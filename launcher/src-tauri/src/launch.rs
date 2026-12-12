//! Finding the engine and running it: the command line and environment come from the profile and the display
//! settings (switches of `avenue::app::prefs::apply_command_line`, env vars of `crates/avenue/src/bin/avenue/main.rs`),
//! stdout and stderr are streamed to the window line by line.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::config::{self, LauncherConfig, Paths, Resolution, WindowMode};
use crate::error_reports::{EngineExit, OutputWatch};
use crate::logs::LogLevel;

/// Event with one output line.
pub const LOG_EVENT: &str = "avenue://log";
/// Event with the process state.
pub const STATE_EVENT: &str = "avenue://state";

#[derive(Debug, Clone, Serialize)]
pub struct LogLine {
    /// `stdout`, `stderr` or `launcher`.
    pub stream: &'static str,
    pub line: String,
    /// Milliseconds since the Unix epoch.
    pub ts: u128,
    /// `debug`, `info`, `warn`, `error` or `danger`: the engine's own tag, else what the line says
    /// (`logs::classify`); the launcher's own lines carry the level they were written with.
    pub level: LogLevel,
    /// The subsystem: `engine`, `launcher`, or the line's leading `[name]` (`mods`, `radio`, ...).
    pub target: String,
    /// `line` without its level tag and subsystem.
    pub message: String,
}

impl LogLine {
    /// A line of the engine's output, classified.
    fn engine(stream: &'static str, line: String) -> Self {
        let c = crate::logs::classify(stream, &line);
        LogLine { stream, line, ts: now_ms(), level: c.level, target: c.target, message: c.message }
    }

    /// One of the launcher's own lines, at the level it is written with.
    fn launcher(level: LogLevel, line: String) -> Self {
        LogLine { stream: "launcher", message: line.clone(), line, ts: now_ms(), level, target: "launcher".into() }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameState {
    pub running: bool,
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
    pub profile_id: Option<String>,
    pub started_at: Option<u128>,
    pub command: Option<String>,
}

impl GameState {
    fn idle() -> Self {
        GameState { running: false, pid: None, exit_code: None, profile_id: None, started_at: None, command: None }
    }
}

/// Which update wants the engine's files or the launcher's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateKind {
    Engine,
    Launcher,
}

impl UpdateKind {
    /// Why the update is refused while the game runs.
    pub fn refusal(self) -> &'static str {
        match self {
            UpdateKind::Engine => "Close the game before updating the engine",
            UpdateKind::Launcher => "Close the game before installing the launcher update",
        }
    }
}

/// Why the game does not start while an update installs.
pub const UPDATE_IN_PROGRESS: &str = "An update is being installed: start the game when it has finished";

/// Why a mod install or mod update is refused while the game runs.
pub const MOD_INSTALL_REFUSAL: &str = "Close the game before installing or updating mods";

/// Why the game does not start while a mod installs.
pub const MOD_INSTALL_IN_PROGRESS: &str = "A mod is being installed: start the game when it has finished";

/// Who holds the files now: an engine or launcher update (alone), or any number of mod installs (each writes its
/// own package, so they do not wait for each other).
#[derive(Debug, Clone, Copy, Default)]
struct Claims {
    update: bool,
    mod_installs: usize,
}

/// Why a launch waits a moment after the engine exited (its exit is still being collected).
pub const STILL_CLOSING: &str = "Avenue is still closing: start it again in a moment";

/// Keeps the engine process and the updates apart: an update never replaces files under a running game (nor ends the
/// launcher, which cuts the game's output pipes), and the game never starts while an update installs. Whether the
/// game runs is asked of the process itself, never of a state saved earlier. Clones share the same state.
#[derive(Clone, Default)]
pub struct UpdateLock {
    /// The running engine.
    child: Arc<Mutex<Option<Child>>>,
    /// What installs now. Its lock is also the turn: a launch, an update and a mod install all check and claim
    /// under it, so a launch and an install can never both pass. (Lock order: this one, then `child`.)
    claims: Arc<Mutex<Claims>>,
}

impl std::fmt::Debug for UpdateLock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateLock").field("game_running", &self.game_running()).finish_non_exhaustive()
    }
}

/// Locks one of the [`UpdateLock`]'s mutexes, also after a panic while it was held: the flag and the engine slot
/// are only ever replaced whole, so what a panic leaves behind is a value they held. Without this, one panic in a
/// launch made every later launch, update and guard release panic too.
fn turn<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the engine slot of an [`UpdateLock`] holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Engine {
    /// No engine: a launch may start one.
    None,
    /// The process is alive (or cannot be asked, which counts as alive).
    Running,
    /// The process has ended; the watcher is still collecting its exit ([`UpdateLock::wait_for_exit`]).
    Exited,
}

impl UpdateLock {
    /// The engine slot, as the process itself answers.
    fn engine(&self) -> Engine {
        match turn(&self.child).as_mut().map(Child::try_wait) {
            None => Engine::None,
            Some(Ok(Some(_))) => Engine::Exited,
            Some(_) => Engine::Running,
        }
    }

    /// Whether the engine process is alive now.
    pub fn game_running(&self) -> bool {
        self.engine() == Engine::Running
    }

    /// Whether an update or a mod install is installing now.
    pub fn updating(&self) -> bool {
        let claims = turn(&self.claims);
        claims.update || claims.mod_installs > 0
    }

    /// Claims the files for an update; refused while the game runs, another update installs or a mod installs.
    /// The claim lasts as long as the returned guard.
    pub fn begin_update(&self, kind: UpdateKind) -> Result<UpdateGuard, String> {
        let mut claims = turn(&self.claims);
        if self.game_running() {
            return Err(kind.refusal().into());
        }
        if claims.update || claims.mod_installs > 0 {
            return Err("Another update is being installed: try again when it has finished".into());
        }
        claims.update = true;
        Ok(UpdateGuard { claims: Arc::clone(&self.claims) })
    }

    /// Claims the mods folder for one mod install or mod update; refused while the game runs (its packages are
    /// open) or an engine or launcher update installs. Other mod installs may run at the same time. The claim lasts
    /// as long as the returned guard, and no launch starts until every claim has ended.
    pub fn begin_mod_install(&self) -> Result<ModInstallGuard, String> {
        let mut claims = turn(&self.claims);
        if self.game_running() {
            return Err(MOD_INSTALL_REFUSAL.into());
        }
        if claims.update {
            return Err("An update is being installed: try again when it has finished".into());
        }
        claims.mod_installs += 1;
        Ok(ModInstallGuard { claims: Arc::clone(&self.claims) })
    }

    /// Whether a launch may start now (checked again, under the turn, by [`UpdateLock::start`]).
    pub fn can_launch(&self) -> Result<(), LaunchFailure> {
        Self::launch_allowed(*turn(&self.claims), self.engine())
    }

    fn launch_allowed(claims: Claims, engine: Engine) -> Result<(), LaunchFailure> {
        if claims.update {
            return Err(UPDATE_IN_PROGRESS.into());
        }
        if claims.mod_installs > 0 {
            return Err(MOD_INSTALL_IN_PROGRESS.into());
        }
        match engine {
            Engine::Running => Err("Avenue is already running".into()),
            Engine::Exited => Err(STILL_CLOSING.into()),
            Engine::None => Ok(()),
        }
    }

    /// Starts the game with `spawn` unless an update installs, the game already runs or the last exit is still
    /// being collected, and keeps the process. Checked and done under the turn, so no update can start in between.
    /// Returns the process id.
    pub fn start(&self, spawn: impl FnOnce() -> Result<Child, LaunchFailure>) -> Result<u32, LaunchFailure> {
        let claims = turn(&self.claims);
        Self::launch_allowed(*claims, self.engine())?;
        let child = spawn()?;
        let pid = child.id();
        *turn(&self.child) = Some(child);
        Ok(pid)
    }

    /// The watcher's side of [`UpdateLock::start`]: polls every `poll` until the engine exits, then runs `collect`
    /// on its exit status while the slot still holds it (a launch meanwhile is refused as still closing), and frees
    /// the slot only once `collect` returns. `Err` when there is no engine, or it cannot be asked (the slot is kept:
    /// the process may still run).
    pub fn wait_for_exit<T>(
        &self,
        poll: Duration,
        collect: impl FnOnce(std::process::ExitStatus) -> T,
    ) -> std::io::Result<T> {
        let status = loop {
            std::thread::sleep(poll);
            let mut slot = turn(&self.child);
            let child = slot.as_mut().ok_or_else(|| std::io::Error::other("no engine to wait for"))?;
            if let Some(status) = child.try_wait()? {
                break status;
            }
        };
        let collected = collect(status);
        *turn(&self.child) = None;
        Ok(collected)
    }
}

/// An update's claim on the files ([`UpdateLock::begin_update`]); released when dropped.
pub struct UpdateGuard {
    claims: Arc<Mutex<Claims>>,
}

impl Drop for UpdateGuard {
    fn drop(&mut self) {
        turn(&self.claims).update = false;
    }
}

/// One mod install's claim on the mods folder ([`UpdateLock::begin_mod_install`]); released when dropped.
pub struct ModInstallGuard {
    claims: Arc<Mutex<Claims>>,
}

impl Drop for ModInstallGuard {
    fn drop(&mut self) {
        let mut claims = turn(&self.claims);
        claims.mod_installs = claims.mod_installs.saturating_sub(1);
    }
}

/// What closing the launcher's window does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// No game: the launcher closes.
    Close,
    /// The game runs: the window hides and the launcher keeps reading the game's output, then quits when the game
    /// exits. Quitting at once would cut the game's output pipes, and its next log line would stop it.
    HideUntilGameExits,
}

pub fn close_action(game_running: bool) -> CloseAction {
    if game_running { CloseAction::HideUntilGameExits } else { CloseAction::Close }
}

/// The running engine, shared between the commands and the watcher thread.
#[derive(Default)]
pub struct Runner {
    /// The engine process, and the turn it takes with the updates.
    gate: UpdateLock,
    state: Arc<Mutex<Option<GameState>>>,
    /// The output kept for an error report: `Some` only for a launch made while the consent was granted.
    watch: Arc<Mutex<Option<OutputWatch>>>,
    /// The player pressed Stop (the kill that follows is not a crash).
    stopped: Arc<Mutex<bool>>,
}

/// Why a launch failed. `reportable` is a real failure of the launcher (the process could not be started), not
/// a setup problem the player can fix or a second click.
#[derive(Debug)]
pub struct LaunchFailure {
    pub message: String,
    pub reportable: bool,
}

impl From<String> for LaunchFailure {
    fn from(message: String) -> Self {
        LaunchFailure { message, reportable: false }
    }
}

impl From<&str> for LaunchFailure {
    fn from(message: &str) -> Self {
        LaunchFailure { message: message.to_owned(), reportable: false }
    }
}

fn failure(message: String) -> LaunchFailure {
    LaunchFailure { message, reportable: true }
}

/// The size `Resolution::Auto` opens at, for the launch preview: the display's size in points. The engine
/// computes the same value itself (the monitor's physical size divided by the scale factor, truncated), so the
/// launcher passes nothing for Auto.
pub fn auto_size(physical: (u32, u32), scale_factor: f64) -> Option<(u32, u32)> {
    let s = if scale_factor.is_finite() && scale_factor > 0.0 { scale_factor } else { 1.0 };
    let w = (f64::from(physical.0) / s).trunc() as u32;
    let h = (f64::from(physical.1) / s).trunc() as u32;
    (w >= 320 && h >= 240).then_some((w, h))
}

fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

/// A line of the engine's output (`stdout` / `stderr`) to the Console.
fn emit_line(app: &AppHandle, stream: &'static str, line: String) {
    let _ = app.emit(LOG_EVENT, LogLine::engine(stream, line));
}

/// One of the launcher's own lines to the Console.
pub(crate) fn emit_launcher(app: &AppHandle, level: LogLevel, line: String) {
    let _ = app.emit(LOG_EVENT, LogLine::launcher(level, line));
}

/// The level of the "Avenue exited" line: info for a clean exit or the player's Stop, danger for a crash (a
/// signal, or a Windows crash status), error for any other failure code.
fn exit_level(code: Option<i32>, signal: Option<i32>, stopped_by_user: bool) -> LogLevel {
    match code {
        _ if stopped_by_user => LogLevel::Info,
        Some(0) => LogLevel::Info,
        Some(c) if (c as u32) >= 0xC000_0000 => LogLevel::Danger,
        Some(_) => LogLevel::Error,
        None if signal.is_some() => LogLevel::Danger,
        None => LogLevel::Error,
    }
}

/// The repository a developer's launcher runs from. Always `None` in a release build: whoever can create a folder
/// above the installed launcher could otherwise plant `target/release/avenue` there and have it executed.
pub fn repo_root() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    {
        let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        if is_repo(&built) {
            return built.canonicalize().ok();
        }
    }
    repo_above(&std::env::current_exe().ok()?, cfg!(debug_assertions))
}

fn is_repo(p: &Path) -> bool {
    p.join("crates/avenue/Cargo.toml").is_file()
}

/// The first ancestor of the launcher at `exe` that looks like the repository, in a developer build only.
fn repo_above(exe: &Path, developer: bool) -> Option<PathBuf> {
    if !developer {
        return None;
    }
    exe.ancestors().find(|p| is_repo(p)).map(Path::to_path_buf)
}

fn exe_name(stem: &str) -> String {
    if cfg!(windows) { format!("{stem}.exe") } else { stem.to_owned() }
}

/// Where the engine may be, in order: the configured path; the active engine installed by an update
/// (`updates.rs`); `avenue` next to the launcher (a bundle); in a debug build only, the repository's
/// release then debug build.
pub fn binary_candidates(cfg: &LauncherConfig, repo: Option<&Path>) -> Vec<(PathBuf, &'static str)> {
    binary_candidates_for(cfg, repo, cfg!(debug_assertions))
}

fn binary_candidates_for(cfg: &LauncherConfig, repo: Option<&Path>, developer: bool) -> Vec<(PathBuf, &'static str)> {
    let mut out = Vec::new();
    if let Some(p) = &cfg.binary_path {
        out.push((PathBuf::from(p), "configured"));
    }
    if let Some(bin) = crate::updates::engine_root().as_deref().and_then(crate::updates::current_binary) {
        out.push((bin, "updated"));
    }
    if let Some(dir) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
        out.push((dir.join(exe_name("avenue")), "bundled"));
    }
    if let Some(repo) = repo.filter(|_| developer) {
        out.push((repo.join("target/release").join(exe_name("avenue")), "release build"));
        out.push((repo.join("target/debug").join(exe_name("avenue")), "debug build"));
    }
    out
}

pub fn find_binary(cfg: &LauncherConfig, repo: Option<&Path>) -> Option<(PathBuf, &'static str)> {
    binary_candidates(cfg, repo).into_iter().find(|(p, _)| p.is_file())
}

/// The game data folder: the configured one, else `AVENUE_GAMEDATA`, else the first default location that
/// holds `SimCity_1.dat`.
pub fn game_data(cfg: &LauncherConfig) -> Option<PathBuf> {
    if let Some(p) = &cfg.game_data_dir {
        return Some(PathBuf::from(p));
    }
    if let Some(p) = std::env::var_os(config::GAMEDATA_ENV).filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    config::game_data_candidates().into_iter().find(|p| p.join("SimCity_1.dat").is_file())
}

/// The environment variable of a profile's Windows 32-bit parity mode (`config::Profile::win32_parity`).
pub const WIN32_PARITY_ENV: &str = "AVENUE_WIN32_PARITY";

/// The arguments and the environment of one launch.
///
/// - Window size: `Auto` passes no `-r` (the engine opens at the display's size by itself), `Saved` keeps the size
///   the game saved (`AVENUE_CLASSIC_RES=1` stops the engine from replacing it), `Custom` passes `-r<w>x<h>x32`.
/// - Frame rate: `AVENUE_VSYNC=1` or `AVENUE_VSYNC=0`, always; `AVENUE_MAX_FPS` for a cap; with no cap at all
///   (VSync off, no original pacing) `AVENUE_MAX_FPS=0` so nothing holds the game at the display's rate.
/// - FPS badge: `AVENUE_FPS_HUD` (`off`, `fps`, `fps_time`, `advanced`) for every profile.
/// - Windows 32-bit parity: `AVENUE_WIN32_PARITY=1` when the profile turned it on, left out otherwise.
/// - Mods profile: `AVENUE_MODS_PROFILE=wasm-only` for a WASM-only profile, left out for compatibility.
/// - UI: `--ui-theme classic` (the game's own panels) unless the profile picked a HUD theme. With no theme named, an
///   enabled HUD theme mod turns the HUD on, so classic is always passed explicitly.
pub fn command_line(
    cfg: &LauncherConfig,
    paths: &Paths,
    profile_id: &str,
    repo: Option<&Path>,
) -> Result<(Vec<String>, Vec<(String, String)>), String> {
    let profile = cfg.profile(profile_id).ok_or_else(|| format!("no profile {profile_id:?}"))?;
    let d = &cfg.display;
    let mut args = Vec::new();
    let mut env_extra: Vec<(String, String)> = Vec::new();
    args.push(match d.window_mode {
        WindowMode::Windowed => "-w".to_owned(),
        WindowMode::Fullscreen => "-f".to_owned(),
    });
    match d.resolution_mode() {
        Resolution::Custom => {
            if let (Some(w), Some(h)) = (d.width, d.height) {
                args.push(format!("-r{w}x{h}x32"));
                if d.custom_resolution {
                    args.push("-CustomResolution:enabled".into());
                }
            }
        }
        Resolution::Auto => {}
        Resolution::Saved => env_extra.push(("AVENUE_CLASSIC_RES".into(), "1".into())),
    }
    let themes = crate::mods::ui_themes(repo, &paths.mods_dir);
    let (theme, theme_dir) = crate::mods::resolve_ui_theme(&profile.ui_theme, profile.ui_theme_dir.as_deref(), &themes);
    args.push("--ui-theme".into());
    args.push(theme);
    if let Some(dir) = theme_dir {
        env_extra.push(("AVENUE_HTML_UI_DIR".into(), dir));
    }
    if d.skip_intro {
        args.push("-intro:off".into());
    }
    if cfg.real_user_dir {
        args.push("--real-user-dir".into());
    } else if let Some(docs) = config::documents_dir(false) {
        // The engine's default sandbox is not the launcher's folder: name it, so the game plays on the regions and
        // plugins the launcher shows.
        env_extra.push((config::DOCUMENTS_ENV.to_owned(), docs.display().to_string()));
    }
    args.extend(split_args(&cfg.extra_args));

    let settings_dir = paths.settings_dir(profile);
    let mut env = vec![
        (config::MODS_ENV.to_owned(), paths.mods_dir.display().to_string()),
        (config::SETTINGS_ENV.to_owned(), settings_dir.display().to_string()),
    ];
    env.extend(env_extra);
    if let Some(gd) = game_data(cfg) {
        env.push((config::GAMEDATA_ENV.to_owned(), gd.display().to_string()));
    }
    let flag = |on: bool, k: &str, env: &mut Vec<(String, String)>| {
        if on {
            env.push((k.to_owned(), "1".to_owned()));
        }
    };
    flag(d.mute, "AVENUE_MUTE", &mut env);
    // Always explicit: told nothing, the engine turns VSync on by itself on macOS for any cap up to 120.
    env.push(("AVENUE_VSYNC".into(), if d.vsync { "1" } else { "0" }.into()));
    flag(d.original_fps_cap, "AVENUE_ORIGINAL_FPS_CAP", &mut env);
    if d.max_fps > 0 {
        env.push(("AVENUE_MAX_FPS".into(), d.max_fps.to_string()));
    } else if !d.vsync && !d.original_fps_cap {
        // No cap at all: with no `AVENUE_MAX_FPS` the engine paces its loop at the display's rate.
        env.push(("AVENUE_MAX_FPS".into(), "0".into()));
    }
    // A display switch, so every profile passes it, Vanilla included.
    env.push(("AVENUE_FPS_HUD".into(), d.fps_hud.env_value().to_owned()));
    // The profile's own switch: passed only when it is on, so the engine's default stays in force otherwise.
    flag(profile.win32_parity, WIN32_PARITY_ENV, &mut env);
    // Only WASM-only is named: a compatibility launch passes nothing, as before the choice existed.
    env.extend(profile.mods_profile.launch_env());
    for v in &cfg.extra_env {
        let k = v.key.trim();
        if !k.is_empty() && !k.contains('=') {
            env.push((k.to_owned(), v.value.clone()));
        }
    }
    Ok((args, env))
}

/// Splits the extra arguments on whitespace, keeping "double-quoted" parts whole.
fn split_args(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in text.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

/// One word of a POSIX shell command line.
fn posix_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=@x".contains(c)) {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// The characters PowerShell ends a single-quoted string with: `'` and the typographic `‘ ’ ‚ ‛`.
const POWERSHELL_QUOTES: [char; 5] = ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'];

/// `s` in PowerShell single quotes, each quote character inside doubled (PowerShell reads two of them as one).
fn powershell_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if POWERSHELL_QUOTES.contains(&c) {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// One word of a PowerShell command line: as it is when it is plain, else [`powershell_quoted`]. (A `cmd.exe`
/// prompt takes the same arguments in double quotes; the copied text is for PowerShell, which Windows opens by
/// default.)
fn powershell_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:=@".contains(c)) {
        s.to_owned()
    } else {
        powershell_quoted(s)
    }
}

/// The command line of a launch as a player pastes it into a terminal: `K=v ... bin args` for a POSIX shell,
/// `$env:K='v'; & 'bin' args` for PowerShell.
pub fn format_command(bin: &str, args: &[String], env: &[(String, String)], windows: bool) -> String {
    if windows {
        let mut out = String::new();
        for (k, v) in env {
            out.push_str(&format!("$env:{k}={}; ", powershell_quote(v)));
        }
        out.push_str(&format!("& {}", powershell_quoted(bin)));
        for a in args {
            out.push(' ');
            out.push_str(&powershell_quote(a));
        }
        out
    } else {
        let mut parts: Vec<String> = env.iter().map(|(k, v)| format!("{k}={}", posix_quote(v))).collect();
        parts.push(posix_quote(bin));
        parts.extend(args.iter().map(|a| posix_quote(a)));
        parts.join(" ")
    }
}

/// Windows: no console window for a child process (the launcher streams its output itself).
#[cfg(windows)]
fn hide_console(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    /// `CREATE_NO_WINDOW`.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console(_cmd: &mut Command) {}

fn pipe<R: Read + Send + 'static>(
    app: AppHandle,
    stream: &'static str,
    reader: R,
    watch: Arc<Mutex<Option<OutputWatch>>>,
) {
    std::thread::spawn(move || {
        let mut r = BufReader::new(reader);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match r.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&buf).trim_end_matches(['\n', '\r']).to_owned();
                    if let Some(w) = watch.lock().unwrap().as_mut() {
                        w.push(&line);
                    }
                    emit_line(&app, stream, line);
                }
            }
        }
    });
}

/// What a launch told the engine about native libraries (`native_index_v1.toml`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct NativeLaunch {
    /// The mods whose library the index lists, by id.
    pub listed: Vec<String>,
    /// The mods that are on and built from source but have no library for this game: the engine refuses them.
    pub missing: Vec<String>,
    /// The enabled mods the profile's mods profile refuses, by id, with the reason (`mods_profile::refusals`).
    pub refused: Vec<(String, String)>,
}

/// Writes `<mods_dir>/native_index_v1.toml` for a launch: the cached library of each mod of `list` that is on,
/// confirmed and trusted and built from source, built for `target` (the newest when there are several). `list` is
/// `None` for a profile with mods off, whose index is empty. A mods folder that does not exist is left alone.
pub fn write_native_index(
    mods_dir: &Path,
    list: Option<&crate::mods::ModList>,
    cache: Option<&crate::native_build::cache::Cache>,
    target: &crate::mods::NativeTarget,
) -> Result<NativeLaunch, String> {
    if !mods_dir.is_dir() {
        return Ok(NativeLaunch::default());
    }
    let wanted: Vec<(String, String)> = list
        .map(|l| {
            l.mods
                .iter()
                .filter(|m| {
                    m.enabled && m.consented && m.trusted && !matches!(m.source, crate::mods::Source::Linked { .. })
                })
                .filter(|m| m.manifest.built_from_source())
                .map(|m| (m.manifest.id.clone(), m.manifest.version.clone()))
                .collect()
        })
        .unwrap_or_default();
    let builds = if wanted.is_empty() { Vec::new() } else { cache.map(|c| c.entries()).unwrap_or_default() };
    let mut chosen: Vec<crate::native_build::cache::CachedBuild> = Vec::new();
    let mut out = NativeLaunch::default();
    for (id, version) in &wanted {
        let newest = builds
            .iter()
            .filter(|b| b.record.mod_id == *id && b.record.version == *version && target.matches(&b.record.key))
            .max_by_key(|b| b.record.built_at);
        match newest {
            Some(b) => {
                chosen.push(b.clone());
                out.listed.push(id.clone());
            }
            None => out.missing.push(id.clone()),
        }
    }
    out.listed.sort();
    out.missing.sort();
    crate::native_build::index::write_index_for(mods_dir, &chosen, &wanted)
        .map_err(|e| format!("the native mod index could not be written: {e}"))?;
    Ok(out)
}

/// The native index of a launch under `profile`: [`write_native_index`] for compatibility. A WASM-only launch reads
/// no build and writes no index: the index of an earlier launch is removed, and the enabled mods the profile refuses
/// are named with their reason (the engine, told `AVENUE_MODS_PROFILE=wasm-only`, refuses the same ones).
pub fn native_index_for(
    profile: crate::mods_profile::ModsProfile,
    mods_dir: &Path,
    list: Option<&crate::mods::ModList>,
    cache: Option<&crate::native_build::cache::Cache>,
    target: &crate::mods::NativeTarget,
) -> Result<NativeLaunch, String> {
    if profile.builds_native() {
        return write_native_index(mods_dir, list, cache, target);
    }
    let index = mods_dir.join(crate::native_build::index::INDEX_FILE);
    match std::fs::remove_file(&index) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("the native mod index {} could not be removed: {e}", index.display())),
    }
    let refused = list
        .map(|l| {
            let refused = crate::mods_profile::refusals(profile, &l.mods);
            l.mods
                .iter()
                .filter(|m| m.enabled)
                .filter_map(|m| refused.get(&m.manifest.id).map(|why| (m.manifest.id.clone(), why.clone())))
                .collect()
        })
        .unwrap_or_default();
    Ok(NativeLaunch { refused, ..NativeLaunch::default() })
}

/// Writes the native index of a launch and tells the player what it left out. A failure is logged, never fatal: the
/// stale index is removed so no library of an earlier launch loads.
fn prepare_native_index(
    app: &AppHandle,
    profile: crate::mods_profile::ModsProfile,
    mods_dir: &Path,
    list: Option<&crate::mods::ModList>,
    cache: Option<&crate::native_build::cache::Cache>,
) {
    match native_index_for(profile, mods_dir, list, cache, &crate::mods::NativeTarget::current()) {
        Ok(done) => {
            for (id, why) in done.refused {
                emit_launcher(app, LogLevel::Warn, format!("{id}: not loaded: {why}"));
            }
            for id in done.missing {
                emit_launcher(
                    app,
                    LogLevel::Warn,
                    format!("{id}: its native code is not built for this game yet; build it from the Mods page"),
                );
            }
        }
        Err(e) => {
            let _ = std::fs::remove_file(mods_dir.join(crate::native_build::index::INDEX_FILE));
            emit_launcher(app, LogLevel::Error, e);
        }
    }
}

impl Runner {
    pub fn state(&self) -> GameState {
        self.state.lock().unwrap().clone().unwrap_or_else(GameState::idle)
    }

    /// The turn the engine takes with the updates.
    pub fn gate(&self) -> &UpdateLock {
        &self.gate
    }

    /// Starts the engine. `capture` keeps its output for an error report (only when the consent is granted
    /// now); `on_exit` runs once on the watcher thread when the process ends.
    ///
    /// `native` is the cache of native mod builds: the libraries of the enabled mods are indexed for the engine.
    pub fn launch(
        &self,
        app: &AppHandle,
        cfg: &LauncherConfig,
        profile_id: &str,
        capture: bool,
        native: Option<&crate::native_build::cache::Cache>,
        on_exit: impl FnOnce(EngineExit) + Send + 'static,
    ) -> Result<GameState, LaunchFailure> {
        self.gate.can_launch()?;
        let repo = repo_root();
        let (bin, _) = find_binary(cfg, repo.as_deref()).ok_or(
            "No Avenue engine found. Install or update the engine from Settings > Updates, or choose its file in Settings > Engine.",
        )?;
        let paths = Paths::resolve(cfg)?;
        let (args, env) = command_line(cfg, &paths, profile_id, repo.as_deref())?;
        let mods_profile = cfg.profile(profile_id).map(|p| p.mods_profile).unwrap_or_default();
        if let Some(profile) = cfg.profile(profile_id).filter(|p| !p.mods_enabled) {
            // An empty folder: no choices file, so no mod is on (`av_mods::choices`).
            let dir = paths.settings_dir(profile);
            std::fs::create_dir_all(&dir).map_err(|e| failure(format!("{}: {e}", dir.display())))?;
            let _ = std::fs::remove_file(dir.join(crate::mods::CHOICES_FILE));
            prepare_native_index(app, mods_profile, &paths.mods_dir, None, native);
        } else if let Some(profile) = cfg.profile(profile_id) {
            // A package the player never confirmed in its current form (replaced, or asking for more) stays off.
            for q in crate::revocation::enforce_for_profile(&paths, profile) {
                emit_launcher(
                    app,
                    LogLevel::Danger,
                    format!("{} {}: withdrawn by the registry and moved aside ({})", q.mod_id, q.version, q.reason),
                );
            }
            let off = crate::mods::enforce_consent(repo.as_deref(), &paths.mods_dir, &paths.settings_dir(profile))
                .map_err(failure)?;
            for id in off {
                emit_launcher(app, LogLevel::Warn, format!("{id}: turned off until you confirm its permissions again"));
            }
            // The profile's preset into a new folder, and no mod on but untrusted (the engine would refuse it).
            match crate::mods::prepare_profile(
                repo.as_deref(),
                &paths.mods_dir,
                &paths.settings_dir(profile),
                profile.mod_preset(),
            ) {
                Ok(changed) if !changed.is_empty() => {
                    emit_launcher(app, LogLevel::Info, format!("mods set for this launch: {}", changed.join(", ")))
                }
                Ok(_) => {}
                Err(e) => emit_launcher(app, LogLevel::Error, format!("could not update the mod choices: {e}")),
            }
            let settings = paths.settings_dir(profile);
            let list = crate::mods::list(repo.as_deref(), &paths.mods_dir, &settings, true);
            prepare_native_index(app, mods_profile, &paths.mods_dir, Some(&list), native);
        }
        let mut cmd = Command::new(&bin);
        cmd.args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        hide_console(&mut cmd);
        for (k, v) in &env {
            cmd.env(k, v);
        }
        // The engine runs from the repository root like `cargo run --release` (relative tool paths).
        if let Some(r) = &repo {
            cmd.current_dir(r);
        } else if let Some(dir) = bin.parent() {
            cmd.current_dir(dir);
        }
        let shown = format_command(&bin.display().to_string(), &args, &[], cfg!(windows));
        let full = format_command(&bin.display().to_string(), &args, &env, cfg!(windows));
        emit_launcher(app, LogLevel::Info, format!("$ {full}"));

        let pid = self.gate.start(|| {
            let mut child = cmd.spawn().map_err(|e| failure(format!("could not start {}: {e}", bin.display())))?;
            *self.watch.lock().unwrap() = capture.then(OutputWatch::default);
            *self.stopped.lock().unwrap() = false;
            if let Some(out) = child.stdout.take() {
                pipe(app.clone(), "stdout", out, Arc::clone(&self.watch));
            }
            if let Some(err) = child.stderr.take() {
                pipe(app.clone(), "stderr", err, Arc::clone(&self.watch));
            }
            Ok(child)
        })?;
        let st = GameState {
            running: true,
            pid: Some(pid),
            exit_code: None,
            profile_id: Some(profile_id.to_owned()),
            started_at: Some(now_ms()),
            command: Some(shown),
        };
        *self.state.lock().unwrap() = Some(st.clone());
        let _ = app.emit(STATE_EVENT, st.clone());
        self.wait(app.clone(), on_exit);
        Ok(st)
    }

    /// Polls the child until it exits, then reports the exit code and hands the exit to `on_exit`.
    /// The output and the Stop flag are collected before the slot is freed ([`UpdateLock::wait_for_exit`]): the
    /// next launch resets both.
    fn wait(&self, app: AppHandle, on_exit: impl FnOnce(EngineExit) + Send + 'static) {
        let gate = self.gate.clone();
        let state = Arc::clone(&self.state);
        let watch = Arc::clone(&self.watch);
        let stopped = Arc::clone(&self.stopped);
        std::thread::spawn(move || {
            let collected = gate.wait_for_exit(Duration::from_millis(250), |status| {
                // Let the pipe threads drain the last lines (the panic message comes last).
                std::thread::sleep(Duration::from_millis(300));
                let (panic, tail) = watch.lock().unwrap().take().map(OutputWatch::finish).unwrap_or_default();
                (status, panic, tail, *stopped.lock().unwrap())
            });
            let (status, panic, tail, stopped_by_user) = match collected {
                Ok(collected) => collected,
                Err(e) => {
                    emit_launcher(&app, LogLevel::Error, format!("cannot wait for the engine: {e}"));
                    watch.lock().unwrap().take();
                    return;
                }
            };
            let mut st = state.lock().unwrap().clone().unwrap_or_else(GameState::idle);
            st.running = false;
            st.exit_code = status.code();
            *state.lock().unwrap() = Some(st.clone());
            let how = match status.code() {
                Some(code) if code != 0 => crate::error_reports::describe_exit_code(code),
                _ => status.to_string(),
            };
            emit_launcher(
                &app,
                exit_level(status.code(), exit_signal(&status), stopped_by_user),
                format!("Avenue exited ({how})"),
            );
            let _ = app.emit(STATE_EVENT, st);
            on_exit(EngineExit {
                exit_code: status.code(),
                signal: exit_signal(&status),
                stopped_by_user,
                panic,
                tail,
            });
        });
    }

    /// Stops the engine: asks it to end (SIGTERM / a close request), and kills it if it is still there after
    /// [`STOP_GRACE`]. The watcher then reports the exit; a stop is never an error report.
    pub fn stop(&self) -> Result<(), String> {
        // An engine that has already exited is not stopped: its exit stays its own (a crash stays a crash).
        let live = |c: &mut Child| (!matches!(c.try_wait(), Ok(Some(_)))).then(|| c.id());
        let Some(pid) = turn(&self.gate.child).as_mut().and_then(live) else {
            return Err("Avenue is not running".into());
        };
        *self.stopped.lock().unwrap() = true;
        if !terminate(pid) {
            return self.kill_now();
        }
        let child = Arc::clone(&self.gate.child);
        std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + STOP_GRACE;
            while std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
                match turn(&child).as_ref() {
                    Some(c) if c.id() == pid => {}
                    _ => return,
                }
            }
            if let Some(c) = turn(&child).as_mut().filter(|c| c.id() == pid) {
                let _ = c.kill();
            }
        });
        Ok(())
    }

    fn kill_now(&self) -> Result<(), String> {
        match turn(&self.gate.child).as_mut() {
            Some(c) => c.kill().map_err(|e| e.to_string()),
            None => Err("Avenue is not running".into()),
        }
    }

    /// Drops the output kept for a report (the player revoked the consent while the game runs).
    pub fn forget_output(&self) {
        self.watch.lock().unwrap().take();
    }
}

/// How long a stop waits for the engine to end by itself before it is killed.
const STOP_GRACE: Duration = Duration::from_secs(5);

/// Asks a process to end without killing it: SIGTERM, or `taskkill` without `/F` (a window close request).
/// `false` when the request could not be sent.
fn terminate(pid: u32) -> bool {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("taskkill");
        c.args(["/PID", &pid.to_string()]);
        c
    } else {
        let mut c = Command::new("kill");
        c.args(["-TERM", &pid.to_string()]);
        c
    };
    hide_console(&mut cmd);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

#[cfg(unix)]
fn exit_signal(status: &std::process::ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    status.signal()
}

#[cfg(not(unix))]
fn exit_signal(_status: &std::process::ExitStatus) -> Option<i32> {
    None
}

/// Opens a folder in Finder / Explorer / the desktop's file manager, creating it first when it is one of
/// the launcher's own folders.
pub fn open_path(path: &Path, create: bool) -> Result<(), String> {
    if create {
        std::fs::create_dir_all(path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    if !path.exists() {
        return Err(format!("{} does not exist", path.display()));
    }
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let mut cmd = Command::new(opener);
    hide_console(&mut cmd);
    cmd.arg(path).spawn().map(|_| ()).map_err(|e| format!("{opener}: {e}"))
}

/// Shows `path` selected in the file manager: Finder on macOS, Explorer on Windows, its folder elsewhere.
pub fn reveal_path(path: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(path).is_err() {
        return Err(format!("{} does not exist", path.display()));
    }
    let mut cmd = reveal_command(path)?;
    hide_console(&mut cmd);
    cmd.spawn().map(|_| ()).map_err(|e| format!("{}: {e}", cmd.get_program().to_string_lossy()))
}

/// The arguments of a file manager: each one passed as it is, or (Explorer) one raw string it parses itself.
#[derive(Debug, PartialEq, Eq)]
enum RevealArgs {
    Each(Vec<std::ffi::OsString>),
    Raw(String),
}

/// The program and arguments that show `path` on `os` (`std::env::consts::OS`): `open -R <path>` on macOS,
/// Explorer's `/select,"<path>"` on Windows, the desktop's opener on its folder elsewhere. Explorer's argument is
/// raw (its own parsing breaks on the usual quoting), so a path holding a `"` is refused there: it would end the
/// quoted path and pass the rest as more arguments.
fn reveal_spec(os: &str, path: &Path) -> Result<(&'static str, RevealArgs), String> {
    match os {
        "macos" => Ok(("open", RevealArgs::Each(vec!["-R".into(), path.into()]))),
        "windows" => {
            let shown = path.to_string_lossy();
            if shown.contains('"') {
                return Err(format!("{shown} cannot be shown: its name has a quote"));
            }
            Ok(("explorer", RevealArgs::Raw(format!("/select,\"{shown}\""))))
        }
        _ => Ok(("xdg-open", RevealArgs::Each(vec![path.parent().unwrap_or(path).into()]))),
    }
}

fn reveal_command(path: &Path) -> Result<Command, String> {
    let (program, args) = reveal_spec(std::env::consts::OS, path)?;
    let mut cmd = Command::new(program);
    match args {
        RevealArgs::Each(args) => {
            cmd.args(args);
        }
        #[cfg(windows)]
        RevealArgs::Raw(raw) => {
            use std::os::windows::process::CommandExt;
            cmd.raw_arg(raw);
        }
        // Only Windows gets a raw argument.
        #[cfg(not(windows))]
        RevealArgs::Raw(raw) => {
            cmd.arg(raw);
        }
    }
    Ok(cmd)
}

/// Opens an `http(s)` link (a registry mod or creator page) in the default browser. Anything else is refused,
/// so a registry cannot make the launcher open local files or custom schemes.
pub fn open_url(url: &str) -> Result<(), String> {
    let url = url.trim();
    let ok = (url.starts_with("https://") || url.starts_with("http://"))
        && url.len() <= 2048
        && !url.chars().any(|c| c.is_whitespace() || c.is_control() || c == '"');
    if !ok {
        return Err(format!("refusing to open {url:?}: only http(s) links are opened"));
    }
    let mut cmd = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else {
        Command::new("xdg-open")
    };
    hide_console(&mut cmd);
    cmd.arg(url).spawn().map(|_| ()).map_err(|e| format!("could not open {url}: {e}"))
}

/// Helpers for the tests of the modules that share the [`UpdateLock`].
#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// A process that runs until it is killed, on every platform.
    pub(crate) fn long_running() -> Child {
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("ping");
            c.args(["-n", "120", "127.0.0.1"]);
            c
        } else {
            let mut c = Command::new("sleep");
            c.arg("120");
            c
        };
        hide_console(&mut cmd);
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()
    }

    /// A process that exits at once, on every platform.
    pub(crate) fn quick_exit() -> Child {
        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("cmd");
            c.args(["/C", "exit 0"]);
            c
        } else {
            Command::new("true")
        };
        hide_console(&mut cmd);
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()
    }

    /// Waits until the process `gate` holds has exited (its exit not yet collected by a watcher).
    pub(crate) fn until_exited(gate: &UpdateLock) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while gate.game_running() {
            assert!(std::time::Instant::now() < deadline, "the test process never exited");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Kills the game `gate` holds and waits until it has exited.
    pub(crate) fn end_game(gate: &UpdateLock) {
        if let Some(c) = gate.child.lock().unwrap().as_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Display, EnvVar, FpsHudMode};
    use std::fs;

    /// The variables the Display settings add to a launch (the rest come from the profile and the paths).
    const DISPLAY_ENV_KEYS: [&str; 5] =
        ["AVENUE_MUTE", "AVENUE_VSYNC", "AVENUE_ORIGINAL_FPS_CAP", "AVENUE_MAX_FPS", "AVENUE_FPS_HUD"];

    /// Behaviour: each file manager gets the path as exactly one argument, spaces and quotes included: Finder
    /// `open -R <path>`, the desktop's opener the folder, Explorer one raw `/select,"<path>"`. On Windows a path
    /// holding a `"` is refused. The command built on this machine is exactly its spec.
    /// Why: Explorer's argument is a raw string, so a `"` in the path would end the quoted path and turn the rest
    /// into arguments of the launcher's choosing.
    #[test]
    fn the_file_manager_gets_the_path_as_one_argument() {
        use std::ffi::{OsStr, OsString};
        let path = Path::new("/Users/a b/My \"City\" 1.zip");
        assert_eq!(reveal_spec("macos", path), Ok(("open", RevealArgs::Each(vec!["-R".into(), path.into()]))));
        assert_eq!(reveal_spec("linux", path), Ok(("xdg-open", RevealArgs::Each(vec!["/Users/a b".into()]))));
        let windows = Path::new(r"C:\Users\a b\My City 1.zip");
        assert_eq!(
            reveal_spec("windows", windows),
            Ok(("explorer", RevealArgs::Raw(r#"/select,"C:\Users\a b\My City 1.zip""#.into())))
        );
        let hostile = Path::new(r#"C:\Users\a b\x" /root,"C:\Windows"#);
        assert_eq!(
            reveal_spec("windows", hostile),
            Err(r#"C:\Users\a b\x" /root,"C:\Windows cannot be shown: its name has a quote"#.into())
        );

        let here = std::env::temp_dir().join("a b").join("My City 1.zip");
        let (program, args) = reveal_spec(std::env::consts::OS, &here).unwrap();
        let cmd = reveal_command(&here).unwrap();
        assert_eq!(cmd.get_program(), program);
        let expected = match args {
            RevealArgs::Each(args) => args,
            RevealArgs::Raw(raw) => vec![OsString::from(raw)],
        };
        assert_eq!(cmd.get_args().map(OsStr::to_os_string).collect::<Vec<_>>(), expected);
    }

    #[test]
    fn open_url_refuses_non_web_links() {
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "avenue://install/x/1.0.0", "https://a b", ""] {
            assert!(open_url(bad).is_err(), "{bad}");
        }
    }

    /// The engine's lines carry the level and subsystem the Console filters on; the launcher's own lines carry
    /// the level they were written with, whatever they say.
    #[test]
    fn log_lines_carry_a_level_and_a_subsystem() {
        let l = LogLine::engine("stderr", "[ERROR] [render] surface lost".into());
        assert_eq!((l.level, l.target.as_str(), l.message.as_str()), (LogLevel::Error, "render", "surface lost"));
        assert_eq!(l.line, "[ERROR] [render] surface lost", "the raw line is kept for copies and reports");
        let l = LogLine::launcher(LogLevel::Info, "$ avenue --ui-theme classic -intro:off".into());
        assert_eq!((l.level, l.target.as_str(), l.stream), (LogLevel::Info, "launcher", "launcher"));
        let json = serde_json::to_value(LogLine::engine("stdout", "[radio] next song".into())).unwrap();
        assert_eq!((json["level"].as_str(), json["target"].as_str()), (Some("debug"), Some("radio")));
        assert_eq!(json["message"], "next song");
    }

    #[test]
    fn an_exit_is_info_when_clean_or_stopped_and_danger_when_it_crashed() {
        assert_eq!(exit_level(Some(0), None, false), LogLevel::Info);
        assert_eq!(exit_level(Some(101), None, true), LogLevel::Info, "the player's Stop");
        assert_eq!(exit_level(None, Some(15), true), LogLevel::Info);
        assert_eq!(exit_level(Some(101), None, false), LogLevel::Error);
        assert_eq!(exit_level(None, Some(11), false), LogLevel::Danger);
        assert_eq!(exit_level(Some(0xC000_0005_u32 as i32), None, false), LogLevel::Danger);
    }

    #[test]
    fn extra_args_keep_quoted_parts() {
        assert_eq!(
            split_args(r#" -a  "b c" -CustomResolution:enabled "" "#),
            ["-a", "b c", "-CustomResolution:enabled", ""]
        );
    }

    fn paths() -> Paths {
        Paths { mods_dir: "/m".into(), engine_settings_dir: "/s".into(), profiles_dir: "/p".into() }
    }

    /// Behaviour: a profile whose mods are WASM-only launches the engine with `AVENUE_MODS_PROFILE=wasm-only`;
    /// every compatibility profile (the default of each, Vanilla included) passes no such variable.
    /// Why: the engine refuses native packages itself only when told; a compatibility launch must run exactly as
    /// before.
    #[test]
    fn a_wasm_only_profile_tells_the_engine_and_compatibility_passes_nothing() {
        let mut cfg = LauncherConfig::default();
        cfg.profiles.iter_mut().find(|p| p.id == "custom").unwrap().mods_profile =
            crate::mods_profile::ModsProfile::WasmOnly;
        let named = |id: &str| {
            let (_, env) = command_line(&cfg, &paths(), id, None).unwrap();
            env.into_iter().filter(|(k, _)| k == "AVENUE_MODS_PROFILE").map(|(_, v)| v).collect::<Vec<_>>()
        };
        assert_eq!(named("custom"), ["wasm-only"]);
        assert!(named("enhanced").is_empty() && named("vanilla").is_empty());
    }

    #[test]
    fn display_flags_become_switches_and_env() {
        let mut cfg = LauncherConfig::default();
        cfg.display.window_mode = WindowMode::Fullscreen;
        cfg.display.resolution = Some(Resolution::Custom);
        cfg.display.width = Some(1920);
        cfg.display.height = Some(1080);
        cfg.display.mute = true;
        cfg.display.max_fps = 60;
        cfg.display.skip_intro = true;
        let (args, env) = command_line(&cfg, &paths(), "enhanced", None).unwrap();
        assert_eq!(args, ["-f", "-r1920x1080x32", "--ui-theme", "classic", "-intro:off"]);
        assert!(env.contains(&("AVENUE_MODS_SETTINGS".into(), "/s".into())));
        assert!(env.contains(&("AVENUE_MUTE".into(), "1".into())));
        assert!(env.contains(&("AVENUE_MAX_FPS".into(), "60".into())));
        assert!(!env.iter().any(|(k, _)| k == "AVENUE_CLASSIC_RES"));
    }

    /// Behaviour: without `--real-user-dir` the engine is told to play on the launcher's sandbox Documents folder
    /// (`AVENUE_DOCUMENTS`, the folder above the launcher's Regions and Plugins); with it, no folder is passed, so the
    /// engine plays on the player's real Documents.
    /// Why: the launcher lists and toggles the plugins and opens the regions of its own folder, while the engine's
    /// default sandbox has another name; without the variable the game would play on cities and plugins the
    /// launcher never shows.
    #[test]
    fn the_engine_plays_on_the_launchers_documents_folder() {
        let mut cfg = LauncherConfig::default();
        let regions = crate::config::regions_dir(false).unwrap();
        let docs = regions.parent().unwrap().parent().unwrap().display().to_string();
        for profile in ["enhanced", "vanilla"] {
            let (_, env) = command_line(&cfg, &paths(), profile, None).unwrap();
            assert!(env.contains(&("AVENUE_DOCUMENTS".into(), docs.clone())), "{profile}: {env:?}");
        }
        cfg.real_user_dir = true;
        let (args, env) = command_line(&cfg, &paths(), "enhanced", None).unwrap();
        assert!(args.iter().any(|a| a == "--real-user-dir"));
        assert!(!env.iter().any(|(k, _)| k == "AVENUE_DOCUMENTS"), "{env:?}");
    }

    #[test]
    fn auto_passes_no_size_and_saved_keeps_the_games_size() {
        let mut cfg = LauncherConfig::default();
        assert_eq!(cfg.display.resolution, Some(Resolution::Auto));
        let (args, env) = command_line(&cfg, &paths(), "vanilla", None).unwrap();
        assert_eq!(args, ["-f", "--ui-theme", "classic"], "the engine picks the display's size itself");
        assert!(!env.iter().any(|(k, _)| k == "AVENUE_CLASSIC_RES"));
        cfg.display.resolution = Some(Resolution::Saved);
        let (args, env) = command_line(&cfg, &paths(), "vanilla", None).unwrap();
        assert_eq!(args, ["-f", "--ui-theme", "classic"]);
        assert!(
            env.contains(&("AVENUE_CLASSIC_RES".into(), "1".into())),
            "the engine must not override the saved size"
        );
    }

    /// The FPS badge mode reaches the engine for every profile, Vanilla included: it is a display switch, not a
    /// mod, so it never changes the game.
    #[test]
    fn the_fps_hud_mode_reaches_the_engine_for_every_profile() {
        let fps_hud = |cfg: &LauncherConfig, id: &str| {
            let (_, env) = command_line(cfg, &paths(), id, None).unwrap();
            env.iter().filter(|(k, _)| k == "AVENUE_FPS_HUD").map(|(_, v)| v.clone()).collect::<Vec<_>>()
        };
        let mut cfg = LauncherConfig::default();
        for id in ["vanilla", "enhanced"] {
            assert_eq!(fps_hud(&cfg, id), ["off"], "{id}");
        }
        for (mode, name) in
            [(FpsHudMode::Fps, "fps"), (FpsHudMode::FpsTime, "fps_time"), (FpsHudMode::Advanced, "advanced")]
        {
            cfg.display.fps_hud = mode;
            for id in ["vanilla", "enhanced"] {
                assert_eq!(fps_hud(&cfg, id), [name], "{id}");
            }
        }
    }

    /// Behaviour: with no frame cap (and VSync not asked for) the engine is told `AVENUE_VSYNC=0`; a cap, the
    /// original pacing or VSync switched on leave it to the engine or ask for VSync.
    /// Why: unless told otherwise the engine presents with VSync on macOS, which holds an uncapped game at the
    /// display's 120 Hz.
    #[test]
    fn an_uncapped_frame_rate_turns_vsync_off() {
        let vsync = |cfg: &LauncherConfig| {
            let (_, env) = command_line(cfg, &paths(), "vanilla", None).unwrap();
            env.iter().filter(|(k, _)| k == "AVENUE_VSYNC").map(|(_, v)| v.clone()).collect::<Vec<_>>()
        };
        let mut cfg = LauncherConfig::default();
        assert_eq!((cfg.display.max_fps, cfg.display.vsync), (0, false));
        assert_eq!(vsync(&cfg), ["0"], "no cap: nothing holds the game at the display's rate");
        cfg.display.max_fps = 60;
        assert_eq!(vsync(&cfg), ["0"], "a cap with VSync off: still off");
        cfg.display.max_fps = 0;
        cfg.display.original_fps_cap = true;
        assert_eq!(vsync(&cfg), ["0"], "the original pacing with VSync off: still off");
        cfg.display.original_fps_cap = false;
        cfg.display.vsync = true;
        assert_eq!(vsync(&cfg), ["1"], "VSync asked for wins");
    }

    /// Behaviour: VSync switched off in Settings is always passed as `AVENUE_VSYNC=0`, also with a frame cap of
    /// 120 or less.
    /// Why: told nothing, the engine turns VSync on by itself on macOS for any cap up to 120, so a player who
    /// switched it off and set a 60 fps cap still got VSync.
    #[test]
    fn vsync_off_with_a_cap_is_explicit() {
        let mut cfg = LauncherConfig::default();
        cfg.display.max_fps = 60;
        let (_, env) = command_line(&cfg, &paths(), "vanilla", None).unwrap();
        assert!(env.contains(&("AVENUE_VSYNC".into(), "0".into())), "{env:?}");
        assert!(env.contains(&("AVENUE_MAX_FPS".into(), "60".into())), "{env:?}");
    }

    /// Behaviour: `tests/fixtures/launch_env.json` holds, for a table of Display settings, the frame-rate and
    /// sound variables a launch adds, in order; `command_line` adds exactly those (rewrite the file with
    /// `AVENUE_WRITE_LAUNCH_ENV=1` after a deliberate change). The browser preview's `launchEnv.ts` is checked
    /// against the same file by `tests/profiles.test.ts`.
    /// Why: the two sides were kept in step by hand and drifted (the preview left out `AVENUE_MAX_FPS=0`).
    #[test]
    fn the_launch_env_fixture_is_what_command_line_sets() {
        const FIXTURE: &str = "tests/fixtures/launch_env.json";
        let cases: Vec<Display> = [
            Display::default(),
            Display { max_fps: 60, ..Display::default() },
            Display { max_fps: 144, ..Display::default() },
            Display { original_fps_cap: true, ..Display::default() },
            Display { original_fps_cap: true, max_fps: 60, ..Display::default() },
            Display { vsync: true, ..Display::default() },
            Display { vsync: true, max_fps: 60, ..Display::default() },
            Display { mute: true, fps_hud: FpsHudMode::Advanced, ..Display::default() },
            Display {
                vsync: true,
                original_fps_cap: true,
                max_fps: 60,
                fps_hud: FpsHudMode::FpsTime,
                ..Display::default()
            },
        ]
        .into();
        let mut table = Vec::new();
        for display in cases {
            let mut cfg = LauncherConfig::default();
            cfg.display = display.clone();
            let (_, env) = command_line(&cfg, &paths(), "vanilla", None).unwrap();
            let env: Vec<_> = env.into_iter().filter(|(k, _)| DISPLAY_ENV_KEYS.contains(&k.as_str())).collect();
            table.push(serde_json::json!({ "display": display, "env": env }));
        }
        let now = serde_json::to_string_pretty(&table).unwrap() + "\n";
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
        if std::env::var_os("AVENUE_WRITE_LAUNCH_ENV").is_some() {
            fs::write(&path, &now).unwrap();
        }
        let kept = fs::read_to_string(&path).unwrap_or_default();
        assert!(kept == now, "{FIXTURE} is stale: run this test with AVENUE_WRITE_LAUNCH_ENV=1 and check launchEnv.ts");
    }

    /// Behaviour: with no frame cap and VSync off the engine is also told `AVENUE_MAX_FPS=0`; a cap passes its
    /// number, and VSync on or the original pacing pass no `AVENUE_MAX_FPS` at all.
    /// Why: without a cap the engine paced its loop at the display's refresh (8 ms on a 120 Hz screen), so a game
    /// launched with VSync off and no limit still ran at about 125 fps.
    #[test]
    fn an_uncapped_frame_rate_is_passed_as_max_fps_zero() {
        let max_fps = |cfg: &LauncherConfig| {
            let (_, env) = command_line(cfg, &paths(), "vanilla", None).unwrap();
            env.iter().filter(|(k, _)| k == "AVENUE_MAX_FPS").map(|(_, v)| v.clone()).collect::<Vec<_>>()
        };
        let mut cfg = LauncherConfig::default();
        assert_eq!((cfg.display.max_fps, cfg.display.vsync), (0, false));
        assert_eq!(max_fps(&cfg), ["0"], "no cap and VSync off: uncapped");
        cfg.display.max_fps = 144;
        assert_eq!(max_fps(&cfg), ["144"], "a cap passes its number");
        cfg.display.max_fps = 0;
        cfg.display.original_fps_cap = true;
        assert!(max_fps(&cfg).is_empty(), "the original pacing is a cap");
        cfg.display.original_fps_cap = false;
        cfg.display.vsync = true;
        assert!(max_fps(&cfg).is_empty(), "VSync on: the display's rate");
    }

    /// Behaviour: while the game runs, an engine update and the launcher's own update are refused, as asked of the
    /// process itself; once it has exited they go ahead.
    /// Why: an engine swap under a running game replaces its files, and the launcher's update ends with the
    /// launcher's exit (or restart), which cuts the game's output pipes so its next log line stops it.
    #[test]
    fn updates_are_refused_while_the_game_runs() {
        let gate = UpdateLock::default();
        gate.start(|| Ok(test_support::long_running())).unwrap();
        assert!(gate.game_running());
        assert_eq!(
            gate.begin_update(UpdateKind::Engine).err().as_deref(),
            Some("Close the game before updating the engine")
        );
        assert_eq!(
            gate.begin_update(UpdateKind::Launcher).err().as_deref(),
            Some("Close the game before installing the launcher update")
        );
        assert!(!gate.updating(), "a refused update claims nothing");
        assert_eq!(gate.can_launch().unwrap_err().message, "Avenue is already running");
        test_support::end_game(&gate);
        assert!(!gate.game_running());
        assert!(gate.begin_update(UpdateKind::Launcher).is_ok());
    }

    /// Behaviour: while an update installs, the game does not start (no process is even spawned) and a second update
    /// is refused; when the update ends, both are possible again.
    /// Why: an engine started halfway through a swap runs a mix of two versions, or none.
    #[test]
    fn the_game_does_not_start_while_an_update_installs() {
        let gate = UpdateLock::default();
        let turn = gate.begin_update(UpdateKind::Engine).unwrap();
        assert!(gate.updating());
        let refused = gate.start(|| panic!("no process is started during an update")).unwrap_err();
        assert_eq!(refused.message, UPDATE_IN_PROGRESS);
        assert!(!refused.reportable, "a refusal, not a failure of the launcher");
        assert!(gate.can_launch().is_err());
        assert!(gate.begin_update(UpdateKind::Launcher).is_err(), "one update at a time");
        drop(turn);
        assert!(!gate.updating() && gate.can_launch().is_ok());
        assert!(gate.begin_update(UpdateKind::Engine).is_ok());
    }

    /// Behaviour: a mod install is refused while the game runs (as asked of its process). Several mod installs may
    /// run at once; while any runs, a launch is refused (no process is even spawned) and an engine or launcher
    /// update waits; while an engine update installs, no mod install starts. Once they end, the game starts.
    /// Why: an install replaces or deletes packages the running engine has open (on Windows the copy fails
    /// half-way with a sharing violation; elsewhere the engine keeps reading a package that is gone).
    #[test]
    fn mod_installs_wait_for_the_game_and_hold_back_a_launch() {
        let gate = UpdateLock::default();
        gate.start(|| Ok(test_support::long_running())).unwrap();
        assert_eq!(gate.begin_mod_install().err().as_deref(), Some(MOD_INSTALL_REFUSAL));
        assert!(!gate.updating(), "a refused install claims nothing");
        test_support::end_game(&gate);
        *gate.child.lock().unwrap() = None;

        let first = gate.begin_mod_install().unwrap();
        let second = gate.begin_mod_install().expect("mod installs do not wait for each other");
        assert!(gate.updating());
        let refused = gate.start(|| panic!("no game starts while a mod installs")).unwrap_err();
        assert_eq!(refused.message, MOD_INSTALL_IN_PROGRESS);
        assert!(!refused.reportable, "a refusal, not a failure of the launcher");
        assert!(gate.begin_update(UpdateKind::Engine).is_err(), "an engine update waits for the mods");
        drop(first);
        assert!(gate.can_launch().is_err(), "one install still runs");
        drop(second);
        assert!(!gate.updating() && gate.can_launch().is_ok());

        let turn = gate.begin_update(UpdateKind::Engine).unwrap();
        assert!(gate.begin_mod_install().is_err(), "no mod install while the engine swaps");
        drop(turn);
        assert!(gate.begin_mod_install().is_ok());
    }

    /// Behaviour: a launch whose start panics leaves the turn usable: no game is recorded, an update can claim the
    /// files and its guard releases them, and the next launch starts the game.
    /// Why: the start runs under the turn's lock, so a panic there poisoned it; every later launch, update and
    /// guard release then panicked on the poisoned lock (a release during another panic aborts the launcher), so
    /// neither Play nor any update worked again until the launcher was restarted.
    #[test]
    fn a_panic_while_starting_the_game_never_locks_out_launches_or_updates() {
        let gate = UpdateLock::default();
        let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            gate.start(|| panic!("building the command panicked"))
        }));
        assert!(crashed.is_err(), "the panic reached the caller");
        assert!(!gate.updating() && !gate.game_running());
        assert!(gate.can_launch().is_ok());
        let turn = gate.begin_update(UpdateKind::Engine).expect("an update claims the files after the panic");
        assert!(gate.updating());
        assert_eq!(gate.can_launch().unwrap_err().message, UPDATE_IN_PROGRESS);
        drop(turn);
        assert!(!gate.updating(), "the guard released the files");
        gate.start(|| Ok(test_support::long_running())).expect("the next launch starts the game");
        assert!(gate.game_running());
        test_support::end_game(&gate);
    }

    /// Behaviour: once the engine has exited, a new launch is refused (as still closing, not as a failure) until the
    /// watcher has collected that exit; then it starts. An update, which asks the process itself, is not held back.
    /// Why: a process put in the slot of one whose exit was not collected yet is adopted by the earlier run's
    /// watcher: the first exit is never reported (no exit line, no crash report, no rollback of an engine update
    /// that failed to start) and the second run's report goes to the first run's handler.
    #[test]
    fn a_new_launch_never_replaces_an_engine_whose_exit_is_not_collected() {
        let gate = UpdateLock::default();
        gate.start(|| Ok(test_support::quick_exit())).unwrap();
        test_support::until_exited(&gate);
        let refused = gate.start(|| panic!("a second engine replaced an exit nobody collected")).unwrap_err();
        assert_eq!(refused.message, STILL_CLOSING);
        assert!(!refused.reportable, "a refusal, not a failure of the launcher");
        assert_eq!(gate.can_launch().unwrap_err().message, STILL_CLOSING);
        assert!(!gate.game_running(), "the process itself has ended");
        drop(gate.begin_update(UpdateKind::Engine).expect("an update asks the process itself"));
        // The watcher collects the exit and frees the slot.
        *gate.child.lock().unwrap() = None;
        gate.start(|| Ok(test_support::long_running())).expect("the next launch starts");
        test_support::end_game(&gate);
    }

    /// Behaviour: the watcher collects an exit (the last output lines, the Stop flag) while the slot still holds the
    /// ended engine, so a launch made meanwhile is refused; the slot is free once the exit is collected. With no
    /// engine there is nothing to wait for.
    /// Why: a new launch resets the kept output and the Stop flag; done before the last exit was collected, the
    /// first run's crash report would carry the second run's output, and a crash after a Stop would be reported.
    #[test]
    fn the_watcher_frees_the_engine_slot_only_after_collecting_the_exit() {
        let gate = UpdateLock::default();
        gate.start(|| Ok(test_support::quick_exit())).unwrap();
        let during = gate
            .wait_for_exit(Duration::from_millis(5), |status| {
                let refused = gate.start(|| panic!("a launch while the exit is collected")).unwrap_err();
                (status.success(), refused.message)
            })
            .unwrap();
        assert_eq!(during, (true, STILL_CLOSING.to_owned()));
        assert!(gate.can_launch().is_ok(), "collected: the slot is free");
        assert!(gate.wait_for_exit(Duration::from_millis(1), |_| ()).is_err(), "no engine to wait for");
    }

    /// Behaviour: Stop on an engine that has already exited (its exit not collected yet) answers "not running" and
    /// does not mark the run as stopped by the player.
    /// Why: the Stop flag tells the watcher the exit was asked for; set on a game that had already crashed, it turns
    /// the crash into a player's stop and no crash report is made. The process id may also belong to another
    /// program by then, so no signal is sent.
    #[test]
    fn stop_never_touches_an_engine_that_has_already_exited() {
        let runner = Runner::default();
        runner.gate.start(|| Ok(test_support::quick_exit())).unwrap();
        test_support::until_exited(&runner.gate);
        assert_eq!(runner.stop().unwrap_err(), "Avenue is not running");
        assert!(!*runner.stopped.lock().unwrap(), "an exit nobody asked for stays a crash candidate");
    }

    /// Behaviour: closing the window while the game runs hides the launcher until the game exits; with no game it
    /// closes.
    /// Why: the launcher reads the game's output; quitting it under a running game cuts the pipes, and the game's
    /// next log line then stops it.
    #[test]
    fn closing_the_window_never_stops_a_running_game() {
        assert_eq!(close_action(true), CloseAction::HideUntilGameExits);
        assert_eq!(close_action(false), CloseAction::Close);
    }

    #[test]
    fn the_display_size_for_the_preview_is_in_points() {
        // A 14" MacBook Pro at its default scaled mode: 3024 x 1964 pixels, scale 2.
        assert_eq!(auto_size((3024, 1964), 2.0), Some((1512, 982)));
        assert_eq!(auto_size((2560, 1440), 1.0), Some((2560, 1440)));
        assert_eq!(auto_size((2880, 1800), 0.0), Some((2880, 1800)));
        assert_eq!(auto_size((100, 100), 1.0), None);
    }

    #[test]
    fn every_profile_of_a_new_config_launches_the_classic_ui() {
        let mut cfg = LauncherConfig::default();
        let theme_of = |cfg: &LauncherConfig, id: &str| {
            let (args, env) = command_line(cfg, &paths(), id, None).unwrap();
            let at = args.iter().position(|a| a == "--ui-theme").expect("the theme is always named");
            (args[at + 1].clone(), env.iter().find(|(k, _)| k == "AVENUE_HTML_UI_DIR").map(|(_, v)| v.clone()))
        };
        assert_eq!(theme_of(&cfg, "vanilla"), ("classic".into(), None));
        assert_eq!(theme_of(&cfg, "enhanced"), ("classic".into(), None), "Enhanced starts on the classic interface");
        assert_eq!(theme_of(&cfg, "custom"), ("classic".into(), None), "a theme is opt-in everywhere");
        cfg.profiles[1].ui_theme = "default".into();
        cfg.profiles[1].ui_theme_dir = Some("/my/theme".into());
        assert_eq!(theme_of(&cfg, "enhanced"), ("default".into(), Some("/my/theme".into())));
        cfg.profiles[1].ui_theme = "classic".into();
        assert_eq!(theme_of(&cfg, "enhanced"), ("classic".into(), None), "a folder alone never turns the HUD on");
    }

    #[test]
    fn commands_are_quoted_for_the_shell_they_are_pasted_into() {
        let args = vec!["-w".to_owned(), "--ui-theme".into(), "my theme".into(), "it's".into()];
        let env = vec![("AVENUE_MODS".to_owned(), "/a b/Mods".to_owned())];
        assert_eq!(
            format_command("/opt/avenue/avenue", &args, &env, false),
            "AVENUE_MODS='/a b/Mods' /opt/avenue/avenue -w --ui-theme 'my theme' 'it'\\''s'"
        );
        assert_eq!(
            format_command(r"C:\Program Files\Avenue\avenue.exe", &args, &env, true),
            r"$env:AVENUE_MODS='/a b/Mods'; & 'C:\Program Files\Avenue\avenue.exe' -w --ui-theme 'my theme' 'it''s'"
        );
    }

    /// Behaviour: a profile with the Windows 32-bit parity switch on launches with exactly one
    /// `AVENUE_WIN32_PARITY=1`, after the display flags and before the player's extra variables; with it off the
    /// variable is not passed at all. Other profiles are not affected, and the copied command shows it.
    /// Why: the engine reads the variable's presence; a profile that never asked for parity must not get it.
    #[test]
    fn the_win32_parity_switch_reaches_the_engine_only_for_its_profile() {
        let parity = |cfg: &LauncherConfig, id: &str| {
            let (_, env) = command_line(cfg, &paths(), id, None).unwrap();
            env.iter().filter(|(k, _)| k == "AVENUE_WIN32_PARITY").map(|(_, v)| v.clone()).collect::<Vec<_>>()
        };
        let mut cfg = LauncherConfig::default();
        for id in ["vanilla", "enhanced", "custom"] {
            assert!(parity(&cfg, id).is_empty(), "{id}: off by default, not passed");
        }
        cfg.profiles.iter_mut().find(|p| p.id == "vanilla").unwrap().win32_parity = true;
        cfg.extra_env.push(EnvVar { key: "RUST_LOG".into(), value: "info".into() });
        assert_eq!(parity(&cfg, "vanilla"), ["1"]);
        assert!(parity(&cfg, "enhanced").is_empty() && parity(&cfg, "custom").is_empty(), "only its own profile");
        let (args, env) = command_line(&cfg, &paths(), "vanilla", None).unwrap();
        let keys: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        let at = keys.iter().position(|k| *k == "AVENUE_WIN32_PARITY").unwrap();
        assert_eq!((keys[at - 1], keys[at + 1]), ("AVENUE_FPS_HUD", "RUST_LOG"), "{keys:?}");
        let shown = format_command("/opt/avenue/avenue", &args, &env, false);
        assert!(shown.contains(" AVENUE_WIN32_PARITY=1 RUST_LOG=info /opt/avenue/avenue "), "{shown}");
        let shown = format_command(r"C:\Avenue\avenue.exe", &args, &env, true);
        assert!(shown.contains("$env:AVENUE_WIN32_PARITY=1; $env:RUST_LOG=info; & "), "{shown}");
    }

    /// Behaviour: in the PowerShell command every quote character PowerShell closes a string with (`'` and the
    /// typographic `‘ ’ ‚ ‛`) is doubled inside the quoted word, in the arguments, the values and the program.
    /// Why: PowerShell ends a single-quoted string at a typographic quote too, so a folder such as `O’Brien` cut the
    /// copied command in two and ran the rest of the path as a command.
    #[test]
    fn typographic_quotes_never_end_a_powershell_word() {
        let args = vec!["-UserDir:C:\\Users\\O’Brien\\SC4".to_owned(), "‘a’‚b‛'c".into()];
        let env = vec![("AVENUE_GAMEDATA".to_owned(), r"D:\Jogos\Sim’s City".to_owned())];
        assert_eq!(
            format_command(r"C:\Users\O’Brien\Avenue\avenue.exe", &args, &env, true),
            "$env:AVENUE_GAMEDATA='D:\\Jogos\\Sim’’s City'; & 'C:\\Users\\O’’Brien\\Avenue\\avenue.exe' \
             '-UserDir:C:\\Users\\O’’Brien\\SC4' '‘‘a’’‚‚b‛‛''c'"
        );
        // A POSIX shell only ends a quoted word at `'`.
        assert_eq!(format_command("/a/O’Brien/avenue", &[], &[], false), "'/a/O’Brien/avenue'");
    }

    /// Behaviour: game data, mods and settings folders with spaces, parentheses and non-ASCII letters
    /// (`C:\Program Files (x86)\SimCity 4 Deluxe`, `/Users/José/My Cities`) survive the settings file, reach the
    /// engine's environment unchanged, and are quoted whole in both copied commands; a profile named with them
    /// keeps its name and gets a folder name of its own under the launcher's profiles folder.
    /// Why: these are the default install folders on Windows and common user names on macOS; a path mangled on its
    /// way to the engine starts the game without its data or with another profile's mods.
    #[test]
    fn unicode_spaces_and_parentheses_in_paths_and_names_round_trip() {
        for (game, mods, profiles) in [
            (r"C:\Program Files (x86)\SimCity 4 Deluxe", r"C:\Users\Zoë\AppData\Avenue (beta)\Mods", r"C:\P (x)"),
            ("/Users/José/My Cities", "/Users/José/Library/Avenue Mods (2)", "/Users/José/Perfis"),
        ] {
            let mut cfg = LauncherConfig { game_data_dir: Some(game.into()), ..LauncherConfig::default() };
            cfg.profiles.push(crate::config::Profile {
                id: "Minhas Cidades (José)".into(),
                name: "Minhas Cidades (José) 東京".into(),
                ..crate::config::Profile::default()
            });
            cfg.normalize();
            let cfg = LauncherConfig::from_toml(&cfg.to_toml().unwrap()).unwrap();
            assert_eq!(cfg.game_data_dir.as_deref(), Some(game));
            let p = cfg.profiles.last().unwrap();
            assert_eq!((p.id.as_str(), p.name.as_str()), ("minhas-cidades--jos--", "Minhas Cidades (José) 東京"));
            let paths =
                Paths { mods_dir: mods.into(), engine_settings_dir: "/s".into(), profiles_dir: profiles.into() };
            let own = PathBuf::from(profiles).join("minhas-cidades--jos--").join("ModSettings");
            assert_eq!(paths.settings_dir(p), own, "a folder of its own, named from the id");
            let (args, env) = command_line(&cfg, &paths, &p.id, None).unwrap();
            let get = |k: &str| env.iter().find(|(key, _)| key == k).map(|(_, v)| v.as_str());
            assert_eq!(get("AVENUE_GAMEDATA"), Some(game));
            assert_eq!(get("AVENUE_MODS"), Some(mods));
            let settings = paths.settings_dir(p).display().to_string();
            assert_eq!(get("AVENUE_MODS_SETTINGS"), Some(settings.as_str()));
            let posix = format_command("/opt/avenue", &args, &env, false);
            assert!(posix.contains(&format!("AVENUE_GAMEDATA='{game}' ")), "{posix}");
            let ps = format_command(r"C:\Program Files (x86)\Avenue\avenue.exe", &args, &env, true);
            assert!(ps.contains(&format!("$env:AVENUE_GAMEDATA='{game}'; ")), "{ps}");
            assert!(ps.contains(r"& 'C:\Program Files (x86)\Avenue\avenue.exe' -f"), "{ps}");
        }
    }

    #[test]
    fn a_release_build_never_runs_an_engine_from_an_ancestor_folder() {
        let root = std::env::temp_dir().join(format!("avenue-planted-{}", std::process::id()));
        std::fs::create_dir_all(root.join("crates/avenue")).unwrap();
        std::fs::write(root.join("crates/avenue/Cargo.toml"), "").unwrap();
        let exe = root.join("apps/launcher");
        assert_eq!(repo_above(&exe, false), None);
        assert_eq!(repo_above(&exe, true), Some(root.clone()), "developers still find their checkout");
        let planted = |developer| {
            binary_candidates_for(&LauncherConfig::default(), Some(&root), developer)
                .iter()
                .any(|(p, _)| p.starts_with(root.join("target")))
        };
        assert!(!planted(false) && planted(true));
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod native_index_tests {
    use super::*;
    use crate::mods::{self, ModList, NativeTarget};
    use crate::native_build::cache::{BuildKey, BuildRecord, Cache};
    use crate::native_build::index::read_index;
    use std::fs;
    use std::io::Write;

    const TRIPLE: &str = "aarch64-apple-darwin";

    fn target() -> NativeTarget {
        NativeTarget { api_line: "1.0".into(), abi: 1, target: TRIPLE.into() }
    }

    fn source_native(id: &str) -> Vec<u8> {
        package(&format!(
            "id = \"{id}\"\nname = \"N {id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n\
             [native]\nbuild = \"source\"\n"
        ))
    }

    fn package(text: &str) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            zip.start_file(mods::MANIFEST_FILE, opts).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    struct Setup {
        root: PathBuf,
        cache: Cache,
    }

    impl Setup {
        /// A mods folder with one source-published native package per id, and an empty build cache.
        fn new(name: &str, ids: &[&str]) -> Setup {
            let root =
                std::env::temp_dir().join(format!("avenue-native-index-{name}-{}", uuid::Uuid::new_v4().simple()));
            fs::create_dir_all(root.join("mods")).unwrap();
            fs::create_dir_all(root.join("settings")).unwrap();
            for id in ids {
                fs::write(root.join("mods").join(format!("{id}.citymod")), source_native(id)).unwrap();
            }
            let cache = Cache::new(&root.join("nb")).unwrap();
            Setup { root, cache }
        }
        fn mods(&self) -> PathBuf {
            self.root.join("mods")
        }
        fn settings(&self) -> PathBuf {
            self.root.join("settings")
        }
        fn list(&self) -> ModList {
            mods::list(None, &self.mods(), &self.settings(), true)
        }
        /// Turns `id` on with the player's confirmation (consent and trust recorded), as the Mods page does.
        fn enable(&self, id: &str) {
            mods::set_enabled(&self.list(), &self.settings(), id, true, true).unwrap();
        }
        /// A cached library for `id` 1.0.0 built from `source` for `api_line`.
        fn build(&self, id: &str, source: &str, api_line: &str, built_at: u64) {
            let key =
                BuildKey { source_sha256: source.repeat(32), api_line: api_line.into(), abi: 1, target: TRIPLE.into() };
            let staging = self.cache.stage().unwrap();
            let lib = staging.dir().join(format!("lib{id}.dylib"));
            let bytes = format!("library of {id} from {source}");
            fs::write(&lib, &bytes).unwrap();
            let record = BuildRecord {
                format: 1,
                key: key.clone(),
                mod_id: id.into(),
                version: "1.0.0".into(),
                toolchain: "rustc 1.99.1".into(),
                built_at,
                library: format!("lib{id}.dylib"),
                library_sha256: crate::registry::sha256_hex(bytes.as_bytes()),
                last_used: built_at,
            };
            self.cache.promote(staging, &key, record, &lib).unwrap();
        }
        fn indexed(&self) -> Vec<(String, String)> {
            let (index, dropped) = read_index(&self.mods()).unwrap();
            assert!(dropped.is_empty(), "{dropped:?}");
            index.builds.into_iter().map(|b| (b.id, b.source_sha256[..2].to_owned())).collect()
        }
    }

    impl Drop for Setup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    /// Behaviour: before the engine starts, the native index lists the cached library of every mod that is on,
    /// confirmed and trusted and built from source for this game, one per mod (the newest when a mod has two
    /// sources); an enabled mod without such a build is reported missing, and a mod that is off is never listed.
    /// Why: the engine loads exactly the libraries the index names, so a library of a mod the player turned off,
    /// or one built for another game API, must not be in it; a duplicate entry makes the whole index unwritable.
    #[test]
    fn the_index_lists_the_builds_of_the_enabled_source_mods_only() {
        let s = Setup::new("select", &["on_built", "on_unbuilt", "off_built", "on_stale"]);
        for id in ["on_built", "on_unbuilt", "off_built", "on_stale"] {
            s.enable(id);
        }
        // Off, with its consent and trust still recorded: only the switch keeps it out.
        let mut choices = mods::load_choices(&s.settings()).unwrap();
        choices.enabled.remove("off_built");
        mods::save_choices(&s.settings(), &choices).unwrap();
        let off = s.list().mods.into_iter().find(|m| m.manifest.id == "off_built").unwrap();
        assert!(!off.enabled && off.consented && off.trusted, "the switch alone keeps it out");
        s.build("on_built", "aa", "1.0", 10);
        s.build("on_built", "bb", "1.0", 20); // a newer build of another source of the same version
        s.build("off_built", "cc", "1.0", 10);
        s.build("on_stale", "dd", "0.9", 10);

        let out = write_native_index(&s.mods(), Some(&s.list()), Some(&s.cache), &target()).unwrap();
        assert_eq!(out.listed, ["on_built"]);
        assert_eq!(out.missing, ["on_stale", "on_unbuilt"]);
        assert_eq!(s.indexed(), [("on_built".to_owned(), "bb".to_owned())], "one entry, the newest build");
    }

    /// Behaviour: a launch with mods off (the original game), or without a build cache, still writes the index:
    /// empty, or with only what can load; enabled mods without a library are reported, never an error.
    /// Why: an index left over from an earlier launch would load a library the player did not choose this time,
    /// and a missing build must not stop the vanilla game from starting.
    #[test]
    fn a_launch_without_mods_or_builds_clears_the_index_and_goes_on() {
        let s = Setup::new("clear", &["on_built"]);
        s.enable("on_built");
        s.build("on_built", "aa", "1.0", 10);
        write_native_index(&s.mods(), Some(&s.list()), Some(&s.cache), &target()).unwrap();
        assert_eq!(s.indexed().len(), 1);

        let vanilla = write_native_index(&s.mods(), None, Some(&s.cache), &target()).unwrap();
        assert_eq!(vanilla, NativeLaunch::default());
        assert!(s.indexed().is_empty(), "the original game loads no library");

        let no_cache = write_native_index(&s.mods(), Some(&s.list()), None, &target()).unwrap();
        assert_eq!((no_cache.listed.len(), no_cache.missing), (0, vec!["on_built".to_owned()]));
        assert!(s.indexed().is_empty());

        let absent = s.root.join("no-mods-folder");
        assert_eq!(write_native_index(&absent, None, None, &target()), Ok(NativeLaunch::default()));
        assert!(!absent.exists(), "a launch does not create a mods folder it does not need");
    }

    /// Behaviour: a WASM-only launch reads no build and lists no library: the index of an earlier launch is
    /// removed, and every enabled package the profile refuses (the native one, and the content one that needs it)
    /// is named with its reason; a wasm package, and a native package that is off, are not. The same folder under
    /// compatibility indexes the built library as before.
    /// Why: a stale index would make the engine look for native code, and the player must see which mods this
    /// launch leaves out and why, before the game starts.
    #[test]
    fn a_wasm_only_launch_indexes_no_native_code_and_names_what_it_refuses() {
        use crate::mods_profile::ModsProfile;
        let s = Setup::new("wasm-only", &["nat", "off_nat"]);
        let head = |id: &str, kind: &str| {
            format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"{kind}\"\n")
        };
        let needs = head("needs", "content") + "[dependencies]\nnat = \"^1\"\n";
        fs::write(s.mods().join("needs.citymod"), package(&needs)).unwrap();
        fs::write(s.mods().join("guest.citymod"), package(&head("guest", "wasm"))).unwrap();
        for id in ["nat", "needs", "guest"] {
            s.enable(id);
        }
        s.build("nat", "aa", "1.0", 10);
        let index = s.mods().join(crate::native_build::index::INDEX_FILE);

        let compat =
            native_index_for(ModsProfile::Compatibility, &s.mods(), Some(&s.list()), Some(&s.cache), &target())
                .unwrap();
        assert_eq!((compat.listed.as_slice(), compat.refused.len()), (&["nat".to_owned()][..], 0));
        assert!(index.exists(), "compatibility writes the index as before");

        let wasm =
            native_index_for(ModsProfile::WasmOnly, &s.mods(), Some(&s.list()), Some(&s.cache), &target()).unwrap();
        assert!(wasm.listed.is_empty() && wasm.missing.is_empty(), "{wasm:?}");
        let refused: Vec<&str> = wasm.refused.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(refused, ["nat", "needs"]);
        assert!(wasm.refused.iter().all(|(_, why)| why.contains("WASM-only")), "{wasm:?}");
        assert!(!index.exists(), "the index of the earlier launch is gone");

        let vanilla = native_index_for(ModsProfile::WasmOnly, &s.mods(), None, Some(&s.cache), &target()).unwrap();
        assert_eq!(vanilla, NativeLaunch::default());
    }

    /// Behaviour: the launch writes the native index after the consent and preset steps and before it spawns
    /// the engine, in both kinds of profile.
    /// Why: written after the spawn, the engine would read the previous launch's index.
    #[test]
    fn the_launch_writes_the_index_before_it_starts_the_engine() {
        let src = include_str!("launch.rs");
        let launch = &src[src.find("    pub fn launch(").unwrap()..];
        let launch = &launch[..launch.find("\n    }\n").unwrap()];
        let spawn = launch.find("Command::new(&bin)").expect("the spawn");
        let writes: Vec<usize> = launch.match_indices("prepare_native_index(").map(|(i, _)| i).collect();
        assert_eq!(writes.len(), 2, "one write per kind of profile");
        assert!(writes.iter().all(|&w| w < spawn));
        assert!(launch.find("prepare_profile(").unwrap() < writes[1], "after the profile's mods are settled");
    }
}
