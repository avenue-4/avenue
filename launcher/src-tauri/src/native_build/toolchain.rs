//! Finding (or installing) the Rust toolchain and the system linker a native build needs.
//!
//! Sources are tried in this order:
//! 1. the managed toolchain the launcher installed itself, under `<data>/Toolchain/{rustup,cargo}`, pinned to
//!    [`PINNED_RUST`];
//! 2. the player's own rustup (`~/.cargo/bin`), with its default toolchain;
//! 3. a `cargo` on `PATH`.
//!
//! A source is used only if its `rustc -vV` parses and its release is at least [`MIN_RUST`]. The toolchain is then
//! resolved to the concrete binaries in its sysroot, so the build never goes through a rustup proxy and no
//! `rust-toolchain.toml` in a mod's source can switch compilers.
//!
//! The linker is the operating system's: MSVC Build Tools on Windows, the Xcode command line tools on macOS, `cc`
//! elsewhere. The launcher reports a missing linker but never installs one.

use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde::Serialize;

use super::job::{CancelToken, kill_tree, spawn_tree};

/// The release the managed install brings.
pub const PINNED_RUST: &str = "1.99.1";
/// The oldest release that can build a native mod (edition 2024).
pub const MIN_RUST: &str = "1.85.0";
/// The managed toolchain's folder under the launcher data directory.
pub const MANAGED_DIR: &str = "Toolchain";

/// Where the toolchain comes from (`ToolchainSource` in the frontend).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolchainSource {
    Managed,
    Rustup,
    Path,
}

/// The system linker rustc needs (`LinkerStatus` in the frontend).
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum LinkerStatus {
    Ready,
    /// Windows without the MSVC Build Tools; `vswhere` tells whether any Visual Studio installer is present.
    MissingMsvc {
        vswhere: bool,
    },
    MissingXcodeClt,
    MissingCc,
}

/// A usable Rust toolchain.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Toolchain {
    /// The `cargo` binary builds run.
    pub cargo: PathBuf,
    /// The `rustc` binary cargo is told to use.
    pub rustc: PathBuf,
    /// The directory holding both, put first on the build's `PATH`.
    pub bin_dir: PathBuf,
    /// `release:` of `rustc -vV` (`1.99.1`).
    pub release: String,
    /// `host:` of `rustc -vV`, the target triple builds are made for.
    pub host: String,
    /// The first line of `rustc -vV`, recorded with each build.
    pub version_line: String,
    pub source: ToolchainSource,
    pub linker: LinkerStatus,
    /// The rustup home of a rustup-managed toolchain.
    pub rustup_home: Option<PathBuf>,
    /// The rustup toolchain name, which overrides any `rust-toolchain.toml` if a proxy is reached.
    pub rustup_toolchain: Option<String>,
}

impl Toolchain {
    /// Whether a build can run: the compiler is there and so is the linker.
    pub fn ready(&self) -> bool {
        self.linker == LinkerStatus::Ready
    }
}

/// Why no toolchain can be used.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ToolchainProblem {
    /// No source has a `cargo`.
    NotFound,
    /// The best toolchain found is older than [`MIN_RUST`].
    TooOld { release: String },
    /// A toolchain is there but does not answer `rustc -vV`.
    Broken(String),
    /// The managed install failed.
    Install(String),
    /// The managed install was cancelled.
    Cancelled,
}

impl fmt::Display for ToolchainProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => write!(f, "no Rust compiler was found"),
            Self::TooOld { release } => write!(f, "Rust {release} is older than the {MIN_RUST} native mods need"),
            Self::Broken(why) => write!(f, "the Rust compiler does not work: {why}"),
            Self::Install(why) => write!(f, "Rust could not be installed: {why}"),
            Self::Cancelled => write!(f, "the Rust install was cancelled"),
        }
    }
}

impl std::error::Error for ToolchainProblem {}

/// `native_toolchain_status` (`ToolchainStatus` in the frontend).
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ToolchainStatus {
    pub source: Option<ToolchainSource>,
    pub release: Option<String>,
    pub host: String,
    pub linker: LinkerStatus,
    pub pinned: String,
    pub min: String,
}

impl ToolchainStatus {
    /// The status of a detection; without a toolchain, the host and linker are the launcher's own.
    pub fn of(found: &Result<Toolchain, ToolchainProblem>, probe: &dyn Probe) -> Self {
        let (source, release, host, linker) = match found {
            Ok(tc) => (Some(tc.source), Some(tc.release.clone()), tc.host.clone(), tc.linker.clone()),
            Err(_) => (None, None, launcher_host().to_owned(), probe.linker(launcher_host())),
        };
        Self { source, release, host, linker, pinned: PINNED_RUST.into(), min: MIN_RUST.into() }
    }
}

/// The `avenue://toolchain` event: one line of the managed install.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ToolchainProgress {
    pub line: String,
    pub done: bool,
}

/// What detection asks of the system; tests answer with fakes.
pub trait Probe {
    /// Runs `program args` with `env` added to the inherited environment.
    fn run(&self, program: &Path, args: &[&str], env: &[(OsString, OsString)]) -> io::Result<Output>;
    /// The player's home directory.
    fn home_dir(&self) -> Option<PathBuf>;
    /// `name` (with the platform's executable suffix) in a `PATH` directory.
    fn find_on_path(&self, name: &str) -> Option<PathBuf>;
    /// The system linker for builds targeting `host`.
    fn linker(&self, host: &str) -> LinkerStatus;
}

/// The real system. `home` and `path` replace the environment's when set.
#[derive(Clone, Debug, Default)]
pub struct SystemProbe {
    pub home: Option<PathBuf>,
    pub path: Option<OsString>,
}

impl Probe for SystemProbe {
    fn run(&self, program: &Path, args: &[&str], env: &[(OsString, OsString)]) -> io::Result<Output> {
        let mut cmd = Command::new(program);
        cmd.args(args).stdin(Stdio::null());
        for (key, value) in env {
            cmd.env(key, value);
        }
        no_window(&mut cmd);
        cmd.output()
    }

    fn home_dir(&self) -> Option<PathBuf> {
        self.home.clone().or_else(dirs::home_dir)
    }

    fn find_on_path(&self, name: &str) -> Option<PathBuf> {
        let path = self.path.clone().or_else(|| std::env::var_os("PATH"))?;
        let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        std::env::split_paths(&path).map(|dir| dir.join(&file)).find(|p| p.is_file())
    }

    fn linker(&self, host: &str) -> LinkerStatus {
        system_linker(self, host)
    }
}

#[cfg(target_os = "macos")]
fn system_linker(probe: &SystemProbe, _host: &str) -> LinkerStatus {
    let ok = |program: &str, args: &[&str]| {
        probe.run(Path::new(program), args, &[]).is_ok_and(|o| o.status.success() && !o.stdout.is_empty())
    };
    if ok("/usr/bin/xcode-select", &["-p"]) && ok("/usr/bin/xcrun", &["--find", "cc"]) {
        LinkerStatus::Ready
    } else {
        LinkerStatus::MissingXcodeClt
    }
}

#[cfg(windows)]
fn system_linker(_probe: &SystemProbe, host: &str) -> LinkerStatus {
    // The same discovery rustc uses (vswhere, the Visual Studio setup API, the registry): `link.exe` does not have to
    // be on PATH for rustc to link.
    if find_msvc_tools::find_tool(host, "link.exe").is_some() {
        return LinkerStatus::Ready;
    }
    let program_files = std::env::var_os("ProgramFiles(x86)").unwrap_or_else(|| r"C:\Program Files (x86)".into());
    let vswhere = PathBuf::from(program_files).join(r"Microsoft Visual Studio\Installer\vswhere.exe");
    LinkerStatus::MissingMsvc { vswhere: vswhere.is_file() }
}

#[cfg(all(not(target_os = "macos"), not(windows)))]
fn system_linker(probe: &SystemProbe, _host: &str) -> LinkerStatus {
    if probe.find_on_path("cc").is_some() { LinkerStatus::Ready } else { LinkerStatus::MissingCc }
}

/// Keeps a console window from flashing up on Windows.
fn no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// The target triple the launcher itself was built for: the fallback host when no toolchain is found.
pub const fn launcher_host() -> &'static str {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "aarch64-apple-darwin"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "x86_64-apple-darwin"
    } else if cfg!(all(windows, target_arch = "aarch64")) {
        "aarch64-pc-windows-msvc"
    } else if cfg!(windows) {
        "x86_64-pc-windows-msvc"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "aarch64-unknown-linux-gnu"
    } else {
        "x86_64-unknown-linux-gnu"
    }
}

/// What `rustc -vV` says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RustcInfo {
    pub version_line: String,
    pub release: String,
    pub host: String,
}

/// Parses `rustc -vV`; `None` without a `rustc ` first line, a `release:` or a `host:`.
pub fn parse_rustc_version(text: &str) -> Option<RustcInfo> {
    let mut lines = text.lines();
    let version_line = lines.next()?.trim();
    if !version_line.starts_with("rustc ") {
        return None;
    }
    let (mut release, mut host) = (None, None);
    for line in lines {
        if let Some(v) = line.strip_prefix("release:") {
            release = Some(v.trim().to_owned());
        } else if let Some(v) = line.strip_prefix("host:") {
            host = Some(v.trim().to_owned());
        }
    }
    let (release, host) = (release.filter(|r| !r.is_empty())?, host.filter(|h| !h.is_empty())?);
    Some(RustcInfo { version_line: version_line.to_owned(), release, host })
}

/// Whether `release` (`1.99.1`, `1.100.0-nightly`) is at least [`MIN_RUST`]. A pre-release counts as its release.
pub fn release_supported(release: &str) -> bool {
    let core = release.split(['-', '+']).next().unwrap_or(release);
    match (semver::Version::parse(core), semver::Version::parse(MIN_RUST)) {
        (Ok(found), Ok(min)) => found >= min,
        _ => false,
    }
}

fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// The managed toolchain's rustup and cargo homes.
pub fn managed_homes(data_dir: &Path) -> (PathBuf, PathBuf) {
    let root = data_dir.join(MANAGED_DIR);
    (root.join("rustup"), root.join("cargo"))
}

fn managed_env(data_dir: &Path) -> Vec<(OsString, OsString)> {
    let (rustup_home, cargo_home) = managed_homes(data_dir);
    vec![
        ("RUSTUP_HOME".into(), rustup_home.into_os_string()),
        ("CARGO_HOME".into(), cargo_home.into_os_string()),
        ("RUSTUP_TOOLCHAIN".into(), PINNED_RUST.into()),
    ]
}

/// One place a `cargo` may be.
struct Candidate {
    source: ToolchainSource,
    cargo: PathBuf,
    env: Vec<(OsString, OsString)>,
    rustup_home: Option<PathBuf>,
    rustup_toolchain: Option<String>,
}

/// Finds the best usable toolchain. A source that is present but broken or too old is skipped for the next one;
/// if none works, the first source's problem is reported.
pub fn detect(data_dir: &Path, probe: &dyn Probe) -> Result<Toolchain, ToolchainProblem> {
    let mut candidates = Vec::new();
    let (managed_rustup, managed_cargo) = managed_homes(data_dir);
    candidates.push(Candidate {
        source: ToolchainSource::Managed,
        cargo: managed_cargo.join("bin").join(exe("cargo")),
        env: managed_env(data_dir),
        rustup_home: Some(managed_rustup),
        rustup_toolchain: Some(PINNED_RUST.into()),
    });
    if let Some(home) = probe.home_dir() {
        candidates.push(Candidate {
            source: ToolchainSource::Rustup,
            cargo: home.join(".cargo").join("bin").join(exe("cargo")),
            env: Vec::new(),
            rustup_home: Some(home.join(".rustup")),
            rustup_toolchain: None,
        });
    }
    if let Some(cargo) = probe.find_on_path("cargo") {
        candidates.push(Candidate {
            source: ToolchainSource::Path,
            cargo,
            env: Vec::new(),
            rustup_home: None,
            rustup_toolchain: None,
        });
    }
    let mut first_problem = None;
    for candidate in candidates {
        if !candidate.cargo.is_file() {
            continue;
        }
        match resolve(candidate, probe) {
            Ok(tc) => return Ok(tc),
            Err(problem) => {
                first_problem.get_or_insert(problem);
            }
        }
    }
    Err(first_problem.unwrap_or(ToolchainProblem::NotFound))
}

/// Detects only the managed toolchain.
pub fn detect_managed(data_dir: &Path, probe: &dyn Probe) -> Result<Toolchain, ToolchainProblem> {
    let (rustup_home, cargo_home) = managed_homes(data_dir);
    let cargo = cargo_home.join("bin").join(exe("cargo"));
    if !cargo.is_file() {
        return Err(ToolchainProblem::NotFound);
    }
    resolve(
        Candidate {
            source: ToolchainSource::Managed,
            cargo,
            env: managed_env(data_dir),
            rustup_home: Some(rustup_home),
            rustup_toolchain: Some(PINNED_RUST.into()),
        },
        probe,
    )
}

fn resolve(c: Candidate, probe: &dyn Probe) -> Result<Toolchain, ToolchainProblem> {
    let proxy_dir = c.cargo.parent().map(Path::to_path_buf).unwrap_or_default();
    let rustc = proxy_dir.join(exe("rustc"));
    let out = probe.run(&rustc, &["-vV"], &c.env).map_err(|e| ToolchainProblem::Broken(e.to_string()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let info = out
        .status
        .success()
        .then(|| parse_rustc_version(&text))
        .flatten()
        .ok_or_else(|| ToolchainProblem::Broken(format!("{} -vV: {}", rustc.display(), text.trim())))?;
    if !release_supported(&info.release) {
        return Err(ToolchainProblem::TooOld { release: info.release });
    }

    // The concrete binaries behind the rustup proxies, when the sysroot has them.
    let mut tc = Toolchain {
        cargo: c.cargo.clone(),
        rustc: rustc.clone(),
        bin_dir: proxy_dir,
        release: info.release,
        host: info.host,
        version_line: info.version_line,
        source: c.source,
        linker: LinkerStatus::Ready,
        rustup_home: c.rustup_home,
        rustup_toolchain: c.rustup_toolchain,
    };
    if let Ok(out) = probe.run(&rustc, &["--print", "sysroot"], &c.env)
        && out.status.success()
    {
        let sysroot = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        let bin = sysroot.join("bin");
        if bin.join(exe("cargo")).is_file() && bin.join(exe("rustc")).is_file() {
            tc.cargo = bin.join(exe("cargo"));
            tc.rustc = bin.join(exe("rustc"));
            tc.bin_dir = bin;
            if tc.rustup_toolchain.is_none()
                && let Some(home) = &tc.rustup_home
                && sysroot.parent() == Some(home.join("toolchains").as_path())
            {
                tc.rustup_toolchain = sysroot.file_name().map(|n| n.to_string_lossy().into_owned());
            }
        }
    }
    if tc.rustup_toolchain.is_none() {
        tc.rustup_home = None;
    }
    tc.linker = probe.linker(&tc.host);
    Ok(tc)
}

/// Where rustup publishes `rustup-init` for `triple`.
pub fn rustup_init_url(triple: &str) -> String {
    let file = if triple.contains("windows") { "rustup-init.exe" } else { "rustup-init" };
    format!("https://static.rust-lang.org/rustup/dist/{triple}/{file}")
}

/// Checks a downloaded `rustup-init` against its published SHA-256 before it is run.
pub fn check_installer(installer: &Path, expected_sha256: &str) -> Result<(), ToolchainProblem> {
    let found =
        super::verify::file_sha256(installer, 64 << 20).map_err(|e| ToolchainProblem::Install(e.to_string()))?;
    if found != expected_sha256.trim().to_ascii_lowercase() {
        return Err(ToolchainProblem::Install(format!("rustup-init has SHA-256 {found}, expected {expected_sha256}")));
    }
    Ok(())
}

/// Runs the downloaded (and checked) `installer` to put Rust [`PINNED_RUST`] under `<data>/Toolchain`, streaming
/// its output to `on`, then detects the result. This is the only step that ever downloads anything, and only after
/// the player asked for it.
pub fn install_managed(
    data_dir: &Path,
    installer: &Path,
    probe: &dyn Probe,
    on: &mut dyn FnMut(ToolchainProgress),
    cancel: &CancelToken,
) -> Result<Toolchain, ToolchainProblem> {
    let install = |e: io::Error| ToolchainProblem::Install(e.to_string());
    let (rustup_home, cargo_home) = managed_homes(data_dir);
    fs::create_dir_all(&rustup_home).map_err(install)?;
    fs::create_dir_all(&cargo_home).map_err(install)?;

    let mut cmd = Command::new(installer);
    cmd.args(["-y", "--no-modify-path", "--profile", "minimal", "--default-toolchain", PINNED_RUST])
        .env("RUSTUP_HOME", &rustup_home)
        .env("CARGO_HOME", &cargo_home)
        .env("RUSTUP_INIT_SKIP_PATH_CHECK", "yes")
        .env_remove("RUSTUP_TOOLCHAIN")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (mut child, tree) = spawn_tree(&mut cmd).map_err(install)?;

    let (tx, rx) = mpsc::channel::<String>();
    for stream in [
        child.stdout.take().map(|s| Box::new(s) as Box<dyn io::Read + Send>),
        child.stderr.take().map(|s| Box::new(s) as _),
    ]
    .into_iter()
    .flatten()
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    drop(tx);

    let status = loop {
        if cancel.is_cancelled() {
            kill_tree(&tree, &mut child);
            return Err(ToolchainProblem::Cancelled);
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => on(ToolchainProgress { line, done: false }),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break child.wait().map_err(install)?,
        }
    };
    // Nothing the installer started may outlive it.
    kill_tree(&tree, &mut child);
    if !status.success() {
        return Err(ToolchainProblem::Install(format!("rustup-init exited with {status}")));
    }
    let tc = detect_managed(data_dir, probe)?;
    on(ToolchainProgress { line: tc.version_line.clone(), done: true });
    Ok(tc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::process::ExitStatus;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("avenue-nb-tc-{name}-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"").unwrap();
    }

    #[cfg(unix)]
    fn status(code: i32) -> ExitStatus {
        use std::os::unix::process::ExitStatusExt;
        ExitStatus::from_raw(code << 8)
    }

    #[cfg(windows)]
    fn status(code: i32) -> ExitStatus {
        use std::os::windows::process::ExitStatusExt;
        ExitStatus::from_raw(code as u32)
    }

    fn vv(release: &str, host: &str) -> String {
        format!("rustc {release} (58cf8f9c3 2026-10-13)\nbinary: rustc\nhost: {host}\nrelease: {release}\n")
    }

    /// Answers `rustc` runs by program path; everything else is absent.
    #[derive(Default)]
    struct FakeProbe {
        answers: HashMap<(PathBuf, String), (i32, String)>,
        home: Option<PathBuf>,
        on_path: Option<PathBuf>,
        linker: Option<LinkerStatus>,
        envs: std::cell::RefCell<Vec<(PathBuf, Vec<(OsString, OsString)>)>>,
    }

    impl FakeProbe {
        fn answer(&mut self, program: &Path, args: &str, code: i32, out: &str) {
            self.answers.insert((program.to_path_buf(), args.into()), (code, out.into()));
        }
    }

    impl Probe for FakeProbe {
        fn run(&self, program: &Path, args: &[&str], env: &[(OsString, OsString)]) -> io::Result<Output> {
            self.envs.borrow_mut().push((program.to_path_buf(), env.to_vec()));
            let (code, out) = self
                .answers
                .get(&(program.to_path_buf(), args.join(" ")))
                .cloned()
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such program"))?;
            Ok(Output { status: status(code), stdout: out.into_bytes(), stderr: Vec::new() })
        }
        fn home_dir(&self) -> Option<PathBuf> {
            self.home.clone()
        }
        fn find_on_path(&self, name: &str) -> Option<PathBuf> {
            (name == "cargo").then(|| self.on_path.clone()).flatten()
        }
        fn linker(&self, _host: &str) -> LinkerStatus {
            self.linker.clone().unwrap_or(LinkerStatus::Ready)
        }
    }

    #[test]
    fn rustc_version_is_parsed() {
        let info = parse_rustc_version(&vv("1.99.1", "aarch64-apple-darwin")).unwrap();
        assert_eq!(info.release, "1.99.1");
        assert_eq!(info.host, "aarch64-apple-darwin");
        assert_eq!(info.version_line, "rustc 1.99.1 (58cf8f9c3 2026-10-13)");
        let windows = "rustc 1.100.0-nightly (abc 2026-11-20)\r\nbinary: rustc\r\nhost: x86_64-pc-windows-msvc\r\n\
                       release: 1.100.0-nightly\r\nLLVM version: 23.1.1\r\n";
        let info = parse_rustc_version(windows).unwrap();
        assert_eq!((info.release.as_str(), info.host.as_str()), ("1.100.0-nightly", "x86_64-pc-windows-msvc"));
        assert_eq!(parse_rustc_version("cargo 1.99.1\nhost: x\nrelease: 1\n"), None);
        assert_eq!(parse_rustc_version("rustc 1.99.1\nhost: x\n"), None);
        assert_eq!(parse_rustc_version("rustc 1.99.1\nrelease: 1.99.1\nhost:\n"), None);
        assert_eq!(parse_rustc_version(""), None);
    }

    #[test]
    fn the_minimum_release_is_enforced() {
        assert!(release_supported("1.85.0"));
        assert!(release_supported(PINNED_RUST));
        assert!(release_supported("1.100.0-nightly"));
        assert!(release_supported("2.0.0"));
        assert!(!release_supported("1.84.1"));
        assert!(release_supported("1.85.0-beta.3"));
        assert!(!release_supported("1.84.9-nightly"));
        assert!(!release_supported("garbage"));
    }

    #[test]
    fn detect_prefers_the_managed_toolchain() {
        let data = scratch("managed");
        let home = scratch("managed-home");
        let managed = data.join(MANAGED_DIR).join("cargo").join("bin");
        let user = home.join(".cargo").join("bin");
        touch(&managed.join(exe("cargo")));
        touch(&user.join(exe("cargo")));
        let mut probe = FakeProbe { home: Some(home.clone()), ..FakeProbe::default() };
        probe.answer(&managed.join(exe("rustc")), "-vV", 0, &vv(PINNED_RUST, "aarch64-apple-darwin"));
        probe.answer(&user.join(exe("rustc")), "-vV", 0, &vv("1.98.0", "aarch64-apple-darwin"));
        let tc = detect(&data, &probe).unwrap();
        assert_eq!(tc.source, ToolchainSource::Managed);
        assert_eq!(tc.release, PINNED_RUST);
        assert_eq!(tc.cargo, managed.join(exe("cargo")));
        assert_eq!(tc.rustup_toolchain.as_deref(), Some(PINNED_RUST));
        assert_eq!(tc.rustup_home, Some(data.join(MANAGED_DIR).join("rustup")));
        // The managed rustc ran with its own homes and pinned toolchain.
        let envs = probe.envs.borrow();
        let (_, env) = envs.iter().find(|(p, _)| p.starts_with(&managed)).unwrap();
        assert!(env.contains(&("RUSTUP_TOOLCHAIN".into(), PINNED_RUST.into())));
        assert!(env.contains(&("CARGO_HOME".into(), data.join(MANAGED_DIR).join("cargo").into_os_string())));
    }

    #[test]
    fn detect_falls_back_to_rustup_then_path_and_skips_old_toolchains() {
        let data = scratch("fallback");
        let home = scratch("fallback-home");
        let user = home.join(".cargo").join("bin");
        let path_bin = scratch("fallback-path");
        touch(&user.join(exe("cargo")));
        touch(&path_bin.join(exe("cargo")));
        let mut probe =
            FakeProbe { home: Some(home.clone()), on_path: Some(path_bin.join(exe("cargo"))), ..FakeProbe::default() };
        probe.answer(&user.join(exe("rustc")), "-vV", 0, &vv("1.98.0", "x86_64-unknown-linux-gnu"));
        probe.answer(&path_bin.join(exe("rustc")), "-vV", 0, &vv("1.90.0", "x86_64-unknown-linux-gnu"));
        let tc = detect(&data, &probe).unwrap();
        assert_eq!((tc.source, tc.release.as_str()), (ToolchainSource::Rustup, "1.98.0"));
        assert_eq!(tc.host, "x86_64-unknown-linux-gnu");

        // An old rustup default is skipped for the PATH cargo.
        probe.answer(&user.join(exe("rustc")), "-vV", 0, &vv("1.80.0", "x86_64-unknown-linux-gnu"));
        let tc = detect(&data, &probe).unwrap();
        assert_eq!((tc.source, tc.release.as_str()), (ToolchainSource::Path, "1.90.0"));
        assert_eq!(tc.rustup_home, None);

        // Nothing usable: the first problem is reported.
        probe.answer(&path_bin.join(exe("rustc")), "-vV", 1, "");
        assert_eq!(detect(&data, &probe), Err(ToolchainProblem::TooOld { release: "1.80.0".into() }));
    }

    #[test]
    fn detect_resolves_the_rustup_proxies_to_the_sysroot_binaries() {
        let data = scratch("sysroot");
        let home = scratch("sysroot-home");
        let user = home.join(".cargo").join("bin");
        touch(&user.join(exe("cargo")));
        let sysroot = home.join(".rustup").join("toolchains").join("1.99.1-aarch64-apple-darwin");
        touch(&sysroot.join("bin").join(exe("cargo")));
        touch(&sysroot.join("bin").join(exe("rustc")));
        let mut probe = FakeProbe { home: Some(home.clone()), ..FakeProbe::default() };
        probe.answer(&user.join(exe("rustc")), "-vV", 0, &vv("1.99.1", "aarch64-apple-darwin"));
        probe.answer(&user.join(exe("rustc")), "--print sysroot", 0, &format!("{}\n", sysroot.display()));
        let tc = detect(&data, &probe).unwrap();
        assert_eq!(tc.cargo, sysroot.join("bin").join(exe("cargo")));
        assert_eq!(tc.rustc, sysroot.join("bin").join(exe("rustc")));
        assert_eq!(tc.bin_dir, sysroot.join("bin"));
        assert_eq!(tc.rustup_toolchain.as_deref(), Some("1.99.1-aarch64-apple-darwin"));
        assert_eq!(tc.rustup_home, Some(home.join(".rustup")));
    }

    #[test]
    fn detect_reports_a_missing_linker_without_failing() {
        let data = scratch("linker");
        let path_bin = scratch("linker-path");
        touch(&path_bin.join(exe("cargo")));
        for linker in
            [LinkerStatus::MissingMsvc { vswhere: true }, LinkerStatus::MissingXcodeClt, LinkerStatus::MissingCc]
        {
            let mut probe = FakeProbe {
                on_path: Some(path_bin.join(exe("cargo"))),
                linker: Some(linker.clone()),
                ..FakeProbe::default()
            };
            probe.answer(&path_bin.join(exe("rustc")), "-vV", 0, &vv("1.99.1", "x86_64-pc-windows-msvc"));
            let tc = detect(&data, &probe).unwrap();
            assert_eq!(tc.linker, linker);
            assert!(!tc.ready());
            let status = ToolchainStatus::of(&Ok(tc), &probe);
            assert_eq!(status.linker, linker);
            assert_eq!(status.source, Some(ToolchainSource::Path));
        }
    }

    #[test]
    fn no_toolchain_is_not_found_and_the_status_says_so() {
        let data = scratch("none");
        let probe = FakeProbe { linker: Some(LinkerStatus::MissingCc), ..FakeProbe::default() };
        let found = detect(&data, &probe);
        assert_eq!(found, Err(ToolchainProblem::NotFound));
        let status = ToolchainStatus::of(&found, &probe);
        assert_eq!(status.source, None);
        assert_eq!(status.release, None);
        assert_eq!(status.host, launcher_host());
        assert_eq!(status.linker, LinkerStatus::MissingCc);
        assert_eq!((status.pinned.as_str(), status.min.as_str()), (PINNED_RUST, MIN_RUST));
        assert_eq!(
            serde_json::to_value(&status).unwrap(),
            serde_json::json!({"source": null, "release": null, "host": launcher_host(),
                "linker": {"status": "missing_cc"}, "pinned": PINNED_RUST, "min": MIN_RUST})
        );
        assert_eq!(
            serde_json::to_value(LinkerStatus::MissingMsvc { vswhere: false }).unwrap(),
            serde_json::json!({"status": "missing_msvc", "vswhere": false})
        );
        assert_eq!(serde_json::to_value(ToolchainSource::Rustup).unwrap(), serde_json::json!("rustup"));
    }

    #[test]
    fn the_installer_url_and_digest_are_checked() {
        assert_eq!(
            rustup_init_url("x86_64-pc-windows-msvc"),
            "https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-msvc/rustup-init.exe"
        );
        assert_eq!(
            rustup_init_url("aarch64-apple-darwin"),
            "https://static.rust-lang.org/rustup/dist/aarch64-apple-darwin/rustup-init"
        );
        let dir = scratch("digest");
        let file = dir.join("rustup-init");
        fs::write(&file, b"installer").unwrap();
        let good = "c2d5b9a2a1bd6c3fcf0e1bc5b0bd6d0cfe3d3d1d0bd1f6c1b2b7b3b1e0f2b8a1";
        assert!(matches!(check_installer(&file, good), Err(ToolchainProblem::Install(_))));
        use sha2::{Digest, Sha256};
        let real = hex::encode(Sha256::digest(b"installer"));
        assert_eq!(check_installer(&file, &real.to_ascii_uppercase()), Ok(()));
    }

    #[cfg(unix)]
    fn script(path: &Path, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A fake `rustup-init` that writes fake `cargo`/`rustc` shims, like the real one writes the proxies.
    #[cfg(unix)]
    const FAKE_INSTALLER: &str = r#"echo "info: syncing channel updates"
echo "info: downloading component 'rustc'" >&2
echo "$@" > "$CARGO_HOME/args"
mkdir -p "$CARGO_HOME/bin"
cat > "$CARGO_HOME/bin/rustc" <<'EOF'
#!/bin/sh
if [ "$1" = "-vV" ] && [ "$RUSTUP_TOOLCHAIN" = "1.99.1" ]; then
  printf 'rustc 1.99.1 (58cf8f9c3 2026-10-13)\nbinary: rustc\nhost: aarch64-apple-darwin\nrelease: 1.99.1\n'
  exit 0
fi
exit 1
EOF
cp "$CARGO_HOME/bin/rustc" "$CARGO_HOME/bin/cargo"
chmod +x "$CARGO_HOME/bin/rustc" "$CARGO_HOME/bin/cargo"
echo "info: default toolchain set to '1.99.1'"
"#;

    #[cfg(unix)]
    #[test]
    fn the_managed_install_streams_its_output_and_is_detected() {
        let data = scratch("install");
        let installer = data.join("rustup-init");
        script(&installer, FAKE_INSTALLER);
        let probe = SystemProbe { home: Some(scratch("install-home")), path: Some(OsString::new()) };
        let mut events = Vec::new();
        let tc = install_managed(&data, &installer, &probe, &mut |p| events.push(p), &CancelToken::default()).unwrap();
        assert_eq!(tc.source, ToolchainSource::Managed);
        assert_eq!(tc.release, PINNED_RUST);
        let lines: Vec<_> = events.iter().filter(|e| !e.done).map(|e| e.line.as_str()).collect();
        assert!(lines.contains(&"info: syncing channel updates"), "{lines:?}");
        assert!(lines.contains(&"info: downloading component 'rustc'"), "{lines:?}");
        assert!(lines.contains(&"info: default toolchain set to '1.99.1'"), "{lines:?}");
        assert_eq!(events.last(), Some(&ToolchainProgress { line: tc.version_line.clone(), done: true }));
        let args = fs::read_to_string(data.join(MANAGED_DIR).join("cargo").join("args")).unwrap();
        assert_eq!(args.trim(), "-y --no-modify-path --profile minimal --default-toolchain 1.99.1");
        // The next detection finds it first.
        assert_eq!(detect(&data, &probe).unwrap().source, ToolchainSource::Managed);
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_or_cancelled_install_is_reported() {
        let data = scratch("install-fail");
        let installer = data.join("rustup-init");
        script(&installer, "echo 'error: could not download'\nexit 3\n");
        let probe = SystemProbe { home: Some(scratch("install-fail-home")), path: Some(OsString::new()) };
        let result = install_managed(&data, &installer, &probe, &mut |_| {}, &CancelToken::default());
        assert!(matches!(result, Err(ToolchainProblem::Install(ref why)) if why.contains('3')), "{result:?}");

        let pids = data.join("pids");
        script(&installer, &format!("sleep 30 &\necho $$ $! > {}\necho started\nwait\n", pids.display()));
        let cancel = CancelToken::default();
        let started = std::time::Instant::now();
        let result = install_managed(
            &data,
            &installer,
            &probe,
            &mut |p| {
                if p.line == "started" {
                    cancel.cancel();
                }
            },
            &cancel,
        );
        assert_eq!(result, Err(ToolchainProblem::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
        // The installer and what it started are gone.
        let ids: Vec<i32> = fs::read_to_string(&pids).unwrap().split_whitespace().map(|p| p.parse().unwrap()).collect();
        assert_eq!(ids.len(), 2);
        // SAFETY: signal 0 only checks that the process exists.
        let alive = |pid: i32| unsafe { libc::kill(pid, 0) == 0 };
        assert!(!ids.iter().any(|&p| alive(p)), "an installer process survived the cancel: {ids:?}");
    }
}
