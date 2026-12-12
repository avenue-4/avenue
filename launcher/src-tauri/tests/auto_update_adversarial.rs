//! Adversarial tests of the engine and mod auto-update: a hostile or broken release host, tampered manifests and
//! archives, replayed old releases, crashed first starts, interrupted swaps and damaged state files.
//!
//! The contract under test:
//! - nothing the network sends is installed unless the Avenue release key signed it (engines) or the audited
//!   listing names its digest (mods), and every field a release gate depends on is covered by that signature;
//! - a refused update writes nothing outside its hidden staging folder, removes that folder, and leaves the active
//!   engine and the installed packages byte for byte what they were;
//! - an older release is never installed over a newer one;
//! - a failed first start returns to an engine that started before, and never loops back to the broken one;
//! - no damaged file (config, `Engine/current`, `Engine/previous`, leftovers) makes the launcher panic or delete
//!   what it cannot read.
//!
//! Tests that go through the startup check talk to a plain-HTTP mock host on loopback. Shipped release builds refuse
//! plain HTTP; the integration tests build the library with the `test-http` feature (a dev-dependency of the
//! crate), so every test here runs in every profile.

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use avenue_launcher_lib::auto_update::{
    self, ApplyError, ApplyMode, CheckInputs, ConfirmReason, InstalledMod, ModUpdate, SkipReason, StartupUpdateSummary,
};
use avenue_launcher_lib::config::{LauncherConfig, Updates};
use avenue_launcher_lib::mods;
use avenue_launcher_lib::registry::{self, SHA256_HEADER};
use avenue_launcher_lib::revocation::Revoked;
use avenue_launcher_lib::updates::{self, EngineBreak, EngineManifest, EngineOffer, EnginePlatform, ReleaseGate};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};

// ---- the mock release host ------------------------------------------------------------------------------------

#[derive(Clone)]
enum Reply {
    /// A well-formed answer with a correct `Content-Length`.
    Full { status: u16, headers: Vec<(String, String)>, body: Vec<u8> },
    /// Exactly these bytes, then the connection closes: lying lengths and bodies cut off mid-way.
    Raw(Vec<u8>),
}

impl Reply {
    fn json(value: &Value) -> Reply {
        Reply::Full {
            status: 200,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: serde_json::to_vec(value).unwrap(),
        }
    }

    fn bytes(body: &[u8]) -> Reply {
        Reply::Full { status: 200, headers: vec![], body: body.to_vec() }
    }

    fn package(body: &[u8], sha256_header: &str) -> Reply {
        Reply::Full { status: 200, headers: vec![(SHA256_HEADER.into(), sha256_header.into())], body: body.to_vec() }
    }

    fn status(status: u16) -> Reply {
        Reply::Full { status, headers: vec![], body: b"{\"detail\":\"no\"}".to_vec() }
    }

    /// Announces `announced` bytes, sends `sent`, then hangs up.
    fn cut_off(announced: u64, sent: &[u8]) -> Reply {
        let mut raw =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {announced}\r\nConnection: close\r\n\r\n").into_bytes();
        raw.extend_from_slice(sent);
        Reply::Raw(raw)
    }
}

/// A local host that answers fixed routes and remembers every path asked for.
struct Host {
    base: String,
    log: Arc<Mutex<Vec<String>>>,
}

impl Host {
    /// Serves the routes `routes` builds from the host's own base URL, until the test process ends.
    fn serve(routes: impl FnOnce(&str) -> Vec<(String, Reply)>) -> Host {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let routes = Arc::new(routes(&base));
        let log = Arc::new(Mutex::new(Vec::new()));
        let (shared_routes, shared_log) = (Arc::clone(&routes), Arc::clone(&log));
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (routes, log) = (Arc::clone(&shared_routes), Arc::clone(&shared_log));
                thread::spawn(move || answer(stream, &routes, &log));
            }
        });
        Host { base, log }
    }

    /// How many requests asked for `path`.
    fn hits(&self, path: &str) -> usize {
        self.log.lock().unwrap().iter().filter(|p| *p == path).count()
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }
}

fn answer(mut stream: TcpStream, routes: &[(String, Reply)], log: &Mutex<Vec<String>>) {
    let mut head = Vec::new();
    let mut chunk = [0u8; 4096];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => head.extend_from_slice(&chunk[..n]),
        }
    }
    let text = String::from_utf8_lossy(&head);
    let target = text.split_whitespace().nth(1).unwrap_or("/");
    let path = target.split('?').next().unwrap_or("/").to_owned();
    log.lock().unwrap().push(path.clone());
    let reply = routes.iter().find(|(r, _)| *r == path).map(|(_, r)| r.clone()).unwrap_or(Reply::status(404));
    let bytes = match reply {
        Reply::Full { status, headers, body } => {
            let mut out =
                format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n", body.len()).into_bytes();
            for (k, v) in headers {
                out.extend_from_slice(format!("{k}: {v}\r\n").as_bytes());
            }
            out.extend_from_slice(b"\r\n");
            out.extend_from_slice(&body);
            out
        }
        Reply::Raw(raw) => raw,
    };
    let _ = stream.write_all(&bytes);
    let _ = stream.flush();
}

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tauri::async_runtime::block_on(f)
}

fn run(inputs: &CheckInputs) -> StartupUpdateSummary {
    block_on(auto_update::check_all(inputs, &avenue_launcher_lib::launch::UpdateLock::default())).0
}

const MANIFEST_PATH: &str = "/engine/manifest.json";
const ZIP_PATH: &str = "/engine/avenue.zip";

/// An engine host: the manifest `manifest` builds from the archive's URL, and `served` as the archive.
fn engine_host(manifest: impl FnOnce(&str) -> EngineManifest, served: Reply) -> Host {
    Host::serve(|base| {
        let m = manifest(&format!("{base}{ZIP_PATH}"));
        vec![(MANIFEST_PATH.to_owned(), Reply::json(&serde_json::to_value(&m).unwrap())), (ZIP_PATH.to_owned(), served)]
    })
}

// ---- the sandbox ----------------------------------------------------------------------------------------------

/// A temporary data folder: `Engine/`, a mods folder, a profile's settings, and `outside/`, a folder no update may
/// ever write to.
struct Sandbox {
    root: PathBuf,
    engine: PathBuf,
    mods_dir: PathBuf,
    settings: PathBuf,
    engine_settings: PathBuf,
    outside: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> Sandbox {
        let root = std::env::temp_dir().join(format!("avenue-adv-{name}-{}", uuid::Uuid::new_v4().simple()));
        let sb = Sandbox {
            engine: root.join("Engine"),
            mods_dir: root.join("Mods"),
            settings: root.join("Profiles").join("enhanced").join("ModSettings"),
            engine_settings: root.join("ModSettings"),
            outside: root.join("outside"),
            root,
        };
        for d in [&sb.engine, &sb.mods_dir, &sb.settings, &sb.engine_settings, &sb.outside] {
            std::fs::create_dir_all(d).unwrap();
        }
        sb
    }

    /// Installs `bytes` as `<id>.citymod`, enabled and confirmed, with a saved setting.
    fn install_mod(&self, id: &str, bytes: &[u8]) {
        std::fs::write(self.mods_dir.join(format!("{id}.citymod")), bytes).unwrap();
        let m = mods::read_manifest_from(Cursor::new(bytes)).unwrap();
        // As the registry installs it: the origin record is what lets a later release replace it.
        mods::record_origin(&self.mods_dir, &m, &registry::sha256_hex(bytes), bytes.len() as u64, true).unwrap();
        let mut c = mods::load_choices(&self.settings).unwrap();
        c.enabled.insert(id.to_owned());
        mods::save_choices(&self.settings, &c).unwrap();
        mods::grant_consent(&self.settings, &m.consent_key).unwrap();
        std::fs::write(self.settings.join(format!("{id}.toml")), "speed = 3\n").unwrap();
    }

    fn package_bytes(&self, id: &str) -> Vec<u8> {
        std::fs::read(self.mods_dir.join(format!("{id}.citymod"))).unwrap()
    }

    fn mod_inputs(&self, base: &str, prefs: Updates) -> CheckInputs {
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
            launcher_version: updates::LAUNCHER_VERSION.to_owned(),
            engine_missing: false,
            defer_engine_install: false,
        }
    }

    fn engine_inputs(&self, host: &Host, pk: &str, prefs: Updates) -> CheckInputs {
        CheckInputs {
            registry_base: None,
            engine_source: Some((host.url(MANIFEST_PATH), pk.to_owned())),
            engine_root: Some(self.engine.clone()),
            current_engine: updates::current_version(&self.engine),
            ..self.mod_inputs("http://unused.invalid", prefs)
        }
    }

    /// Both channels at once: the engine from `engine`, the mods from `registry`.
    fn all_inputs(&self, engine: &Host, registry: &Host, pk: &str, prefs: Updates) -> CheckInputs {
        CheckInputs { registry_base: Some(registry.base.clone()), ..self.engine_inputs(engine, pk, prefs) }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// One entry of a folder tree, as "untouched" compares it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Dir,
    File(Vec<u8>),
    Link,
}

/// Every entry under `dir` (links are not followed), keyed by its relative path with `/` separators.
fn tree(dir: &Path) -> BTreeMap<String, Node> {
    fn walk(dir: &Path, base: &Path, out: &mut BTreeMap<String, Node>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
            let meta = std::fs::symlink_metadata(&p).unwrap();
            if meta.file_type().is_symlink() {
                out.insert(rel, Node::Link);
            } else if meta.is_dir() {
                out.insert(rel, Node::Dir);
                walk(&p, base, out);
            } else {
                out.insert(rel, Node::File(std::fs::read(&p).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// The names directly under `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

// ---- engine releases ------------------------------------------------------------------------------------------

fn exe() -> &'static str {
    if cfg!(windows) { "avenue.exe" } else { "avenue" }
}

fn target() -> String {
    updates::target()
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

/// A zip with `(name, bytes)` entries, names written exactly as given.
fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .unix_permissions(0o755);
        for (name, data) in entries {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }
    buf.into_inner()
}

/// An engine release: the program at the root, and data in a subfolder.
fn engine_zip(tag: &[u8]) -> Vec<u8> {
    let mut data = b"shaders of ".to_vec();
    data.extend_from_slice(tag);
    zip_of(&[(exe(), tag), ("data/shaders.pak", &data)])
}

const ARCHIVE_URL: &str = "https://downloads.avenue.invalid/avenue.zip";

fn sign(sk: &SigningKey, version: &str, target: &str, sha256: &str, gate: &ReleaseGate) -> String {
    hex::encode(sk.sign(updates::signed_message_for(version, target, sha256, gate).as_bytes()).to_bytes())
}

/// A format-1 manifest of `version` for this machine with its archive at `url`, signed by `sk` over the gate too.
fn manifest_at(sk: &SigningKey, version: &str, bytes: &[u8], url: &str, gate: ReleaseGate) -> EngineManifest {
    let sha256 = registry::sha256_hex(bytes);
    let signature = sign(sk, version, &target(), &sha256, &gate);
    let platform = EnginePlatform { url: url.into(), sha256, size: bytes.len() as u64, signature };
    EngineManifest {
        format: 1,
        version: version.into(),
        notes: format!("Avenue {version}"),
        pub_date: None,
        platforms: [(target(), platform)].into(),
        gate,
    }
}

fn manifest(sk: &SigningKey, version: &str, bytes: &[u8], gate: ReleaseGate) -> EngineManifest {
    manifest_at(sk, version, bytes, ARCHIVE_URL, gate)
}

fn platform_mut(m: &mut EngineManifest) -> &mut EnginePlatform {
    m.platforms.get_mut(&target()).unwrap()
}

/// What `pick` says about `m` for an installed 0.1.0 with key `pk`: must be a refusal naming the signature.
fn refused(m: &EngineManifest, pk: &str) -> String {
    let err = updates::pick(m, &target(), Some("0.1.0"), pk).expect_err("a tampered manifest must be refused");
    assert!(err.contains("signature"), "{err}");
    err
}

/// The signed offer of `bytes` as `version`, whatever is installed.
fn offer(sk: &SigningKey, pk: &str, version: &str, bytes: &[u8], gate: ReleaseGate) -> EngineOffer {
    updates::pick(&manifest(sk, version, bytes, gate), &target(), None, pk).unwrap().unwrap()
}

/// Installs `version` (its archive made from `tag`) through the signed path and returns the archive.
fn install_signed(root: &Path, sk: &SigningKey, pk: &str, version: &str, tag: &[u8]) -> Vec<u8> {
    let bytes = engine_zip(tag);
    updates::install(root, &offer(sk, pk, version, &bytes, ReleaseGate::default()), &target(), pk, &bytes).unwrap();
    bytes
}

fn current_bytes(root: &Path) -> Vec<u8> {
    std::fs::read(updates::current_binary(root).expect("an active engine program")).unwrap()
}

/// No hidden staging or trash folder is left in the engine folder.
fn assert_no_leftovers(root: &Path) {
    let left: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".staging-") || n.starts_with(".trash-"))
        .collect();
    assert!(left.is_empty(), "leftovers in {}: {left:?}", root.display());
}

fn auto_engine() -> Updates {
    Updates { auto_update_engine: true, ..Updates::default() }
}

// ---- mod packages ---------------------------------------------------------------------------------------------

/// A `.citymod` (a zip with `mod.toml` at its root).
fn package(id: &str, version: &str) -> Vec<u8> {
    let toml = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\napi = \"1.0\"\nkind = \"content\"\ncapabilities = []\n"
    );
    zip_of(&[("mod.toml", toml.as_bytes()), ("content/readme.txt", format!("{id} {version}").as_bytes())])
}

/// One mod of `GET /api/v1/mods`, shaped like the website's listing.
fn listed(id: &str, version: &str, bytes: &[u8]) -> Value {
    json!({
        "slug": id.replace('_', "-"), "id": id, "name": id, "summary": "s", "kind": "content", "runtime": "Content",
        "type": "gameplay", "tags": [], "authors": ["ana"], "downloads": 1, "likes": 0, "featured": false,
        "latest_version": version, "sha256": registry::sha256_hex(bytes), "size_bytes": bytes.len(), "api": "1.0",
        "status": "verified", "audit_status": "verified", "verified": true,
        "url": "", "download_url": "", "capabilities": [], "breaks_original_saves": false,
    })
}

fn download_path(id: &str, version: &str) -> String {
    format!("/api/v1/mods/{}/versions/{version}/download", id.replace('_', "-"))
}

/// A registry that lists `mods` and serves each `(listing, served reply)`.
fn registry_host(mods: Vec<(Value, Reply)>) -> Host {
    Host::serve(move |_| {
        let listing: Vec<Value> = mods.iter().map(|(v, _)| v.clone()).collect();
        let mut routes =
            vec![("/api/v1/mods".to_owned(), Reply::json(&json!({ "count": listing.len(), "mods": listing })))];
        for (v, reply) in mods {
            routes.push((download_path(v["id"].as_str().unwrap(), v["latest_version"].as_str().unwrap()), reply));
        }
        routes
    })
}

/// A registry that lists and serves each `(id, version, bytes)` honestly.
fn honest_registry(mods: &[(&str, &str, &[u8])]) -> Host {
    registry_host(
        mods.iter()
            .map(|(id, version, bytes)| {
                let entry = listed(id, version, bytes);
                let sha = entry["sha256"].as_str().unwrap().to_owned();
                (entry, Reply::package(bytes, &sha))
            })
            .collect(),
    )
}

/// Automatic mod updates on, and only those (the engine's switch, on by default, off).
fn auto_mods() -> Updates {
    Updates { auto_update_mods: true, auto_update_engine: false, ..Updates::default() }
}

/// The update of the installed `id` to `version`, as the registry listed it with `sha256`.
fn mod_update(id: &str, from: &str, version: &str, sha256: &str) -> ModUpdate {
    ModUpdate {
        id: id.into(),
        slug: id.replace('_', "-"),
        name: id.into(),
        summary: String::new(),
        from_version: from.into(),
        to_version: version.into(),
        sha256: sha256.into(),
        size_bytes: 0,
        verified: true,
        kind: "content".into(),
        api_from: "1.0".into(),
        api_to: "1.0".into(),
        capabilities: Some(vec![]),
        added_capabilities: vec![],
        reasons: vec![],
    }
}

fn installed_mod(sb: &Sandbox, id: &str) -> InstalledMod {
    let path = sb.mods_dir.join(format!("{id}.citymod"));
    InstalledMod::from_manifest(&mods::read_package_manifest(&path).unwrap(), path, mods::Origin::Verified)
}

// ================================================================================================================
// 1. Ed25519 gate and signature tampering
// ================================================================================================================

#[test]
fn every_single_bit_flip_of_the_signature_is_rejected() {
    let (sk, pk) = release_key();
    let m = manifest(&sk, "0.2.0", &engine_zip(b"0.2.0"), ReleaseGate::default());
    assert!(updates::pick(&m, &target(), Some("0.1.0"), &pk).unwrap().is_some(), "the genuine release is offered");
    let good = hex::decode(&m.platforms[&target()].signature).unwrap();
    assert_eq!(good.len(), 64);
    for bit in 0..good.len() * 8 {
        let mut sig = good.clone();
        sig[bit / 8] ^= 1 << (bit % 8);
        let mut t = m.clone();
        platform_mut(&mut t).signature = hex::encode(&sig);
        refused(&t, &pk);
    }
}

#[test]
fn a_malleated_signature_with_s_plus_the_group_order_is_rejected() {
    // The order of the ed25519 base point, little-endian. (R, s + L) satisfies the cofactored equation for any
    // valid (R, s): only a verifier that insists on a canonical s refuses it.
    const ORDER: [u8; 32] = [
        0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
    ];
    let (sk, pk) = release_key();
    let m = manifest(&sk, "0.2.0", &engine_zip(b"0.2.0"), ReleaseGate::default());
    let mut sig = hex::decode(&m.platforms[&target()].signature).unwrap();
    let mut carry = 0u16;
    for (i, byte) in sig[32..].iter_mut().enumerate() {
        let sum = u16::from(*byte) + u16::from(ORDER[i]) + carry;
        *byte = sum as u8;
        carry = sum >> 8;
    }
    assert_eq!(carry, 0, "s + L still fits in 32 bytes");
    let mut t = m.clone();
    platform_mut(&mut t).signature = hex::encode(&sig);
    refused(&t, &pk);
}

/// A release signed with `gate`, then each of `tampered` swapped in after signing: every one is refused.
fn assert_gate_tampering_refused(gate: ReleaseGate, tampered: &[ReleaseGate]) {
    let (sk, pk) = release_key();
    let m = manifest(&sk, "0.2.0", &engine_zip(b"0.2.0"), gate.clone());
    let offer = updates::pick(&m, &target(), Some("0.1.0"), &pk).unwrap().unwrap();
    assert_eq!(offer.gate, gate, "the genuine gate reaches the dialog");
    for t in tampered {
        let mut forged = m.clone();
        forged.gate = t.clone();
        let err = refused(&forged, &pk);
        assert!(!err.is_empty(), "{t:?}");
    }
}

#[test]
fn tampering_the_mod_api_line_after_signing_is_rejected() {
    let gate = ReleaseGate { mod_api_line: Some("2.0".into()), ..ReleaseGate::default() };
    let with = |line: Option<&str>| ReleaseGate { mod_api_line: line.map(str::to_owned), ..ReleaseGate::default() };
    // Back to the launcher's own line (to pass as a silent update), removed, blanked, or another line.
    assert_gate_tampering_refused(gate, &[with(Some("1.0")), with(None), with(Some("")), with(Some("2.1"))]);
}

#[test]
fn tampering_the_min_launcher_version_after_signing_is_rejected() {
    let gate = ReleaseGate { min_launcher_version: Some("99.0.0".into()), ..ReleaseGate::default() };
    let with = |v: Option<&str>| ReleaseGate { min_launcher_version: v.map(str::to_owned), ..ReleaseGate::default() };
    assert_gate_tampering_refused(gate, &[with(Some("0.0.1")), with(Some(updates::LAUNCHER_VERSION)), with(None)]);
}

#[test]
fn stripping_forging_or_reordering_breaking_changes_after_signing_is_rejected() {
    let gate = ReleaseGate {
        breaking_changes: vec!["New save format".into(), "Old mods stop loading".into()],
        ..ReleaseGate::default()
    };
    let with = |list: &[&str]| ReleaseGate {
        breaking_changes: list.iter().map(|s| (*s).to_owned()).collect(),
        ..ReleaseGate::default()
    };
    assert_gate_tampering_refused(
        gate,
        &[
            with(&[]),
            with(&["New save format"]),
            with(&["Old mods stop loading", "New save format"]),
            with(&["Minor fixes"]),
            with(&["New save format", "Old mods stop loading", "Extra"]),
        ],
    );
}

#[test]
fn stripping_or_adding_required_capabilities_after_signing_is_rejected() {
    let gate = ReleaseGate { required_capabilities: vec!["shaders".into()], ..ReleaseGate::default() };
    let with = |list: &[&str]| ReleaseGate {
        required_capabilities: list.iter().map(|s| (*s).to_owned()).collect(),
        ..ReleaseGate::default()
    };
    assert_gate_tampering_refused(gate, &[with(&[]), with(&["shaders", "network"]), with(&["network"])]);
}

#[test]
fn tampering_the_version_or_the_sha256_after_signing_is_rejected() {
    let (sk, pk) = release_key();
    let zip = engine_zip(b"0.2.0");
    let m = manifest(&sk, "0.2.0", &zip, ReleaseGate::default());
    for version in ["0.2.1", "9.0.0", "0.2.0-rc.1", "0.2.0+evil", "1.0.0"] {
        let mut t = m.clone();
        t.version = version.into();
        refused(&t, &pk);
    }
    let good = m.platforms[&target()].sha256.clone();
    let mut one_nibble = good.clone().into_bytes();
    one_nibble[0] = if one_nibble[0] == b'0' { b'1' } else { b'0' };
    for sha in [String::from_utf8(one_nibble).unwrap(), registry::sha256_hex(b"evil engine")] {
        let mut t = m.clone();
        platform_mut(&mut t).sha256 = sha;
        refused(&t, &pk);
    }
}

#[test]
fn a_newline_cannot_move_a_signed_gate_line_into_another_field() {
    // The release was signed with one breaking change and one capability. A forger folds the capability into the
    // breaking change's text with a newline, hoping the signed text comes out the same with no capability asked.
    let (sk, pk) = release_key();
    let gate = ReleaseGate {
        breaking_changes: vec!["New save format".into()],
        required_capabilities: vec!["network".into()],
        ..ReleaseGate::default()
    };
    let m = manifest(&sk, "0.2.0", &engine_zip(b"0.2.0"), gate);
    for smuggled in ["New save format\nrequired_capability=network", "New save format\r\nrequired_capability=network"] {
        let mut t = m.clone();
        t.gate = ReleaseGate { breaking_changes: vec![smuggled.into()], ..ReleaseGate::default() };
        refused(&t, &pk);
    }
    // The other way round: a gate line hidden in the version cannot even parse as a version.
    let mut t = m.clone();
    t.version = "0.2.0\nmod_api_line=1.0".into();
    assert!(updates::pick(&t, &target(), Some("0.1.0"), &pk).is_err());
}

#[test]
fn a_signature_cannot_be_transplanted_to_another_target_or_release() {
    let (sk, pk) = release_key();
    let zip = engine_zip(b"0.2.0");
    let sha = registry::sha256_hex(&zip);
    // Signed for another machine, put under this one.
    let other_target = if target() == "windows-x86_64" { "linux-x86_64" } else { "windows-x86_64" };
    let mut m = manifest(&sk, "0.2.0", &zip, ReleaseGate::default());
    platform_mut(&mut m).signature = sign(&sk, "0.2.0", other_target, &sha, &ReleaseGate::default());
    refused(&m, &pk);
    // The signature of an older release of the very same archive.
    let mut m = manifest(&sk, "0.2.0", &zip, ReleaseGate::default());
    platform_mut(&mut m).signature = sign(&sk, "0.1.9", &target(), &sha, &ReleaseGate::default());
    refused(&m, &pk);
    // The signature of the same release without its gate (gate fields added later).
    let gate = ReleaseGate { breaking_changes: vec!["New save format".into()], ..ReleaseGate::default() };
    let mut m = manifest(&sk, "0.2.0", &zip, gate);
    platform_mut(&mut m).signature = sign(&sk, "0.2.0", &target(), &sha, &ReleaseGate::default());
    refused(&m, &pk);
}

#[test]
fn a_wrong_or_degenerate_public_key_is_rejected() {
    let (sk, _) = release_key();
    let (_, other_pk) = release_key();
    let m = manifest(&sk, "0.2.0", &engine_zip(b"0.2.0"), ReleaseGate::default());
    refused(&m, &other_pk);
    for bad_key in ["".to_owned(), "zz".repeat(32), "00".repeat(31), "00".repeat(33), format!("0x{}", "ab".repeat(31))]
    {
        assert!(updates::pick(&m, &target(), Some("0.1.0"), &bad_key).is_err(), "{bad_key:?}");
    }
    // The identity point as the key with (R = identity, s = 0): the textbook small-order forgery that a
    // non-strict verifier accepts for every message. Strict verification refuses the weak key.
    let identity = format!("01{}", "00".repeat(31));
    let forged = format!("01{}{}", "00".repeat(31), "00".repeat(32));
    let message = updates::signed_message("0.2.0", &target(), &registry::sha256_hex(b"evil"));
    assert!(updates::verify_signature(&identity, &message, &forged).is_err());
    let mut t = m.clone();
    platform_mut(&mut t).signature = forged;
    assert!(updates::pick(&t, &target(), Some("0.1.0"), &identity).is_err());
    // An all-zero key (another small-order point) checks nothing either.
    assert!(updates::verify_signature(&"00".repeat(32), &message, &"00".repeat(64)).is_err());
}

#[test]
fn a_manifest_cannot_nominate_its_own_signing_key() {
    let (_, pk) = release_key();
    let (attacker, attacker_pk) = release_key();
    let zip = engine_zip(b"evil");
    let mut value = serde_json::to_value(manifest(&attacker, "0.2.0", &zip, ReleaseGate::default())).unwrap();
    value["public_key"] = json!(attacker_pk);
    value["key_id"] = json!("avenue-release-2026");
    value["platforms"][target()]["public_key"] = json!(attacker_pk);
    let m = updates::parse_manifest(&serde_json::to_vec(&value).unwrap()).expect("unknown fields are ignored");
    refused(&m, &pk);
}

#[test]
fn missing_malformed_or_truncated_signatures_are_rejected() {
    let (sk, pk) = release_key();
    let m = manifest(&sk, "0.2.0", &engine_zip(b"0.2.0"), ReleaseGate::default());
    let good = m.platforms[&target()].signature.clone();
    let raw = hex::decode(&good).unwrap();
    let base64 = {
        const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in raw.chunks(3) {
            let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
            let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    };
    let cases = [
        ("unsigned", String::new()),
        ("blank", "   ".to_owned()),
        ("truncated by one byte", good[..126].to_owned()),
        ("truncated by one digit", good[..127].to_owned()),
        ("one byte too long", format!("{good}00")),
        ("base64 of the right bytes", base64),
        ("0x prefix", format!("0x{good}")),
        ("not hex", format!("g{}", &good[1..])),
        ("space inside", format!("{} {}", &good[..64], &good[64..])),
        ("null byte inside", format!("{}\0{}", &good[..64], &good[65..])),
    ];
    for (name, sig) in cases {
        let mut t = m.clone();
        platform_mut(&mut t).signature = sig;
        let err = updates::pick(&t, &target(), Some("0.1.0"), &pk).expect_err(name);
        assert!(err.contains("signature"), "{name}: {err}");
    }
    // A manifest without the field at all does not even parse.
    let mut value = serde_json::to_value(&m).unwrap();
    value["platforms"][target()].as_object_mut().unwrap().remove("signature");
    assert!(updates::parse_manifest(&serde_json::to_vec(&value).unwrap()).is_err());
}

#[test]
fn install_reverifies_a_hand_built_or_stripped_offer() {
    let sb = Sandbox::new("reverify");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
    let before = tree(&sb.root);
    let evil = engine_zip(b"evil engine");
    // An offer nobody signed, built by a caller that skipped `pick`.
    let unsigned = EngineOffer {
        version: "0.2.0".into(),
        notes: String::new(),
        url: ARCHIVE_URL.into(),
        sha256: registry::sha256_hex(&evil),
        size: evil.len() as u64,
        signature: String::new(),
        gate: ReleaseGate::default(),
    };
    let err = updates::install(&sb.engine, &unsigned, &target(), &pk, &evil).unwrap_err();
    assert!(err.contains("signature"), "refused for its missing signature, not by chance: {err}");
    // A genuine gated offer whose gate was stripped after `pick`, to look like a plain update.
    let zip = engine_zip(b"engine 0.2.0");
    let gate = ReleaseGate { breaking_changes: vec!["New save format".into()], ..ReleaseGate::default() };
    let mut stripped = offer(&sk, &pk, "0.2.0", &zip, gate);
    stripped.gate = ReleaseGate::default();
    let err = updates::install(&sb.engine, &stripped, &target(), &pk, &zip).unwrap_err();
    assert!(err.contains("signature"), "{err}");
    // A genuine offer installed for another machine's target.
    let genuine = offer(&sk, &pk, "0.2.0", &zip, ReleaseGate::default());
    let err = updates::install(&sb.engine, &genuine, "plan9-mips", &pk, &zip).unwrap_err();
    assert!(err.contains("signature"), "the signature names the target it was made for: {err}");
    assert_eq!(tree(&sb.root), before, "nothing was written anywhere");
}

// ================================================================================================================
// 2. Downgrade, replay and channel isolation
// ================================================================================================================

#[test]
fn a_replayed_older_release_is_ignored_and_refused() {
    let sb = Sandbox::new("replay");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
    install_signed(&sb.engine, &sk, &pk, "0.3.0", b"engine 0.3.0");
    updates::record_engine_boot_ok(&sb.engine);
    let before = tree(&sb.root);
    // An old, genuinely signed manifest served again: not even offered.
    let old_zip = engine_zip(b"engine 0.2.0 with a known hole");
    let old = manifest(&sk, "0.2.0", &old_zip, ReleaseGate::default());
    assert_eq!(updates::pick(&old, &target(), Some("0.3.0"), &pk).unwrap(), None);
    let same = manifest(&sk, "0.3.0", &engine_zip(b"engine 0.3.0"), ReleaseGate::default());
    assert_eq!(updates::pick(&same, &target(), Some("0.3.0"), &pk).unwrap(), None);
    // A stale offer forced through the installer is refused too.
    let forced = updates::pick(&old, &target(), None, &pk).unwrap().unwrap();
    let err = updates::install(&sb.engine, &forced, &target(), &pk, &old_zip).unwrap_err();
    assert!(err.contains("downgrade"), "{err}");
    assert_eq!(tree(&sb.root), before);
}

#[test]
fn a_prerelease_of_the_installed_version_is_a_downgrade() {
    let sb = Sandbox::new("prerelease");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.2.0", b"engine 0.2.0");
    let before = tree(&sb.root);
    for version in ["0.2.0-rc.9", "0.2.0-alpha", "0.2.0-0"] {
        let zip = engine_zip(version.as_bytes());
        let m = manifest(&sk, version, &zip, ReleaseGate::default());
        assert_eq!(updates::pick(&m, &target(), Some("0.2.0"), &pk).unwrap(), None, "{version}");
        let forced = updates::pick(&m, &target(), None, &pk).unwrap().unwrap();
        let err = updates::install(&sb.engine, &forced, &target(), &pk, &zip).unwrap_err();
        assert!(err.contains("downgrade"), "{version}: {err}");
    }
    assert_eq!(tree(&sb.root), before);
}

#[test]
fn a_downgrade_is_refused_even_when_engine_current_is_damaged() {
    let (sk, pk) = release_key();
    let damages: [(&str, Option<&[u8]>); 5] = [
        ("missing", None),
        ("empty (a write lost to a power cut)", Some(b"")),
        ("binary garbage", Some(b"\xff\xfe\x00\x01garbage")),
        ("a path instead of a version", Some(b"../0.1.0\n")),
        ("not a version", Some(b"latest\n")),
    ];
    for (name, damage) in damages {
        let sb = Sandbox::new("downgrade-damaged");
        install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
        let v3 = install_signed(&sb.engine, &sk, &pk, "0.3.0", b"engine 0.3.0");
        updates::record_engine_boot_ok(&sb.engine);
        let current = sb.engine.join(updates::CURRENT_FILE);
        match damage {
            None => std::fs::remove_file(&current).unwrap(),
            Some(bytes) => std::fs::write(&current, bytes).unwrap(),
        }
        assert_eq!(updates::current_version(&sb.engine), None, "{name}");
        let installed_before = tree(&sb.engine.join("0.3.0"));
        // The launcher cannot read the active version, and an old signed release is replayed.
        let old_zip = engine_zip(b"engine 0.2.0 with a known hole");
        let old = updates::pick(&manifest(&sk, "0.2.0", &old_zip, ReleaseGate::default()), &target(), None, &pk)
            .unwrap()
            .unwrap();
        let err = updates::install(&sb.engine, &old, &target(), &pk, &old_zip)
            .expect_err("an older release must never replace a newer installed engine");
        assert!(err.contains("downgrade"), "{name}: {err}");
        assert!(!sb.engine.join("0.2.0").exists(), "{name}");
        assert_eq!(tree(&sb.engine.join("0.3.0")), installed_before, "{name}");
        // The newest installed release itself may be installed again, which repairs `Engine/current`.
        let again = offer(&sk, &pk, "0.3.0", &v3, ReleaseGate::default());
        updates::install(&sb.engine, &again, &target(), &pk, &v3).unwrap();
        assert_eq!(updates::current_version(&sb.engine).as_deref(), Some("0.3.0"), "{name}");
        assert_eq!(current_bytes(&sb.engine), b"engine 0.3.0", "{name}");
    }
}

/// Behaviour: along the first public chain 0.0.1 -> 0.0.2 -> 0.0.3, a damaged 0.0.2 (other bytes than the signed
/// ones, or a signed archive cut short) leaves the active 0.0.1 byte-identical with no `.staging-*` folder; the
/// genuine 0.0.2 and 0.0.3 then install in order, and on 0.0.3 a genuinely signed 0.0.2 or 0.0.1 is neither
/// offered nor installed when forced through the installer, also once `Engine/current` is lost.
/// Why: the first three releases are what every early player goes through; a replayed older release would put back
/// whatever the newer one fixed, and a failed download must never cost the player the engine they have.
#[test]
fn the_first_release_chain_refuses_damage_and_downgrades_at_every_step() {
    let sb = Sandbox::new("chain-0-0-x");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.0.1", b"engine 0.0.1");
    updates::record_engine_boot_ok(&sb.engine);
    let on_0_0_1 = tree(&sb.root);

    let v2 = engine_zip(b"engine 0.0.2");
    let genuine = offer(&sk, &pk, "0.0.2", &v2, ReleaseGate::default());
    let err = updates::install(&sb.engine, &genuine, &target(), &pk, &engine_zip(b"evil 0.0.2")).unwrap_err();
    assert!(err.contains("SHA-256"), "{err}");
    assert_eq!(tree(&sb.root), on_0_0_1, "other bytes: 0.0.1 untouched");
    let cut = v2[..v2.len() / 2].to_vec();
    let signed_cut = offer(&sk, &pk, "0.0.2", &cut, ReleaseGate::default());
    let err = updates::install(&sb.engine, &signed_cut, &target(), &pk, &cut).unwrap_err();
    assert!(err.contains("not a zip archive"), "{err}");
    assert_eq!(tree(&sb.root), on_0_0_1, "a cut archive: 0.0.1 untouched");
    assert_no_leftovers(&sb.engine);
    assert_eq!(current_bytes(&sb.engine), b"engine 0.0.1");

    updates::install(&sb.engine, &genuine, &target(), &pk, &v2).unwrap();
    updates::record_engine_boot_ok(&sb.engine);
    install_signed(&sb.engine, &sk, &pk, "0.0.3", b"engine 0.0.3");
    updates::record_engine_boot_ok(&sb.engine);
    assert_eq!(updates::current_version(&sb.engine).as_deref(), Some("0.0.3"));
    let on_0_0_3 = tree(&sb.root);

    for (older, tag) in [("0.0.2", b"engine 0.0.2"), ("0.0.1", b"engine 0.0.1")] {
        let zip = engine_zip(tag);
        let m = manifest(&sk, older, &zip, ReleaseGate::default());
        assert_eq!(updates::pick(&m, &target(), Some("0.0.3"), &pk).unwrap(), None, "{older} is not offered");
        let forced = updates::pick(&m, &target(), None, &pk).unwrap().unwrap();
        let err = updates::install(&sb.engine, &forced, &target(), &pk, &zip).unwrap_err();
        assert_eq!(err, format!("{older} is older than the active engine 0.0.3: a downgrade is never installed"));
        assert_eq!(tree(&sb.root), on_0_0_3, "{older}: the engine folder is byte-identical");
    }
    // `Engine/current` lost: the newest installed engine is the floor.
    std::fs::remove_file(sb.engine.join(updates::CURRENT_FILE)).unwrap();
    let without_current = tree(&sb.root);
    let zip = engine_zip(b"engine 0.0.2");
    let forced = offer(&sk, &pk, "0.0.2", &zip, ReleaseGate::default());
    let err = updates::install(&sb.engine, &forced, &target(), &pk, &zip).unwrap_err();
    assert_eq!(err, "0.0.2 is older than the installed engine 0.0.3: a downgrade is never installed");
    assert_eq!(tree(&sb.root), without_current, "nothing written, no staging folder");
}

#[test]
fn the_launcher_requirement_blocks_exactly_the_releases_for_a_newer_launcher() {
    let me = semver::Version::parse(updates::LAUNCHER_VERSION).unwrap();
    let next_patch = format!("{}.{}.{}", me.major, me.minor, me.patch + 1);
    let gate = |v: &str| ReleaseGate { min_launcher_version: Some(v.into()), ..ReleaseGate::default() };
    let have = updates::LAUNCHER_VERSION;
    assert_eq!(updates::launcher_requirement(&gate(have), have), None, "this very launcher is new enough");
    assert_eq!(updates::launcher_requirement(&gate(&format!("{have}-rc.1")), have), None, "an rc is older");
    assert_eq!(updates::launcher_requirement(&gate("   "), have), None, "a blank requirement is none");
    for blocking in [next_patch.clone(), format!(" {next_patch} "), "latest".into(), "1".into(), "99.0.0".into()] {
        let why = updates::launcher_requirement(&gate(&blocking), have).expect(&blocking);
        assert!(why.starts_with("Update the Launcher first"), "{blocking}: {why}");
    }
    // The installer refuses such a release by itself, before writing anything.
    let sb = Sandbox::new("min-launcher");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
    let before = tree(&sb.root);
    let zip = engine_zip(b"engine 0.2.0");
    let o = offer(&sk, &pk, "0.2.0", &zip, gate(&next_patch));
    let err = updates::install(&sb.engine, &o, &target(), &pk, &zip).unwrap_err();
    assert!(err.starts_with("Update the Launcher first") && err.contains(&next_patch), "{err}");
    assert_eq!(tree(&sb.root), before);
}

#[test]
fn engine_channel_off_never_downloads_or_writes() {
    let sb = Sandbox::new("engine-off");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
    let before = tree(&sb.root);
    let zip = engine_zip(b"engine 0.2.0");
    let host = engine_host(|url| manifest_at(&sk, "0.2.0", &zip, url, ReleaseGate::default()), Reply::bytes(&zip));

    let s = run(&sb.engine_inputs(&host, &pk, Updates { auto_update_engine: false, ..Updates::default() }));
    assert_eq!(s.failures, []);
    assert_eq!(s.auto_applied_engine, None);
    assert_eq!(s.engine_offer.as_ref().map(|o| o.version.as_str()), Some("0.2.0"), "offered in the dialog");
    assert!(s.should_show_modal);
    assert_eq!(host.hits(MANIFEST_PATH), 1);
    assert_eq!(host.hits(ZIP_PATH), 0, "the archive is never downloaded");
    assert_eq!(tree(&sb.root), before);
}

#[test]
fn mods_channel_off_never_downloads_or_writes() {
    let sb = Sandbox::new("mods-off");
    sb.install_mod("roads", &package("roads", "1.0.0"));
    let before = tree(&sb.root);
    let v2 = package("roads", "1.1.0");
    let host = honest_registry(&[("roads", "1.1.0", &v2)]);

    let s = run(&sb.mod_inputs(&host.base, Updates::default()));
    assert!(s.auto_applied_mods.is_empty());
    assert_eq!(s.mod_plan.needs_confirmation[0].reasons, [ConfirmReason::AutoUpdateDisabled]);
    assert!(s.should_show_modal);
    assert_eq!(host.hits(&download_path("roads", "1.1.0")), 0, "the package is never downloaded");
    assert_eq!(tree(&sb.root), before);
}

#[test]
fn each_channel_stays_isolated_from_the_others() {
    let (sk, pk) = release_key();
    let zip = engine_zip(b"engine 0.2.0");
    let v2 = package("roads", "1.1.0");
    let setup = |name: &str| {
        let sb = Sandbox::new(name);
        install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
        sb.install_mod("roads", &package("roads", "1.0.0"));
        let engine =
            engine_host(|url| manifest_at(&sk, "0.2.0", &zip, url, ReleaseGate::default()), Reply::bytes(&zip));
        let registry = honest_registry(&[("roads", "1.1.0", &v2)]);
        (sb, engine, registry)
    };

    // Every channel off, the launcher's too: nothing is downloaded, nothing changes, everything waits.
    let (sb, engine, registry) = setup("channels-all-off");
    let before = tree(&sb.root);
    let off = Updates { auto_update_launcher: false, auto_update_engine: false, ..Updates::default() };
    let s = run(&sb.all_inputs(&engine, &registry, &pk, off));
    assert_eq!((engine.hits(ZIP_PATH), registry.hits(&download_path("roads", "1.1.0"))), (0, 0));
    assert_eq!(tree(&sb.root), before);
    assert!(s.auto_applied_engine.is_none() && s.auto_applied_mods.is_empty() && s.auto_applied_launcher.is_none());
    assert!(s.should_show_modal && s.engine_offer.is_some() && !s.mod_plan.needs_confirmation.is_empty());

    // The engine and launcher channels on: the engine updates, the mods do not move.
    let (sb, engine, registry) = setup("channels-engine-only");
    let mods_before = tree(&sb.mods_dir);
    let prefs = Updates { auto_update_launcher: true, ..auto_engine() };
    let s = run(&sb.all_inputs(&engine, &registry, &pk, prefs));
    assert_eq!(s.auto_applied_engine.as_deref(), Some("0.2.0"));
    assert!(s.auto_applied_mods.is_empty() && s.auto_applied_launcher.is_none(), "the check never self-updates");
    assert_eq!(registry.hits(&download_path("roads", "1.1.0")), 0);
    assert_eq!(tree(&sb.mods_dir), mods_before);

    // The mods channel on: the mod updates, the engine does not move.
    let (sb, engine, registry) = setup("channels-mods-only");
    let engine_before = tree(&sb.engine);
    let s = run(&sb.all_inputs(&engine, &registry, &pk, auto_mods()));
    assert_eq!(s.auto_applied_mods.len(), 1);
    assert_eq!(s.auto_applied_engine, None);
    assert_eq!(engine.hits(ZIP_PATH), 0);
    assert_eq!(tree(&sb.engine), engine_before);
}

#[test]
fn a_pinned_mod_is_skipped_while_unpinned_mods_update() {
    let sb = Sandbox::new("pin-mixed");
    let roads1 = package("roads", "1.0.0");
    sb.install_mod("roads", &roads1);
    sb.install_mod("parks", &package("parks", "1.0.0"));
    let (roads2, parks2) = (package("roads", "1.1.0"), package("parks", "1.1.0"));
    let host = honest_registry(&[("roads", "1.1.0", &roads2), ("parks", "1.1.0", &parks2)]);

    let prefs = Updates { pinned_mods: ["roads".to_owned()].into(), ..auto_mods() };
    let s = run(&sb.mod_inputs(&host.base, prefs));
    assert_eq!(s.failures, []);
    assert_eq!(s.auto_applied_mods.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["parks"]);
    assert_eq!(s.mod_plan.skipped.len(), 1);
    assert_eq!((s.mod_plan.skipped[0].id.as_str(), &s.mod_plan.skipped[0].reason), ("roads", &SkipReason::Pinned));
    assert_eq!(host.hits(&download_path("roads", "1.1.0")), 0, "a pinned mod is never even downloaded");
    assert_eq!(sb.package_bytes("roads"), roads1);
    assert_eq!(sb.package_bytes("parks"), parks2);
    assert!(!s.should_show_modal);
}

#[test]
fn a_gated_engine_release_is_never_silent_and_never_downloaded_before_the_player_agrees() {
    let sb = Sandbox::new("gate-all");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
    let before = tree(&sb.root);
    let zip = engine_zip(b"engine 0.2.0");
    let gate = ReleaseGate {
        mod_api_line: Some("2.0".into()),
        min_launcher_version: Some("99.0.0".into()),
        breaking_changes: vec!["New save format".into()],
        required_capabilities: vec!["network".into()],
    };
    let host = engine_host(|url| manifest_at(&sk, "0.2.0", &zip, url, gate.clone()), Reply::bytes(&zip));

    let s = run(&sb.engine_inputs(&host, &pk, auto_engine()));
    assert_eq!(s.auto_applied_engine, None);
    assert!(s.engine_needs_confirm && s.should_show_modal);
    assert_eq!(
        s.engine_breaking_reasons,
        [
            EngineBreak::BreakingChange { text: "New save format".into() },
            EngineBreak::ApiLineChanged { from: mods::SERVED_API.last().unwrap().to_string(), to: "2.0".into() },
            EngineBreak::NewCapabilities { capabilities: vec!["network".into()] },
        ]
    );
    let blocked = s.engine_blocked.as_deref().unwrap();
    assert!(blocked.starts_with("Update the Launcher first") && blocked.contains("99.0.0"), "{blocked}");
    // "Update now" on a release for a newer launcher stops before the download.
    let o = updates::pick(&manifest_at(&sk, "0.2.0", &zip, &host.url(ZIP_PATH), gate), &target(), None, &pk)
        .unwrap()
        .unwrap();
    let err = block_on(auto_update::install_engine_offer(
        &sb.engine,
        &o,
        &pk,
        true,
        &avenue_launcher_lib::launch::UpdateLock::default(),
    ))
    .unwrap_err();
    assert!(err.starts_with("Update the Launcher first"), "{err}");
    assert_eq!(host.hits(ZIP_PATH), 0);
    assert_eq!(tree(&sb.root), before);
}

// ================================================================================================================
// 3. SHA-256, archive and transport integrity
// ================================================================================================================

#[test]
fn a_payload_modified_after_download_is_refused_with_the_engine_untouched() {
    let sb = Sandbox::new("payload");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
    let before = tree(&sb.root);
    let zip = engine_zip(b"engine 0.2.0");
    let o = offer(&sk, &pk, "0.2.0", &zip, ReleaseGate::default());
    let mut variants: Vec<(String, Vec<u8>)> = [0, zip.len() / 2, zip.len() - 1]
        .into_iter()
        .map(|i| {
            let mut b = zip.clone();
            b[i] ^= 0x01;
            (format!("byte {i} flipped"), b)
        })
        .collect();
    variants.push(("one byte appended".into(), [zip.as_slice(), b"\0"].concat()));
    variants.push(("last byte cut".into(), zip[..zip.len() - 1].to_vec()));
    variants.push(("another valid engine".into(), engine_zip(b"evil engine")));
    for (name, bytes) in variants {
        let err = updates::install(&sb.engine, &o, &target(), &pk, &bytes).unwrap_err();
        assert!(err.contains("SHA-256"), "{name}: {err}");
        assert_eq!(tree(&sb.root), before, "{name}: no staging folder, no version folder, current untouched");
    }
}

#[test]
fn signed_but_empty_truncated_or_garbage_archives_fail_cleanly() {
    let sb = Sandbox::new("broken-archive");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
    let before = tree(&sb.root);
    let zip = engine_zip(b"engine 0.2.0");
    // A release process that signed a broken file: the digest matches, the archive does not hold up.
    const NOT_A_ZIP: &str = "the update is not a zip archive";
    const NO_PROGRAM: &str = "the update has no engine program";
    let cases: [(&str, Vec<u8>, &str); 6] = [
        ("empty", Vec::new(), NOT_A_ZIP),
        ("garbage", b"this is not a zip archive at all".to_vec(), NOT_A_ZIP),
        ("cut in half", zip[..zip.len() / 2].to_vec(), NOT_A_ZIP),
        ("end record only", zip[zip.len() - 22..].to_vec(), NOT_A_ZIP),
        ("no engine program", zip_of(&[("README.txt", b"hello")]), NO_PROGRAM),
        ("program in a subfolder", zip_of(&[(&format!("bin/{}", exe()), b"engine")]), NO_PROGRAM),
    ];
    for (name, bytes, why) in cases {
        let o = offer(&sk, &pk, "0.2.0", &bytes, ReleaseGate::default());
        let err = updates::install(&sb.engine, &o, &target(), &pk, &bytes).expect_err(name);
        assert!(err.starts_with(why), "{name}: refused for the right reason, not by chance: {err}");
        assert_eq!(tree(&sb.root), before, "{name}");
        assert_eq!(current_bytes(&sb.engine), b"engine 0.1.0", "{name}");
    }
}

#[test]
fn zip_slip_entries_are_refused_with_zero_writes_outside_staging() {
    let (sk, pk) = release_key();
    for evil in ["../evil", "../../evil", "../../outside/evil", "a/../../evil", "./../evil", "data/../../../evil"]
        .into_iter()
        .chain(["..\\evil", "..\\..\\outside\\evil"])
    {
        let sb = Sandbox::new("slip");
        install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
        let before = tree(&sb.root);
        // The engine program before and after the escaping entry: a half-extracted folder must go as well.
        for bytes in [zip_of(&[(exe(), b"engine"), (evil, b"pwned")]), zip_of(&[(evil, b"pwned"), (exe(), b"engine")])]
        {
            let o = offer(&sk, &pk, "0.2.0", &bytes, ReleaseGate::default());
            let err = updates::install(&sb.engine, &o, &target(), &pk, &bytes).expect_err(evil);
            assert!(err.contains("unsafe path"), "{evil}: {err}");
            assert_eq!(tree(&sb.root), before, "{evil}: nothing written anywhere");
        }
    }
}

#[test]
fn absolute_path_entries_stay_inside_the_engine_folder() {
    let (sk, pk) = release_key();
    fn probe(sb: &Sandbox) -> PathBuf {
        sb.outside.join("evil")
    }
    let cases: [fn(&Sandbox) -> String; 3] = [
        |sb| probe(sb).to_string_lossy().replace('\\', "/"),
        |sb| probe(sb).to_string_lossy().into_owned(),
        |_| "/evil".to_owned(),
    ];
    for case in cases {
        let sb = Sandbox::new("absolute");
        install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
        let outside_engine = |sb: &Sandbox| {
            let mut t = tree(&sb.root);
            t.retain(|k, _| !k.starts_with("Engine"));
            t
        };
        let before = outside_engine(&sb);
        let name = case(&sb);
        let bytes = zip_of(&[(exe(), b"engine"), (name.as_str(), b"pwned")]);
        let o = offer(&sk, &pk, "0.2.0", &bytes, ReleaseGate::default());
        updates::install(&sb.engine, &o, &target(), &pk, &bytes).expect(&name);
        assert!(!probe(&sb).exists(), "{name}: written through an absolute path");
        assert_eq!(outside_engine(&sb), before, "{name}: nothing outside Engine/ changed");
        // The drive and the root are dropped: the entry lands at the same path inside the new version's folder.
        let mut rest = name.as_str();
        if rest.as_bytes().get(1) == Some(&b':') {
            rest = &rest[2..];
        }
        let inside: PathBuf = rest.split(['/', '\\']).filter(|c| !c.is_empty()).collect();
        assert_eq!(std::fs::read(sb.engine.join("0.2.0").join(&inside)).unwrap(), b"pwned", "{name}");
        assert_eq!(current_bytes(&sb.engine), b"engine");
    }
}

#[test]
fn symlink_entries_never_become_links_or_redirect_writes() {
    let (sk, pk) = release_key();
    let symlink_zip = |entries: &[(&str, Option<&str>, &[u8])]| {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            for (name, link, data) in entries {
                match link {
                    Some(target) => zip.add_symlink(*name, *target, opts).unwrap(),
                    None => {
                        zip.start_file(*name, opts.unix_permissions(0o755)).unwrap();
                        zip.write_all(data).unwrap();
                    }
                }
            }
            zip.finish().unwrap();
        }
        buf.into_inner()
    };
    for case in ["link-to-outside", "program-is-a-link"] {
        let sb = Sandbox::new(case);
        install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
        let outside = sb.outside.to_string_lossy().into_owned();
        let bytes = match case {
            // A link to a folder outside, then a file "through" it.
            "link-to-outside" => {
                symlink_zip(&[(exe(), None, b"engine"), ("link", Some(&outside), b""), ("link/evil", None, b"pwned")])
            }
            // The engine program itself as a link to a system binary.
            _ => symlink_zip(&[(exe(), Some("/bin/sh"), b""), ("data/x", None, b"x")]),
        };
        let o = offer(&sk, &pk, "0.2.0", &bytes, ReleaseGate::default());
        let result = updates::install(&sb.engine, &o, &target(), &pk, &bytes);
        assert!(names(&sb.outside).is_empty(), "{case}: wrote into outside/");
        let links: Vec<_> = tree(&sb.root).into_iter().filter(|(_, n)| *n == Node::Link).collect();
        assert!(links.is_empty(), "{case}: an archive entry became a link on disk: {links:?}");
        if case == "link-to-outside" {
            // The link is a plain file holding its target, so nothing can be written "through" it: refused.
            assert!(result.is_err(), "{case}");
            assert_eq!(current_bytes(&sb.engine), b"engine 0.1.0");
            assert!(!sb.engine.join("0.2.0").exists());
            assert_no_leftovers(&sb.engine);
        } else {
            // The program entry is written as a plain file holding the link's target, never a link to `/bin/sh`.
            result.expect(case);
            assert_eq!(current_bytes(&sb.engine), b"/bin/sh");
        }
    }
}

#[cfg(unix)]
#[test]
fn extracted_files_lose_setuid_and_group_or_world_write_bits() {
    use std::os::unix::fs::PermissionsExt;
    let sb = Sandbox::new("perms");
    let (sk, pk) = release_key();
    // The zip writer never records setuid, so the central directory is rewritten as another tool could write it:
    // host system Unix, a regular file with setuid + setgid + rwx for everyone.
    let mut bytes = zip_of(&[(exe(), b"engine"), ("data/tool", b"tool")]);
    let (mut i, mut patched) = (0, 0);
    while i + 46 <= bytes.len() {
        if bytes[i..i + 4] == [0x50, 0x4b, 0x01, 0x02] {
            bytes[i + 5] = 3;
            bytes[i + 38..i + 42].copy_from_slice(&(0o106777u32 << 16).to_le_bytes());
            patched += 1;
            i += 46;
        } else {
            i += 1;
        }
    }
    assert_eq!(patched, 2, "both entries ask for setuid + setgid + 0777");
    // Still a readable archive (whatever mode the reader chooses to report).
    assert_eq!(zip::ZipArchive::new(Cursor::new(bytes.clone())).unwrap().len(), 2);
    updates::install(&sb.engine, &offer(&sk, &pk, "0.1.0", &bytes, ReleaseGate::default()), &target(), &pk, &bytes)
        .unwrap();
    for file in [exe(), "data/tool"] {
        let mode = std::fs::metadata(sb.engine.join("0.1.0").join(file)).unwrap().permissions().mode();
        assert_eq!(mode & 0o6000, 0, "{file}: setuid/setgid kept ({mode:o})");
        assert_eq!(mode & 0o022, 0, "{file}: group/world write kept ({mode:o})");
        assert_eq!(mode & 0o111, 0o111, "{file}: still runnable ({mode:o})");
    }
}

#[test]
fn a_bogus_content_length_is_refused_before_the_body_is_read() {
    let sb = Sandbox::new("content-length");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
    let before = tree(&sb.root);
    let zip = engine_zip(b"engine 0.2.0");
    // One tebibyte announced: refused from the header alone, nothing buffered.
    let host =
        engine_host(|url| manifest_at(&sk, "0.2.0", &zip, url, ReleaseGate::default()), Reply::cut_off(1 << 40, b"PK"));
    let s = run(&sb.engine_inputs(&host, &pk, auto_engine()));
    assert_eq!(s.auto_applied_engine, None);
    assert_eq!(s.failures.len(), 1);
    assert_eq!(s.failures[0].part, "engine");
    assert!(s.failures[0].error.contains("larger than"), "{}", s.failures[0].error);
    assert!(s.engine_offer.is_some() && s.should_show_modal, "the player can try again from the dialog");
    assert_eq!(tree(&sb.root), before);
}

#[test]
fn http_errors_and_a_reset_mid_download_leave_the_engine_intact() {
    let (sk, pk) = release_key();
    let zip = engine_zip(b"engine 0.2.0");
    let cases: [(&str, Reply); 4] = [
        ("404", Reply::status(404)),
        ("500", Reply::status(500)),
        ("cut off mid-body", Reply::cut_off(zip.len() as u64, &zip[..zip.len() / 3])),
        ("closed before the body", Reply::cut_off(zip.len() as u64, b"")),
    ];
    for (name, reply) in cases {
        let sb = Sandbox::new("http-errors");
        install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
        let before = tree(&sb.root);
        let host = engine_host(|url| manifest_at(&sk, "0.2.0", &zip, url, ReleaseGate::default()), reply);
        let s = run(&sb.engine_inputs(&host, &pk, auto_engine()));
        assert_eq!(host.hits(ZIP_PATH), 1, "{name}");
        assert_eq!(s.auto_applied_engine, None, "{name}");
        assert_eq!(s.failures.len(), 1, "{name}");
        assert_eq!(s.failures[0].part, "engine", "{name}");
        assert!(s.engine_offer.is_some(), "{name}: still offered");
        assert_eq!(tree(&sb.root), before, "{name}");
        assert_eq!(current_bytes(&sb.engine), b"engine 0.1.0", "{name}");
    }
}

#[test]
fn a_failing_or_lying_manifest_endpoint_is_a_listed_failure() {
    let (sk, pk) = release_key();
    let zip = engine_zip(b"engine 0.2.0");
    let good = serde_json::to_vec(&manifest(&sk, "0.2.0", &zip, ReleaseGate::default())).unwrap();
    let mut format2 = serde_json::to_value(manifest(&sk, "0.2.0", &zip, ReleaseGate::default())).unwrap();
    format2["format"] = json!(2);
    let mut not_semver = serde_json::to_value(manifest(&sk, "0.2.0", &zip, ReleaseGate::default())).unwrap();
    not_semver["version"] = json!("latest");
    let cases: [(&str, Reply); 6] = [
        ("500", Reply::status(500)),
        ("not JSON", Reply::bytes(b"<html>maintenance</html>")),
        ("unknown format", Reply::json(&format2)),
        ("version is not semver", Reply::json(&not_semver)),
        ("announces 2 MB", Reply::cut_off(2_000_000, b"{")),
        ("cut off mid-body", Reply::cut_off(good.len() as u64, &good[..good.len() / 2])),
    ];
    for (name, reply) in cases {
        let sb = Sandbox::new("manifest-errors");
        install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
        let before = tree(&sb.root);
        let host = Host::serve(|_| vec![(MANIFEST_PATH.to_owned(), reply), (ZIP_PATH.to_owned(), Reply::bytes(&zip))]);
        let s = run(&sb.engine_inputs(&host, &pk, auto_engine()));
        assert_eq!(s.failures.len(), 1, "{name}: {:?}", s.failures);
        assert_eq!(s.failures[0].part, "engine", "{name}");
        assert!(s.engine_offer.is_none() && s.auto_applied_engine.is_none() && !s.should_show_modal, "{name}");
        assert_eq!(host.hits(ZIP_PATH), 0, "{name}");
        assert_eq!(tree(&sb.root), before, "{name}");
    }
}

#[test]
fn a_failed_or_cut_off_mod_download_keeps_the_installed_package() {
    let v1 = package("roads", "1.0.0");
    let v2 = package("roads", "1.1.0");
    let cases: [(&str, Reply); 4] = [
        ("404", Reply::status(404)),
        ("500", Reply::status(500)),
        ("cut off mid-body", Reply::cut_off(v2.len() as u64, &v2[..v2.len() / 2])),
        ("announces 1 TiB", Reply::cut_off(1 << 40, b"PK")),
    ];
    for (name, reply) in cases {
        let sb = Sandbox::new("mod-http-errors");
        sb.install_mod("roads", &v1);
        let before = tree(&sb.root);
        let host = registry_host(vec![(listed("roads", "1.1.0", &v2), reply)]);
        let s = run(&sb.mod_inputs(&host.base, auto_mods()));
        assert!(s.auto_applied_mods.is_empty(), "{name}");
        assert_eq!(s.failures.len(), 1, "{name}: {:?}", s.failures);
        assert_eq!((s.failures[0].part.as_str(), s.failures[0].id.as_deref()), ("mod", Some("roads")), "{name}");
        assert_eq!(tree(&sb.root), before, "{name}: no half-written package");
    }
}

#[test]
fn a_mod_package_with_another_identity_or_no_archive_is_refused() {
    let sb = Sandbox::new("mod-identity");
    sb.install_mod("roads", &package("roads", "1.0.0"));
    let installed = installed_mod(&sb, "roads");
    let before = tree(&sb.root);
    // In every case the registry lists the digest of exactly these bytes: only the package check can catch them.
    let cases: [(&str, Vec<u8>); 5] = [
        ("another mod", package("parks", "1.1.0")),
        ("another version", package("roads", "9.0.0")),
        ("garbage", b"definitely not a zip".to_vec()),
        ("empty", Vec::new()),
        ("no mod.toml", zip_of(&[("content/readme.txt", b"hi")])),
    ];
    for (name, bytes) in cases {
        let sha = registry::sha256_hex(&bytes);
        let update = mod_update("roads", "1.0.0", "1.1.0", &sha);
        for mode in [ApplyMode::Silent, ApplyMode::Confirmed] {
            let result = auto_update::apply_mod_update(
                &bytes,
                Some(&sha),
                &update,
                &installed,
                &sb.mods_dir,
                std::slice::from_ref(&sb.settings),
                &[],
                mode,
            );
            assert!(matches!(result, Err(ApplyError::Failed(_))), "{name} {mode:?}: {result:?}");
            assert_eq!(tree(&sb.root), before, "{name} {mode:?}");
        }
    }
}

#[test]
fn a_hostile_slug_or_version_never_reaches_the_network_or_the_disk() {
    let sb = Sandbox::new("mod-slug");
    sb.install_mod("roads", &package("roads", "1.0.0"));
    let installed = vec![installed_mod(&sb, "roads")];
    let before = tree(&sb.root);
    let mut bad_slug = mod_update("roads", "1.0.0", "1.1.0", &"ab".repeat(32));
    bad_slug.slug = "../../admin".into();
    let mut bad_version = mod_update("roads", "1.0.0", "1.1.0", &"ab".repeat(32));
    bad_version.to_version = "../1.1.0".into();
    let mut query = mod_update("roads", "1.0.0", "1.1.0", &"ab".repeat(32));
    query.slug = "roads?redirect=https://evil.invalid".into();
    // Port 9 (discard) on loopback: a request that got this far would fail differently.
    let report = block_on(auto_update::apply_mod_updates(
        "http://127.0.0.1:9",
        &[bad_slug, bad_version, query],
        &installed,
        &sb.mods_dir,
        std::slice::from_ref(&sb.settings),
        &[],
        ApplyMode::Confirmed,
    ));
    assert!(report.applied.is_empty());
    let errors: Vec<&str> = report.failed.iter().map(|f| f.error.as_str()).collect();
    assert_eq!(errors.len(), 3, "{errors:?}");
    assert!(errors[0].contains("invalid slug"), "{}", errors[0]);
    assert!(errors[1].contains("invalid version"), "{}", errors[1]);
    assert!(errors[2].contains("invalid slug"), "{}", errors[2]);
    assert_eq!(tree(&sb.root), before);
}

#[test]
fn a_release_revoked_after_the_check_is_refused_at_install() {
    let sb = Sandbox::new("mod-revoked-late");
    sb.install_mod("roads", &package("roads", "1.0.0"));
    let installed = installed_mod(&sb, "roads");
    let before = tree(&sb.root);
    let v2 = package("roads", "1.1.0");
    let sha = registry::sha256_hex(&v2);
    let update = mod_update("roads", "1.0.0", "1.1.0", &sha);
    let by_version = Revoked { mod_id: "roads".into(), version: "1.1.0".into(), ..Revoked::default() };
    let by_digest = Revoked { sha256: sha.to_ascii_uppercase(), ..Revoked::default() };
    for revoked in [by_version, by_digest] {
        let result = auto_update::apply_mod_update(
            &v2,
            Some(&sha),
            &update,
            &installed,
            &sb.mods_dir,
            std::slice::from_ref(&sb.settings),
            std::slice::from_ref(&revoked),
            ApplyMode::Confirmed,
        );
        assert!(matches!(result, Err(ApplyError::Failed(_))), "{revoked:?}: {result:?}");
        assert_eq!(tree(&sb.root), before);
    }
}

// ================================================================================================================
// 4. Atomic rollback (`Engine/previous`) and crash recovery
// ================================================================================================================

#[test]
fn a_crash_on_first_start_restores_the_byte_identical_previous_engine() {
    let sb = Sandbox::new("crash-restore");
    let (sk, pk) = release_key();
    let program: Vec<u8> = (0u8..=255).cycle().take(4096).collect();
    let v1 = zip_of(&[
        (exe(), &program),
        ("data/shaders.pak", b"shaders 0.1.0"),
        ("data/deep/locale/en.txt", b"Hello, Mayor"),
    ]);
    updates::install(&sb.engine, &offer(&sk, &pk, "0.1.0", &v1, ReleaseGate::default()), &target(), &pk, &v1).unwrap();
    let v1_tree = tree(&sb.engine.join("0.1.0"));
    install_signed(&sb.engine, &sk, &pk, "0.2.0", b"engine 0.2.0 that crashes");
    let st = updates::engine_status(&sb.engine);
    assert!(st.unverified && st.can_rollback);

    // Exit codes and signals of a crashed first start on every platform.
    let early = Duration::from_millis(1500);
    assert!(updates::is_boot_failure(early, Some(-1073741819), None, false, false), "Windows access violation");
    assert!(updates::is_boot_failure(early, None, Some(11), false, false), "SIGSEGV");
    assert!(updates::is_boot_failure(early, Some(0), None, true, false), "a panic that still exited 0");
    let rb = updates::record_engine_boot_failure(&sb.engine).unwrap();
    assert_eq!((rb.from.as_str(), rb.to.as_str()), ("0.2.0", "0.1.0"));
    assert_eq!(updates::current_version(&sb.engine).as_deref(), Some("0.1.0"));
    assert_eq!(current_bytes(&sb.engine), program, "the very program that ran before");
    assert_eq!(tree(&sb.engine.join("0.1.0")), v1_tree, "every file of the restored engine is byte-identical");
    let st = updates::engine_status(&sb.engine);
    assert!(!st.unverified && !st.can_rollback);
    // The failed version stays on disk until the next prune, which removes it.
    assert_eq!(updates::prune_inactive(&sb.engine), ["0.2.0"]);
    assert_eq!(tree(&sb.engine.join("0.1.0")), v1_tree);
}

#[test]
fn a_crash_loop_never_reapplies_the_broken_version() {
    let sb = Sandbox::new("crash-loop");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
    let broken = engine_zip(b"engine 0.2.0 that crashes");
    let host =
        engine_host(|url| manifest_at(&sk, "0.2.0", &broken, url, ReleaseGate::default()), Reply::bytes(&broken));
    let config_path = sb.root.join("config").join("avenue-launcher.toml");
    let mut cfg = LauncherConfig { updates: auto_engine(), ..LauncherConfig::default() };
    cfg.save_to(&config_path).unwrap();

    let s = run(&sb.engine_inputs(&host, &pk, LauncherConfig::load_from(&config_path).updates));
    assert_eq!(s.auto_applied_engine.as_deref(), Some("0.2.0"));
    let rb = updates::record_engine_boot_failure(&sb.engine).expect("the failed first start rolls back");
    // What the launcher records after a rolled-back start: the failed version is skipped from now on.
    cfg.updates.skipped_engine_version = Some(rb.from.clone());
    cfg.save_to(&config_path).unwrap();
    let after_rollback = tree(&sb.engine);

    for start in 0..3 {
        let prefs = LauncherConfig::load_from(&config_path).updates;
        let s = run(&sb.engine_inputs(&host, &pk, prefs));
        assert_eq!(s.auto_applied_engine, None, "start {start}");
        assert!(s.engine_offer.is_none() && !s.should_show_modal, "start {start}: not even offered again");
        // A later crash of the restored engine never flips back to the broken one.
        assert_eq!(updates::record_engine_boot_failure(&sb.engine), None, "start {start}");
        assert_eq!(tree(&sb.engine), after_rollback, "start {start}");
    }
    assert_eq!(host.hits(ZIP_PATH), 1, "the broken archive was downloaded exactly once");
    assert_eq!(current_bytes(&sb.engine), b"engine 0.1.0");

    // A fixed release is installed as usual.
    let fixed = engine_zip(b"engine 0.2.1");
    let host = engine_host(|url| manifest_at(&sk, "0.2.1", &fixed, url, ReleaseGate::default()), Reply::bytes(&fixed));
    let s = run(&sb.engine_inputs(&host, &pk, LauncherConfig::load_from(&config_path).updates));
    assert_eq!(s.auto_applied_engine.as_deref(), Some("0.2.1"));
}

#[test]
fn two_unproven_updates_in_a_row_keep_the_last_engine_that_started() {
    let sb = Sandbox::new("unproven-chain");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0 (started fine)");
    updates::record_engine_boot_ok(&sb.engine);
    // Two updates land before the player launches the game even once.
    install_signed(&sb.engine, &sk, &pk, "0.2.0", b"engine 0.2.0 (never started)");
    install_signed(&sb.engine, &sk, &pk, "0.3.0", b"engine 0.3.0 (crashes)");
    assert_eq!(
        updates::previous_version(&sb.engine).as_deref(),
        Some("0.1.0"),
        "a failed start must fall back to an engine that started, not to one that never ran"
    );
    // "Keep two engines" (on by default) must not delete the last engine known to start.
    updates::prune_inactive(&sb.engine);
    assert!(sb.engine.join("0.1.0").join(exe()).is_file(), "the last proven engine was pruned");
    let rb = updates::record_engine_boot_failure(&sb.engine).unwrap();
    assert_eq!((rb.from.as_str(), rb.to.as_str()), ("0.3.0", "0.1.0"));
    assert_eq!(current_bytes(&sb.engine), b"engine 0.1.0 (started fine)");

    // A version that did start is the fallback of the next update, as before.
    install_signed(&sb.engine, &sk, &pk, "0.4.0", b"engine 0.4.0");
    updates::record_engine_boot_ok(&sb.engine);
    install_signed(&sb.engine, &sk, &pk, "0.5.0", b"engine 0.5.0");
    assert_eq!(updates::previous_version(&sb.engine).as_deref(), Some("0.4.0"));
}

#[test]
fn a_missing_or_corrupt_previous_engine_fails_rollback_without_touching_current() {
    let (sk, pk) = release_key();
    type Damage = fn(&Path);
    let cases: [(&str, Damage); 8] = [
        ("previous file missing", |e| std::fs::remove_file(e.join(updates::PREVIOUS_FILE)).unwrap()),
        ("previous file garbage", |e| std::fs::write(e.join(updates::PREVIOUS_FILE), b"\xff\x00garbage").unwrap()),
        ("previous names a path", |e| std::fs::write(e.join(updates::PREVIOUS_FILE), "../../outside\n").unwrap()),
        ("previous not installed", |e| std::fs::write(e.join(updates::PREVIOUS_FILE), "0.0.9\n").unwrap()),
        ("previous is current", |e| std::fs::write(e.join(updates::PREVIOUS_FILE), "0.2.0\n").unwrap()),
        ("program deleted", |e| std::fs::remove_file(e.join("0.1.0").join(exe())).unwrap()),
        ("folder deleted", |e| std::fs::remove_dir_all(e.join("0.1.0")).unwrap()),
        ("program is a folder", |e| {
            std::fs::remove_file(e.join("0.1.0").join(exe())).unwrap();
            std::fs::create_dir_all(e.join("0.1.0").join(exe())).unwrap();
        }),
    ];
    for (name, damage) in cases {
        let sb = Sandbox::new("previous-damaged");
        install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
        install_signed(&sb.engine, &sk, &pk, "0.2.0", b"engine 0.2.0");
        damage(&sb.engine);
        let before = tree(&sb.root);
        assert!(!updates::engine_status(&sb.engine).can_rollback, "{name}");
        let err = updates::rollback_engine(&sb.engine).unwrap_err();
        assert!(err.contains("no previous engine"), "{name}: {err}");
        assert_eq!(updates::record_engine_boot_failure(&sb.engine), None, "{name}");
        assert_eq!(tree(&sb.root), before, "{name}: nothing deleted or rewritten");
        assert_eq!(current_bytes(&sb.engine), b"engine 0.2.0", "{name}");
    }
}

#[test]
fn damaged_engine_state_files_never_panic_or_delete_anything() {
    let (sk, pk) = release_key();
    let huge = vec![b'9'; 1 << 20];
    let junk: [(&str, &[u8]); 6] = [
        ("empty", b""),
        ("binary", b"\xff\xfe\x00\x01\x02"),
        ("huge", &huge),
        ("null inside", b"0.2.0\0"),
        ("two lines", b"0.2.0\n0.1.0\n"),
        ("traversal", b"../../../etc\n"),
    ];
    for file in [updates::CURRENT_FILE, updates::PREVIOUS_FILE, updates::UNVERIFIED_FILE] {
        for (name, bytes) in junk {
            let sb = Sandbox::new("state-junk");
            install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
            install_signed(&sb.engine, &sk, &pk, "0.2.0", b"engine 0.2.0");
            std::fs::write(sb.engine.join(file), bytes).unwrap();
            // The engines and the state files, but the proof mark a good start is meant to clear.
            let engines = || {
                let mut t = tree(&sb.root);
                t.remove("Engine/unverified");
                t
            };
            let before = engines();
            // Everything the launcher does on its own at start and after a run (the player's explicit rollback
            // is covered above).
            let st = updates::engine_status(&sb.engine);
            // A damaged `current` names no engine; otherwise 0.2.0 is still the one that starts.
            let damaged_current = file == updates::CURRENT_FILE;
            let binary = updates::current_binary(&sb.engine);
            assert_eq!(binary, (!damaged_current).then(|| sb.engine.join("0.2.0").join(exe())), "{file} {name}");
            // No rollback without a readable `previous`, or while `unverified` names nothing.
            assert_eq!(updates::record_engine_boot_failure(&sb.engine), None, "{file} {name}");
            // Only an intact `current` and `unverified` let a good start clear the proof mark.
            let proven = updates::record_engine_boot_ok(&sb.engine);
            assert_eq!(proven, file == updates::PREVIOUS_FILE, "{file} {name}");
            let pruned = updates::prune_inactive(&sb.engine);
            assert!(pruned.is_empty(), "{file} {name}: pruned {pruned:?} with a damaged state");
            assert_eq!(engines(), before, "{file} {name}: no engine deleted, no state file rewritten");
            if file == updates::CURRENT_FILE {
                assert_eq!(st.current_version, None, "{file} {name}");
            } else {
                // Without a readable fallback or proof mark the active engine just stays active.
                assert_eq!(updates::current_version(&sb.engine).as_deref(), Some("0.2.0"), "{file} {name}");
            }
        }
    }
}

#[test]
fn stale_staging_trash_and_tmp_leftovers_are_ignored_then_cleaned() {
    let sb = Sandbox::new("leftovers");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
    updates::record_engine_boot_ok(&sb.engine);
    // What a killed launcher leaves behind (a power cut, a force-quit, a Windows file lock).
    let half = sb.engine.join(".staging-0.2.0");
    std::fs::create_dir_all(&half).unwrap();
    std::fs::write(half.join(exe()), b"half-extracted evil").unwrap();
    let trash = sb.engine.join(".trash-0.0.9-deadbeef");
    std::fs::create_dir_all(&trash).unwrap();
    std::fs::write(trash.join(exe()), b"old engine").unwrap();
    std::fs::write(sb.engine.join("current.tmp"), "9.9.9\n").unwrap();
    std::fs::write(sb.engine.join("previous.tmp"), "0.0.1\n").unwrap();
    std::fs::write(sb.engine.join("unverified.tmp"), "0.1.0\n").unwrap();

    // None of it counts as an installed, active, previous or unproven engine.
    let st = updates::engine_status(&sb.engine);
    assert_eq!(st, updates::EngineStatus { current_version: Some("0.1.0".into()), ..Default::default() });
    assert_eq!(updates::installed_versions(&sb.engine).iter().map(ToString::to_string).collect::<Vec<_>>(), ["0.1.0"]);

    // The next install starts its staging afresh and moves each state file into place.
    let v2 = install_signed(&sb.engine, &sk, &pk, "0.2.0", b"engine 0.2.0");
    assert!(!v2.is_empty());
    assert_eq!(current_bytes(&sb.engine), b"engine 0.2.0", "never the half-extracted leftover");
    assert_eq!(updates::previous_version(&sb.engine).as_deref(), Some("0.1.0"));
    // A prune removes what is left of the interrupted ones; the stale temporary file nobody renamed stays harmless.
    updates::prune_inactive(&sb.engine);
    assert_eq!(names(&sb.engine), ["0.1.0", "0.2.0", "current", "previous", "unverified"]);
}

#[test]
fn an_install_interrupted_before_the_switch_is_finished_by_the_next_one() {
    let sb = Sandbox::new("interrupted-install");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
    updates::record_engine_boot_ok(&sb.engine);
    // The install of 0.2.0 stopped after the new folder and the side files, before `Engine/current` switched; the
    // folder's program was being replaced when it stopped.
    std::fs::create_dir_all(sb.engine.join("0.2.0")).unwrap();
    std::fs::write(sb.engine.join("0.2.0").join(exe()), b"half-written").unwrap();
    std::fs::write(sb.engine.join(updates::PREVIOUS_FILE), "0.1.0\n").unwrap();
    std::fs::write(sb.engine.join(updates::UNVERIFIED_FILE), "0.2.0\n").unwrap();

    let st = updates::engine_status(&sb.engine);
    assert_eq!(st.current_version.as_deref(), Some("0.1.0"));
    assert!(!st.can_rollback && !st.unverified, "the proven engine is still the one that runs");
    assert_eq!(updates::record_engine_boot_failure(&sb.engine), None, "a crash never jumps to the half install");
    assert_eq!(current_bytes(&sb.engine), b"engine 0.1.0");

    // The next try replaces the leftover folder with the checked bytes and completes the switch.
    install_signed(&sb.engine, &sk, &pk, "0.2.0", b"engine 0.2.0");
    assert_eq!(current_bytes(&sb.engine), b"engine 0.2.0");
    let st = updates::engine_status(&sb.engine);
    assert_eq!(st.previous_version.as_deref(), Some("0.1.0"));
    assert!(st.unverified && st.can_rollback);
}

#[test]
fn a_rollback_interrupted_after_the_switch_never_flips_back() {
    let sb = Sandbox::new("interrupted-rollback");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
    install_signed(&sb.engine, &sk, &pk, "0.2.0", b"engine 0.2.0");
    // The rollback switched `Engine/current` back to 0.1.0, then stopped before clearing the side files.
    std::fs::write(sb.engine.join(updates::CURRENT_FILE), "0.1.0\n").unwrap();
    let before = tree(&sb.root);
    let st = updates::engine_status(&sb.engine);
    assert_eq!(st.current_version.as_deref(), Some("0.1.0"));
    assert!(!st.can_rollback && !st.unverified, "{st:?}");
    assert_eq!(updates::record_engine_boot_failure(&sb.engine), None, "no jump back to the failed version");
    assert!(!updates::record_engine_boot_ok(&sb.engine), "nothing to prove");
    assert!(updates::rollback_engine(&sb.engine).is_err());
    assert_eq!(tree(&sb.root), before);
    assert_eq!(current_bytes(&sb.engine), b"engine 0.1.0");
}

// ================================================================================================================
// 5. Startup dialog, "skip this version" and damaged preferences
// ================================================================================================================

#[test]
fn dont_show_again_hides_engine_version_x_until_a_newer_y_arrives() {
    let sb = Sandbox::new("skip-engine");
    let (sk, pk) = release_key();
    install_signed(&sb.engine, &sk, &pk, "0.1.0", b"engine 0.1.0");
    let config_path = sb.root.join("config").join("avenue-launcher.toml");
    let mut cfg = LauncherConfig::default();
    cfg.updates.skipped_engine_version = Some("0.2.0".into());
    // Automatic engine updates off: a skipped version is about the dialog (with them on, Y installs on its own).
    cfg.updates.auto_update_engine = false;
    cfg.save_to(&config_path).unwrap();
    let prefs = LauncherConfig::load_from(&config_path).updates;
    assert_eq!(prefs.skipped_engine_version.as_deref(), Some("0.2.0"), "the choice survives a restart");

    let x = engine_zip(b"engine 0.2.0");
    let host = engine_host(|url| manifest_at(&sk, "0.2.0", &x, url, ReleaseGate::default()), Reply::bytes(&x));
    let s = run(&sb.engine_inputs(&host, &pk, prefs.clone()));
    assert_eq!(s.failures, []);
    assert!(s.engine_offer.is_none() && !s.should_show_modal, "X does not open the dialog again");
    // Settings > Updates (the persistent badge) checks without the skip and still sees X.
    let m = block_on(updates::fetch_manifest(&host.url(MANIFEST_PATH))).unwrap();
    let badge = updates::pick(&m, &target(), updates::current_version(&sb.engine).as_deref(), &pk).unwrap();
    assert_eq!(badge.map(|o| o.version).as_deref(), Some("0.2.0"));
    assert_eq!(host.hits(ZIP_PATH), 0);
    assert_eq!(updates::current_version(&sb.engine).as_deref(), Some("0.1.0"));

    let y = engine_zip(b"engine 0.3.0");
    let host = engine_host(|url| manifest_at(&sk, "0.3.0", &y, url, ReleaseGate::default()), Reply::bytes(&y));
    let s = run(&sb.engine_inputs(&host, &pk, prefs));
    assert!(s.should_show_modal, "Y > X opens the dialog again");
    assert_eq!(s.engine_offer.map(|o| o.version).as_deref(), Some("0.3.0"));
}

#[test]
fn a_skipped_mod_version_stays_in_the_badge_and_returns_when_newer() {
    let sb = Sandbox::new("skip-mod");
    let v1 = package("roads", "1.0.0");
    sb.install_mod("roads", &v1);
    let config_path = sb.root.join("config").join("avenue-launcher.toml");
    let mut cfg = LauncherConfig::default();
    cfg.updates.skipped_mod_versions.insert("roads".into(), "1.1.0".into());
    cfg.save_to(&config_path).unwrap();
    let prefs = LauncherConfig::load_from(&config_path).updates;

    let x = package("roads", "1.1.0");
    let host = honest_registry(&[("roads", "1.1.0", &x)]);
    let s = run(&sb.mod_inputs(&host.base, prefs.clone()));
    assert!(!s.should_show_modal);
    assert!(s.mod_plan.needs_confirmation.is_empty() && s.mod_plan.auto_eligible.is_empty());
    let skipped = &s.mod_plan.skipped[0];
    assert_eq!((skipped.to_version.as_str(), &skipped.reason), ("1.1.0", &SkipReason::SkippedVersion));
    assert_eq!(host.hits(&download_path("roads", "1.1.0")), 0);
    assert_eq!(sb.package_bytes("roads"), v1);

    let y = package("roads", "1.2.0");
    let host = honest_registry(&[("roads", "1.2.0", &y)]);
    let s = run(&sb.mod_inputs(&host.base, prefs));
    assert!(s.should_show_modal);
    assert_eq!(s.mod_plan.needs_confirmation[0].to_version, "1.2.0");
}

#[test]
fn a_damaged_launcher_config_falls_back_to_safe_defaults() {
    let defaults = Updates::default();
    // Only signed engine releases without a breaking change install on their own by default (`auto_update.rs`).
    assert!(
        defaults.auto_update_engine && !defaults.auto_update_mods && !defaults.auto_update_launcher,
        "mods and the launcher update on their own only when the player said so"
    );
    let sb = Sandbox::new("config");
    let fresh = |name: &str| {
        let dir = sb.root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("avenue-launcher.toml")
    };
    let cfg = LauncherConfig {
        updates: Updates { auto_update_engine: true, skipped_engine_version: Some("0.2.0".into()), ..auto_mods() },
        ..LauncherConfig::default()
    };
    let text = cfg.to_toml().unwrap();

    // Cut inside a value, as a full disk or a crash mid-write leaves it.
    let at = text.find("skippedEngineVersion = \"").unwrap() + "skippedEngineVersion = \"".len() + 2;
    let cut = &text[..at];
    assert!(LauncherConfig::from_toml(cut).is_err());
    let path = fresh("truncated");
    std::fs::write(&path, cut).unwrap();
    assert_eq!(LauncherConfig::load_from(&path), LauncherConfig::default());
    assert_eq!(std::fs::read_to_string(path.with_extension("toml.bak")).unwrap(), cut, "kept aside, not lost");

    // Not text at all: kept aside byte for byte too, so the next save never replaces the only copy.
    let path = fresh("binary");
    let garbage = b"\xff\xfe\x00\x9f\x92\x96 not toml";
    std::fs::write(&path, garbage).unwrap();
    assert_eq!(LauncherConfig::load_from(&path), LauncherConfig::default());
    LauncherConfig::default().save_to(&path).expect("the next save writes a fresh file");
    assert_eq!(std::fs::read(path.with_extension("toml.bak")).ok().as_deref(), Some(&garbage[..]), "kept aside");

    // A wrong type for an update switch.
    let path = fresh("wrong-type");
    std::fs::write(&path, "[updates]\nautoUpdateEngine = \"yes\"\n").unwrap();
    assert_eq!(LauncherConfig::load_from(&path).updates, defaults);

    // Values that cannot be right are dropped one by one; the rest of the choices stay.
    let path = fresh("hostile-values");
    std::fs::write(
        &path,
        "[updates]\nautoUpdateMods = true\npinnedMods = [\"roads\", \"../../evil\", \"\", \"C:\\\\Windows\"]\n\
         skippedEngineVersion = \"latest\"\nskippedLauncherVersion = \"../0.9.0\"\n\
         [updates.skippedModVersions]\nroads = \"1.1.0\"\n\"../x\" = \"1.0.0\"\nparks = \"soon\"\n",
    )
    .unwrap();
    let u = LauncherConfig::load_from(&path).updates;
    assert!(u.auto_update_mods);
    assert_eq!(u.pinned_mods.iter().map(String::as_str).collect::<Vec<_>>(), ["roads"]);
    assert_eq!((u.skipped_engine_version, u.skipped_launcher_version), (None, None));
    assert_eq!(u.skipped_mod_versions, BTreeMap::from([("roads".to_owned(), "1.1.0".to_owned())]));

    // The legacy JSON file, truncated, before any TOML exists.
    let path = fresh("legacy");
    let legacy = path.with_file_name("avenue-launcher.json");
    std::fs::write(&legacy, "{\"updates\": {\"autoUpdateEngine\": tr").unwrap();
    assert_eq!(LauncherConfig::load_from(&path), LauncherConfig::default());
    assert!(legacy.with_extension("json.bak").is_file());
}
