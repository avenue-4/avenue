//! Live end-to-end drill of the signed engine update, on the launcher's real code paths and, when asked, the real
//! engine binary.
//!
//! Each test builds a sandbox in the temporary folder that mirrors a player's machine (`<data>/dev.avenue4.launcher/Engine/` with
//! versioned engines and `Engine/current`, plus the launcher's `launcher.toml`), publishes signed engine releases
//! from a local `127.0.0.1` HTTP host (a format-1 manifest and a zip, signed by an ephemeral ed25519 release key over
//! `updates::signed_message`), and drives the launcher through what a player sees: the startup check and its dialog,
//! "Don't show again", "Update now" in Settings, the first start of the new engine and its proof, and the automatic
//! rollback of an engine that fails its first start.
//!
//! The engine that is published and started:
//! - `AVENUE_DRILL_ENGINE_BIN` set: that file, the real `avenue` (`avenue.exe`), shipped as `avenue[.exe]` the way a
//!   release ships it. A start is the launcher's own command line for the Vanilla profile (`launch::command_line`)
//!   plus an automated quit (`AVENUE_BACKGROUND=1`, `AVENUE_MUTE=1`, `AVENUE_SECONDS`), with the engine's mods,
//!   settings and documents folders in the sandbox. The broken release is the same program started with
//!   `--giant-city` in the profile's extra arguments: the engine's argument parser refuses the command line and exits
//!   with an error before any window opens. `AVENUE_DRILL_SC4_DATA` names the SimCity 4 game data (else the
//!   launcher's own detection) and `AVENUE_DRILL_BOOT_SECONDS` the automated quit (default 10).
//! - Unset: a stub engine, a copy of this test program that exits with the code written in a file its release
//!   carries (0 for a good release, 42 for a broken one), so a plain `cargo test` runs the whole drill anywhere.
//!
//! `launch::binary_candidates` reads the data folder from the OS. A child run of this program, with `HOME` (and the
//! other profile variables) pointing into the sandbox, checks it, so nothing of the player's own folders is used. On
//! Windows the data folder is a known folder that environment variables may not move: the child then reports that
//! it skipped, without reading anything, and the drill relies on `updates::current_binary`, the function that
//! candidate comes from.
//!
//! Every step prints a `[DRILL]` line (run with `-- --nocapture` to see them).

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use avenue_launcher_lib::auto_update::{self, CheckInputs, CheckState, StartupUpdateSummary};
use avenue_launcher_lib::config::{self, LauncherConfig, Paths, Updates, WindowMode};
use avenue_launcher_lib::launch;
use avenue_launcher_lib::mods;
use avenue_launcher_lib::registry;
use avenue_launcher_lib::updates::{
    self, EngineExitVerdict, EngineManifest, EngineOffer, EnginePlatform, EngineRun, EngineStatus, ReleaseGate,
    Rollback,
};
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

/// The real engine to publish and start (`avenue` / `avenue.exe`).
const ENGINE_BIN_ENV: &str = "AVENUE_DRILL_ENGINE_BIN";
/// The SimCity 4 game data the real engine starts with.
const GAME_DATA_ENV: &str = "AVENUE_DRILL_SC4_DATA";
/// Seconds before the real engine's automated quit.
const BOOT_SECONDS_ENV: &str = "AVENUE_DRILL_BOOT_SECONDS";
const DEFAULT_BOOT_SECONDS: u64 = 10;

/// Set on a child run of this program: what the child is.
const ROLE_ENV: &str = "AVENUE_DRILL_ROLE";
const ROLE_STUB_ENGINE: &str = "stub-engine";
const ROLE_CANDIDATES_PROBE: &str = "candidates-probe";
/// The engine root and the binary the candidates probe expects.
const PROBE_ROOT_ENV: &str = "AVENUE_DRILL_PROBE_ENGINE_ROOT";
const PROBE_BINARY_ENV: &str = "AVENUE_DRILL_PROBE_BINARY";
/// The test a child run of this program runs; it checks [`ROLE_ENV`] before anything else.
const CHILD_ENTRY: &str = "live_signed_engine_update_install_and_launch_drill";
/// The file next to a stub engine that names its release and the code it exits with.
const STUB_RELEASE_FILE: &str = "drill-release.txt";
/// The exit code of a broken stub release.
const STUB_CRASH_CODE: i32 = 42;
/// The longest a child run of this program may take.
const CHILD_TIMEOUT: Duration = Duration::from_secs(120);
/// Output lines of a child shown in the drill log (the last ones).
const TAIL_LINES: usize = 30;

const MANIFEST_PATH: &str = "/engine/manifest.json";
const ARCHIVE_PATH: &str = "/engine/avenue.zip";
const NOTES_020: &str = "Avenue 0.2.0: faster traffic routing, smoother region view, signed release drill.";
const NOTES_030: &str = "Avenue 0.3.0: a release that cannot start (crash drill).";

/// One engine start at a time: two real engines booting together would share the GPU and the audio device.
static ENGINE_LOCK: Mutex<()> = Mutex::new(());

macro_rules! drill {
    ($tag:expr, $($arg:tt)*) => {
        println!("[DRILL] [{}] {}", $tag, format_args!($($arg)*))
    };
}

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tauri::async_runtime::block_on(f)
}

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The engine program's name in a release (`updates.rs` and `launch::binary_candidates` look for it first).
fn engine_file_name() -> &'static str {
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

fn boot_seconds() -> u64 {
    std::env::var(BOOT_SECONDS_ENV).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(DEFAULT_BOOT_SECONDS)
}

/// The arguments that make a child run of this program run [`CHILD_ENTRY`] alone.
fn child_args() -> [&'static str; 5] {
    [CHILD_ENTRY, "--exact", "--nocapture", "--test-threads=1", "-q"]
}

// ---- child runs of this program -------------------------------------------------------------------------------

/// A child run of this program: the stub engine (which exits the process) or the candidates probe. `false` for the
/// drill itself.
fn child_role() -> bool {
    match std::env::var(ROLE_ENV).as_deref() {
        Ok(ROLE_STUB_ENGINE) => stub_engine_main(),
        Ok(ROLE_CANDIDATES_PROBE) => {
            candidates_probe();
            true
        }
        _ => false,
    }
}

/// The stub engine: names the release found next to it and exits with the code that release carries.
fn stub_engine_main() -> ! {
    let exe = std::env::current_exe().expect("the stub engine's path");
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let text = exe.parent().and_then(|d| std::fs::read_to_string(d.join(STUB_RELEASE_FILE)).ok()).unwrap_or_default();
    let field = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).map(|v| v.trim().to_owned());
    let version = field("version=").unwrap_or_else(|| "(no release file)".into());
    let code = field("exit=").and_then(|c| c.parse::<i32>().ok()).unwrap_or(3);
    println!("[DRILL-STUB] Avenue {version} stub engine started from {}", exe.display());
    if code == 0 {
        println!("[DRILL-STUB] boot complete, quitting cleanly");
    } else {
        eprintln!("[DRILL-STUB] fatal: Avenue {version} cannot start (exit {code})");
    }
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    std::process::exit(code)
}

/// Runs in a child whose profile folders point into the sandbox: the launcher's engine candidates must start with
/// the engine the update installed.
fn candidates_probe() {
    let root = PathBuf::from(std::env::var_os(PROBE_ROOT_ENV).expect("the probe's engine root"));
    let want = PathBuf::from(std::env::var_os(PROBE_BINARY_ENV).expect("the probe's expected binary"));
    let resolved = updates::engine_root();
    if resolved.as_deref() != Some(root.as_path()) {
        assert!(cfg!(windows), "the data folder did not follow HOME: {resolved:?}, expected {}", root.display());
        println!("[DRILL-PROBE] SKIP: the data folder stays {resolved:?} (a Windows known folder); nothing was read");
        return;
    }
    let cfg = LauncherConfig::default();
    let repo = launch::repo_root();
    let candidates = launch::binary_candidates(&cfg, repo.as_deref());
    for (i, (path, source)) in candidates.iter().enumerate() {
        println!("[DRILL-PROBE] candidate {i}: {source:<13} {}", path.display());
    }
    assert_eq!(candidates.first(), Some(&(want.clone(), "updated")), "the updated engine comes first");
    assert_eq!(launch::find_binary(&cfg, repo.as_deref()), Some((want.clone(), "updated")), "and is the one started");
    println!("[DRILL-PROBE] OK: launch::binary_candidates starts {}", want.display());
}

// ---- processes ------------------------------------------------------------------------------------------------

/// One finished run of a program.
struct Run {
    code: Option<i32>,
    signal: Option<i32>,
    ran_for: Duration,
    stdout: String,
    stderr: String,
    timed_out: bool,
}

impl Run {
    fn clean_exit(&self) -> bool {
        !self.timed_out && self.code == Some(0)
    }
}

#[cfg(unix)]
fn exit_signal(status: &ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    status.signal()
}

#[cfg(not(unix))]
fn exit_signal(_: &ExitStatus) -> Option<i32> {
    None
}

fn drain<R: Read + Send + 'static>(mut r: R) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = r.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    })
}

/// Starts `cmd` with its output captured and waits for it; past `timeout` it is killed.
fn run_process(mut cmd: Command, timeout: Duration) -> Run {
    let program = cmd.get_program().to_owned();
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let started = Instant::now();
    let mut child = cmd.spawn().unwrap_or_else(|e| panic!("cannot start {}: {e}", Path::new(&program).display()));
    let out = drain(child.stdout.take().expect("piped stdout"));
    let err = drain(child.stderr.take().expect("piped stderr"));
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child.try_wait().expect("the child's status") {
            break status;
        }
        if started.elapsed() > timeout {
            timed_out = true;
            let _ = child.kill();
            break child.wait().expect("the killed child's status");
        }
        thread::sleep(Duration::from_millis(20));
    };
    let ran_for = started.elapsed();
    Run {
        code: status.code(),
        signal: exit_signal(&status),
        ran_for,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
        timed_out,
    }
}

fn print_run(tag: &str, what: &str, run: &Run) {
    drill!(
        tag,
        "{what}: exit code {:?}, signal {:?}, ran {:.2}s{}",
        run.code,
        run.signal,
        run.ran_for.as_secs_f64(),
        if run.timed_out { " (TIMED OUT, killed)" } else { "" }
    );
    for (name, text) in [("stdout", &run.stdout), ("stderr", &run.stderr)] {
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        let skip = lines.len().saturating_sub(TAIL_LINES);
        if skip > 0 {
            drill!(tag, "  {name}: ({skip} earlier lines not shown)");
        }
        for line in &lines[skip..] {
            drill!(tag, "  {name}> {line}");
        }
    }
}

// ---- the sandbox ----------------------------------------------------------------------------------------------

/// A player's machine in the temporary folder.
struct Sandbox {
    root: PathBuf,
    /// The profile folder a child run gets as `HOME` (`USERPROFILE` on Windows).
    home: PathBuf,
    /// What `dirs::data_dir()` is for that profile.
    data_dir: PathBuf,
    /// `<data>/dev.avenue4.launcher/Engine`.
    engine_root: PathBuf,
    /// The launcher's `launcher.toml`.
    config_file: PathBuf,
    /// The engine's mods, settings and documents folders.
    engine_user: PathBuf,
}

impl Sandbox {
    fn new(tag: &str) -> Sandbox {
        let root = std::env::temp_dir().join(format!("avenue-live-drill-{tag}-{}", uuid::Uuid::new_v4().simple()));
        let home = root.join("home");
        let data_dir = if cfg!(target_os = "macos") {
            home.join("Library").join("Application Support")
        } else if cfg!(windows) {
            home.join("AppData").join("Roaming")
        } else {
            home.join(".local").join("share")
        };
        let sb = Sandbox {
            engine_root: data_dir.join(config::APP_FOLDER).join(updates::ENGINE_FOLDER),
            config_file: root.join("config").join("launcher.toml"),
            engine_user: root.join("engine-user"),
            data_dir,
            home,
            root,
        };
        for dir in [&sb.engine_root, &sb.engine_user] {
            std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        }
        drill!(tag, "sandbox {}", sb.root.display());
        drill!(tag, "engine root {}", sb.engine_root.display());
        sb
    }

    /// The profile variables of a child run whose data folder is the sandbox's.
    fn profile_env(&self) -> Vec<(&'static str, PathBuf)> {
        vec![
            ("HOME", self.home.clone()),
            ("XDG_DATA_HOME", self.data_dir.clone()),
            ("XDG_CONFIG_HOME", self.home.join(".config")),
            ("USERPROFILE", self.home.clone()),
            ("APPDATA", self.data_dir.clone()),
            ("LOCALAPPDATA", self.home.join("AppData").join("Local")),
        ]
    }

    /// The launcher's command line for the Vanilla profile with the engine's folders in the sandbox, plus the
    /// automated quit. `extra_args` is the profile's "extra arguments" setting.
    fn launch_line(&self, extra_args: &str) -> (Vec<String>, Vec<(String, String)>) {
        let mut cfg = LauncherConfig::default();
        cfg.display.window_mode = WindowMode::Windowed;
        cfg.display.mute = true;
        cfg.display.skip_intro = true;
        cfg.extra_args = extra_args.to_owned();
        cfg.game_data_dir = std::env::var(GAME_DATA_ENV).ok().filter(|s| !s.trim().is_empty());
        let paths = Paths {
            mods_dir: self.engine_user.join("Mods"),
            engine_settings_dir: self.engine_user.join("ModSettings"),
            profiles_dir: self.engine_user.join("LauncherProfiles"),
        };
        let (args, mut env) =
            launch::command_line(&cfg, &paths, config::VANILLA_PROFILE, None).expect("the launcher's command line");
        env.push(("AVENUE_BACKGROUND".into(), "1".into()));
        env.push(("AVENUE_SECONDS".into(), boot_seconds().to_string()));
        env.push(("AVENUE_DOCUMENTS".into(), self.engine_user.join("Documents").display().to_string()));
        (args, env)
    }

    fn prefs(&self) -> Updates {
        LauncherConfig::load_from(&self.config_file).updates
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        // Windows may hold an exited program's image for a moment: retry before giving up.
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.root).is_ok() || !self.root.exists() {
                return;
            }
            thread::sleep(Duration::from_millis(250));
        }
        println!("[DRILL] could not remove the sandbox {}", self.root.display());
    }
}

/// `update_prefs` of the launcher: changes the update preferences, then normalizes and saves `launcher.toml`.
fn save_prefs(sb: &Sandbox, f: impl FnOnce(&mut Updates)) -> Updates {
    let mut next = LauncherConfig::load_from(&sb.config_file);
    f(&mut next.updates);
    next.normalize();
    next.save_to(&sb.config_file).expect("save launcher.toml");
    next.updates
}

/// The update dialog's "Don't show again" on close: `skip_update_version("engine", version)`.
fn skip_engine_version(sb: &Sandbox, version: &str) -> Updates {
    let version = semver::Version::parse(version.trim()).expect("a version").to_string();
    save_prefs(sb, move |u| u.skipped_engine_version = Some(version))
}

fn state_file(root: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(root.join(name)).ok().map(|s| s.trim().to_owned())
}

/// `Engine/current`, `Engine/previous` and `Engine/unverified` (`None`: no such file).
fn assert_engine_files(tag: &str, root: &Path, current: &str, previous: Option<&str>, unverified: Option<&str>) {
    let got = (
        state_file(root, updates::CURRENT_FILE),
        state_file(root, updates::PREVIOUS_FILE),
        state_file(root, updates::UNVERIFIED_FILE),
    );
    let show = |v: &Option<String>| v.clone().unwrap_or_else(|| "(none)".into());
    drill!(
        tag,
        "Engine/current = {}, Engine/previous = {}, Engine/unverified = {}",
        show(&got.0),
        show(&got.1),
        show(&got.2)
    );
    let want = (Some(current.to_owned()), previous.map(str::to_owned), unverified.map(str::to_owned));
    assert_eq!(got, want, "the engine state files");
}

/// No staging or trash folder is left next to the versions.
fn assert_no_leftovers(root: &Path) {
    let leftovers: Vec<String> = std::fs::read_dir(root)
        .expect("the engine root")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".staging-") || n.starts_with(".trash-"))
        .collect();
    assert_eq!(leftovers, Vec::<String>::new(), "leftovers in {}", root.display());
}

// ---- releases and the update host -----------------------------------------------------------------------------

/// What one engine release carries: its files, at the root of the archive, the engine program first.
struct Release {
    version: String,
    files: Vec<(String, Vec<u8>)>,
}

impl Release {
    fn program(&self) -> &[u8] {
        &self.files[0].1
    }

    fn zip(&self) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored)
                .unix_permissions(0o755);
            for (name, bytes) in &self.files {
                zip.start_file(name.as_str(), opts).expect("a zip entry");
                zip.write_all(bytes).expect("the zip entry's bytes");
            }
            zip.finish().expect("the zip's directory");
        }
        buf.into_inner()
    }

    /// Lays the release out as `Engine/<version>/` and makes it the active version: what an earlier update left
    /// once its first start was proven.
    fn preinstall(&self, root: &Path) {
        let dir = root.join(&self.version);
        std::fs::create_dir_all(&dir).expect("the version folder");
        for (name, bytes) in &self.files {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
            }
        }
        config::write_atomic(&root.join(updates::CURRENT_FILE), &format!("{}\n", self.version)).expect("current");
    }
}

/// The engine the drill publishes and starts.
enum Engine {
    /// The real `avenue` from [`ENGINE_BIN_ENV`].
    Real(PathBuf),
    /// This test program, acting as an engine (see [`stub_engine_main`]).
    Stub(PathBuf),
}

impl Engine {
    fn from_env(tag: &str) -> Engine {
        let engine = match std::env::var_os(ENGINE_BIN_ENV).filter(|v| !v.is_empty()) {
            Some(bin) => {
                let bin = PathBuf::from(bin);
                assert!(bin.is_file(), "{ENGINE_BIN_ENV}={} is not a file", bin.display());
                Engine::Real(std::fs::canonicalize(&bin).unwrap_or(bin))
            }
            None => Engine::Stub(std::env::current_exe().expect("this test program")),
        };
        match &engine {
            Engine::Real(bin) => drill!(tag, "engine: REAL {} ({ENGINE_BIN_ENV})", bin.display()),
            Engine::Stub(bin) => {
                drill!(tag, "engine: STUB (copy of {}); set {ENGINE_BIN_ENV} for the real one", bin.display())
            }
        }
        drill!(
            tag,
            "target {}, launcher {}, boot grace {}s",
            updates::target(),
            updates::LAUNCHER_VERSION,
            updates::BOOT_GRACE.as_secs()
        );
        engine
    }

    /// A release of this engine. A stub release carries whether it starts; the real engine's broken release is the
    /// same program, started with arguments it refuses ([`start_engine`]).
    fn release(&self, version: &str, starts: bool) -> Release {
        let (Engine::Real(bin) | Engine::Stub(bin)) = self;
        let program = std::fs::read(bin).unwrap_or_else(|e| panic!("{}: {e}", bin.display()));
        let mut files = vec![(engine_file_name().to_owned(), program)];
        if let Engine::Stub(_) = self {
            let code = if starts { 0 } else { STUB_CRASH_CODE };
            files.push((STUB_RELEASE_FILE.to_owned(), format!("version={version}\nexit={code}\n").into_bytes()));
        }
        Release { version: version.to_owned(), files }
    }

    /// A run of `bin` that ended cleanly was really that program at that version.
    fn assert_ran(&self, run: &Run, version: &str, bin: &Path) {
        match self {
            Engine::Stub(_) => {
                let bin = std::fs::canonicalize(bin).unwrap_or_else(|_| bin.to_path_buf());
                let line = format!("Avenue {version} stub engine started from {}", bin.display());
                assert!(run.stdout.contains(&line), "the installed copy did not run: {}", run.stdout);
            }
            Engine::Real(_) => {
                let seconds = boot_seconds();
                assert!(
                    run.ran_for >= Duration::from_secs(seconds),
                    "the engine quit after {:.2}s, before its automated quit at {seconds}s",
                    run.ran_for.as_secs_f64()
                );
            }
        }
    }
}

struct Route {
    path: String,
    content_type: &'static str,
    body: Arc<Vec<u8>>,
}

type Hits = Arc<Mutex<BTreeMap<String, usize>>>;

/// A plain HTTP host on an ephemeral `127.0.0.1` port that lives until the test program ends.
struct Host {
    base: String,
    hits: Hits,
}

impl Host {
    /// Serves what `routes` returns for the host's base URL.
    fn start(routes: impl FnOnce(&str) -> Vec<Route>) -> Host {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        let base = format!("http://{}", listener.local_addr().expect("the local address"));
        let routes = Arc::new(routes(&base));
        let hits: Hits = Arc::default();
        let counter = Arc::clone(&hits);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (routes, counter) = (Arc::clone(&routes), Arc::clone(&counter));
                thread::spawn(move || answer(stream, &routes, &counter));
            }
        });
        Host { base, hits }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// How many requests reached `path`.
    fn hits(&self, path: &str) -> usize {
        self.hits.lock().unwrap_or_else(PoisonError::into_inner).get(path).copied().unwrap_or(0)
    }
}

fn answer(mut stream: TcpStream, routes: &[Route], hits: &Mutex<BTreeMap<String, usize>>) {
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
    *hits.lock().unwrap_or_else(PoisonError::into_inner).entry(path.clone()).or_default() += 1;
    let (status, content_type, body): (&str, &str, &[u8]) = match routes.iter().find(|r| r.path == path) {
        Some(r) => ("200 OK", r.content_type, r.body.as_slice()),
        None => ("404 Not Found", "text/plain", &b"not found"[..]),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

/// A release on the update host.
struct Published {
    host: Host,
    sha256: String,
    size: u64,
}

/// Zips `release`, signs `updates::signed_message` for this machine with `sk`, and serves the format-1 manifest
/// and the archive.
fn publish(tag: &str, sk: &SigningKey, pk: &str, release: &Release, notes: &str) -> Published {
    let zip = release.zip();
    let sha = sha256(&zip);
    assert_eq!(sha, registry::sha256_hex(&zip), "the launcher computes the same SHA-256");
    let target = updates::target();
    let message = updates::signed_message(&release.version, &target, &sha);
    let signature = hex::encode(sk.sign(message.as_bytes()).to_bytes());
    updates::verify_signature(pk, &message, &signature).expect("the release key verifies its own signature");
    let size = zip.len() as u64;
    let version = release.version.clone();
    let notes = notes.to_owned();
    let archive = Arc::new(zip);
    let host = Host::start(|base| {
        let platform = EnginePlatform {
            url: format!("{base}{ARCHIVE_PATH}"),
            sha256: sha.clone(),
            size,
            signature: signature.clone(),
        };
        let manifest = EngineManifest {
            format: updates::MANIFEST_FORMAT,
            version,
            notes,
            pub_date: Some("2026-12-08T00:00:00Z".into()),
            platforms: [(target.clone(), platform)].into(),
            gate: ReleaseGate::default(),
        };
        let json = serde_json::to_vec_pretty(&manifest).expect("the manifest's JSON");
        vec![
            Route { path: MANIFEST_PATH.into(), content_type: "application/json", body: Arc::new(json) },
            Route { path: ARCHIVE_PATH.into(), content_type: "application/zip", body: archive },
        ]
    });
    drill!(tag, "published Avenue {} for {target} at {}", release.version, host.url(MANIFEST_PATH));
    drill!(tag, "  archive {size} bytes, sha256 {sha}");
    drill!(tag, "  ed25519 signature {}... by release key {}...", &signature[..32], &pk[..16]);
    Published { host, sha256: sha, size }
}

// ---- the launcher's update flows ------------------------------------------------------------------------------

/// The startup check (`check_all_updates`) with the saved preferences, against the drill's update host.
fn startup_check(sb: &Sandbox, published: &Published, pk: &str) -> (StartupUpdateSummary, CheckState) {
    let inputs = CheckInputs {
        prefs: sb.prefs(),
        registry_base: None,
        engine_source: Some((published.host.url(MANIFEST_PATH), pk.to_owned())),
        engine_root: Some(sb.engine_root.clone()),
        current_engine: updates::current_version(&sb.engine_root),
        mods_dir: sb.engine_user.join("Mods"),
        settings_dirs: Vec::new(),
        revocation_dir: None,
        repo: None,
        game_running: false,
        launcher_version: updates::LAUNCHER_VERSION.to_owned(),
        engine_missing: false,
        defer_engine_install: false,
    };
    block_on(auto_update::check_all(&inputs, &avenue_launcher_lib::launch::UpdateLock::default()))
}

/// Settings > Updates "Check for updates" (`check_engine_update`): asks by hand, so a skipped version is offered
/// too. The offer is what "Update now" installs.
fn settings_check(sb: &Sandbox, published: &Published, pk: &str) -> Option<EngineOffer> {
    let manifest = block_on(updates::fetch_manifest(&published.host.url(MANIFEST_PATH))).expect("the manifest");
    let current = updates::current_version(&sb.engine_root);
    updates::pick(&manifest, &updates::target(), current.as_deref(), pk).expect("a signed manifest")
}

/// The pending-updates pill of the launcher window (`App.tsx`): the engine and launcher offers and the mod updates
/// that wait for the player, as the last startup check found them.
fn pending_pill(s: &StartupUpdateSummary) -> usize {
    usize::from(s.engine_offer.is_some())
        + usize::from(s.launcher_offer.is_some())
        + s.mod_plan.needs_confirmation.len()
}

/// The launcher's side of `updates::on_updated_engine_exit` on the sandbox: the skip is saved to the sandbox's
/// `launcher.toml` the way `update_prefs` saves it, the announcement goes to the drill log.
struct SandboxHost<'a>(&'a Sandbox);

impl updates::UpdatedEngineHost for SandboxHost<'_> {
    fn remember_skipped_engine(&self, version: &str) -> Result<(), String> {
        let version = version.to_owned();
        save_prefs(self.0, move |u| u.skipped_engine_version = Some(version));
        Ok(())
    }

    fn announce_rollback(&self, rb: &Rollback, skip_error: Option<&str>) {
        drill!("rollback", "announced: {} failed to start, back to {} (skip error: {skip_error:?})", rb.from, rb.to);
    }
}

/// What the launcher does when a run of an engine an update installed ends: the real
/// `updates::on_updated_engine_exit`, on the sandbox's engine folder and `launcher.toml`.
fn after_engine_exit(sb: &Sandbox, run: &Run) -> EngineExitVerdict {
    let run = EngineRun {
        ran_for: run.ran_for,
        exit_code: run.code,
        signal: run.signal,
        panicked: run.stderr.contains("panicked at"),
        stopped_by_user: false,
    };
    updates::on_updated_engine_exit(&sb.engine_root, &run, &SandboxHost(sb))
}

/// Checks the launcher would start `want`: `updates::current_binary` on the sandbox root, then
/// `launch::binary_candidates` and `launch::find_binary` in a child whose data folder is the sandbox's.
fn assert_launcher_starts(tag: &str, sb: &Sandbox, want: &Path) {
    assert_eq!(updates::current_binary(&sb.engine_root).as_deref(), Some(want), "updates::current_binary");
    let mut cmd = Command::new(std::env::current_exe().expect("this test program"));
    cmd.args(child_args())
        .env(ROLE_ENV, ROLE_CANDIDATES_PROBE)
        .env(PROBE_ROOT_ENV, &sb.engine_root)
        .env(PROBE_BINARY_ENV, want)
        .envs(sb.profile_env());
    let run = run_process(cmd, CHILD_TIMEOUT);
    for line in run.stdout.lines().filter(|l| l.starts_with("[DRILL-PROBE]")) {
        drill!(tag, "{line}");
    }
    assert!(run.clean_exit(), "the candidates probe failed:\n{}\n{}", run.stdout, run.stderr);
    let ok = run.stdout.contains("[DRILL-PROBE] OK");
    let skipped = cfg!(windows) && run.stdout.contains("[DRILL-PROBE] SKIP");
    assert!(ok || skipped, "the candidates probe did not run:\n{}", run.stdout);
}

/// Starts `bin` the way the launcher starts the engine (from its own folder) and waits for it to exit. With
/// `refused_args`, the real engine gets `--giant-city` in the profile's extra arguments, a command line its argument
/// parser refuses; a stub's exit comes from its release.
fn start_engine(tag: &str, engine: &Engine, sb: &Sandbox, bin: &Path, refused_args: bool) -> Run {
    let mut cmd = Command::new(bin);
    if let Some(dir) = bin.parent() {
        cmd.current_dir(dir);
    }
    let timeout = match engine {
        Engine::Stub(_) => {
            cmd.args(child_args()).env(ROLE_ENV, ROLE_STUB_ENGINE);
            CHILD_TIMEOUT
        }
        Engine::Real(_) => {
            let (args, env) = sb.launch_line(if refused_args { "--giant-city" } else { "" });
            let line = launch::format_command(&bin.display().to_string(), &args, &env, cfg!(windows));
            drill!(tag, "$ {line}");
            cmd.args(&args).envs(env);
            Duration::from_secs(boot_seconds() + 240)
        }
    };
    let _one_at_a_time = ENGINE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    drill!(tag, "starting {}", bin.display());
    run_process(cmd, timeout)
}

// ---- the drills -----------------------------------------------------------------------------------------------

/// A player on 0.1.0 is offered a signed 0.2.0 at start, closes the dialog with "Don't show again", later installs
/// it from Settings, and its first start proves it.
#[test]
fn live_signed_engine_update_install_and_launch_drill() {
    if child_role() {
        return;
    }
    const T: &str = "install";
    let engine = Engine::from_env(T);
    let sb = Sandbox::new(T);
    let root = sb.engine_root.clone();
    let (sk, pk) = release_key();

    // The machine before the update: 0.1.0 active (an older install, never started by the drill) and automatic
    // engine updates turned off in Settings (on by default), so the launcher asks before an engine update.
    let old = Release {
        version: "0.1.0".into(),
        files: vec![(engine_file_name().into(), b"Avenue 0.1.0: kept for a rollback, never started".to_vec())],
    };
    old.preinstall(&root);
    let mut asks = LauncherConfig::default();
    asks.updates.auto_update_engine = false;
    asks.save_to(&sb.config_file).expect("launcher.toml");
    assert!(!sb.prefs().auto_update_engine, "the player's choice: ask before an engine update");
    assert_engine_files(T, &root, "0.1.0", None, None);

    let release = engine.release("0.2.0", true);
    let published = publish(T, &sk, &pk, &release, NOTES_020);

    // ---- Phase 1: the startup check finds 0.2.0 and opens the dialog ----
    drill!(T, "PHASE 1: update notification and \"Don't show again\"");
    let (s, held) = startup_check(&sb, &published, &pk);
    assert_eq!(s.failures, []);
    let info = s.engine_offer.clone().expect("the startup check offers 0.2.0");
    drill!(T, "startup check: offer {} ({} bytes), notes {:?}", info.version, info.size, info.notes);
    drill!(T, "  dialog opens = {}, pending pill = {}", s.should_show_modal, pending_pill(&s));
    assert_eq!((info.version.as_str(), info.notes.as_str(), info.size), ("0.2.0", NOTES_020, published.size));
    assert!(s.should_show_modal, "the update dialog opens");
    assert!(!s.engine_needs_confirm && s.engine_breaking_reasons.is_empty() && s.engine_blocked.is_none());
    assert_eq!(s.auto_applied_engine, None, "asking installs nothing");
    assert_eq!(pending_pill(&s), 1);
    assert_eq!(held.engine_offer.map(|o| o.sha256), Some(published.sha256.clone()), "held for \"Update now\"");
    assert_eq!(published.host.hits(ARCHIVE_PATH), 0, "nothing downloaded yet");

    // Closing the dialog (Escape, a click outside) without "Don't show again" saves nothing: it opens again.
    let saved = std::fs::read(&sb.config_file).expect("launcher.toml");
    let (again, _) = startup_check(&sb, &published, &pk);
    assert!(again.should_show_modal && pending_pill(&again) == 1, "a plain close does not silence the dialog");
    assert_eq!(std::fs::read(&sb.config_file).expect("launcher.toml"), saved, "a plain close saves nothing");
    drill!(T, "plain close: nothing saved, the next check opens the dialog again");

    // "Don't show again", then close: the dialog skips the version it shows.
    let prefs = skip_engine_version(&sb, &info.version);
    assert_eq!(prefs.skipped_engine_version.as_deref(), Some("0.2.0"));
    assert_eq!(sb.prefs().skipped_engine_version.as_deref(), Some("0.2.0"), "saved in launcher.toml");
    let (quiet, quiet_held) = startup_check(&sb, &published, &pk);
    assert_eq!(quiet.failures, []);
    drill!(T, "\"Don't show again\": skipped_engine_version = 0.2.0 saved in {}", sb.config_file.display());
    drill!(
        T,
        "  next startup check: dialog opens = {}, pending pill = {}",
        quiet.should_show_modal,
        pending_pill(&quiet)
    );
    assert!(!quiet.should_show_modal, "the dialog stays closed");
    assert_eq!(quiet.engine_offer, None);
    // Not shown at start, but still held, so the Settings card's Install works after the startup check ran.
    assert_eq!(quiet_held.engine_offer.map(|o| o.version).as_deref(), Some("0.2.0"));
    assert_eq!(pending_pill(&quiet), 0, "the pill counts the startup check's offers only");
    // Settings > Updates still offers it.
    let offer = settings_check(&sb, &published, &pk).expect("Settings > Updates still offers the skipped 0.2.0");
    assert_eq!((offer.version.as_str(), offer.notes.as_str()), ("0.2.0", NOTES_020));
    assert_eq!(offer.sha256, published.sha256);
    assert!(updates::engine_gate(&offer.gate, updates::LAUNCHER_VERSION, mods::SERVED_API).silent_ok());
    drill!(T, "Settings > Updates: 0.2.0 still offered (signature verified), notes {:?}", offer.notes);
    assert_engine_files(T, &root, "0.1.0", None, None);
    assert_eq!(published.host.hits(ARCHIVE_PATH), 0, "nothing downloaded yet");

    // ---- Phase 2: "Update now" in Settings ----
    drill!(T, "PHASE 2: signed download, verification and atomic install");
    let done = block_on(auto_update::install_engine_offer(
        &root,
        &offer,
        &pk,
        sb.prefs().keep_two_engines,
        &avenue_launcher_lib::launch::UpdateLock::default(),
    ))
    .expect("the signed 0.2.0 installs");
    drill!(T, "installed {} (removed {:?})", done.version, done.removed);
    assert_eq!(done.version, "0.2.0");
    assert_eq!(done.removed, Vec::<String>::new(), "0.1.0 stays as the rollback target");
    assert_eq!(published.host.hits(ARCHIVE_PATH), 1, "downloaded once");
    assert_engine_files(T, &root, "0.2.0", Some("0.1.0"), Some("0.2.0"));
    assert_eq!(
        updates::engine_status(&root),
        EngineStatus {
            current_version: Some("0.2.0".into()),
            previous_version: Some("0.1.0".into()),
            can_rollback: true,
            unverified: true,
        }
    );
    let bin = root.join("0.2.0").join(engine_file_name());
    let installed = std::fs::read(&bin).expect("the installed engine");
    assert_eq!(sha256(&installed), sha256(release.program()), "the installed program is the published one");
    drill!(T, "installed program {} ({} bytes, sha256 {})", bin.display(), installed.len(), sha256(&installed));
    drop(installed);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&bin).expect("the installed engine").permissions().mode();
        assert_eq!(mode & 0o111, 0o111, "the installed engine is executable (mode {mode:o})");
    }
    assert_no_leftovers(&root);
    assert_launcher_starts(T, &sb, &bin);

    // ---- Phase 3: the first start of the installed engine ----
    drill!(T, "PHASE 3: first start of the installed engine and its proof");
    let run = start_engine(T, &engine, &sb, &bin, false);
    print_run(T, "first start of 0.2.0", &run);
    assert!(run.clean_exit(), "the installed 0.2.0 must exit with 0");
    engine.assert_ran(&run, "0.2.0", &bin);
    assert_eq!(after_engine_exit(&sb, &run), EngineExitVerdict::Proven, "a clean start proves the version");
    assert_engine_files(T, &root, "0.2.0", Some("0.1.0"), None);
    assert_eq!(
        updates::engine_status(&root),
        EngineStatus {
            current_version: Some("0.2.0".into()),
            previous_version: Some("0.1.0".into()),
            can_rollback: true,
            unverified: false,
        }
    );
    let (after, _) = startup_check(&sb, &published, &pk);
    assert_eq!(after.failures, []);
    assert_eq!(after.engine_offer, None, "up to date");
    assert!(!after.should_show_modal);
    assert_eq!(after.current_engine_version.as_deref(), Some("0.2.0"));
    drill!(T, "next startup check: up to date on 0.2.0, no dialog");
    drill!(T, "PASS: 0.2.0 offered, skipped, installed from Settings, started cleanly and proven");
}

/// A player on a proven 0.2.0 with automatic engine updates gets a signed 0.3.0 that cannot start: its failed
/// first start rolls back to 0.2.0, the next startup check does not install 0.3.0 again, and 0.2.0 still starts.
#[test]
fn live_signed_engine_crash_rollback_drill() {
    if child_role() {
        return;
    }
    const T: &str = "rollback";
    let engine = Engine::from_env(T);
    let sb = Sandbox::new(T);
    let root = sb.engine_root.clone();
    let (sk, pk) = release_key();

    // A proven 0.2.0 (no `Engine/unverified`) and automatic engine updates on.
    let good = engine.release("0.2.0", true);
    good.preinstall(&root);
    LauncherConfig::default().save_to(&sb.config_file).expect("launcher.toml");
    let prefs = save_prefs(&sb, |u| u.auto_update_engine = true);
    assert!(prefs.auto_update_engine);
    assert_engine_files(T, &root, "0.2.0", None, None);
    assert_eq!(
        updates::engine_status(&root),
        EngineStatus { current_version: Some("0.2.0".into()), ..EngineStatus::default() }
    );
    let bin2 = root.join("0.2.0").join(engine_file_name());

    let broken = engine.release("0.3.0", false);
    let published = publish(T, &sk, &pk, &broken, NOTES_030);

    // ---- The startup check installs 0.3.0 on its own ----
    drill!(T, "PHASE 1: automatic install of the signed 0.3.0");
    let (s, _) = startup_check(&sb, &published, &pk);
    drill!(T, "startup check: auto-applied {:?}, dialog opens = {}", s.auto_applied_engine, s.should_show_modal);
    assert_eq!(s.failures, []);
    assert_eq!(s.auto_applied_engine.as_deref(), Some("0.3.0"));
    assert_eq!(s.engine_offer, None);
    assert!(!s.should_show_modal);
    assert!(s.can_rollback_engine);
    assert_eq!(s.previous_engine_version.as_deref(), Some("0.2.0"));
    assert_eq!(published.host.hits(ARCHIVE_PATH), 1, "downloaded once");
    assert_engine_files(T, &root, "0.3.0", Some("0.2.0"), Some("0.3.0"));
    let bin3 = root.join("0.3.0").join(engine_file_name());
    let installed = std::fs::read(&bin3).expect("the installed engine");
    assert_eq!(sha256(&installed), sha256(broken.program()), "the installed program is the published one");
    drop(installed);
    assert_no_leftovers(&root);
    assert_launcher_starts(T, &sb, &bin3);

    // ---- Its first start fails within the boot grace ----
    drill!(T, "PHASE 2: failed first start and automatic rollback");
    let run = start_engine(T, &engine, &sb, &bin3, true);
    print_run(T, "first start of 0.3.0", &run);
    assert!(!run.timed_out, "the broken engine must fail fast");
    assert!(run.code != Some(0) || run.signal.is_some(), "the broken 0.3.0 must not exit cleanly");
    if let Engine::Stub(_) = engine {
        assert_eq!(run.code, Some(STUB_CRASH_CODE));
    }
    assert!(run.ran_for < updates::BOOT_GRACE, "failed within the boot grace ({:.2}s)", run.ran_for.as_secs_f64());
    assert!(updates::is_boot_failure(run.ran_for, run.code, run.signal, false, false));
    // The same exit is a failed start up to the last millisecond of the grace, and not at the grace itself.
    let just_before = updates::BOOT_GRACE - Duration::from_millis(1);
    assert!(updates::is_boot_failure(just_before, run.code, run.signal, false, false));
    assert!(!updates::is_boot_failure(updates::BOOT_GRACE, run.code, run.signal, false, false));
    let rollback = Rollback { from: "0.3.0".into(), to: "0.2.0".into() };
    assert_eq!(after_engine_exit(&sb, &run), EngineExitVerdict::RolledBack(rollback));
    drill!(T, "rolled back 0.3.0 -> 0.2.0; skipped_engine_version = {:?}", sb.prefs().skipped_engine_version);
    assert_engine_files(T, &root, "0.2.0", None, None);
    assert_eq!(
        updates::engine_status(&root),
        EngineStatus { current_version: Some("0.2.0".into()), ..EngineStatus::default() }
    );
    assert_eq!(sb.prefs().skipped_engine_version.as_deref(), Some("0.3.0"));
    assert!(root.join("0.3.0").is_dir(), "the version left stays on disk until the next prune");
    assert_launcher_starts(T, &sb, &bin2);

    // ---- No crash loop: the next startup check leaves 0.3.0 alone ----
    let (next, _) = startup_check(&sb, &published, &pk);
    drill!(
        T,
        "next startup check: auto-applied {:?}, dialog opens = {}",
        next.auto_applied_engine,
        next.should_show_modal
    );
    assert_eq!(next.failures, []);
    assert_eq!(next.auto_applied_engine, None, "the failed 0.3.0 is not installed again");
    assert_eq!(next.engine_offer, None);
    assert!(!next.should_show_modal);
    assert_eq!(published.host.hits(ARCHIVE_PATH), 1, "not downloaded again");
    assert_engine_files(T, &root, "0.2.0", None, None);

    // ---- The rolled-back 0.2.0 still starts ----
    drill!(T, "PHASE 3: the rolled-back 0.2.0 starts again");
    let run = start_engine(T, &engine, &sb, &bin2, false);
    print_run(T, "start of the rolled-back 0.2.0", &run);
    assert!(run.clean_exit(), "the rolled-back 0.2.0 must exit with 0");
    engine.assert_ran(&run, "0.2.0", &bin2);
    assert_eq!(after_engine_exit(&sb, &run), EngineExitVerdict::AlreadyProven);
    assert_engine_files(T, &root, "0.2.0", None, None);
    drill!(T, "PASS: 0.3.0 auto-installed, failed its first start, rolled back to 0.2.0, which still starts");
}
