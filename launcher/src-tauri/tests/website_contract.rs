//! The launcher's side of the mod pipeline, against a local mock of the website.
//!
//! A tiny HTTP server answers exactly what the Django registry answers (`website/app/views/api.py`:
//! `GET /api/v1/mods` and `GET /api/v1/mods/<slug>/versions/<version>/download` with `X-Avenue-SHA256`), with JSON
//! shaped like the site's `mod_summary_json`. The test then walks what the player's window does: list the mods,
//! parse an `avenue://install/<slug>/<version>` link, resolve it against the listing, download, check the SHA-256,
//! install the `.citymod` and turn it on in the profile's `choices.toml`; and it checks the command line the
//! launcher builds for the engine (UI theme and window size).
//!
//! The Tauri commands (`resolve_install_link`, `inspect_registry_mod`, `download_registry_mod`) are thin wrappers
//! over `install_flow`, which the helpers `resolve`, `inspect` and `install` here call with a sandbox's folders.
//! The website's own serializers made `fixtures/website_contract.json` (`fixtures/website_contract.py`), so the
//! listing entry and the revocation list parsed here are exactly what the site writes.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use avenue_launcher_lib::config::{DEFAULT_PROFILE, LauncherConfig, Paths, Resolution, VANILLA_PROFILE};
use avenue_launcher_lib::deep_link::parse_install_link;
use avenue_launcher_lib::install_flow;
use avenue_launcher_lib::launch::command_line;
use avenue_launcher_lib::mods::{self, CHOICES_FILE, ORIGIN_FILE};
use avenue_launcher_lib::registry::{self, RegistryMod, SHA256_HEADER, StagedStore, VerifiedListings};
use avenue_launcher_lib::revocation;
use serde_json::{Value, json};

// ---- the mock website -----------------------------------------------------------------------------------------

/// One canned answer.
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

    fn package(bytes: &[u8], sha256_header: &str) -> Reply {
        Reply {
            status: 200,
            headers: vec![
                ("Content-Type".into(), "application/vnd.avenue.citymod+zip".into()),
                (SHA256_HEADER.into(), sha256_header.into()),
                ("X-Avenue-Verified".into(), "false".into()),
            ],
            body: bytes.to_vec(),
        }
    }

    fn status(status: u16, text: &str) -> Reply {
        Reply { status, headers: vec![], body: text.as_bytes().to_vec() }
    }
}

struct Site {
    base: String,
    /// The path of every request, in order.
    hits: Arc<Mutex<Vec<String>>>,
}

impl Site {
    fn hits(&self, path: &str) -> usize {
        self.hits.lock().unwrap().iter().filter(|p| *p == path).count()
    }
}

const DOWNLOAD_PATH: &str = "/api/v1/mods/city-lens/versions/0.1.0/download";

/// Serves `routes` (path without query string -> reply) on `listener` until the test process ends.
fn serve_on(listener: TcpListener, routes: Vec<(String, Reply)>) -> Site {
    let base = format!("http://{}", listener.local_addr().unwrap());
    let routes = Arc::new(routes);
    let hits = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&hits);
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (routes, log) = (Arc::clone(&routes), Arc::clone(&log));
            thread::spawn(move || answer(stream, &routes, &log));
        }
    });
    Site { base, hits }
}

/// Serves `routes` on an ephemeral port.
fn serve(routes: Vec<(String, Reply)>) -> Site {
    serve_on(TcpListener::bind("127.0.0.1:0").unwrap(), routes)
}

fn answer(mut stream: TcpStream, routes: &[(String, Reply)], hits: &Mutex<Vec<String>>) {
    let mut request = Vec::new();
    let mut chunk = [0u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => request.extend_from_slice(&chunk[..n]),
        }
    }
    let line = String::from_utf8_lossy(&request);
    let target = line.lines().next().unwrap_or("").split_whitespace().nth(1).unwrap_or("/").to_owned();
    let path = target.split('?').next().unwrap_or("/");
    hits.lock().unwrap().push(path.to_owned());
    let reply =
        routes.iter().find(|(p, _)| p == path).map(|(_, r)| r.clone()).unwrap_or(Reply::status(404, "not found"));
    let mut head =
        format!("HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n", reply.status, reply.body.len());
    for (k, v) in &reply.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&reply.body);
}

// ---- website payloads -----------------------------------------------------------------------------------------

/// A `.citymod` of kind `content` (what `registry::verify_and_install` reads back with `mods::read_package_manifest`).
fn citymod(id: &str, version: &str, with_ui: bool) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mod.toml", opts).unwrap();
        let ui =
            if with_ui { "\n[ui]\n[[ui.fragment]]\nslot = \"side-panel\"\nentry = \"ui/panel.html\"\n" } else { "" };
        write!(
            zip,
            "id = \"{id}\"\nname = \"City Lens\"\nversion = \"{version}\"\napi = \"1.0\"\nkind = \"content\"\n\
             capabilities = [\"ui\", \"sim-read\"]\n\n[settings.tax_rate]\nkind = \"int\"\ndefault = 9\nmin = 0\nmax = 20\n{ui}"
        )
        .unwrap();
        zip.finish().unwrap();
    }
    buf.into_inner()
}

/// One entry of `GET /api/v1/mods`: the entry the site's `mod_summary_json` writes (`fixture()["mod_summary"]`),
/// for this mod. Each field set here is one the site writes.
fn listing_entry(base: &str, slug: &str, id: &str, version: &str, sha256: &str, size: usize) -> Value {
    let mut v = fixture()["mod_summary"].clone();
    for (key, value) in [
        ("slug", json!(slug)),
        ("id", json!(id)),
        ("latest_version", json!(version)),
        ("sha256", json!(sha256)),
        ("size_bytes", json!(size)),
        ("tags", json!(["ui", "hud"])),
        ("capabilities", json!(["ui", "sim-read"])),
        ("dependencies", json!([])),
        ("conflicts", json!([])),
        ("url", json!(format!("{base}/api/v1/mods/{slug}"))),
        ("page_url", json!(format!("{base}/mods/{slug}"))),
        ("download_url", json!(format!("{base}/api/v1/mods/{slug}/versions/{version}/download"))),
        ("install_uri", json!(format!("avenue://install/{slug}/{version}"))),
    ] {
        assert!(v.get(key).is_some(), "the site writes no {key:?}");
        v[key] = value;
    }
    v["creator"]["profile_url"] = json!(format!("{base}/u/alice"));
    v
}

/// A community-indexed listing of someone else's work (the Creator Attribution fields of the site).
fn indexed_entry(base: &str) -> Value {
    let mut v = listing_entry(base, "sandstone-terrain", "sandstone_terrain", "1.0.0", &"ab".repeat(32), 10);
    v["format"] = json!("classic");
    v["curation_status"] = json!("community_indexed");
    v["original_author"] = json!("Dune Studio");
    v["source_url"] = json!("https://example.com/dune-studio/sandstone-terrain");
    v["creator"]["username"] = json!("lotsmith");
    v["creator"]["profile_url"] = json!(format!("{base}/u/lotsmith"));
    v
}

fn listing(entries: Vec<Value>) -> Reply {
    Reply::json(&json!({"count": entries.len(), "verified_only": false, "mods": entries}))
}

// ---- the launcher's side --------------------------------------------------------------------------------------

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tauri::async_runtime::block_on(f)
}

/// A fresh set of folders and a config pointing at them. The Enhanced profile edits `settings`, Vanilla has none.
struct Sandbox {
    root: PathBuf,
    cfg: LauncherConfig,
    paths: Paths,
    /// The launcher's held state: inspected packages and the registry's verified versions.
    staged: Mutex<StagedStore>,
    verified: Mutex<VerifiedListings>,
}

impl Sandbox {
    fn new(name: &str) -> Sandbox {
        let root = std::env::temp_dir().join(format!("avenue-contract-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut cfg = LauncherConfig::default();
        cfg.mods_dir = Some(root.join("Mods").display().to_string());
        let paths = Paths {
            mods_dir: root.join("Mods"),
            engine_settings_dir: root.join("ModSettings"),
            profiles_dir: root.join("Profiles"),
        };
        Sandbox { root, cfg, paths, staged: Mutex::default(), verified: Mutex::default() }
    }

    fn settings(&self, profile: &str) -> PathBuf {
        self.paths.settings_dir(self.cfg.profile(profile).unwrap())
    }

    fn packages(&self) -> Vec<String> {
        let Ok(dir) = std::fs::read_dir(&self.paths.mods_dir) else { return Vec::new() };
        let mut names: Vec<String> =
            dir.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n != ORIGIN_FILE).collect();
        names.sort();
        names
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// `resolve_install_link`: the registry's own entry for the link's slug, whose current version the link must name.
fn resolve(base: &str, url: &str) -> Result<RegistryMod, String> {
    let verified = Mutex::new(VerifiedListings::default());
    let found = block_on(install_flow::resolve_link(base, url, &verified))?;
    Ok(RegistryMod::from_wire(found, None, base))
}

fn request(entry: &RegistryMod) -> install_flow::Request<'_> {
    install_flow::Request { slug: &entry.slug, id: &entry.id, version: &entry.version, expected_sha256: &entry.sha256 }
}

/// `inspect_registry_mod`: download, check and stage, with the sandbox's cached revocation list.
fn inspect(sb: &Sandbox, base: &str, entry: &RegistryMod) -> Result<install_flow::Inspected, String> {
    block_on(install_flow::inspect(base, Some(&sb.paths.engine_settings_dir), &sb.staged, request(entry)))
}

/// `download_registry_mod` with the token the player's "Allow" sends.
fn install_with(sb: &Sandbox, entry: &RegistryMod, token: &str) -> Result<install_flow::Installed, String> {
    install_flow::install_inspected(&sb.cfg, &sb.paths, None, &sb.staged, &sb.verified, request(entry), token, |_| {})
}

/// `inspect_registry_mod`, the player's "Allow", then `download_registry_mod`.
fn install(sb: &Sandbox, base: &str, entry: &RegistryMod) -> Result<(registry::InstalledPackage, bool), String> {
    let inspected = inspect(sb, base, entry)?;
    let done = install_with(sb, entry, &inspected.inspect_token)?;
    Ok((done.installed, done.enabled))
}

fn site_with(package: &[u8], listed_sha: &str, served_header: &str) -> (Site, String) {
    // The base URL is only known once the listener is bound, so the listing is built with a placeholder-free
    // two-step: bind first, then serve routes that embed the base.
    let probe = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", probe.local_addr().unwrap());
    drop(probe);
    let routes = vec![
        (
            "/api/v1/mods".to_owned(),
            listing(vec![
                listing_entry(&base, "city-lens", "city_lens", "0.1.0", listed_sha, package.len()),
                indexed_entry(&base),
            ]),
        ),
        (DOWNLOAD_PATH.to_owned(), Reply::package(package, served_header)),
    ];
    let listener = TcpListener::bind(base.trim_start_matches("http://")).expect("the probed port is still free");
    (serve_on(listener, routes), base)
}

// ---- 1. listing, link, resolve, install, enable ---------------------------------------------------------------

#[test]
fn listing_link_resolve_download_install_and_enable() {
    let package = citymod("city_lens", "0.1.0", true);
    let sha = registry::sha256_hex(&package);
    let (site, base) = site_with(&package, &sha, &sha);
    let sb = Sandbox::new("flow");

    // 1. the Discover page: the whole listing parses, including a community-indexed entry
    let wire = block_on(registry::fetch_mods(&site.base, None)).unwrap();
    assert_eq!(wire.iter().map(|w| w.slug.as_str()).collect::<Vec<_>>(), ["city-lens", "sandstone-terrain"]);
    let lens = &wire[0];
    assert_eq!(
        (lens.id.as_str(), lens.kind.as_str(), lens.format.as_deref()),
        ("city_lens", "content", Some("avenue"))
    );
    assert_eq!((lens.sha256.as_str(), lens.size_bytes), (sha.as_str(), package.len() as u64));
    assert!(!lens.is_verified() && lens.security_warning.is_some());
    assert_eq!(lens.creator.as_ref().and_then(|c| c.username.as_deref()), Some("alice"));
    assert_eq!(wire[1].format.as_deref(), Some("classic"));

    // 2. the link the site's "Install with launcher" button writes
    let uri = lens_install_uri(&wire[0]);
    assert_eq!(uri, "avenue://install/city-lens/0.1.0");
    let link = parse_install_link(&uri).unwrap();
    assert_eq!((link.slug.as_str(), link.version.as_deref()), ("city-lens", Some("0.1.0")));

    // 3. the registry's entry, with the digest the player is shown
    let entry = resolve(&base, &uri).unwrap();
    assert_eq!(entry.sha256, sha);
    assert_eq!(entry.download_url, format!("{base}/api/v1/mods/city-lens/versions/0.1.0/download"));
    assert_eq!(entry.page_url, format!("{base}/mods/city-lens"));
    assert_eq!(entry.creator_username.as_deref(), Some("alice"));

    // 4. download -> SHA-256 -> install -> enabled in the active profile's choices.toml
    let (installed, enabled) = install(&sb, &base, &entry).unwrap();
    assert!(enabled);
    assert_eq!(
        (installed.id.as_str(), installed.version.as_str(), installed.sha256.as_str()),
        ("city_lens", "0.1.0", sha.as_str())
    );
    assert_eq!(std::fs::read(&installed.path).unwrap(), package);
    assert_eq!(sb.packages(), ["city_lens.citymod"]);
    let settings = sb.settings(DEFAULT_PROFILE);
    let text = std::fs::read_to_string(settings.join(CHOICES_FILE)).unwrap();
    assert!(text.contains("city_lens"), "{text}");
    assert!(mods::load_choices(&settings).unwrap().enabled.contains("city_lens"));

    // the Mods page now lists it as an enabled package with the capabilities, settings and UI the site accepted
    let list = mods::list(None, &sb.paths.mods_dir, &settings, true);
    let info = list.mods.iter().find(|m| m.manifest.id == "city_lens").expect("the installed mod is listed");
    assert!(info.enabled);
    assert_eq!(info.manifest.capabilities.as_deref(), Some(&["ui".to_owned(), "sim-read".to_owned()][..]));
    assert_eq!(info.manifest.settings.len(), 1);
    assert_eq!(info.manifest.ui_fragments, 1);
}

fn lens_install_uri(w: &registry::WireMod) -> String {
    // The site writes `install_uri`; the launcher rebuilds the same link from the listing's slug and version.
    format!("avenue://install/{}/{}", w.slug, w.latest_version)
}

#[test]
fn a_new_version_replaces_the_older_package_and_stays_enabled() {
    let v1 = citymod("city_lens", "0.1.0", false);
    let sb = Sandbox::new("upgrade");
    let (site, base) = site_with(&v1, &registry::sha256_hex(&v1), &registry::sha256_hex(&v1));
    let entry = resolve(&base, "avenue://install/city-lens/0.1.0").unwrap();
    install(&sb, &site.base, &entry).unwrap();
    let again = install(&sb, &site.base, &entry).unwrap();
    assert!(again.0.replaced.is_empty(), "the same file is overwritten in place, not duplicated");
    assert_eq!(sb.packages(), ["city_lens.citymod"]);
    assert_eq!(mods::load_choices(&sb.settings(DEFAULT_PROFILE)).unwrap().enabled.len(), 1);
}

// ---- 2. tampering and refusals --------------------------------------------------------------------------------

#[test]
fn a_tampered_package_is_rejected_and_nothing_is_installed() {
    let package = citymod("city_lens", "0.1.0", false);
    let tampered = citymod("city_lens", "0.1.0", true);
    let audited = registry::sha256_hex(&package);
    // the listing says `audited`, the server hands out other bytes (and, as a hostile mirror would, their digest)
    let (site, base) = site_with(&tampered, &audited, &registry::sha256_hex(&tampered));
    let sb = Sandbox::new("tamper");
    let entry = resolve(&base, "avenue://install/city-lens/0.1.0").unwrap();
    let err = install(&sb, &site.base, &entry).unwrap_err();
    assert!(err.contains("SHA-256 mismatch"), "{err}");
    assert!(sb.packages().is_empty() && !sb.paths.mods_dir.exists());
    assert!(!sb.settings(DEFAULT_PROFILE).join(CHOICES_FILE).exists());
}

#[test]
fn a_header_that_disagrees_with_the_listing_is_rejected() {
    let package = citymod("city_lens", "0.1.0", false);
    let sha = registry::sha256_hex(&package);
    let (site, base) = site_with(&package, &sha, &"0".repeat(64));
    let sb = Sandbox::new("header");
    let entry = resolve(&base, "avenue://install/city-lens/0.1.0").unwrap();
    let err = install(&sb, &site.base, &entry).unwrap_err();
    assert!(err.contains("SHA-256 mismatch") && err.contains("nothing was installed"), "{err}");
    assert!(sb.packages().is_empty());
    assert!(
        registry::verify_and_install(
            &package,
            "not-a-digest",
            None,
            registry::Listing { id: "city_lens", version: "0.1.0" },
            &sb.paths.mods_dir
        )
        .is_err()
    );
}

#[test]
fn a_link_for_another_version_or_an_unknown_mod_does_not_resolve() {
    let package = citymod("city_lens", "0.1.0", false);
    let (_site, base) = site_with(&package, &registry::sha256_hex(&package), &registry::sha256_hex(&package));
    let stale = resolve(&base, "avenue://install/city-lens/9.9.9").unwrap_err();
    assert!(stale.contains("0.1.0"), "{stale}");
    let unknown = resolve(&base, "avenue://install/no-such-mod/1.0.0").unwrap_err();
    assert_eq!(unknown, "the registry has no mod \"no-such-mod\"");
    assert!(resolve(&base, "avenue://install/city-lens/0.1.0?sha256=00").is_err());
    assert!(resolve(&base, "https://example.com/city-lens/0.1.0").is_err());
}

#[test]
fn a_takedown_blocks_the_download() {
    // after an approved takedown the site answers 410 for the file and lists nothing
    let base = {
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", probe.local_addr().unwrap())
    };
    let routes = vec![
        ("/api/v1/mods".to_owned(), listing(vec![])),
        (
            "/api/v1/mods/sandstone-terrain/versions/1.0.0/download".to_owned(),
            Reply::status(410, "this version was blocked by the Avenue security team and is no longer served"),
        ),
    ];
    let site = serve(routes);
    let _ = base;
    assert!(block_on(registry::fetch_mods(&site.base, Some("sandstone"))).unwrap().is_empty());
    let err = block_on(registry::download(&site.base, "sandstone-terrain", "1.0.0")).unwrap_err();
    assert!(err.contains("410"), "{err}");
    let missing = block_on(registry::download(&site.base, "sandstone-terrain", "2.0.0")).unwrap_err();
    assert!(missing.contains("404"), "{missing}");
    assert!(block_on(registry::download(&site.base, "../etc", "1.0.0")).is_err(), "path segments are checked");
}

#[test]
fn the_vanilla_profile_keeps_mods_off() {
    let package = citymod("city_lens", "0.1.0", false);
    let sha = registry::sha256_hex(&package);
    let (site, base) = site_with(&package, &sha, &sha);
    let mut sb = Sandbox::new("vanilla");
    sb.cfg.active_profile = VANILLA_PROFILE.into();
    let entry = resolve(&base, "avenue://install/city-lens/0.1.0").unwrap();
    let (installed, enabled) = install(&sb, &site.base, &entry).unwrap();
    assert!(!enabled, "the original game stays unmodded");
    assert_eq!(installed.id, "city_lens");
    assert!(!sb.settings(VANILLA_PROFILE).join(CHOICES_FILE).exists());
}

#[test]
fn a_revoked_release_is_refused_before_anything_is_downloaded() {
    let package = citymod("city_lens", "0.1.0", false);
    let sha = registry::sha256_hex(&package);
    let (site, base) = site_with(&package, &sha, &sha);
    let sb = Sandbox::new("revoked");
    // The site's `GET /api/v1/revoked` answer (withdraws city_lens 0.1.0), cached where `refresh` keeps it.
    let list = revocation::parse_list(&serde_json::to_vec(&fixture()["revoked"]).unwrap()).unwrap();
    revocation::save_cached(&sb.paths.engine_settings_dir, &list).unwrap();
    let entry = resolve(&base, "avenue://install/city-lens/0.1.0").unwrap();
    let err = inspect(&sb, &base, &entry).unwrap_err();
    assert_eq!(err, "city_lens 0.1.0 was withdrawn by the registry (malware); nothing was installed");
    assert_eq!(site.hits(DOWNLOAD_PATH), 0, "nothing is downloaded");
    assert!(sb.packages().is_empty());
}

#[test]
fn a_release_withdrawn_while_the_player_reads_its_permissions_is_not_installed() {
    let package = citymod("city_lens", "0.1.0", false);
    let sha = registry::sha256_hex(&package);
    let (site, base) = site_with(&package, &sha, &sha);
    let sb = Sandbox::new("revoked-late");
    let entry = resolve(&base, "avenue://install/city-lens/0.1.0").unwrap();
    let inspected = inspect(&sb, &base, &entry).unwrap();
    assert_eq!(site.hits(DOWNLOAD_PATH), 1);
    // The digest itself is withdrawn meanwhile.
    let withdrawn = revocation::Revoked { sha256: sha.clone(), reason: "malware".into(), ..Default::default() };
    revocation::save_cached(&sb.paths.engine_settings_dir, &[withdrawn]).unwrap();
    let err = install_with(&sb, &entry, &inspected.inspect_token).unwrap_err();
    assert!(err.contains("withdrawn") && err.contains("malware"), "{err}");
    assert!(sb.packages().is_empty());
    assert!(!sb.settings(DEFAULT_PROFILE).join(CHOICES_FILE).exists());
}

#[test]
fn nothing_is_installed_without_the_inspect_token_and_a_token_works_once() {
    let package = citymod("city_lens", "0.1.0", false);
    let sha = registry::sha256_hex(&package);
    let (_site, base) = site_with(&package, &sha, &sha);
    let sb = Sandbox::new("token");
    let entry = resolve(&base, "avenue://install/city-lens/0.1.0").unwrap();
    assert!(install_with(&sb, &entry, "").is_err());
    assert!(install_with(&sb, &entry, &"0".repeat(64)).is_err());
    assert!(sb.packages().is_empty());
    let inspected = inspect(&sb, &base, &entry).unwrap();
    assert_eq!(inspected.manifest.id, "city_lens");
    assert!(sb.packages().is_empty(), "inspecting installs nothing");
    install_with(&sb, &entry, &inspected.inspect_token).unwrap();
    assert_eq!(sb.packages(), ["city_lens.citymod"]);
    let again = install_with(&sb, &entry, &inspected.inspect_token).unwrap_err();
    assert!(again.contains("not inspected"), "{again}");
}

/// What the website's own serializers write (`fixtures/website_contract.py`).
fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/website_contract.json")).unwrap()
}

#[test]
fn the_websites_own_listing_entry_parses_into_what_the_window_shows() {
    let site_entry = fixture()["mod_summary"].clone();
    let w: registry::WireMod = serde_json::from_value(site_entry.clone()).unwrap();
    assert_eq!((w.slug.as_str(), w.id.as_str(), w.latest_version.as_str()), ("city-lens", "city_lens", "0.1.0"));
    assert_eq!((w.sha256.as_str(), w.size_bytes, w.api.as_str()), ("ab".repeat(32).as_str(), 1234, "1.0"));
    assert_eq!(
        (w.kind.as_str(), w.format.as_deref(), w.mod_type.as_deref()),
        ("content", Some("avenue"), Some("interface"))
    );
    assert_eq!(w.download_url, "https://mods.example/api/v1/mods/city-lens/versions/0.1.0/download");
    assert_eq!(w.creator.as_ref().and_then(|c| c.username.as_deref()), Some("alice"));
    assert_eq!(w.conflicts, ["old_roads"]);
    assert_eq!(w.capabilities.as_deref(), Some(&["ui".to_owned()][..]));
    assert_eq!(w.dependencies.len(), 1);
    assert_eq!((w.dependencies[0].id.as_str(), w.dependencies[0].version.as_str()), ("lib", "^1.2"));
    assert_eq!(w.dependencies[0].settings["some_fix"], json!(true));
    assert!(!w.is_verified());
    let shown = RegistryMod::from_wire(w.clone(), None, "https://mods.example");
    assert_eq!(shown.page_url, site_entry["page_url"].as_str().unwrap());
    assert_eq!(shown.creator_profile_url.as_deref(), Some("https://mods.example/u/alice"));
    assert_eq!(shown.dependencies[0].settings["some_fix"], "true");

    // Every field the launcher reads is one the site writes, except the fallbacks kept for older registries; the
    // site's other fields are known and deliberately not read.
    let sent: std::collections::BTreeSet<String> = site_entry.as_object().unwrap().keys().cloned().collect();
    let read: std::collections::BTreeSet<String> =
        serde_json::to_value(&w).unwrap().as_object().unwrap().keys().cloned().collect();
    let older_registries =
        ["author", "creator_display_name", "creator_profile_url", "creator_username", "creator_verified"];
    assert_eq!(read.difference(&sent).cloned().collect::<Vec<_>>(), older_registries);
    let not_read = [
        "compatibility_reason",
        "good_code_quality",
        "install_uri",
        "is_fork",
        "license",
        "lifecycle_status",
        "open_source",
        "page_url",
        "project_id",
        "quality_score",
        "readme_locales",
        "revoked",
        "source_repo_url",
        "upstream_repo_url",
    ];
    assert_eq!(sent.difference(&read).cloned().collect::<Vec<_>>(), not_read);
}

#[test]
fn the_websites_revocation_list_parses() {
    let list = revocation::parse_list(&serde_json::to_vec(&fixture()["revoked"]).unwrap()).unwrap();
    assert_eq!(
        list,
        [revocation::Revoked {
            mod_id: "city_lens".into(),
            version: "0.1.0".into(),
            sha256: "cd".repeat(32),
            reason: "malware".into(),
            withdrawn_at: "2026-12-02T00:00:00Z".into(),
        }]
    );
    assert!(revocation::refuse_if_revoked(&list, "city_lens", "0.1.0", None).is_err());
    assert!(revocation::refuse_if_revoked(&list, "other", "9.9.9", Some(&"CD".repeat(32))).is_err());
    assert!(revocation::refuse_if_revoked(&list, "city_lens", "0.1.1", Some(&"ab".repeat(32))).is_ok());
}

// ---- 3. the website's attribution fields ----------------------------------------------------------------------

#[test]
fn attribution_fields_and_newer_site_fields_do_not_break_the_listing() {
    let base = "http://registry.test";
    let entry: registry::WireMod = serde_json::from_value(indexed_entry(base)).unwrap();
    assert_eq!(entry.slug, "sandstone-terrain");
    assert_eq!(entry.format.as_deref(), Some("classic"));
    // the attribution fields round-trip through the wire type; `project_id`, `license` are ignored, not rejected
    assert_eq!(entry.curation_status.as_deref(), Some("community_indexed"));
    assert_eq!(entry.original_author.as_deref(), Some("Dune Studio"));
    assert_eq!(entry.source_url.as_deref(), Some("https://example.com/dune-studio/sandstone-terrain"));
    let wire_again: registry::WireMod = serde_json::from_str(&serde_json::to_string(&entry).unwrap()).unwrap();
    assert_eq!(wire_again, entry);
    let shown = RegistryMod::from_wire(entry, None, base);
    assert_eq!(shown.format, "classic");
    assert!(!shown.verified && !shown.audited);
    assert_eq!(shown.creator_username.as_deref(), Some("lotsmith"));
    assert_eq!(shown.creator_profile_url.as_deref(), Some("http://registry.test/u/lotsmith"));
    assert_eq!(shown.page_url, "http://registry.test/mods/sandstone-terrain");
    assert!(shown.immutable);
    assert_eq!(shown.curation_status.as_deref(), Some("community_indexed"));
    assert_eq!(shown.original_author.as_deref(), Some("Dune Studio"));
    assert_eq!(shown.source_url.as_deref(), Some("https://example.com/dune-studio/sandstone-terrain"));
    assert_eq!(shown.creator_request_url, "http://registry.test/creator-requests/new?mod=sandstone-terrain");
}

#[test]
fn a_listing_without_attribution_fields_defaults_cleanly() {
    let v = listing_entry("http://r.test", "a", "a", "1.0.0", &"00".repeat(32), 1);
    let w: registry::WireMod = serde_json::from_value(v).unwrap();
    // the site sends empty strings for a creator-published mod; the launcher shows no attribution for them
    assert_eq!(w.original_author.as_deref(), Some(""));
    let m = RegistryMod::from_wire(w, None, "http://r.test");
    assert_eq!(m.curation_status.as_deref(), Some("creator_published"));
    assert!(m.original_author.is_none() && m.source_url.is_none());
    // an older registry without the fields at all
    let bare: registry::WireMod = serde_json::from_value(json!({"slug": "old"})).unwrap();
    assert!(bare.curation_status.is_none() && bare.original_author.is_none() && bare.source_url.is_none());
}

#[test]
fn a_creator_with_a_null_avatar_and_unverified_status_parses() {
    let v = listing_entry("http://r.test", "a", "a", "1.0.0", &"00".repeat(32), 1);
    let w: registry::WireMod = serde_json::from_value(v).unwrap();
    let m = RegistryMod::from_wire(w, Some("0.9.0".into()), "http://r.test");
    assert!(m.update_available && m.installed_version.as_deref() == Some("0.9.0"));
    assert_eq!(m.creator_avatar_url, None);
}

// ---- 4. the engine command line -------------------------------------------------------------------------------

fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn env_of<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
    env.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// Installs a Blitz-style UI theme mod (a folder of the mods folder with `theme.toml`, as the launcher finds them).
/// It `extends` the old `console` name, which the launcher reads as the engine's `default` theme.
fn install_ui_theme(mods_dir: &Path) -> PathBuf {
    let dir = mods_dir.join("avenue-modern");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("theme.toml"),
        "id = \"avenue-modern\"\nname = \"Avenue Modern\"\nkind = \"ui-theme\"\nextends = \"console\"\n",
    )
    .unwrap();
    dir
}

#[test]
fn enhanced_launches_the_modern_ui_and_vanilla_the_classic_one() {
    let sb = Sandbox::new("classic");
    for (profile, theme) in [(DEFAULT_PROFILE, "default"), (VANILLA_PROFILE, "classic"), ("custom", "classic")] {
        let (args, env) = command_line(&sb.cfg, &sb.paths, profile, None).unwrap();
        assert_eq!(flag_value(&args, "--ui-theme"), Some(theme), "{profile}: {args:?}");
        assert_eq!(env_of(&env, "AVENUE_HTML_UI_DIR"), None, "{profile}");
    }
    let (_, env) = command_line(&sb.cfg, &sb.paths, VANILLA_PROFILE, None).unwrap();
    let settings = env_of(&env, "AVENUE_MODS_SETTINGS").unwrap();
    assert!(Path::new(settings).ends_with("Profiles/vanilla/NoMods") || settings.contains("NoMods"), "{settings}");
    assert!(command_line(&sb.cfg, &sb.paths, "no-such-profile", None).is_err());
}

#[test]
fn choosing_the_modern_ui_mod_launches_with_the_default_theme() {
    let mut sb = Sandbox::new("default-theme");
    let dir = install_ui_theme(&sb.paths.mods_dir);
    sb.cfg.profiles.iter_mut().find(|p| p.id == DEFAULT_PROFILE).unwrap().ui_theme = "avenue-modern".into();
    let (args, env) = command_line(&sb.cfg, &sb.paths, DEFAULT_PROFILE, None).unwrap();
    assert_eq!(flag_value(&args, "--ui-theme"), Some("default"), "the mod's base theme: {args:?}");
    assert_eq!(env_of(&env, "AVENUE_HTML_UI_DIR"), Some(dir.display().to_string().as_str()));
    // the built-in theme itself, still reachable by its old `console` name
    sb.cfg.profiles.iter_mut().find(|p| p.id == "custom").unwrap().ui_theme = "console".into();
    let (args, env) = command_line(&sb.cfg, &sb.paths, "custom", None).unwrap();
    assert_eq!(flag_value(&args, "--ui-theme"), Some("default"));
    assert_eq!(env_of(&env, "AVENUE_HTML_UI_DIR"), None);
    // a theme that is not installed falls back to classic instead of launching a missing UI
    sb.cfg.profiles.iter_mut().find(|p| p.id == "custom").unwrap().ui_theme = "removed-theme".into();
    let (args, _) = command_line(&sb.cfg, &sb.paths, "custom", None).unwrap();
    assert_eq!(flag_value(&args, "--ui-theme"), Some("classic"));
    // the original game never gets a HUD theme, even if its profile was edited by hand
    sb.cfg.profiles.iter_mut().find(|p| p.id == VANILLA_PROFILE).unwrap().ui_theme = "avenue-modern".into();
    sb.cfg.normalize();
    let (args, _) = command_line(&sb.cfg, &sb.paths, VANILLA_PROFILE, None).unwrap();
    assert_eq!(flag_value(&args, "--ui-theme"), Some("classic"));
}

#[test]
fn saved_resolution_keeps_the_game_size_and_auto_passes_no_size() {
    let mut sb = Sandbox::new("res");
    sb.cfg.display.resolution = Some(Resolution::Saved);
    let (args, env) = command_line(&sb.cfg, &sb.paths, DEFAULT_PROFILE, None).unwrap();
    assert_eq!(env_of(&env, "AVENUE_CLASSIC_RES"), Some("1"));
    assert!(!args.iter().any(|a| a.starts_with("-r")), "{args:?}");

    sb.cfg.display.resolution = Some(Resolution::Auto);
    let (args, env) = command_line(&sb.cfg, &sb.paths, DEFAULT_PROFILE, None).unwrap();
    assert_eq!(env_of(&env, "AVENUE_CLASSIC_RES"), None);
    assert!(!args.iter().any(|a| a.starts_with("-r")), "{args:?}");

    sb.cfg.display.resolution = Some(Resolution::Custom);
    sb.cfg.display.width = Some(1920);
    sb.cfg.display.height = Some(1080);
    let (args, env) = command_line(&sb.cfg, &sb.paths, DEFAULT_PROFILE, None).unwrap();
    assert!(args.contains(&"-r1920x1080x32".to_owned()), "{args:?}");
    assert_eq!(env_of(&env, "AVENUE_CLASSIC_RES"), None);
}

#[test]
fn the_launch_points_the_engine_at_the_mods_and_the_profile_settings() {
    let sb = Sandbox::new("env");
    let (_, env) = command_line(&sb.cfg, &sb.paths, DEFAULT_PROFILE, None).unwrap();
    assert_eq!(env_of(&env, "AVENUE_MODS"), Some(sb.paths.mods_dir.display().to_string().as_str()));
    assert_eq!(env_of(&env, "AVENUE_MODS_SETTINGS"), Some(sb.paths.engine_settings_dir.display().to_string().as_str()));
    let (_, custom) = command_line(&sb.cfg, &sb.paths, "custom", None).unwrap();
    assert!(
        Path::new(env_of(&custom, "AVENUE_MODS_SETTINGS").unwrap()).ends_with(Path::new("custom").join("ModSettings"))
    );
}

// ---- 5. install links -----------------------------------------------------------------------------------------

#[test]
fn every_slug_shape_the_site_produces_is_a_valid_link() {
    for slug in ["no-fade-vehicles", "community-fixes", "nam", "ui-examples", "monthly-report", "city_lens", "a.b"] {
        let link = parse_install_link(&format!("avenue://install/{slug}/0.1.0")).unwrap();
        assert_eq!(link.slug, slug);
    }
    assert!(parse_install_link("avenue://install/Upper-Case/0.1.0").is_err());
    assert!(parse_install_link("avenue://install/nam/0.1").is_err());
}

#[test]
fn dependencies_with_pinned_config_and_conflicts_reach_the_window() {
    let mut v = listing_entry("http://r.test", "nam", "nam", "1.0.0", &"00".repeat(32), 1);
    // the shape of the site's `dependency_list` (website/app/views/common.py)
    v["dependencies"] = json!([
        {"id": "lib", "version": "^1.2", "settings": {}},
        {"id": "community_fixes", "version": ">=0.1", "settings": {"some_fix": true, "max_vehicles": 200}},
    ]);
    v["conflicts"] = json!(["old_roads"]);
    let w: registry::WireMod = serde_json::from_value(v).unwrap();
    let shown = RegistryMod::from_wire(w, None, "http://r.test");
    assert_eq!(shown.conflicts, ["old_roads"]);
    assert_eq!(shown.dependencies.len(), 2);
    assert!(shown.dependencies[0].settings.is_empty());
    assert_eq!(shown.dependencies[1].id, "community_fixes");
    assert_eq!(shown.dependencies[1].settings["some_fix"], "true");
    assert_eq!(shown.dependencies[1].settings["max_vehicles"], "200");
    // what the window gets (camelCase JSON)
    let json = serde_json::to_value(&shown).unwrap();
    assert_eq!(json["dependencies"][1]["settings"]["some_fix"], "true");
    // a listing from before the fields existed
    let bare: registry::WireMod = serde_json::from_value(json!({"slug": "old"})).unwrap();
    let m = RegistryMod::from_wire(bare, None, "http://r.test");
    assert!(m.dependencies.is_empty() && m.conflicts.is_empty());
}

// ---- 6. live staging round-trip -------------------------------------------------------------------------------

#[test]
#[ignore = "needs a live registry (AVENUE_REGISTRY_URL or https://mods.avenue4.dev)"]
fn live_staging_https_round_trip() {
    let base = std::env::var("AVENUE_REGISTRY_URL").unwrap_or_else(|_| "https://mods.avenue4.dev".into());
    // normalize_base enforces https:// (allowing http:// only in debug builds, matching the release client).
    let base = registry::normalize_base(&base).expect("AVENUE_REGISTRY_URL must be https://");

    // a) Fetch the live mod listing: at least 10 mods, including ui-examples and monthly-report.
    let wire = block_on(registry::fetch_mods(&base, None)).expect("live listing");
    assert!(wire.len() >= 10, "expected >=10 mods, got {}", wire.len());
    assert!(wire.iter().any(|m| m.slug == "ui-examples"), "ui-examples missing from listing");
    assert!(wire.iter().any(|m| m.slug == "monthly-report"), "monthly-report missing from listing");

    // b) Resolve the install link for ui-examples.
    let version = wire.iter().find(|m| m.slug == "ui-examples").unwrap().latest_version.clone();
    let uri = format!("avenue://install/ui-examples/{version}");
    let entry = resolve(&base, &uri).expect("ui-examples must resolve against the live registry");
    assert_eq!(entry.slug, "ui-examples");

    // c) Download & install ui-examples into a temporary sandbox, verifying SHA-256.
    let sb = Sandbox::new("staging");
    let (bytes, header) =
        block_on(registry::download(&base, &entry.slug, &entry.version)).expect("download ui-examples");

    // The X-Avenue-SHA256 header, when present, must equal the listing's digest.
    if let Some(h) = &header {
        assert_eq!(h.to_ascii_lowercase(), entry.sha256, "X-Avenue-SHA256 header must match the listing digest");
    }

    let listing_ref = registry::Listing { id: &entry.id, version: &entry.version };
    let (_, installed) =
        registry::verify_and_install(&bytes, &entry.sha256, header.as_deref(), listing_ref, &sb.paths.mods_dir)
            .expect("SHA-256 verified, package installed");
    assert_eq!(installed.sha256, entry.sha256, "installed digest matches the listing");
    assert!(sb.paths.mods_dir.join(format!("{}.citymod", installed.id)).exists(), ".citymod is on disk");

    // Enable it in the active profile's choices.toml.
    let settings = sb.paths.settings_dir(sb.cfg.active());
    let mut choices = mods::load_choices(&settings).expect("load choices");
    choices.enabled.insert(installed.id.clone());
    mods::save_choices(&settings, &choices).expect("save choices");
    assert!(
        mods::load_choices(&settings).expect("reload choices").enabled.contains(&installed.id),
        "ui-examples is enabled in choices.toml"
    );

    // d) Build the avenue launch command and check the expected flags and env vars.
    let (args, env) = command_line(&sb.cfg, &sb.paths, DEFAULT_PROFILE, None).expect("command_line builds");
    assert_eq!(
        env_of(&env, "AVENUE_MODS"),
        Some(sb.paths.mods_dir.display().to_string().as_str()),
        "AVENUE_MODS points at the sandbox Mods dir"
    );
    assert_eq!(
        env_of(&env, "AVENUE_MODS_SETTINGS"),
        Some(sb.paths.engine_settings_dir.display().to_string().as_str()),
        "AVENUE_MODS_SETTINGS points at the profile settings dir"
    );
    assert_eq!(flag_value(&args, "--ui-theme"), Some("classic"), "default profile uses the classic theme");
}
