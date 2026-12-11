//! Starting, finding and ending the processes behind sessions and live games: which binary (the caller's build),
//! building it when asked, spawning it detached so it outlives one `execute`, its record on disk so a later call
//! (or another `av_qa run`) finds it, and waiting for its socket.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Map, Value};

use crate::proto::{self, Record};

/// Where the session's binary comes from and how it runs (api.d.ts `SessionOptions`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StartOptions {
    pub target_dir: Option<PathBuf>,
    pub binary: Option<PathBuf>,
    pub repo: Option<PathBuf>,
    pub profile: Option<String>,
    pub build: Option<String>,
    pub idle_minutes: Option<f64>,
    pub deterministic: Option<bool>,
    /// Live games: enter this city of the region at the start.
    pub enter_city: Option<i64>,
}

impl StartOptions {
    pub fn from_json(v: &Map<String, Value>) -> Result<StartOptions, String> {
        let path = |k: &str| v.get(k).and_then(Value::as_str).map(PathBuf::from);
        let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let known =
            ["targetDir", "host", "app", "repo", "profile", "build", "idleMinutes", "deterministic", "enterCity"];
        if let Some(k) = v.keys().find(|k| !known.contains(&k.as_str())) {
            return Err(format!("unknown option {k:?}: {}", known.join(", ")));
        }
        let profile = text("profile");
        if let Some(p) = &profile
            && p != "release"
            && p != "debug"
        {
            return Err(format!("profile {p:?}: release or debug"));
        }
        let build = text("build");
        if let Some(b) = &build
            && !["auto", "always", "never"].contains(&b.as_str())
        {
            return Err(format!("build {b:?}: auto, always or never"));
        }
        Ok(StartOptions {
            target_dir: path("targetDir"),
            binary: path("host").or_else(|| path("app")),
            repo: path("repo"),
            profile,
            build,
            idle_minutes: v.get("idleMinutes").and_then(Value::as_f64),
            deterministic: v.get("deterministic").and_then(Value::as_bool),
            enter_city: v.get("enterCity").and_then(Value::as_i64),
        })
    }

    /// The build profile of the binaries: the option, else the one av_qa itself was built with.
    pub fn profile(&self) -> &str {
        match self.profile.as_deref() {
            Some(p) => p,
            None => own_profile(),
        }
    }

    pub fn idle(&self) -> Duration {
        Duration::from_secs_f64(self.idle_minutes.unwrap_or(30.0).clamp(0.1, 24.0 * 60.0) * 60.0)
    }
}

/// The cargo target dir av_qa itself was built in (`<target>/<profile>/av-qa`), if it looks like one.
pub fn own_target_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent()?;
    // A test binary lives in <target>/<profile>/deps.
    if dir.file_name().is_some_and(|n| n == "deps") {
        dir = dir.parent()?;
    }
    Some(dir.parent()?.to_path_buf())
}

/// The profile av_qa was built with: "debug" for a build with debug assertions, else "release".
/// Read from the build itself, not from the binary's folder, whose layout depends on the host's
/// cargo setup (target triple folders, a separate build dir).
pub fn own_profile() -> &'static str {
    if cfg!(debug_assertions) { "debug" } else { "release" }
}

/// The checkout: `start` or a folder above it that holds crates/av-e2e.
pub fn find_repo(start: &Path) -> Option<PathBuf> {
    start.ancestors().find(|d| d.join("crates").join("av-e2e").join("Cargo.toml").is_file()).map(Path::to_path_buf)
}

/// The checkout to use: the option, `$SC4QA_REPO`, the cwd's, or the target dir's parent's.
pub fn resolve_repo(opt: Option<&Path>, target_dir: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(r) = opt {
        return find_repo(r).ok_or_else(|| format!("{} is not an Avenue checkout", r.display()));
    }
    if let Some(r) = std::env::var_os("SC4QA_REPO").filter(|v| !v.is_empty()) {
        return find_repo(Path::new(&r))
            .ok_or_else(|| format!("SC4QA_REPO {} is not an Avenue checkout", Path::new(&r).display()));
    }
    if let Some(r) = std::env::current_dir().ok().as_deref().and_then(find_repo) {
        return Ok(r);
    }
    target_dir
        .and_then(find_repo)
        .ok_or_else(|| "no Avenue checkout found from the working folder: pass {repo: ...} or set SC4QA_REPO".into())
}

/// The newest modification time of the Rust sources and manifests under `repo/crates` (and the workspace manifest).
pub fn newest_source(repo: &Path) -> Option<SystemTime> {
    fn walk(dir: &Path, newest: &mut Option<SystemTime>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            let name = e.file_name();
            let name = name.to_string_lossy();
            if p.is_dir() {
                if !name.starts_with('.') && name != "target" {
                    walk(&p, newest);
                }
            } else if (name.ends_with(".rs") || name == "Cargo.toml")
                && let Ok(t) = e.metadata().and_then(|m| m.modified())
                && newest.is_none_or(|n| t > n)
            {
                *newest = Some(t);
            }
        }
    }
    let mut newest = std::fs::metadata(repo.join("Cargo.toml")).and_then(|m| m.modified()).ok();
    walk(&repo.join("crates"), &mut newest);
    newest
}

/// Builds one binary of one package with cargo in the checkout, into `target_dir`; on failure the end of the output.
pub fn cargo_build(
    repo: &Path,
    target_dir: &Path,
    package: &str,
    bin: &str,
    profile: &str,
    log: &Path,
) -> Result<(), String> {
    let mut cmd = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cmd.current_dir(repo).args(["build", "-p", package, "--bin", bin]).env("CARGO_TARGET_DIR", target_dir);
    if profile == "release" {
        cmd.arg("--release");
    }
    let out = cmd.output().map_err(|e| format!("cargo: {e}"))?;
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(log, &text);
    if out.status.success() {
        return Ok(());
    }
    let errors: Vec<&str> = text.lines().filter(|l| !l.trim_start().starts_with("Compiling")).collect();
    let tail = errors[errors.len().saturating_sub(40)..].join("\n");
    Err(format!("building {bin} failed (full output: {}):\n{tail}", log.display()))
}

/// Builds the binary when the mode asks for it: "always", or "auto" and it is missing or older than the sources.
pub fn ensure_built(
    binary: &Path,
    mode: &str,
    repo: &Path,
    target_dir: &Path,
    package: &str,
    bin: &str,
    profile: &str,
    log: &Path,
) -> Result<bool, String> {
    let stale = || {
        let built = std::fs::metadata(binary).and_then(|m| m.modified()).ok();
        match (built, newest_source(repo)) {
            (None, _) => true,
            (Some(b), Some(s)) => s > b,
            (Some(_), None) => false,
        }
    };
    let needed = match mode {
        "always" => true,
        "never" => false,
        _ => stale(),
    };
    if needed {
        cargo_build(repo, target_dir, package, bin, profile, log)?;
    }
    if !binary.is_file() {
        return Err(format!("{} does not exist (build it, or pass build: \"auto\")", binary.display()));
    }
    Ok(needed)
}

/// Spawns a process detached from the caller (its own process group on Unix), its output to `log`.
pub fn spawn_detached(mut cmd: Command, log: &Path) -> Result<Child, String> {
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let out = std::fs::File::create(log).map_err(|e| format!("{}: {e}", log.display()))?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    cmd.stdin(Stdio::null()).stdout(out).stderr(err);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.spawn().map_err(|e| format!("cannot start {}: {e}", Path::new(cmd.get_program()).display()))
}

/// The last lines of a log.
pub fn log_tail(log: &Path, lines: usize) -> String {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Waits until the socket accepts a connection; fails early when the child ends.
pub fn wait_for_socket(socket: &str, child: &mut Child, log: &Path, timeout: Duration) -> Result<proto::Conn, String> {
    let start = Instant::now();
    loop {
        if let Ok(conn) = proto::Conn::open(socket) {
            return Ok(conn);
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("the process ended ({status}) before it listened; its log:\n{}", log_tail(log, 30)));
        }
        if start.elapsed() > timeout {
            return Err(format!("no socket after {} s; its log:\n{}", timeout.as_secs(), log_tail(log, 30)));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The records on disk of one kind ("session" or "live"), the stale ones (dead process) removed.
pub fn records(state: &Path, kind: &str) -> Vec<Record> {
    let Ok(entries) = std::fs::read_dir(state.join(kind)) else { return Vec::new() };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let Some(record) = std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str::<Record>(&t).ok())
        else {
            continue;
        };
        if proto::alive(record.pid) {
            out.push(record);
        } else {
            let _ = std::fs::remove_file(&p);
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn read_record(state: &Path, kind: &str, name: &str) -> Option<Record> {
    let p = proto::record_path(state, kind, name);
    let record: Record = serde_json::from_str(&std::fs::read_to_string(&p).ok()?).ok()?;
    if proto::alive(record.pid) {
        Some(record)
    } else {
        let _ = std::fs::remove_file(&p);
        None
    }
}

pub fn write_record(state: &Path, record: &Record) -> Result<(), String> {
    let p = proto::record_path(state, &record.kind, &record.name);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(record).map_err(|e| e.to_string())?;
    std::fs::write(&p, text).map_err(|e| format!("{}: {e}", p.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: session options read from the script's object, and unknown or wrong ones are refused with the
    /// right ones named. Why: port-only tooling; a typo must not silently start the wrong build.
    #[test]
    fn options_are_checked() {
        let v = serde_json::json!({ "targetDir": "/t", "profile": "debug", "idleMinutes": 2 });
        let o = StartOptions::from_json(v.as_object().unwrap()).unwrap();
        assert_eq!(o.target_dir, Some(PathBuf::from("/t")));
        assert_eq!(o.profile(), "debug");
        assert_eq!(o.idle(), Duration::from_secs(120));
        let bad = serde_json::json!({ "profle": "debug" });
        assert!(StartOptions::from_json(bad.as_object().unwrap()).unwrap_err().contains("targetDir"));
        let bad = serde_json::json!({ "build": "sometimes" });
        assert!(StartOptions::from_json(bad.as_object().unwrap()).is_err());
    }

    /// Behaviour: without a `profile` option the host and app come from the profile av_qa was built with.
    /// Why: port-only tooling; a debug av_qa must not ask for a release host build that nobody made.
    #[test]
    fn the_default_profile_is_qas_own() {
        let o = StartOptions::from_json(&serde_json::Map::new()).unwrap();
        let expected = if cfg!(debug_assertions) { "debug" } else { "release" };
        assert_eq!(own_profile(), expected);
        assert_eq!(o.profile(), expected);
    }

    /// Behaviour: the checkout is found from any folder inside it. Why: port-only tooling; the host is built
    /// from the caller's checkout.
    #[test]
    fn the_checkout_is_found_from_inside() {
        // cargo test runs in the package folder, which is inside the checkout
        let here = std::env::current_dir().unwrap();
        let repo = find_repo(&here).unwrap();
        assert!(repo.join("crates/av-e2e/Cargo.toml").is_file());
        assert!(find_repo(Path::new("/")).is_none());
    }
}
