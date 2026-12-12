//! The startup update check end to end, against a local HTTP server that answers like the Avenue website
//! (`/api/v1/mods`, `/api/v1/mods/<slug>`, `/api/v1/mods/<slug>/versions/<version>/download` with
//! `X-Avenue-SHA256`, `/api/v1/revoked`) and hosts a signed engine manifest and its zip.
//!
//! Every test works on real files in a temporary sandbox: `.citymod` packages in a mods folder, a profile's
//! `choices.toml`, its confirmation record and a mod's settings file, and an `Engine/` folder with versioned
//! engines. The engine release key is an ephemeral ed25519 key made for each test.

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use avenue_launcher_lib::auto_update::{
    self, ApplyMode, CheckInputs, ConfirmReason, SkipReason, StartupUpdateSummary, check_all,
};
use avenue_launcher_lib::config::Updates;
use avenue_launcher_lib::mods::{self, CHOICES_FILE, CONSENT_FILE};
use avenue_launcher_lib::registry::{self, SHA256_HEADER};
use avenue_launcher_lib::updates::{self, EngineBreak, EngineManifest, EnginePlatform, ReleaseGate};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};

// ---- the mock website -----------------------------------------------------------------------------------------

#[derive(Clone)]
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn json(value: &Value) -> Reply {
        Reply {
            status: 200,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: serde_json::to_vec(value).unwrap(),
        }
    }

    fn bytes(body: &[u8]) -> Reply {
        Reply { status: 200, headers: vec![], body: body.to_vec() }
    }

    fn package(bytes: &[u8], sha256_header: &str) -> Reply {
        Reply { status: 200, headers: vec![(SHA256_HEADER.into(), sha256_header.into())], body: bytes.to_vec() }
    }

    fn status(status: u16) -> Reply {
        Reply { status, headers: vec![], body: b"{\"detail\":\"no\"}".to_vec() }
    }
}

/// Serves `routes` on an ephemeral port until the test process ends. A route with a `?` matches the full request
/// target; one without matches the path whatever the query.
fn serve(routes: Vec<(String, Reply)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    serve_on(listener, routes);
    base
}

fn serve_on(listener: TcpListener, routes: Vec<(String, Reply)>) {
    let routes = Arc::new(routes);
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let routes = Arc::clone(&routes);
            thread::spawn(move || answer(stream, &routes));
        }
    });
}

fn answer(mut stream: TcpStream, routes: &[(String, Reply)]) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let head = String::from_utf8_lossy(&buf);
    let target = head.split_whitespace().nth(1).unwrap_or("/").to_owned();
    let path = target.split('?').next().unwrap_or("/");
    let reply = routes
        .iter()
        .find(|(r, _)| *r == target)
        .or_else(|| routes.iter().find(|(r, _)| !r.contains('?') && r == path))
        .map(|(_, reply)| reply.clone())
        .unwrap_or_else(|| Reply::status(404));
    let mut out =
        format!("HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n", reply.status, reply.body.len());
    for (k, v) in &reply.headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str("\r\n");
    let _ = stream.write_all(out.as_bytes());
    let _ = stream.write_all(&reply.body);
}

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tauri::async_runtime::block_on(f)
}

// ---- packages, listings and the sandbox -----------------------------------------------------------------------

/// A `.citymod` (a zip with `mod.toml` at its root).
fn package(id: &str, version: &str, api: &str, caps: &[&str]) -> Vec<u8> {
    let mut toml =
        format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\napi = \"{api}\"\nkind = \"content\"\n");
    let list: Vec<String> = caps.iter().map(|c| format!("\"{c}\"")).collect();
    toml.push_str(&format!("capabilities = [{}]\n", list.join(", ")));
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mod.toml", opts).unwrap();
        zip.write_all(toml.as_bytes()).unwrap();
        zip.start_file("content/readme.txt", opts).unwrap();
        zip.write_all(format!("{id} {version}").as_bytes()).unwrap();
        zip.finish().unwrap();
    }
    buf.into_inner()
}

/// What the website's own serializers write (`fixtures/website_contract.py`).
fn site_fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/website_contract.json")).unwrap()
}

/// Sets fields of an object the website wrote; each must be one the website writes.
fn with_fields(mut v: Value, fields: &[(&str, Value)]) -> Value {
    for (key, value) in fields {
        assert!(v.get(*key).is_some(), "the website writes no {key:?}");
        v[*key] = value.clone();
    }
    v
}

/// One mod of `GET /api/v1/mods`: the entry the website's `mod_summary_json` writes, for this mod.
fn listed(id: &str, version: &str, bytes: &[u8], api: &str, caps: &[&str], verified: bool) -> Value {
    let slug = id.replace('_', "-");
    let status = if verified { "verified" } else { "unverified" };
    let site = "https://mods.example";
    with_fields(
        site_fixture()["mod_summary"].clone(),
        &[
            ("slug", json!(slug)),
            ("id", json!(id)),
            ("name", json!(id)),
            ("latest_version", json!(version)),
            ("sha256", json!(registry::sha256_hex(bytes))),
            ("size_bytes", json!(bytes.len())),
            ("api", json!(api)),
            ("status", json!(status)),
            ("audit_status", json!(status)),
            ("verified", json!(verified)),
            ("capabilities", json!(caps)),
            ("breaks_original_saves", json!(false)),
            ("dependencies", json!([])),
            ("conflicts", json!([])),
            ("url", json!(format!("{site}/api/v1/mods/{slug}"))),
            ("page_url", json!(format!("{site}/mods/{slug}"))),
            ("download_url", json!(format!("{site}{}", download_path(id, version)))),
            ("install_uri", json!(format!("avenue://install/{slug}/{version}"))),
        ],
    )
}

/// The website's `GET /api/v1/revoked` answer, withdrawing `id` `version` for `reason`.
fn revoked_answer(id: &str, version: &str, reason: &str) -> Value {
    let site = site_fixture()["revoked"].clone();
    let entry = with_fields(
        site["revoked"][0].clone(),
        &[
            ("mod_id", json!(id)),
            ("slug", json!(id.replace('_', "-"))),
            ("version", json!(version)),
            ("sha256", json!("")),
            ("reason", json!(reason)),
        ],
    );
    with_fields(site, &[("count", json!(1)), ("revoked", json!([entry]))])
}

fn download_path(id: &str, version: &str) -> String {
    format!("/api/v1/mods/{}/versions/{version}/download", id.replace('_', "-"))
}

/// A registry that lists `mods` and serves each `(listing, bytes)` with its digest header.
fn registry_routes(mods: &[(Value, Vec<u8>)]) -> Vec<(String, Reply)> {
    let listing: Vec<Value> = mods.iter().map(|(v, _)| v.clone()).collect();
    let mut routes =
        vec![("/api/v1/mods".to_owned(), Reply::json(&json!({ "count": listing.len(), "mods": listing })))];
    for (v, bytes) in mods {
        let path = download_path(v["id"].as_str().unwrap(), v["latest_version"].as_str().unwrap());
        routes.push((path, Reply::package(bytes, v["sha256"].as_str().unwrap())));
    }
    routes
}

struct Sandbox {
    root: PathBuf,
    mods_dir: PathBuf,
    settings: PathBuf,
    engine_settings: PathBuf,
    engine_root: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Sandbox {
        let root = std::env::temp_dir().join(format!("avenue-auto-update-{name}-{}", uuid::Uuid::new_v4().simple()));
        let sb = Sandbox {
            mods_dir: root.join("Mods"),
            settings: root.join("Profiles/enhanced/ModSettings"),
            engine_settings: root.join("ModSettings"),
            engine_root: root.join("Engine"),
            root,
        };
        for d in [&sb.mods_dir, &sb.settings, &sb.engine_settings, &sb.engine_root] {
            std::fs::create_dir_all(d).unwrap();
        }
        sb
    }

    /// Installs `bytes` as `<id>.citymod`, enables it, records the player's confirmation and saves a setting.
    /// Installs `bytes` as the registry does (`<id>.citymod` and its origin record), enabled and confirmed.
    fn install_enabled(&self, id: &str, bytes: &[u8]) {
        self.install_local_enabled(id, bytes);
        let m = mods::read_manifest_from(Cursor::new(bytes)).unwrap();
        mods::record_origin(&self.mods_dir, &m, &registry::sha256_hex(bytes), bytes.len() as u64, true).unwrap();
    }

    /// Copies `bytes` in as `<id>.citymod` by hand (no origin record: a local file), enabled and confirmed.
    fn install_local_enabled(&self, id: &str, bytes: &[u8]) {
        std::fs::write(self.mods_dir.join(format!("{id}.citymod")), bytes).unwrap();
        let m = mods::read_manifest_from(Cursor::new(bytes)).unwrap();
        let mut c = mods::load_choices(&self.settings).unwrap();
        c.enabled.insert(id.to_owned());
        mods::save_choices(&self.settings, &c).unwrap();
        mods::grant_consent(&self.settings, &m.consent_key).unwrap();
        std::fs::write(self.settings.join(format!("{id}.toml")), "speed = 3\nlabel = \"mine\"\n").unwrap();
    }

    fn inputs(&self, base: &str, prefs: Updates) -> CheckInputs {
        CheckInputs {
            prefs,
            registry_base: Some(base.to_owned()),
            engine_source: None,
            engine_root: None,
            current_engine: None,
            mods_dir: self.mods_dir.clone(),
            settings_dirs: vec![self.settings.clone()],
            revocation_dir: Some(self.engine_settings.clone()),
            repo: None,
            game_running: false,
            launcher_version: "0.1.0".into(),
            engine_missing: false,
            defer_engine_install: false,
        }
    }

    fn package_bytes(&self, id: &str) -> Vec<u8> {
        std::fs::read(self.mods_dir.join(format!("{id}.citymod"))).unwrap()
    }

    /// Every file of the mods and settings folders with its bytes: what "touches nothing" compares.
    fn snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else {
                    out.insert(p.clone(), std::fs::read(&p).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.mods_dir, &mut out);
        walk(&self.settings, &mut out);
        out
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Automatic mod updates on, the engine's off (these tests serve no engine anyway).
fn auto_on() -> Updates {
    Updates { auto_update_mods: true, auto_update_engine: false, ..Updates::default() }
}

fn run(inputs: &CheckInputs) -> StartupUpdateSummary {
    block_on(check_all(inputs, &avenue_launcher_lib::launch::UpdateLock::default())).0
}

// ---- 1. mods --------------------------------------------------------------------------------------------------

#[test]
fn opt_in_updates_a_verified_mod_atomically_and_keeps_choices_and_settings() {
    let sb = Sandbox::new("mod-on");
    let v1 = package("roads", "1.0.0", "1.0", &["traffic"]);
    let v2 = package("roads", "1.1.0", "1.0", &["traffic"]);
    sb.install_enabled("roads", &v1);
    let choices_before = std::fs::read(sb.settings.join(CHOICES_FILE)).unwrap();
    let values_before = std::fs::read(sb.settings.join("roads.toml")).unwrap();
    let base = serve(registry_routes(&[(listed("roads", "1.1.0", &v2, "1.0", &["traffic"], true), v2.clone())]));

    let s = run(&sb.inputs(&base, auto_on()));
    assert_eq!(s.failures, []);
    assert_eq!(s.auto_applied_mods.len(), 1);
    let applied = &s.auto_applied_mods[0];
    assert_eq!(
        (applied.id.as_str(), applied.from_version.as_str(), applied.to_version.as_str()),
        ("roads", "1.0.0", "1.1.0")
    );
    assert!(applied.consent_carried);
    assert!(!s.should_show_modal, "a silent update needs no dialog");
    assert!(s.mod_plan.auto_eligible.is_empty() && s.mod_plan.needs_confirmation.is_empty());

    // The new package replaced the old one in place; nothing half-written is left. Beside it sits only the hidden
    // origin record, which the engine skips like every dot file.
    assert_eq!(sb.package_bytes("roads"), v2);
    let names: Vec<_> = std::fs::read_dir(&sb.mods_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| n != mods::ORIGIN_FILE)
        .collect();
    assert_eq!(names, ["roads.citymod"]);
    // The player's choices and the mod's settings are byte for byte what they were.
    assert_eq!(std::fs::read(sb.settings.join(CHOICES_FILE)).unwrap(), choices_before);
    assert_eq!(std::fs::read(sb.settings.join("roads.toml")).unwrap(), values_before);
    // The confirmation carried over: the mod stays on at the next launch.
    let list = mods::list(None, &sb.mods_dir, &sb.settings, true);
    let roads = list.mods.iter().find(|m| m.manifest.id == "roads").unwrap();
    assert_eq!(roads.manifest.version, "1.1.0");
    assert!(roads.enabled && roads.consented && !roads.consent_missing);
    // The registry verified the new version, so it keeps its badge.
    assert!(roads.curated && !roads.needs_confirmation);
    assert!(mods::enforce_consent(None, &sb.mods_dir, &sb.settings).unwrap().is_empty());
}

#[test]
fn opt_in_off_sends_the_update_to_the_dialog_and_touches_nothing() {
    let sb = Sandbox::new("mod-off");
    let v1 = package("roads", "1.0.0", "1.0", &[]);
    let v2 = package("roads", "1.1.0", "1.0", &[]);
    sb.install_enabled("roads", &v1);
    let before = sb.snapshot();
    let base = serve(registry_routes(&[(listed("roads", "1.1.0", &v2, "1.0", &[], true), v2)]));

    let s = run(&sb.inputs(&base, Updates::default()));
    assert!(s.should_show_modal);
    assert!(s.auto_applied_mods.is_empty());
    let u = &s.mod_plan.needs_confirmation[0];
    assert_eq!((u.id.as_str(), u.from_version.as_str(), u.to_version.as_str()), ("roads", "1.0.0", "1.1.0"));
    assert_eq!(u.reasons, [ConfirmReason::AutoUpdateDisabled]);
    assert_eq!(sb.snapshot(), before);
}

#[test]
fn nothing_is_replaced_under_a_running_game() {
    let sb = Sandbox::new("mod-running");
    let v1 = package("roads", "1.0.0", "1.0", &[]);
    let v2 = package("roads", "1.1.0", "1.0", &[]);
    sb.install_enabled("roads", &v1);
    let before = sb.snapshot();
    let base = serve(registry_routes(&[(listed("roads", "1.1.0", &v2, "1.0", &[], true), v2.clone())]));

    let running = CheckInputs { game_running: true, ..sb.inputs(&base, auto_on()) };
    let s = run(&running);
    assert!(s.auto_applied_mods.is_empty() && !s.should_show_modal);
    assert_eq!(s.mod_plan.auto_eligible.len(), 1, "it waits for the next check");
    assert_eq!(sb.snapshot(), before);

    // Once the game has closed, the next check installs it.
    let s = run(&sb.inputs(&base, auto_on()));
    assert_eq!(s.auto_applied_mods.len(), 1);
    assert_eq!(sb.package_bytes("roads"), v2);
}

/// A game process held by `gate` (as a launch holds it), for a check that must ask the process itself.
fn hold_a_running_game(gate: &avenue_launcher_lib::launch::UpdateLock) -> u32 {
    use std::process::{Command, Stdio};
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("ping");
        c.args(["-n", "120", "127.0.0.1"]);
        c
    } else {
        let mut c = Command::new("sleep");
        c.arg("120");
        c
    };
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    gate.start(|| Ok(cmd.spawn().unwrap())).unwrap()
}

/// Ends the game [`hold_a_running_game`] started and waits until the gate sees it gone.
fn end_the_game(gate: &avenue_launcher_lib::launch::UpdateLock, pid: u32) {
    let status = if cfg!(windows) {
        std::process::Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).status()
    } else {
        std::process::Command::new("kill").arg(pid.to_string()).status()
    };
    assert!(status.unwrap().success());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while gate.game_running() {
        assert!(std::time::Instant::now() < deadline, "the game never exited");
        thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Behaviour: the automatic mod update asks the game's process itself (through the launch gate), so a game that
/// started after the check's snapshot said "not running" still holds the update back; once it has exited, the
/// next check installs it.
/// Why: the check read a running flag once at its start and then replaced packages the engine had open (on
/// Windows the copy fails half-way with a sharing violation; elsewhere the engine reads a file that is gone).
#[test]
fn a_mod_update_waits_for_a_game_the_snapshot_missed() {
    let sb = Sandbox::new("mod-gate");
    let v1 = package("roads", "1.0.0", "1.0", &[]);
    let v2 = package("roads", "1.1.0", "1.0", &[]);
    sb.install_enabled("roads", &v1);
    let before = sb.snapshot();
    let base = serve(registry_routes(&[(listed("roads", "1.1.0", &v2, "1.0", &[], true), v2.clone())]));

    let gate = avenue_launcher_lib::launch::UpdateLock::default();
    let pid = hold_a_running_game(&gate);
    let inputs = sb.inputs(&base, auto_on());
    assert!(!inputs.game_running, "the snapshot missed the game");
    let s = block_on(check_all(&inputs, &gate)).0;
    end_the_game(&gate, pid);
    assert!(s.auto_applied_mods.is_empty());
    assert_eq!(s.mod_plan.auto_eligible.len(), 1, "it waits for the next check");
    assert_eq!(sb.snapshot(), before, "no package was touched under the game");

    let s = block_on(check_all(&inputs, &gate)).0;
    assert_eq!(s.auto_applied_mods.len(), 1);
    assert_eq!(sb.package_bytes("roads"), v2);
}

#[test]
fn a_pinned_mod_is_skipped_even_with_automatic_updates_on() {
    let sb = Sandbox::new("mod-pin");
    let v1 = package("roads", "1.0.0", "1.0", &[]);
    let v2 = package("roads", "1.1.0", "1.0", &[]);
    sb.install_enabled("roads", &v1);
    let before = sb.snapshot();
    let base = serve(registry_routes(&[(listed("roads", "1.1.0", &v2, "1.0", &[], true), v2)]));

    let prefs = Updates { pinned_mods: ["roads".to_owned()].into(), ..auto_on() };
    let s = run(&sb.inputs(&base, prefs));
    assert_eq!(s.mod_plan.skipped.len(), 1);
    assert_eq!(s.mod_plan.skipped[0].reason, SkipReason::Pinned);
    assert!(s.auto_applied_mods.is_empty() && !s.should_show_modal);
    assert_eq!(sb.snapshot(), before);
}

#[test]
fn an_unverified_mod_waits_for_the_dialog_when_only_verified_mods_update_alone() {
    let sb = Sandbox::new("mod-unverified");
    let v1 = package("roads", "1.0.0", "1.0", &[]);
    let v2 = package("roads", "1.0.1", "1.0", &[]);
    sb.install_enabled("roads", &v1);
    let before = sb.snapshot();
    let base = serve(registry_routes(&[(listed("roads", "1.0.1", &v2, "1.0", &[], false), v2.clone())]));

    let s = run(&sb.inputs(&base, auto_on()));
    assert!(s.auto_applied_mods.is_empty());
    assert_eq!(s.mod_plan.needs_confirmation[0].reasons, [ConfirmReason::UnverifiedMod]);
    assert!(!s.mod_plan.needs_confirmation[0].verified);
    assert!(s.should_show_modal);
    assert_eq!(sb.snapshot(), before);

    // A player who allows unverified mods gets it on its own (still only after the SHA-256 check).
    let s = run(&sb.inputs(&base, Updates { auto_update_mods_verified_only: false, ..auto_on() }));
    assert_eq!(s.auto_applied_mods.len(), 1);
    assert_eq!(sb.package_bytes("roads"), v2);
}

#[test]
fn a_new_capability_is_never_granted_silently() {
    let sb = Sandbox::new("mod-caps");
    let v1 = package("hud", "1.0.0", "1.0", &[]);
    let v2 = package("hud", "1.1.0", "1.0", &["ui"]);
    sb.install_enabled("hud", &v1);
    let before = sb.snapshot();
    let base = serve(registry_routes(&[(listed("hud", "1.1.0", &v2, "1.0", &["ui"], true), v2.clone())]));

    let s = run(&sb.inputs(&base, auto_on()));
    assert!(s.auto_applied_mods.is_empty());
    let u = &s.mod_plan.needs_confirmation[0];
    assert_eq!(u.reasons, [ConfirmReason::NewCapabilities { capabilities: vec!["ui".into()] }]);
    assert_eq!(u.added_capabilities, ["ui"]);
    assert!(s.should_show_modal);
    assert_eq!(sb.snapshot(), before);
}

#[test]
fn a_listing_that_hides_a_new_capability_is_caught_by_the_package_check() {
    let sb = Sandbox::new("mod-caps-lie");
    let v1 = package("hud", "1.0.0", "1.0", &[]);
    let v2 = package("hud", "1.1.0", "1.0", &["ui", "input"]);
    sb.install_enabled("hud", &v1);
    let before = sb.snapshot();
    // The registry claims the new version asks for nothing.
    let base = serve(registry_routes(&[(listed("hud", "1.1.0", &v2, "1.0", &[], true), v2)]));

    let s = run(&sb.inputs(&base, auto_on()));
    assert!(s.auto_applied_mods.is_empty(), "the package asks for more than the installed version");
    let u = &s.mod_plan.needs_confirmation[0];
    assert_eq!(u.reasons, [ConfirmReason::NewCapabilities { capabilities: vec!["input".into(), "ui".into()] }]);
    assert!(s.should_show_modal);
    assert_eq!(sb.snapshot(), before);
}

#[test]
fn a_mod_for_another_api_line_is_refused() {
    let sb = Sandbox::new("mod-api");
    let v1 = package("roads", "1.0.0", "1.0", &[]);
    // The engine serves API 1.0 only: the listing's 2.0 package is never downloaded.
    let base =
        serve(registry_routes(&[(listed("roads", "1.1.0", b"whatever", "2.0", &[], true), b"whatever".to_vec())]));
    sb.install_enabled("roads", &v1);
    let before = sb.snapshot();

    let s = run(&sb.inputs(&base, auto_on()));
    assert_eq!(
        s.mod_plan.skipped[0].reason,
        SkipReason::IncompatibleApi { required: "2.0".into(), supported: vec!["1.0".into(), "1.1".into()] }
    );
    assert!(s.auto_applied_mods.is_empty() && !s.should_show_modal);
    assert_eq!(sb.snapshot(), before);
}

#[test]
fn a_tampered_download_fails_cleanly_and_the_old_package_stays() {
    let sb = Sandbox::new("mod-tamper");
    let v1 = package("roads", "1.0.0", "1.0", &[]);
    let v2 = package("roads", "1.1.0", "1.0", &[]);
    let evil = package("roads", "1.1.0", "1.0", &["cheats"]);
    sb.install_enabled("roads", &v1);
    let before = sb.snapshot();
    let entry = listed("roads", "1.1.0", &v2, "1.0", &[], true);
    let good_sha = entry["sha256"].as_str().unwrap().to_owned();

    // Other bytes than the listed ones, with the listed digest in the header.
    let mut routes = registry_routes(&[(entry.clone(), v2.clone())]);
    routes.retain(|(p, _)| !p.ends_with("/download"));
    routes.push((download_path("roads", "1.1.0"), Reply::package(&evil, &good_sha)));
    let s = run(&sb.inputs(&serve(routes), auto_on()));
    assert!(s.auto_applied_mods.is_empty());
    assert_eq!(s.failures.len(), 1);
    assert!(s.failures[0].error.contains("SHA-256 mismatch"), "{}", s.failures[0].error);
    assert_eq!(s.failures[0].id.as_deref(), Some("roads"));
    assert_eq!(sb.snapshot(), before, "the old .citymod is untouched and nothing half-written is left");

    // The right bytes with a header that disagrees with the listing: refused too.
    let mut routes = registry_routes(&[(entry, v2)]);
    routes.retain(|(p, _)| !p.ends_with("/download"));
    routes.push((
        download_path("roads", "1.1.0"),
        Reply::package(&package("roads", "1.1.0", "1.0", &[]), &"0".repeat(64)),
    ));
    let s = run(&sb.inputs(&serve(routes), auto_on()));
    assert!(s.failures[0].error.contains("SHA-256 mismatch"), "{}", s.failures[0].error);
    assert_eq!(sb.snapshot(), before);
}

/// Behaviour: a mod the player copied in by hand (no registry install on record) is never replaced by the
/// registry's release of the same id, with automatic updates on: nothing is installed, nothing is offered in the
/// dialog, and the folders keep every byte.
/// Why: the update matched installed packages by id only, so a sideloaded build was silently overwritten.
#[test]
fn a_sideloaded_package_is_never_auto_updated() {
    let sb = Sandbox::new("mod-sideloaded");
    let mine = package("roads", "1.0.0", "1.0", &[]);
    let v2 = package("roads", "1.1.0", "1.0", &[]);
    sb.install_local_enabled("roads", &mine);
    let before = sb.snapshot();
    let base = serve(registry_routes(&[(listed("roads", "1.1.0", &v2, "1.0", &[], true), v2)]));

    let s = run(&sb.inputs(&base, auto_on()));
    assert!(s.auto_applied_mods.is_empty(), "{:?}", s.auto_applied_mods);
    assert!(s.mod_plan.auto_eligible.is_empty() && s.mod_plan.needs_confirmation.is_empty());
    assert!(s.failures.is_empty(), "{:?}", s.failures);
    assert_eq!(sb.package_bytes("roads"), mine);
    assert_eq!(sb.snapshot(), before);
}

#[test]
fn a_revoked_release_is_never_auto_updated() {
    let sb = Sandbox::new("mod-revoked");
    let v1 = package("roads", "1.0.0", "1.0", &[]);
    let v2 = package("roads", "1.1.0", "1.0", &[]);
    sb.install_enabled("roads", &v1);
    let before = sb.snapshot();
    let mut routes = registry_routes(&[(listed("roads", "1.1.0", &v2, "1.0", &[], true), v2)]);
    routes.push(("/api/v1/revoked".into(), Reply::json(&revoked_answer("roads", "1.1.0", "malware"))));

    let s = run(&sb.inputs(&serve(routes), auto_on()));
    assert_eq!(s.mod_plan.skipped[0].reason, SkipReason::Revoked { reason: "malware".into() });
    assert!(s.auto_applied_mods.is_empty() && !s.should_show_modal);
    assert_eq!(sb.snapshot(), before);
}

#[test]
fn the_dialog_applies_a_confirmed_update_with_exactly_the_capabilities_shown() {
    let sb = Sandbox::new("mod-confirm");
    let v1 = package("hud", "1.0.0", "1.0", &[]);
    let v2 = package("hud", "1.1.0", "1.0", &["ui"]);
    sb.install_enabled("hud", &v1);
    let choices_before = std::fs::read(sb.settings.join(CHOICES_FILE)).unwrap();
    let base = serve(registry_routes(&[(listed("hud", "1.1.0", &v2, "1.0", &["ui"], true), v2.clone())]));
    let s = run(&sb.inputs(&base, auto_on()));
    let offered = s.mod_plan.needs_confirmation.clone();
    assert_eq!(offered.len(), 1);

    // The player said yes to "ui": the update installs and the confirmation covers it.
    let installed = auto_update::installed_mods(None, &sb.mods_dir, &sb.settings);
    let report = block_on(auto_update::apply_mod_updates(
        &base,
        &offered,
        &installed,
        &sb.mods_dir,
        std::slice::from_ref(&sb.settings),
        &[],
        ApplyMode::Confirmed,
    ));
    assert_eq!(report.failed, []);
    assert_eq!(report.applied[0].to_version, "1.1.0");
    assert!(report.applied[0].consent_carried);
    assert_eq!(sb.package_bytes("hud"), v2);
    assert_eq!(std::fs::read(sb.settings.join(CHOICES_FILE)).unwrap(), choices_before);
    let consent = std::fs::read_to_string(sb.settings.join(CONSENT_FILE)).unwrap();
    let new_key = mods::read_manifest_from(Cursor::new(&v2)).unwrap().consent_key;
    assert!(consent.contains(&new_key), "{consent}");
    assert!(mods::enforce_consent(None, &sb.mods_dir, &sb.settings).unwrap().is_empty());
}

#[test]
fn a_confirmed_update_whose_package_asks_for_more_than_was_shown_is_refused() {
    let sb = Sandbox::new("mod-confirm-more");
    let v1 = package("hud", "1.0.0", "1.0", &[]);
    let v2 = package("hud", "1.1.0", "1.0", &["ui", "cheats"]);
    sb.install_enabled("hud", &v1);
    let before = sb.snapshot();
    // The dialog showed "ui" only.
    let base = serve(registry_routes(&[(listed("hud", "1.1.0", &v2, "1.0", &["ui"], true), v2)]));
    let s = run(&sb.inputs(&base, Updates::default()));
    let installed = auto_update::installed_mods(None, &sb.mods_dir, &sb.settings);
    let report = block_on(auto_update::apply_mod_updates(
        &base,
        &s.mod_plan.needs_confirmation,
        &installed,
        &sb.mods_dir,
        std::slice::from_ref(&sb.settings),
        &[],
        ApplyMode::Confirmed,
    ));
    assert!(report.applied.is_empty());
    assert!(report.failed[0].error.contains("cheats"), "{}", report.failed[0].error);
    assert_eq!(sb.snapshot(), before);
}

#[test]
fn an_install_link_resolves_even_when_the_search_misses_the_hyphenated_slug() {
    let bytes = package("skyline_props", "1.2.0", "1.0", &[]);
    let entry = listed("skyline_props", "1.2.0", &bytes, "1.0", &[], true);
    // No per-mod page, and a search that does not match the slug: the full listing still finds it.
    let routes = vec![
        ("/api/v1/mods?q=skyline-props".to_owned(), Reply::json(&json!({"count": 0, "mods": []}))),
        ("/api/v1/mods".to_owned(), Reply::json(&json!({"count": 1, "mods": [entry.clone()]}))),
    ];
    let base = serve(routes);
    let w = block_on(registry::find_mod_by_slug(&base, "skyline-props")).unwrap();
    assert_eq!((w.id.as_str(), w.latest_version.as_str()), ("skyline_props", "1.2.0"));

    // A registry with the per-mod page answers from there.
    let base = serve(vec![("/api/v1/mods/skyline-props".to_owned(), Reply::json(&entry))]);
    assert_eq!(block_on(registry::find_mod_by_slug(&base, "skyline-props")).unwrap().id, "skyline_props");

    // A slug nobody lists is an error, never another mod.
    let base = serve(vec![("/api/v1/mods".to_owned(), Reply::json(&json!({"count": 1, "mods": [entry]})))]);
    let err = block_on(registry::find_mod_by_slug(&base, "other-mod")).unwrap_err();
    assert!(err.contains("no mod"), "{err}");
}

// ---- 2. the engine --------------------------------------------------------------------------------------------

fn exe() -> &'static str {
    if cfg!(windows) { "avenue.exe" } else { "avenue" }
}

/// An ephemeral release key: 32 random bytes from two v4 UUIDs.
fn release_key() -> (SigningKey, String) {
    let mut seed = [0u8; 32];
    seed[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    seed[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    let sk = SigningKey::from_bytes(&seed);
    let pk = hex::encode(sk.verifying_key().to_bytes());
    (sk, pk)
}

fn engine_zip(tag: &[u8]) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .unix_permissions(0o755);
        zip.start_file(exe(), opts).unwrap();
        zip.write_all(tag).unwrap();
        zip.finish().unwrap();
    }
    buf.into_inner()
}

/// A format-1 manifest of `version` for this machine, its archive at `url`, signed by `sk` over the gate too.
fn signed_manifest(sk: &SigningKey, version: &str, bytes: &[u8], url: &str, gate: ReleaseGate) -> EngineManifest {
    let sha = registry::sha256_hex(bytes);
    let message = updates::signed_message_for(version, &updates::target(), &sha, &gate);
    let signature = hex::encode(sk.sign(message.as_bytes()).to_bytes());
    let platform = EnginePlatform { url: url.into(), sha256: sha, size: bytes.len() as u64, signature };
    EngineManifest {
        format: 1,
        version: version.into(),
        notes: format!("Avenue {version}"),
        pub_date: None,
        platforms: [(updates::target(), platform)].into(),
        gate,
    }
}

/// Puts `version` in `Engine/<version>/avenue` and makes it the active one (what an earlier update left).
fn preinstall(root: &Path, version: &str, tag: &[u8]) {
    std::fs::create_dir_all(root.join(version)).unwrap();
    std::fs::write(root.join(version).join(exe()), tag).unwrap();
    std::fs::write(root.join(updates::CURRENT_FILE), format!("{version}\n")).unwrap();
}

/// An engine host serving the manifest built by `manifest` (given the archive's URL) and the archive bytes `served`.
fn engine_host(manifest: impl Fn(&str) -> EngineManifest, served: &[u8]) -> (String, EngineManifest) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let m = manifest(&format!("{base}/engine/avenue.zip"));
    serve_on(
        listener,
        vec![
            ("/engine/manifest.json".to_owned(), Reply::json(&serde_json::to_value(&m).unwrap())),
            ("/engine/avenue.zip".to_owned(), Reply::bytes(served)),
        ],
    );
    (base, m)
}

fn engine_inputs(sb: &Sandbox, host: &str, pk: &str, prefs: Updates) -> CheckInputs {
    CheckInputs {
        registry_base: None,
        engine_source: Some((format!("{host}/engine/manifest.json"), pk.to_owned())),
        engine_root: Some(sb.engine_root.clone()),
        current_engine: updates::current_version(&sb.engine_root),
        ..sb.inputs("http://unused", prefs)
    }
}

fn read_current(root: &Path) -> String {
    std::fs::read_to_string(root.join(updates::CURRENT_FILE)).unwrap().trim().to_owned()
}

#[test]
fn a_clean_engine_upgrade_switches_current_keeps_previous_and_rolls_back() {
    let sb = Sandbox::new("engine-upgrade");
    let (sk, pk) = release_key();
    preinstall(&sb.engine_root, "0.1.0", b"engine 0.1.0");
    let zip = engine_zip(b"engine 0.2.0");
    let (host, _) = engine_host(|url| signed_manifest(&sk, "0.2.0", &zip, url, ReleaseGate::default()), &zip);

    let prefs = Updates { auto_update_engine: true, ..Updates::default() };
    let s = run(&engine_inputs(&sb, &host, &pk, prefs));
    assert_eq!(s.failures, []);
    assert_eq!(s.auto_applied_engine.as_deref(), Some("0.2.0"));
    assert!(!s.should_show_modal);
    assert!(s.can_rollback_engine);
    assert_eq!(s.previous_engine_version.as_deref(), Some("0.1.0"));
    assert_eq!(read_current(&sb.engine_root), "0.2.0");
    assert_eq!(std::fs::read_to_string(sb.engine_root.join(updates::PREVIOUS_FILE)).unwrap().trim(), "0.1.0");
    assert_eq!(std::fs::read(sb.engine_root.join("0.2.0").join(exe())).unwrap(), b"engine 0.2.0");
    assert_eq!(std::fs::read(updates::current_binary(&sb.engine_root).unwrap()).unwrap(), b"engine 0.2.0");
    assert!(updates::engine_status(&sb.engine_root).unverified, "proven only by its first start");

    // Rollback: Engine/current points at 0.1.0 again, with its program intact.
    let rb = updates::rollback_engine(&sb.engine_root).unwrap();
    assert_eq!((rb.from.as_str(), rb.to.as_str()), ("0.2.0", "0.1.0"));
    assert_eq!(read_current(&sb.engine_root), "0.1.0");
    assert_eq!(std::fs::read(updates::current_binary(&sb.engine_root).unwrap()).unwrap(), b"engine 0.1.0");
    assert!(!updates::engine_status(&sb.engine_root).can_rollback);
}

/// The launcher's side of `updates::on_updated_engine_exit`: keeps the skipped version and the announcements.
#[derive(Default)]
struct ExitHost {
    skipped: std::cell::RefCell<Option<String>>,
    announced: std::cell::RefCell<Vec<updates::Rollback>>,
}

impl updates::UpdatedEngineHost for ExitHost {
    fn remember_skipped_engine(&self, version: &str) -> Result<(), String> {
        *self.skipped.borrow_mut() = Some(version.to_owned());
        Ok(())
    }

    fn announce_rollback(&self, rb: &updates::Rollback, skip_error: Option<&str>) {
        assert_eq!(skip_error, None);
        self.announced.borrow_mut().push(rb.clone());
    }
}

#[test]
fn a_failed_first_start_of_an_auto_installed_engine_rolls_back() {
    let sb = Sandbox::new("engine-boot");
    let (sk, pk) = release_key();
    preinstall(&sb.engine_root, "0.1.0", b"engine 0.1.0");
    let zip = engine_zip(b"engine 0.2.0");
    let (host, _) = engine_host(|url| signed_manifest(&sk, "0.2.0", &zip, url, ReleaseGate::default()), &zip);
    let prefs = Updates { auto_update_engine: true, ..Updates::default() };
    let s = run(&engine_inputs(&sb, &host, &pk, prefs.clone()));
    assert_eq!(s.auto_applied_engine.as_deref(), Some("0.2.0"));

    // The engine exits with an error two seconds after it started: the launcher's exit handler rolls back.
    let exits = ExitHost::default();
    let crash = updates::EngineRun {
        ran_for: std::time::Duration::from_secs(2),
        exit_code: Some(101),
        signal: None,
        panicked: false,
        stopped_by_user: false,
    };
    let rb = updates::Rollback { from: "0.2.0".into(), to: "0.1.0".into() };
    assert_eq!(
        updates::on_updated_engine_exit(&sb.engine_root, &crash, &exits),
        updates::EngineExitVerdict::RolledBack(rb.clone())
    );
    assert_eq!(read_current(&sb.engine_root), "0.1.0");
    assert_eq!(*exits.announced.borrow(), [rb]);
    let skipped = exits.skipped.borrow().clone();
    assert_eq!(skipped.as_deref(), Some("0.2.0"));

    // With the skip saved, the next startup check does not install the failed release again.
    let next = run(&engine_inputs(&sb, &host, &pk, Updates { skipped_engine_version: skipped, ..prefs }));
    assert_eq!(next.failures, []);
    assert_eq!(next.auto_applied_engine, None);
    assert_eq!(read_current(&sb.engine_root), "0.1.0");
}

#[test]
fn breaking_changes_or_another_mod_api_line_always_wait_for_the_player() {
    for (name, gate, reason) in [
        (
            "breaking",
            ReleaseGate { breaking_changes: vec!["New save format".into()], ..ReleaseGate::default() },
            EngineBreak::BreakingChange { text: "New save format".into() },
        ),
        (
            "api",
            ReleaseGate { mod_api_line: Some("2.0".into()), ..ReleaseGate::default() },
            EngineBreak::ApiLineChanged { from: "1.1".into(), to: "2.0".into() },
        ),
        (
            "caps",
            ReleaseGate { required_capabilities: vec!["shaders".into()], ..ReleaseGate::default() },
            EngineBreak::NewCapabilities { capabilities: vec!["shaders".into()] },
        ),
    ] {
        let sb = Sandbox::new(&format!("engine-{name}"));
        let (sk, pk) = release_key();
        preinstall(&sb.engine_root, "0.1.0", b"engine 0.1.0");
        let zip = engine_zip(b"engine 0.2.0");
        let (host, _) = engine_host(|url| signed_manifest(&sk, "0.2.0", &zip, url, gate.clone()), &zip);

        let s = run(&engine_inputs(&sb, &host, &pk, Updates { auto_update_engine: true, ..Updates::default() }));
        assert_eq!(s.failures, [], "{name}");
        assert_eq!(s.auto_applied_engine, None, "{name}: never installed silently");
        assert!(s.engine_needs_confirm && s.should_show_modal, "{name}");
        assert_eq!(s.engine_breaking_reasons, [reason], "{name}");
        let offer = s.engine_offer.as_ref().unwrap();
        assert_eq!(offer.version, "0.2.0");
        assert_eq!(read_current(&sb.engine_root), "0.1.0", "{name}");
        assert!(!sb.engine_root.join("0.2.0").exists(), "{name}");
    }
}

#[test]
fn automatic_engine_updates_off_still_offer_the_update_in_the_dialog() {
    let sb = Sandbox::new("engine-ask");
    let (sk, pk) = release_key();
    preinstall(&sb.engine_root, "0.1.0", b"engine 0.1.0");
    let zip = engine_zip(b"engine 0.2.0");
    let (host, _) = engine_host(|url| signed_manifest(&sk, "0.2.0", &zip, url, ReleaseGate::default()), &zip);
    let off = Updates { auto_update_engine: false, ..Updates::default() };
    let s = run(&engine_inputs(&sb, &host, &pk, off.clone()));
    assert!(s.should_show_modal && !s.engine_needs_confirm);
    assert_eq!(s.engine_offer.as_ref().map(|o| o.version.as_str()), Some("0.2.0"));
    assert_eq!(read_current(&sb.engine_root), "0.1.0");
    // A skipped version is not offered at start.
    let skipped = Updates { skipped_engine_version: Some("0.2.0".into()), ..off };
    let s = run(&engine_inputs(&sb, &host, &pk, skipped));
    assert!(s.engine_offer.is_none() && !s.should_show_modal);
}

/// Behaviour: a skipped engine version is not shown at start, but the check still keeps it as the held offer, so
/// Settings > Updates (which offers skipped versions too) can install it after the startup check ran.
/// Why: the startup check replaced the held offer with "none", so the Settings card's Install answered "check for
/// updates first" for the very version it showed.
#[test]
fn a_skipped_engine_version_stays_held_for_settings() {
    let sb = Sandbox::new("engine-skip-held");
    let (sk, pk) = release_key();
    preinstall(&sb.engine_root, "0.1.0", b"engine 0.1.0");
    let zip = engine_zip(b"engine 0.2.0");
    let (host, _) = engine_host(|url| signed_manifest(&sk, "0.2.0", &zip, url, ReleaseGate::default()), &zip);
    let skipped = Updates { skipped_engine_version: Some("0.2.0".into()), ..Updates::default() };
    let (summary, held) = block_on(check_all(
        &engine_inputs(&sb, &host, &pk, skipped),
        &avenue_launcher_lib::launch::UpdateLock::default(),
    ));
    assert!(summary.engine_offer.is_none() && !summary.should_show_modal, "not offered at start");
    assert_eq!(held.engine_offer.map(|o| o.version), Some("0.2.0".to_owned()), "still held for Settings");
    assert_eq!(read_current(&sb.engine_root), "0.1.0");
}

#[test]
fn a_release_for_a_newer_launcher_is_blocked_with_a_clear_message() {
    let sb = Sandbox::new("engine-min-launcher");
    let (sk, pk) = release_key();
    preinstall(&sb.engine_root, "0.1.0", b"engine 0.1.0");
    let zip = engine_zip(b"engine 0.2.0");
    let gate = ReleaseGate { min_launcher_version: Some("99.0.0".into()), ..ReleaseGate::default() };
    let (host, m) = engine_host(|url| signed_manifest(&sk, "0.2.0", &zip, url, gate.clone()), &zip);

    let s = run(&engine_inputs(&sb, &host, &pk, Updates { auto_update_engine: true, ..Updates::default() }));
    assert_eq!(s.auto_applied_engine, None);
    assert!(s.engine_needs_confirm && s.should_show_modal);
    let blocked = s.engine_blocked.as_deref().unwrap();
    assert!(blocked.starts_with("Update the Launcher first") && blocked.contains("99.0.0"), "{blocked}");

    // Even asked directly, the install is refused before anything is downloaded or written.
    let offer = updates::pick(&m, &updates::target(), Some("0.1.0"), &pk).unwrap().unwrap();
    let err = block_on(auto_update::install_engine_offer(
        &sb.engine_root,
        &offer,
        &pk,
        true,
        &avenue_launcher_lib::launch::UpdateLock::default(),
    ))
    .unwrap_err();
    assert!(err.starts_with("Update the Launcher first"), "{err}");
    assert_eq!(read_current(&sb.engine_root), "0.1.0");
    assert!(!sb.engine_root.join("0.2.0").exists());
}

#[test]
fn a_forged_signature_is_rejected_and_current_is_untouched() {
    let sb = Sandbox::new("engine-forged");
    let (_, pk) = release_key();
    let (attacker, _) = release_key();
    preinstall(&sb.engine_root, "0.1.0", b"engine 0.1.0");
    let zip = engine_zip(b"evil engine");
    let (host, _) = engine_host(|url| signed_manifest(&attacker, "0.2.0", &zip, url, ReleaseGate::default()), &zip);

    let s = run(&engine_inputs(&sb, &host, &pk, Updates { auto_update_engine: true, ..Updates::default() }));
    assert_eq!(s.auto_applied_engine, None);
    assert!(s.engine_offer.is_none() && !s.should_show_modal);
    assert_eq!(s.failures.len(), 1);
    assert!(s.failures[0].error.contains("signature"), "{}", s.failures[0].error);
    assert_eq!(read_current(&sb.engine_root), "0.1.0");
    assert!(!sb.engine_root.join("0.2.0").exists());
}

#[test]
fn a_swapped_archive_is_rejected_and_current_is_untouched() {
    let sb = Sandbox::new("engine-swapped");
    let (sk, pk) = release_key();
    preinstall(&sb.engine_root, "0.1.0", b"engine 0.1.0");
    let zip = engine_zip(b"engine 0.2.0");
    let evil = engine_zip(b"evil engine");
    // The manifest is genuine, the host serves other bytes.
    let (host, _) = engine_host(|url| signed_manifest(&sk, "0.2.0", &zip, url, ReleaseGate::default()), &evil);

    let s = run(&engine_inputs(&sb, &host, &pk, Updates { auto_update_engine: true, ..Updates::default() }));
    assert_eq!(s.auto_applied_engine, None);
    assert!(s.failures[0].error.contains("SHA-256"), "{}", s.failures[0].error);
    // The offer stays in the dialog (a later try may get the right bytes).
    assert!(s.engine_offer.is_some() && s.should_show_modal);
    assert_eq!(read_current(&sb.engine_root), "0.1.0");
    assert!(!sb.engine_root.join("0.2.0").exists());
    let leftovers: Vec<_> = std::fs::read_dir(&sb.engine_root)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with('.'))
        .collect();
    assert!(leftovers.is_empty(), "no staging folder is left");
}

#[test]
fn a_downgrade_is_never_offered_or_installed() {
    let sb = Sandbox::new("engine-downgrade");
    let (sk, pk) = release_key();
    preinstall(&sb.engine_root, "0.2.0", b"engine 0.2.0");
    let zip = engine_zip(b"engine 0.1.0");
    let (host, m) = engine_host(|url| signed_manifest(&sk, "0.1.0", &zip, url, ReleaseGate::default()), &zip);

    let s = run(&engine_inputs(&sb, &host, &pk, Updates { auto_update_engine: true, ..Updates::default() }));
    assert_eq!(s.failures, []);
    assert!(s.engine_offer.is_none() && s.auto_applied_engine.is_none() && !s.should_show_modal);

    // A validly signed older release forced through the installer is refused as well.
    let offer = updates::pick(&m, &updates::target(), None, &pk).unwrap().unwrap();
    let err = block_on(auto_update::install_engine_offer(
        &sb.engine_root,
        &offer,
        &pk,
        true,
        &avenue_launcher_lib::launch::UpdateLock::default(),
    ))
    .unwrap_err();
    assert!(err.contains("downgrade"), "{err}");
    assert_eq!(read_current(&sb.engine_root), "0.2.0");
    assert_eq!(std::fs::read(updates::current_binary(&sb.engine_root).unwrap()).unwrap(), b"engine 0.2.0");
}

// ---- the first-run engine install -----------------------------------------------------------------------------

/// Behaviour: with no engine at all, the startup check neither installs one on its own nor offers one in the
/// update dialog, even with automatic engine updates on; it only says the engine is missing.
/// Why: the first-run install owns that download, with its progress and a Retry; a silent second download in the
/// startup check left the player with an empty Engine folder and nothing but a line in the update dialog.
#[test]
fn with_no_engine_the_startup_check_leaves_the_engine_to_the_first_run_install() {
    let sb = Sandbox::new("engine-missing-check");
    let (sk, pk) = release_key();
    let zip = engine_zip(b"engine 0.0.1");
    let (host, _) = engine_host(|url| signed_manifest(&sk, "0.0.1", &zip, url, ReleaseGate::default()), &zip);
    let prefs = Updates { auto_update_engine: true, ..Updates::default() };
    let s = run(&CheckInputs { engine_missing: true, ..engine_inputs(&sb, &host, &pk, prefs) });
    assert!(s.engine_missing);
    assert_eq!(s.failures, []);
    assert_eq!(s.auto_applied_engine, None);
    assert_eq!(s.engine_offer, None);
    assert!(!s.should_show_modal);
    assert_eq!(updates::current_version(&sb.engine_root), None, "nothing was installed");
}

/// Behaviour: the first-run install takes the newest release into an empty Engine folder whatever the update
/// preferences say (automatic updates off, that very version skipped), and reports the download from 0 to the
/// signed size, then the install.
/// Why: without an engine nothing can be played; the window draws its progress bar from these events.
#[test]
fn the_first_run_install_fills_an_empty_engine_folder_and_reports_its_progress() {
    let sb = Sandbox::new("engine-first-run");
    let (sk, pk) = release_key();
    let zip = engine_zip(&vec![7u8; 300_000]);
    let (host, _) = engine_host(|url| signed_manifest(&sk, "0.0.1", &zip, url, ReleaseGate::default()), &zip);
    let manifest = block_on(updates::fetch_manifest(&format!("{host}/engine/manifest.json"))).unwrap();
    // An empty Engine folder has no engine, even when the launcher was built with an engine version (the update
    // check's fallback): a first install of that same version must not be refused as "already installed".
    let current = auto_update::first_install_current(&sb.engine_root);
    assert_eq!(current, None);
    assert!(updates::version_to_update_from(&sb.engine_root, Some("0.0.1".into())).is_some(), "the check's fallback");
    let offer = auto_update::first_install_offer(&manifest, &updates::target(), current.as_deref(), &pk).unwrap();

    let mut seen = Vec::new();
    let lock = avenue_launcher_lib::launch::UpdateLock::default();
    let done = block_on(auto_update::install_engine_offer_reporting(&sb.engine_root, &offer, &pk, true, &lock, |p| {
        seen.push(p)
    }))
    .unwrap();
    assert_eq!(done.version, "0.0.1");
    assert_eq!(updates::current_version(&sb.engine_root).as_deref(), Some("0.0.1"));
    assert!(updates::current_binary(&sb.engine_root).is_some());

    use auto_update::EngineInstallProgress::{Downloading, Installing};
    let total = zip.len() as u64;
    assert_eq!(seen.first(), Some(&Downloading { received: 0, total }));
    assert_eq!(seen.last(), Some(&Installing));
    assert_eq!(seen[seen.len() - 2], Downloading { received: total, total });
    assert!(seen.len() <= 103, "at most one event per percent: {}", seen.len());
    let received: Vec<u64> =
        seen.iter().filter_map(|p| if let Downloading { received, .. } = p { Some(*received) } else { None }).collect();
    assert!(received.windows(2).all(|w| w[0] <= w[1]), "the bar never goes back: {received:?}");

    // Installed now: a second first install has nothing to do, and says so.
    let current = updates::version_to_update_from(&sb.engine_root, None);
    let err = auto_update::first_install_offer(&manifest, &updates::target(), current.as_deref(), &pk).unwrap_err();
    assert!(err.contains("already installed"), "{err}");
}

/// Behaviour: a release whose archive is not there (a draft release answers 404) fails the first-run install with
/// the address and the status, and leaves the Engine folder as it was; a release without this machine says so.
/// Why: the window shows that error next to Retry, and nothing half-installed may be left to launch.
#[test]
fn a_missing_archive_fails_the_first_run_install_and_installs_nothing() {
    let sb = Sandbox::new("engine-first-run-404");
    let (sk, pk) = release_key();
    let zip = engine_zip(b"engine 0.0.1");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let m = signed_manifest(&sk, "0.0.1", &zip, &format!("{base}/download/avenue-0.0.1.zip"), ReleaseGate::default());
    serve_on(listener, vec![("/engine/manifest.json".to_owned(), Reply::json(&serde_json::to_value(&m).unwrap()))]);

    let offer = auto_update::first_install_offer(&m, &updates::target(), None, &pk).unwrap();
    let lock = avenue_launcher_lib::launch::UpdateLock::default();
    let err = block_on(auto_update::install_engine_offer_reporting(&sb.engine_root, &offer, &pk, true, &lock, |_| {}))
        .unwrap_err();
    assert!(err.contains("avenue-0.0.1.zip") && err.contains("404"), "{err}");
    assert_eq!(updates::current_version(&sb.engine_root), None);
    assert_eq!(std::fs::read_dir(&sb.engine_root).unwrap().count(), 0, "nothing left in Engine/");

    let elsewhere = EngineManifest { platforms: BTreeMap::new(), ..m };
    let err = auto_update::first_install_offer(&elsewhere, &updates::target(), None, &pk).unwrap_err();
    assert!(err.contains("no download for this computer"), "{err}");
}

/// Behaviour: in the launcher the startup check holds a release that may install on its own and says so
/// (`engine_auto_install`) instead of installing it, so the window installs it with its progress on the Play key;
/// a release with a breaking change is never marked to install alone: it waits for the player's yes.
/// Why: the engine updates on its own by default, visibly, and asks only when the release breaks something.
#[test]
fn the_launcher_installs_a_safe_engine_release_itself_and_asks_only_for_a_breaking_one() {
    let (sk, pk) = release_key();
    for (name, gate, auto) in [
        ("safe", ReleaseGate::default(), true),
        ("breaking", ReleaseGate { breaking_changes: vec!["New save format".into()], ..ReleaseGate::default() }, false),
    ] {
        let sb = Sandbox::new(&format!("engine-deferred-{name}"));
        preinstall(&sb.engine_root, "0.1.0", b"engine 0.1.0");
        let zip = engine_zip(b"engine 0.2.0");
        let (host, _) = engine_host(|url| signed_manifest(&sk, "0.2.0", &zip, url, gate.clone()), &zip);
        let inputs = CheckInputs { defer_engine_install: true, ..engine_inputs(&sb, &host, &pk, Updates::default()) };
        let lock = avenue_launcher_lib::launch::UpdateLock::default();
        let (s, state) = block_on(check_all(&inputs, &lock));
        assert_eq!(s.failures, [], "{name}");
        assert_eq!(s.engine_auto_install, auto, "{name}");
        assert_eq!(s.engine_needs_confirm, !auto, "{name}");
        assert_eq!(s.auto_applied_engine, None, "{name}: nothing installed by the check itself");
        assert_eq!(s.engine_offer.as_ref().map(|o| o.version.as_str()), Some("0.2.0"), "{name}");
        assert_eq!(read_current(&sb.engine_root), "0.1.0", "{name}");
        // The held offer is what the window's install takes; its notes come back for the "what changed" notice.
        let offer = state.engine_offer.expect("held");
        let done = block_on(auto_update::install_engine_offer(&sb.engine_root, &offer, &pk, true, &lock)).unwrap();
        assert_eq!((done.version.as_str(), done.notes.as_str()), ("0.2.0", "Avenue 0.2.0"));
    }
}
