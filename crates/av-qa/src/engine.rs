//! The engine: what a script's `__call` reaches. It keeps the connections to the session hosts and live games of
//! this process, starts them on first use, and runs `qa.record`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::host::{Args, host_binary};
use crate::live::{self, LiveConn};
use crate::proto::{self, Conn, Record};
use crate::record::{self, RecordOptions};
use crate::script::{self, Limits, Outcome};
use crate::session::{self, StartOptions};

/// One process's view of the sessions and live games.
pub struct Engine {
    state: PathBuf,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    sessions: HashMap<String, Arc<Mutex<Conn>>>,
    lives: HashMap<String, Arc<Mutex<LiveConn>>>,
    /// Processes this engine started, waited for when they end.
    children: Vec<Child>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Default for Engine {
    fn default() -> Engine {
        Engine::new(proto::state_dir())
    }
}

impl Engine {
    pub fn new(state: PathBuf) -> Engine {
        Engine { state, inner: Mutex::new(Inner::default()) }
    }

    pub fn state_dir(&self) -> &Path {
        &self.state
    }

    /// Runs one script; `session` names the session behind the `game` global.
    pub fn execute(self: &Arc<Self>, code: &str, session: &str, limits: &Limits) -> Outcome {
        if let Err(e) = proto::check_name(session) {
            return Outcome { ok: false, logs: Vec::new(), answer: e };
        }
        let engine = self.clone();
        let call: script::CallFn = Box::new(move |op, args| engine.call(op, &args));
        script::run(code, &crate::api::prelude(session), call, limits)
    }

    /// One operation of a script.
    pub fn call(&self, op: &str, args: &Value) -> Result<Value, String> {
        self.reap();
        let list = args.as_array().cloned().unwrap_or_default();
        let a = Args(&list);
        match op {
            "session" => {
                let name = a.str(0, "session")?;
                let sop = a.str(1, "operation")?;
                let sargs = a.value(2);
                let conn = self.session(&name, &StartOptions::default(), false)?;
                let answer = lock(&conn).call(&sop, sargs.as_array().cloned().unwrap_or_default());
                if let Err(e) = &answer
                    && (e.starts_with("the connection broke") || e.starts_with("the process closed"))
                {
                    lock(&self.inner).sessions.remove(&name);
                    let log = proto::work_dir(&self.state, "session", &name).join("host.log");
                    return Err(format!(
                        "session {name} ended ({e}); the next call starts a new one. Its log ({}):\n{}",
                        log.display(),
                        session::log_tail(&log, 25)
                    ));
                }
                answer
            }
            "qa.open" => {
                let opts = StartOptions::from_json(&a.obj(1))?;
                self.session(&a.str(0, "session")?, &opts, true)?;
                Ok(Value::Null)
            }
            "qa.sessions" => Ok(self.sessions()),
            "qa.close" => self.close(&a.str(0, "name")?).map(Value::Bool),
            "live.open" => {
                let opts = StartOptions::from_json(&a.obj(1))?;
                self.live(&a.str(0, "name")?, Some(&opts))?;
                Ok(Value::Null)
            }
            "live" => {
                let name = a.str(0, "name")?;
                let lop = a.str(1, "operation")?;
                let largs = a.value(2).as_array().cloned().unwrap_or_default();
                let conn = self.live(&name, None)?;
                let answer = lock(&conn).op(&lop, &largs);
                if lop == "stop" {
                    self.close(&name)?;
                }
                answer
            }
            "qa.record" => self.record(&a),
            other => Err(format!("no operation {other:?}")),
        }
    }

    fn reap(&self) {
        lock(&self.inner).children.retain_mut(|c| matches!(c.try_wait(), Ok(None)));
    }

    /// The connection to a session, starting the host when none runs. `explicit` (qa.session) checks that a
    /// running session runs the binary the options name.
    fn session(&self, name: &str, opts: &StartOptions, explicit: bool) -> Result<Arc<Mutex<Conn>>, String> {
        proto::check_name(name)?;
        let wanted = || -> Result<PathBuf, String> {
            if let Some(b) = &opts.binary {
                return Ok(b.clone());
            }
            let target =
                opts.target_dir.clone().or_else(session::own_target_dir).ok_or("no target dir: pass targetDir")?;
            Ok(host_binary(&target, opts.profile()))
        };
        let mut inner = lock(&self.inner);
        let running = session::read_record(&self.state, "session", name);
        if let Some(record) = &running {
            if explicit && (opts.binary.is_some() || opts.target_dir.is_some()) {
                let want = wanted()?;
                if Path::new(&record.binary) != want {
                    return Err(format!(
                        "session {name} runs {}, not {}: qa.close({name:?}) first",
                        record.binary,
                        want.display()
                    ));
                }
            }
            if let Some(c) = inner.sessions.get(name) {
                return Ok(c.clone());
            }
            let conn = Conn::open(&record.socket).map_err(|e| format!("session {name}: {e}"))?;
            let conn = Arc::new(Mutex::new(conn));
            inner.sessions.insert(name.to_string(), conn.clone());
            return Ok(conn);
        }
        inner.sessions.remove(name);
        let binary = wanted()?;
        let target = opts.target_dir.clone().or_else(session::own_target_dir);
        let dir = proto::work_dir(&self.state, "session", name);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let repo = session::resolve_repo(opts.repo.as_deref(), target.as_deref())?;
        if opts.binary.is_none() {
            let target = target.clone().ok_or("no target dir: pass targetDir")?;
            let mode = opts.build.as_deref().unwrap_or("auto");
            session::ensure_built(
                &binary,
                mode,
                &repo,
                &target,
                "av-qa",
                "av-qa-host",
                opts.profile(),
                &dir.join("build.log"),
            )?;
        } else if !binary.is_file() {
            return Err(format!("no host binary at {}", binary.display()));
        }
        let socket = proto::socket_name(&self.state, "session", name);
        let record_path = proto::record_path(&self.state, "session", name);
        let log = dir.join("host.log");
        let mut cmd = Command::new(&binary);
        cmd.args(["--name", name, "--socket", &socket])
            .arg("--record")
            .arg(&record_path)
            .arg("--dir")
            .arg(&dir)
            .arg("--repo")
            .arg(&repo)
            .args(["--idle-secs", &opts.idle().as_secs().to_string()])
            .current_dir(&repo);
        if let Some(t) = &target {
            cmd.arg("--target-dir").arg(t);
        }
        if opts.deterministic == Some(false) {
            cmd.arg("--wallclock");
        }
        let mut child = session::spawn_detached(cmd, &log)?;
        let record = Record {
            name: name.to_string(),
            kind: "session".into(),
            pid: child.id(),
            socket: socket.clone(),
            binary: binary.display().to_string(),
            log: log.display().to_string(),
            started: proto::now_secs(),
        };
        session::write_record(&self.state, &record)?;
        let ready = session::wait_for_socket(&socket, &mut child, &log, Duration::from_secs(60))
            .and_then(|mut conn| conn.call("info", Vec::new()).map(|_| conn));
        match ready {
            Ok(conn) => {
                let conn = Arc::new(Mutex::new(conn));
                inner.sessions.insert(name.to_string(), conn.clone());
                inner.children.push(child);
                Ok(conn)
            }
            Err(e) => {
                proto::kill(child.id());
                let _ = child.wait();
                let _ = std::fs::remove_file(&record_path);
                Err(format!(
                    "session {name} did not start: {e}\nits log ({}):\n{}",
                    log.display(),
                    session::log_tail(&log, 25)
                ))
            }
        }
    }

    fn live(&self, name: &str, opts: Option<&StartOptions>) -> Result<Arc<Mutex<LiveConn>>, String> {
        proto::check_name(name)?;
        let mut inner = lock(&self.inner);
        if let Some(record) = session::read_record(&self.state, "live", name) {
            if let Some(c) = inner.lives.get(name) {
                return Ok(c.clone());
            }
            let conn = Arc::new(Mutex::new(live::connect(&self.state, &record)?));
            inner.lives.insert(name.to_string(), conn.clone());
            return Ok(conn);
        }
        inner.lives.remove(name);
        let Some(opts) = opts else {
            return Err(format!("no live game {name:?}: start it with qa.live({name:?})"));
        };
        let (conn, child) = live::start(&self.state, name, opts)?;
        let conn = Arc::new(Mutex::new(conn));
        inner.lives.insert(name.to_string(), conn.clone());
        inner.children.push(child);
        Ok(conn)
    }

    /// The running sessions and live games.
    pub fn sessions(&self) -> Value {
        let now = proto::now_secs();
        let rows: Vec<Value> = ["session", "live"]
            .iter()
            .flat_map(|kind| session::records(&self.state, kind))
            .map(|r| {
                json!({
                    "name": r.name, "kind": r.kind, "pid": r.pid, "binary": r.binary, "log": r.log,
                    "upSeconds": now.saturating_sub(r.started),
                })
            })
            .collect();
        Value::Array(rows)
    }

    /// Ends a session or live game this tool started; true if one ran.
    pub fn close(&self, name: &str) -> Result<bool, String> {
        proto::check_name(name)?;
        let mut closed = false;
        for kind in ["session", "live"] {
            let Some(record) = session::read_record(&self.state, kind, name) else { continue };
            let mut inner = lock(&self.inner);
            let quit = if kind == "session" {
                let conn = inner.sessions.remove(name);
                let conn = conn.map_or_else(|| Conn::open(&record.socket).map(|c| Arc::new(Mutex::new(c))), Ok);
                conn.ok().map(|c| lock(&c).call("close", Vec::new()).is_ok())
            } else {
                inner.lives.remove(name);
                Some(Conn::open(&record.socket).is_ok_and(|mut c| c.call_line(r#"{"cmd":"quit"}"#).is_ok()))
            };
            drop(inner);
            let deadline = Instant::now() + Duration::from_secs(if quit == Some(true) { 15 } else { 0 });
            while proto::alive(record.pid) && Instant::now() < deadline {
                self.reap();
                std::thread::sleep(Duration::from_millis(100));
            }
            if proto::alive(record.pid) {
                proto::kill(record.pid);
            }
            self.reap();
            let _ = std::fs::remove_file(proto::record_path(&self.state, kind, name));
            if !cfg!(windows) {
                let _ = std::fs::remove_file(&record.socket);
            }
            closed = true;
        }
        Ok(closed)
    }

    fn record(&self, a: &Args<'_>) -> Result<Value, String> {
        let name = a.str(0, "test name")?;
        let steps = a.value(1);
        let steps = steps.as_array().ok_or("steps must be a list (or a session: qa.record(name, game))")?;
        let o = a.obj(2);
        let text = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
        let opts = RecordOptions {
            run: o.get("run").and_then(Value::as_bool).unwrap_or(false),
            overwrite: o.get("overwrite").and_then(Value::as_bool).unwrap_or(false),
            behaviour: text("behaviour"),
            why: text("why"),
            target_dir: text("targetDir").map(PathBuf::from).or_else(session::own_target_dir),
        };
        let repo = session::resolve_repo(text("repo").as_deref().map(Path::new), opts.target_dir.as_deref())?;
        record::record(&repo, &name, steps, &opts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: an operation the engine does not know, a bad session name and a session that never ran are
    /// refused with a reason, and closing a session that does not run answers false. Why: port-only tooling.
    #[test]
    fn unknown_operations_and_names_are_refused() {
        let state = std::env::temp_dir().join(format!("av-qa-engine-test-{}", std::process::id()));
        let engine = Engine::new(state.clone());
        assert!(engine.call("qa.fly", &json!([])).unwrap_err().contains("no operation"));
        assert!(engine.call("session", &json!(["../x", "info", []])).unwrap_err().contains("bad name"));
        assert_eq!(engine.call("qa.close", &json!(["nobody"])).unwrap(), Value::Bool(false));
        assert!(engine.call("live", &json!(["nolive", "ping", []])).unwrap_err().contains("qa.live"));
        assert_eq!(engine.sessions(), json!([]));
        let _ = std::fs::remove_dir_all(&state);
    }
}
