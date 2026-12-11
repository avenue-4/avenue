//! Running native builds: one at a time, cancellable, bounded in time, and with every process they start ended
//! with them.
//!
//! A build goes through [`Progress::Verifying`] (the signature, before anything else), then either finds the
//! library in the cache ([`Progress::Done`] with `cached`) or unpacks the source into a fresh staging directory,
//! checks it against the policy, runs `cargo build --offline --locked --release` and promotes the library into the
//! cache. Whatever happens, the staging directory is removed, so a failed or cancelled build never reaches `cache/`.
//!
//! cargo runs as the leader of its own process group (a new session on Unix) or inside a Job Object that kills
//! everything in it when closed (Windows), so cancelling or timing out ends cargo, rustc, build scripts and anything
//! they started.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::cache::{BuildKey, BuildRecord, CACHE_FORMAT, Cache, now_secs};
use super::extract::{ExtractError, Limits, extract_package};
use super::policy::{self, BuildPlan};
use super::toolchain::Toolchain;
use super::verify::{KeyRing, SourceListing, VerifyError, file_sha256, verify_source};
use super::{BuildEvent, FailReason, Progress};

/// The longest a build may run.
pub const TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// How long the process tree gets to stop after it is asked to, before it is killed.
#[cfg(unix)]
const KILL_GRACE: Duration = Duration::from_secs(3);
/// The largest build log kept.
const LOG_CAP: u64 = 4 << 20;
/// The log lines a failure event carries.
const LOG_TAIL_LINES: usize = 60;
/// The largest part of a log [`NativeBuilds::read_log`] returns.
const READ_LOG_CAP: u64 = 64 << 10;
/// The fewest milliseconds between two compiling events.
const EVENT_INTERVAL: Duration = Duration::from_millis(100);

/// Asks a running build (or install) to stop.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Every process a spawned command started.
#[derive(Debug)]
pub struct ProcessTree {
    #[cfg(unix)]
    pgid: libc::pid_t,
    #[cfg(windows)]
    job: windows_job::Job,
}

/// Spawns `cmd` as the root of a new process tree that [`kill_tree`] ends as a whole.
pub fn spawn_tree(cmd: &mut Command) -> io::Result<(Child, ProcessTree)> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: `setsid` and `setpriority` are async-signal-safe and touch nothing of the parent.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                // A lower priority keeps the game and the launcher responsive while a build runs.
                libc::setpriority(libc::PRIO_PROCESS, 0, 10);
                Ok(())
            });
        }
        let child = cmd.spawn()?;
        let pgid = child.id() as libc::pid_t;
        Ok((child, ProcessTree { pgid }))
    }
    #[cfg(windows)]
    {
        windows_job::spawn(cmd)
    }
}

/// Ends every process of `tree`: asked first, then killed after [`KILL_GRACE`]. `child` (the root) is reaped.
pub fn kill_tree(tree: &ProcessTree, child: &mut Child) {
    #[cfg(unix)]
    {
        // SAFETY: plain syscalls on a process group id this module created.
        let alive = || unsafe { libc::killpg(tree.pgid, 0) } == 0;
        unsafe { libc::killpg(tree.pgid, libc::SIGTERM) };
        let deadline = Instant::now() + KILL_GRACE;
        loop {
            // The root must be reaped, or its zombie keeps the group alive.
            let _ = child.try_wait();
            if !alive() {
                break;
            }
            if Instant::now() >= deadline {
                unsafe { libc::killpg(tree.pgid, libc::SIGKILL) };
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = child.wait();
    }
    #[cfg(windows)]
    {
        tree.job.terminate();
        if child.try_wait().ok().flatten().is_none() {
            let _ = child.kill();
        }
        let _ = child.wait();
    }
}

#[cfg(windows)]
mod windows_job {
    //! A Job Object that kills every process in it when it is closed or terminated.

    use std::io;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command};

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
        TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{
        BELOW_NORMAL_PRIORITY_CLASS, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_SUSPENDED, OpenThread,
        ResumeThread, THREAD_SUSPEND_RESUME,
    };

    use super::ProcessTree;

    #[derive(Debug)]
    pub struct Job(HANDLE);

    // SAFETY: a job handle may be used and closed from any thread.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        fn new() -> io::Result<Self> {
            // SAFETY: plain Win32 calls; the handle is owned by the returned value.
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return Err(io::Error::last_os_error());
                }
                let job = Self(handle);
                let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    job.0,
                    JobObjectExtendedLimitInformation,
                    (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if ok == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(job)
            }
        }

        pub fn terminate(&self) {
            // SAFETY: a valid job handle.
            unsafe { TerminateJobObject(self.0, 1) };
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: the handle is owned; closing it kills whatever is still in the job.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// Resumes every thread of the suspended process `pid`.
    fn resume(pid: u32) -> io::Result<()> {
        // SAFETY: plain Win32 calls on handles closed before returning.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
            let mut resumed = 0;
            let mut more = Thread32First(snapshot, &mut entry) != 0;
            while more {
                if entry.th32OwnerProcessID == pid {
                    let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                    if !thread.is_null() {
                        if ResumeThread(thread) != u32::MAX {
                            resumed += 1;
                        }
                        CloseHandle(thread);
                    }
                }
                more = Thread32Next(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
            if resumed == 0 { Err(io::Error::other("the build process could not be started")) } else { Ok(()) }
        }
    }

    /// Spawns `cmd` suspended, puts it in a new job, then lets it run: nothing it starts can escape the job.
    pub fn spawn(cmd: &mut Command) -> io::Result<(Child, ProcessTree)> {
        let job = Job::new()?;
        cmd.creation_flags(
            CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | BELOW_NORMAL_PRIORITY_CLASS | CREATE_SUSPENDED,
        );
        let mut child = cmd.spawn()?;
        // SAFETY: the child's process handle is valid while `child` lives.
        let assigned = unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle() as HANDLE) } != 0;
        let started = if assigned { resume(child.id()) } else { Err(io::Error::last_os_error()) };
        if let Err(e) = started {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok((child, ProcessTree { job }))
    }
}

/// Turns one line of cargo's `--message-format=json` output into progress: a finished compilation unit counts one
/// of `total`, and the end of the build means linking is done.
pub(crate) fn parse_progress(line: &str, total: u32, done: &mut u32) -> Option<Progress> {
    let value: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    match value.get("reason")?.as_str()? {
        "compiler-artifact" => {
            *done = (*done + 1).min(total);
            let unit = value.pointer("/target/name").and_then(|n| n.as_str()).unwrap_or_default().to_owned();
            Some(Progress::Compiling { done: *done, total, unit })
        }
        "build-finished" => Some(Progress::Linking),
        _ => None,
    }
}

/// What to build.
#[derive(Clone, Debug)]
pub struct BuildRequest {
    /// The downloaded source package.
    pub package: PathBuf,
    /// Its signed listing (which names the mod and version).
    pub listing: SourceListing,
    /// The installed engine's mod API line.
    pub api_line: String,
    /// The installed engine's native ABI.
    pub native_abi: u32,
    /// The target triple to build for (the toolchain's host).
    pub target: String,
}

/// `start_native_build`'s answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct BuildTicket {
    pub build_id: u64,
    pub cached: bool,
}

/// Why a build could not even start.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuildError {
    pub reason: FailReason,
    pub message: String,
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.reason)
    }
}

impl std::error::Error for BuildError {}

/// Receives the events of every build.
pub type Emit = Arc<dyn Fn(BuildEvent) + Send + Sync>;

/// One build the registry knows about.
struct Job {
    digest: String,
    cancel: CancelToken,
    finished: Mutex<Option<Progress>>,
    ended: Condvar,
}

impl Job {
    fn finish(&self, progress: Progress) {
        *self.finished.lock().unwrap_or_else(|e| e.into_inner()) = Some(progress);
        self.ended.notify_all();
    }
}

/// The native builds of this launcher: the cache and every build started since launch.
pub struct NativeBuilds {
    cache: Cache,
    keys: KeyRing,
    limits: Limits,
    timeout: Duration,
    next: AtomicU64,
    jobs: Mutex<HashMap<u64, Arc<Job>>>,
    /// Held by the build that runs cargo: one compile at a time.
    gate: Mutex<()>,
    spawns: AtomicU64,
}

impl NativeBuilds {
    /// The builds under `root` (`<data>/NativeBuilds`), trusting `keys` for source signatures.
    pub fn new(root: &Path, keys: KeyRing) -> io::Result<Self> {
        Ok(Self {
            cache: Cache::new(root)?,
            keys,
            limits: Limits::default(),
            timeout: TIMEOUT,
            next: AtomicU64::new(1),
            jobs: Mutex::new(HashMap::new()),
            gate: Mutex::new(()),
            spawns: AtomicU64::new(0),
        })
    }

    /// Replaces the time limit of builds started from now on.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn cache(&self) -> &Cache {
        &self.cache
    }

    /// How many times cargo was started.
    pub fn spawn_count(&self) -> u64 {
        self.spawns.load(Ordering::SeqCst)
    }

    fn job(&self, build_id: u64) -> Option<Arc<Job>> {
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).get(&build_id).cloned()
    }

    /// Checks the source's signature, then returns the cached build or starts building it in the background.
    ///
    /// `toolchain` is only needed when there is no cached build. Every event of the build goes to `emit`; the last
    /// one is `Done`, `Failed` or `Cancelled`.
    pub fn start_build(
        self: &Arc<Self>,
        req: BuildRequest,
        toolchain: Option<Toolchain>,
        emit: Emit,
    ) -> Result<BuildTicket, BuildError> {
        let build_id = self.next.fetch_add(1, Ordering::SeqCst);
        let (mod_id, version) = (req.listing.id.clone(), req.listing.version.clone());
        let send = {
            let emit = emit.clone();
            let (mod_id, version) = (mod_id.clone(), version.clone());
            move |progress: Progress| {
                emit(BuildEvent { build_id, mod_id: mod_id.clone(), version: version.clone(), progress })
            }
        };
        let refuse = |job: Option<&Job>, reason: FailReason, message: String| {
            let failed = Progress::Failed { reason, log_tail: message.clone() };
            send(failed.clone());
            if let Some(job) = job {
                job.finish(failed);
            }
            Err(BuildError { reason, message })
        };

        send(Progress::Verifying);
        if let Err(e) = verify_source(&req.package, &req.listing, &self.keys) {
            let reason = if matches!(e, VerifyError::Io(_)) { FailReason::Io } else { FailReason::Signature };
            return refuse(None, reason, e.to_string());
        }
        if req.listing.abi != req.native_abi {
            return refuse(
                None,
                FailReason::Policy,
                format!("the mod is built for native ABI {}, the game speaks {}", req.listing.abi, req.native_abi),
            );
        }
        let key = BuildKey {
            source_sha256: req.listing.sha256.clone(),
            api_line: req.api_line.clone(),
            abi: req.native_abi,
            target: req.target.clone(),
        };
        let job = Arc::new(Job {
            digest: key.digest(),
            cancel: CancelToken::default(),
            finished: Mutex::new(None),
            ended: Condvar::new(),
        });
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).insert(build_id, job.clone());

        if let Some(found) = self.cache.lookup(&key) {
            let done = Progress::Done { library: found.library.to_string_lossy().into_owned(), cached: true };
            send(done.clone());
            job.finish(done);
            return Ok(BuildTicket { build_id, cached: true });
        }
        let toolchain = match toolchain {
            Some(tc) if tc.ready() => tc,
            Some(tc) => {
                let why = format!("the system linker is missing: {:?}", tc.linker);
                return refuse(Some(&job), FailReason::Toolchain, why);
            }
            None => return refuse(Some(&job), FailReason::Toolchain, "no Rust compiler is installed".into()),
        };

        let builds = self.clone();
        std::thread::Builder::new()
            .name(format!("native-build-{build_id}"))
            .spawn(move || {
                let mut events = Throttle::new(&send);
                let end = builds.run(&job, &req, &toolchain, &key, &mut events);
                send(end.clone());
                job.finish(end);
            })
            .map_err(|e| BuildError { reason: FailReason::Io, message: e.to_string() })?;
        Ok(BuildTicket { build_id, cached: false })
    }

    /// Asks the build `build_id` to stop; `false` when there is no such running build.
    pub fn cancel_build(&self, build_id: u64) -> bool {
        match self.job(build_id) {
            Some(job) if job.finished.lock().unwrap_or_else(|e| e.into_inner()).is_none() => {
                job.cancel.cancel();
                true
            }
            _ => false,
        }
    }

    /// Waits up to `timeout` for the build `build_id` to end, and returns how it ended.
    pub fn wait(&self, build_id: u64, timeout: Duration) -> Option<Progress> {
        let job = self.job(build_id)?;
        let guard = job.finished.lock().unwrap_or_else(|e| e.into_inner());
        let (guard, _) =
            job.ended.wait_timeout_while(guard, timeout, |f| f.is_none()).unwrap_or_else(|e| e.into_inner());
        guard.clone()
    }

    /// The end of the log of the build `build_id` (at most 64 KiB).
    pub fn read_log(&self, build_id: u64) -> io::Result<String> {
        let job = self.job(build_id).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such build"))?;
        self.read_log_digest(&job.digest)
    }

    /// The end of the last log of the build named `digest` (at most 64 KiB).
    pub fn read_log_digest(&self, digest: &str) -> io::Result<String> {
        if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a build digest"));
        }
        let mut file = File::open(self.log_path(digest))?;
        let len = file.metadata()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(READ_LOG_CAP)))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn log_path(&self, digest: &str) -> PathBuf {
        self.cache.logs_dir().join(format!("{digest}.log"))
    }

    /// The whole build after the signature check; returns its last event.
    fn run(
        &self,
        job: &Job,
        req: &BuildRequest,
        tc: &Toolchain,
        key: &BuildKey,
        events: &mut Throttle<'_>,
    ) -> Progress {
        let mut log = match Log::create(&self.log_path(&job.digest)) {
            Ok(log) => log,
            Err(e) => return failed_io(e, String::new()),
        };
        log.line(&format!(
            "building {} {} for {} with {}",
            req.listing.id, req.listing.version, key.target, tc.version_line
        ));

        // One compile at a time; a build cancelled while it waits never starts.
        let _turn = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        if job.cancel.is_cancelled() {
            return Progress::Cancelled;
        }
        let staging = match self.cache.stage() {
            Ok(staging) => staging,
            Err(e) => return failed_io(e, log.tail()),
        };

        events.send(Progress::Extracting);
        let extracted = match extract_package(&req.package, &staging.dir().join("x"), &req.listing, &self.limits) {
            Ok(ex) => ex,
            Err(ExtractError::Io(e)) => {
                log.line(&format!("unpacking failed: {e}"));
                return Progress::Failed { reason: FailReason::Io, log_tail: log.tail() };
            }
            Err(e) => {
                log.line(&e.to_string());
                return Progress::Failed { reason: FailReason::Policy, log_tail: log.tail() };
            }
        };

        events.send(Progress::Resolving);
        let plan = match policy::plan(&extracted, tc, staging.dir(), &key.target) {
            Ok(plan) => plan,
            Err(e) => {
                log.line(&format!("refused by the native mod policy: {e}"));
                return Progress::Failed { reason: FailReason::Policy, log_tail: log.tail() };
            }
        };
        for config in policy::ancestor_configs(staging.dir()) {
            log.line(&format!("warning: cargo also reads {}", config.display()));
        }
        if job.cancel.is_cancelled() {
            return Progress::Cancelled;
        }

        // One unit per locked package; the lock lists the mod itself too.
        let total = (plan.locked.len() as u32).max(1);
        events.send(Progress::Compiling { done: 0, total, unit: plan.package.clone() });
        let outcome = self.run_cargo(&plan, &job.cancel, &mut log, events, total);
        match outcome {
            Ok(Ended::Exited(status)) if status.success() => {}
            Ok(Ended::Exited(status)) => {
                log.line(&format!("cargo exited with {status}"));
                return Progress::Failed { reason: FailReason::Compile, log_tail: log.tail() };
            }
            Ok(Ended::Cancelled) => {
                log.line("cancelled");
                return Progress::Cancelled;
            }
            Ok(Ended::TimedOut) => {
                log.line(&format!("stopped after {} seconds", self.timeout.as_secs()));
                return Progress::Failed { reason: FailReason::Timeout, log_tail: log.tail() };
            }
            Err(e) => {
                log.line(&format!("cargo could not be started: {e}"));
                let reason = if e.kind() == io::ErrorKind::NotFound { FailReason::Toolchain } else { FailReason::Io };
                return Progress::Failed { reason, log_tail: log.tail() };
            }
        }

        let built = plan.library_path();
        if !fs::symlink_metadata(&built).is_ok_and(|m| m.file_type().is_file()) {
            log.line(&format!("cargo succeeded but {} is missing", built.display()));
            return Progress::Failed { reason: FailReason::Compile, log_tail: log.tail() };
        }
        events.send(Progress::Linking);
        events.send(Progress::Promoting);
        let library_sha256 = match file_sha256(&built, u64::MAX - 1) {
            Ok(sha) => sha,
            Err(e) => {
                log.line(&e.to_string());
                return Progress::Failed { reason: FailReason::Io, log_tail: log.tail() };
            }
        };
        let now = now_secs();
        let record = BuildRecord {
            format: CACHE_FORMAT,
            key: key.clone(),
            mod_id: req.listing.id.clone(),
            version: req.listing.version.clone(),
            toolchain: tc.version_line.clone(),
            built_at: now,
            library: policy::library_file_name(&plan.lib, &plan.target),
            library_sha256,
            last_used: now,
        };
        match self.cache.promote(staging, key, record, &built) {
            Ok(cached) => {
                log.line(&format!("saved {}", cached.library.display()));
                Progress::Done { library: cached.library.to_string_lossy().into_owned(), cached: false }
            }
            Err(e) => {
                log.line(&format!("the build could not be saved: {e}"));
                failed_io(e, log.tail())
            }
        }
    }

    fn run_cargo(
        &self,
        plan: &BuildPlan,
        cancel: &CancelToken,
        log: &mut Log,
        events: &mut Throttle<'_>,
        total: u32,
    ) -> io::Result<Ended> {
        let staging = plan.config_path.parent().unwrap_or(&plan.crate_dir).to_path_buf();
        for dir in ["tmp", "home", "ch"] {
            fs::create_dir_all(staging.join(dir))?;
        }
        let mut cmd = Command::new(&plan.cargo);
        cmd.args(&plan.args)
            .env_clear()
            .envs(plan.env.iter().map(|(k, v)| (k, v)))
            .current_dir(&staging)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        log.line(&format!(
            "{} {}",
            plan.cargo.display(),
            plan.args.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ")
        ));
        let (mut child, tree) = spawn_tree(&mut cmd)?;
        self.spawns.fetch_add(1, Ordering::SeqCst);

        let (tx, rx) = mpsc::channel::<(bool, String)>();
        for (is_stdout, stream) in [
            (true, child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>)),
            (false, child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>)),
        ] {
            let Some(stream) = stream else { continue };
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match reader.read_until(b'\n', &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let line = String::from_utf8_lossy(&buf).trim_end().to_owned();
                            if tx.send((is_stdout, line)).is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }
        drop(tx);

        let deadline = Instant::now() + self.timeout;
        let mut done = 0;
        let mut exited: Option<(ExitStatus, Instant)> = None;
        let ended = loop {
            if cancel.is_cancelled() {
                break Ended::Cancelled;
            }
            if Instant::now() >= deadline {
                break Ended::TimedOut;
            }
            match rx.recv_timeout(Duration::from_millis(25)) {
                Ok((true, line)) => match parse_progress(&line, total, &mut done) {
                    Some(Progress::Linking) => log.line("cargo: build finished"),
                    Some(progress) => events.send(progress),
                    None if line.starts_with('{') => {}
                    None => log.line(&line),
                },
                Ok((false, line)) => log.line(&line),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if let Some((status, _)) = exited {
                        break Ended::Exited(status);
                    }
                    if let Some(status) = child.try_wait()? {
                        break Ended::Exited(status);
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if exited.is_none()
                && let Some(status) = child.try_wait()?
            {
                exited = Some((status, Instant::now()));
            }
            // A process cargo left behind may hold the pipes open; it does not hold the build up for long.
            if let Some((status, at)) = exited
                && at.elapsed() > Duration::from_secs(2)
            {
                break Ended::Exited(status);
            }
        };
        // Whatever happened, nothing the build started outlives it.
        kill_tree(&tree, &mut child);
        while let Ok((_, line)) = rx.try_recv() {
            if !line.starts_with('{') {
                log.line(&line);
            }
        }
        Ok(ended)
    }
}

enum Ended {
    Exited(ExitStatus),
    Cancelled,
    TimedOut,
}

fn failed_io(e: io::Error, log_tail: String) -> Progress {
    let reason = if e.kind() == io::ErrorKind::StorageFull { FailReason::Disk } else { FailReason::Io };
    let log_tail = if log_tail.is_empty() { e.to_string() } else { log_tail };
    Progress::Failed { reason, log_tail }
}

/// Sends progress, at most one compiling step per [`EVENT_INTERVAL`] (the last one always goes through).
struct Throttle<'a> {
    send: &'a (dyn Fn(Progress) + Send + Sync),
    last_compiling: Option<Instant>,
}

impl<'a> Throttle<'a> {
    fn new(send: &'a (dyn Fn(Progress) + Send + Sync)) -> Self {
        Self { send, last_compiling: None }
    }

    fn send(&mut self, progress: Progress) {
        if let Progress::Compiling { done, total, .. } = &progress {
            let now = Instant::now();
            let recent = self.last_compiling.is_some_and(|at| now.duration_since(at) < EVENT_INTERVAL);
            if recent && done < total {
                return;
            }
            self.last_compiling = Some(now);
        }
        (self.send)(progress);
    }
}

/// A build log on disk, capped at [`LOG_CAP`], with its last lines kept for the failure event.
struct Log {
    file: File,
    written: u64,
    tail: VecDeque<String>,
}

impl Log {
    fn create(path: &Path) -> io::Result<Self> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        Ok(Self { file: File::create(path)?, written: 0, tail: VecDeque::new() })
    }

    fn line(&mut self, line: &str) {
        if self.tail.len() == LOG_TAIL_LINES {
            self.tail.pop_front();
        }
        self.tail.push_back(line.to_owned());
        if self.written >= LOG_CAP {
            return;
        }
        let bytes = format!("{line}\n");
        let room = (LOG_CAP - self.written) as usize;
        let cut = &bytes.as_bytes()[..bytes.len().min(room)];
        if self.file.write_all(cut).is_ok() {
            self.written += cut.len() as u64;
        }
    }

    fn tail(&self) -> String {
        self.tail.iter().map(String::as_str).collect::<Vec<_>>().join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("avenue-nb-job-{name}-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_progress_parser_counts_compiler_artifacts() {
        let mut done = 0;
        let artifact = |name: &str| {
            format!(r#"{{"reason":"compiler-artifact","package_id":"x","target":{{"name":"{name}","kind":["lib"]}}}}"#)
        };
        assert_eq!(
            parse_progress(&artifact("serde"), 3, &mut done),
            Some(Progress::Compiling { done: 1, total: 3, unit: "serde".into() })
        );
        assert_eq!(parse_progress(r#"{"reason":"build-script-executed"}"#, 3, &mut done), None);
        assert_eq!(parse_progress("   Compiling serde v1.0.0", 3, &mut done), None);
        assert_eq!(parse_progress(r#"{"no_reason":1}"#, 3, &mut done), None);
        assert_eq!(
            parse_progress(&artifact("hello"), 3, &mut done),
            Some(Progress::Compiling { done: 2, total: 3, unit: "hello".into() })
        );
        // More artifacts than expected (build scripts count too) never go past the total.
        parse_progress(&artifact("a"), 3, &mut done);
        assert_eq!(
            parse_progress(&artifact("b"), 3, &mut done),
            Some(Progress::Compiling { done: 3, total: 3, unit: "b".into() })
        );
        assert_eq!(
            parse_progress(r#"{"reason":"build-finished","success":true}"#, 3, &mut done),
            Some(Progress::Linking)
        );
    }

    #[test]
    fn compiling_events_are_throttled_but_the_last_goes_through() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let send = move |p: Progress| sink.lock().unwrap().push(p);
        let mut throttle = Throttle::new(&send);
        for done in 1..=50 {
            throttle.send(Progress::Compiling { done, total: 50, unit: format!("u{done}") });
        }
        throttle.send(Progress::Linking);
        let seen = seen.lock().unwrap();
        assert!(seen.len() < 10, "{} events", seen.len());
        assert_eq!(seen[0], Progress::Compiling { done: 1, total: 50, unit: "u1".into() });
        assert_eq!(seen[seen.len() - 2], Progress::Compiling { done: 50, total: 50, unit: "u50".into() });
        assert_eq!(seen[seen.len() - 1], Progress::Linking);
    }

    #[test]
    fn the_log_is_capped_and_keeps_its_tail() {
        let dir = scratch("log");
        let path = dir.join("x.log");
        let mut log = Log::create(&path).unwrap();
        let long = "x".repeat(1024);
        for i in 0..(LOG_CAP / 1024 + 100) {
            log.line(&format!("{i} {long}"));
        }
        log.line("error[E0308]: mismatched types");
        assert_eq!(fs::metadata(&path).unwrap().len(), LOG_CAP);
        let tail = log.tail();
        assert_eq!(tail.lines().count(), LOG_TAIL_LINES);
        assert!(tail.ends_with("error[E0308]: mismatched types"));
    }

    #[test]
    fn a_cancel_token_is_shared() {
        let token = CancelToken::default();
        let copy = token.clone();
        assert!(!copy.is_cancelled());
        token.cancel();
        assert!(copy.is_cancelled());
    }

    #[cfg(unix)]
    fn alive(pid: i32) -> bool {
        // SAFETY: signal 0 only checks that the process exists.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    /// A fake cargo that starts a grandchild, both waiting long; the tree ends as a whole.
    #[cfg(unix)]
    #[test]
    fn cancel_kills_the_cargo_process_tree() {
        let dir = scratch("tree");
        let pids = dir.join("pids");
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c").arg(format!("sleep 600 & echo $$ $! > {}; wait", pids.display()));
        let (mut child, tree) = spawn_tree(&mut cmd).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let text = loop {
            if let Ok(text) = fs::read_to_string(&pids)
                && text.ends_with('\n')
            {
                break text;
            }
            assert!(Instant::now() < deadline, "the fake cargo never started");
            std::thread::sleep(Duration::from_millis(10));
        };
        let ids: Vec<i32> = text.split_whitespace().map(|p| p.parse().unwrap()).collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.iter().all(|&p| alive(p)));
        // The tree is its own session: the grandchild shares the root's group, not the test's.
        assert_eq!(unsafe { libc::getpgid(ids[1]) }, ids[0]);
        assert_ne!(unsafe { libc::getpgid(0) }, ids[0]);

        // A tree that stops when asked ends well before the grace period runs out.
        let started = Instant::now();
        kill_tree(&tree, &mut child);
        assert!(started.elapsed() < KILL_GRACE, "{:?}", started.elapsed());
        let gone = Instant::now() + Duration::from_secs(5);
        while ids.iter().any(|&p| alive(p)) && Instant::now() < gone {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive(ids[0]) && !alive(ids[1]), "a process of the tree survived: {ids:?}");
    }

    /// A process that ignores the polite request is killed after the grace period.
    #[cfg(unix)]
    #[test]
    fn a_tree_that_ignores_sigterm_is_killed() {
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c").arg("trap '' TERM; while true; do sleep 1; done");
        let (mut child, tree) = spawn_tree(&mut cmd).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let pid = child.id() as i32;
        let started = Instant::now();
        kill_tree(&tree, &mut child);
        assert!(started.elapsed() >= KILL_GRACE - Duration::from_millis(100));
        assert!(started.elapsed() < KILL_GRACE + Duration::from_secs(3));
        assert!(!alive(pid));
    }

    fn builds(name: &str) -> Arc<NativeBuilds> {
        Arc::new(NativeBuilds::new(&scratch(name), KeyRing::empty()).unwrap())
    }

    fn request(package: PathBuf) -> BuildRequest {
        BuildRequest {
            package,
            listing: SourceListing { id: "m".into(), version: "1.0.0".into(), ..SourceListing::default() },
            api_line: "1.0".into(),
            native_abi: 1,
            target: "aarch64-apple-darwin".into(),
        }
    }

    #[test]
    fn an_unsigned_source_is_refused_before_anything_runs() {
        let b = builds("unsigned");
        let dir = scratch("unsigned-pkg");
        fs::write(dir.join("p.tar.gz"), b"x").unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let err = b
            .start_build(
                request(dir.join("p.tar.gz")),
                None,
                Arc::new(move |e: BuildEvent| sink.lock().unwrap().push(e)),
            )
            .unwrap_err();
        assert_eq!(err.reason, FailReason::Signature);
        let events = events.lock().unwrap();
        assert_eq!(events[0].progress, Progress::Verifying);
        assert!(matches!(events[1].progress, Progress::Failed { reason: FailReason::Signature, .. }));
        assert_eq!(events[1].mod_id, "m");
        assert_eq!(b.spawn_count(), 0);
        assert!(!b.cancel_build(events[0].build_id));
        assert!(fs::read_dir(b.cache().cache_dir()).unwrap().next().is_none());
    }

    #[test]
    fn unknown_builds_cannot_be_cancelled_or_read() {
        let b = builds("unknown");
        assert!(!b.cancel_build(42));
        assert_eq!(b.read_log(42).unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(b.read_log_digest("../../etc/passwd").unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert_eq!(b.wait(42, Duration::from_millis(1)), None);
    }

    #[test]
    fn a_timeout_reports_failed_timeout() {
        // `run_cargo` with a fake cargo that never ends and a short limit.
        let dir = scratch("timeout");
        let b = NativeBuilds::new(&dir, KeyRing::empty()).unwrap().with_timeout(Duration::from_millis(500));
        let (program, args): (PathBuf, Vec<std::ffi::OsString>) = if cfg!(windows) {
            ("cmd".into(), vec!["/C".into(), "ping -n 60 127.0.0.1 >NUL".into()])
        } else {
            ("/bin/sh".into(), vec!["-c".into(), "echo compiling >&2; sleep 60".into()])
        };
        let plan = BuildPlan {
            crate_dir: dir.clone(),
            package: "p".into(),
            lib: "p".into(),
            target: "t".into(),
            locked: vec![],
            cargo_config: String::new(),
            config_path: dir.join("cargo-config.toml"),
            cargo: program,
            args,
            env: std::env::vars_os().collect(),
            target_dir: dir.join("t"),
        };
        let mut log = Log::create(&dir.join("x.log")).unwrap();
        let send = |_: Progress| {};
        let mut events = Throttle::new(&send);
        let started = Instant::now();
        let ended = b.run_cargo(&plan, &CancelToken::default(), &mut log, &mut events, 1).unwrap();
        assert!(matches!(ended, Ended::TimedOut));
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
        assert_eq!(b.spawn_count(), 1);
        #[cfg(unix)]
        assert!(log.tail().contains("compiling"), "{}", log.tail());
    }
}
