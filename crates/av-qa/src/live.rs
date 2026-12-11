//! Live games: a hidden, muted avenue (`AVENUE_BACKGROUND=1 AVENUE_MUTE=1`) started with `AVENUE_QA_SOCKET`, driven
//! through the QA socket of crates/avenue/src/bin/avenue/qa.rs (one JSON command a line, `{"cmd": ...}`). It shows
//! what only the real window shows: the 3D, the frame as drawn, the camera. No real input reaches it.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::host::Args;
use crate::proto::{self, Record};
use crate::session::{self, StartOptions};

/// The operations of a live game, as the API's `Live` methods (api.d.ts) name them.
pub const LIVE_OPS: &[&str] = &[
    "ping",
    "listCities",
    "enterCity",
    "waitFrames",
    "screenshot",
    "click",
    "drag",
    "key",
    "zoom",
    "zoomTo",
    "pan",
    "rotate",
    "inspectUi",
    "inspectCity",
    "stop",
];

/// A connection to a live game.
pub struct LiveConn {
    conn: proto::Conn,
    pub dir: PathBuf,
    pub pid: u32,
}

/// The avenue binary of a target dir and profile.
pub fn app_binary(target_dir: &Path, profile: &str) -> PathBuf {
    target_dir.join(profile).join(format!("avenue{}", std::env::consts::EXE_SUFFIX))
}

/// Starts a hidden live game: its own empty mod folders (no mods of the owner's), the QA socket, the idle quit.
pub fn start(state: &Path, name: &str, opts: &StartOptions) -> Result<(LiveConn, Child), String> {
    let target = opts.target_dir.clone().or_else(session::own_target_dir).ok_or("no target dir: pass targetDir")?;
    let app = opts.binary.clone().unwrap_or_else(|| app_binary(&target, opts.profile()));
    if !app.is_file() {
        return Err(format!(
            "no avenue at {}: build it with `CARGO_TARGET_DIR={} tools/sc4 build -p avenue --release`, or pass app",
            app.display(),
            target.display()
        ));
    }
    let dir = proto::work_dir(state, "live", name);
    let socket = proto::socket_name(state, "live", name);
    if let Some(parent) = Path::new(&socket).parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let _ = std::fs::remove_file(&socket);
    let mods = dir.join("mods");
    let settings = dir.join("mod-settings");
    for d in [&mods, &settings] {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let mut cmd = Command::new(&app);
    cmd.env("AVENUE_BACKGROUND", "1")
        .env("AVENUE_MUTE", "1")
        .env("AVENUE_AUTOMATED", "1")
        .env("AVENUE_QA_SOCKET", &socket)
        .env("AVENUE_QA_IDLE_S", opts.idle().as_secs().to_string())
        .env("AVENUE_MODS", &mods)
        .env("AVENUE_MODS_SETTINGS", &settings)
        .env_remove("AVENUE_SECONDS");
    if let Some(gd) = av_test::game_data() {
        cmd.env("AVENUE_GAMEDATA", gd);
    }
    if let Some(city) = opts.enter_city {
        cmd.env("AVENUE_ENTER_CITY", city.to_string());
    }
    if let Some(repo) = app.ancestors().find_map(session::find_repo) {
        cmd.current_dir(repo);
    }
    let log = dir.join("avenue.log");
    let mut child = session::spawn_detached(cmd, &log)?;
    let record = Record {
        name: name.to_string(),
        kind: "live".into(),
        pid: child.id(),
        socket: socket.clone(),
        binary: app.display().to_string(),
        log: log.display().to_string(),
        started: proto::now_secs(),
    };
    session::write_record(state, &record)?;
    let conn = match session::wait_for_socket(&socket, &mut child, &log, Duration::from_secs(180)) {
        Ok(c) => c,
        Err(e) => {
            proto::kill(child.id());
            let _ = child.wait();
            let _ = std::fs::remove_file(proto::record_path(state, "live", name));
            return Err(format!("the live game did not start: {e}"));
        }
    };
    let pid = child.id();
    Ok((LiveConn { conn, dir, pid }, child))
}

/// Connects to a running live game of a record.
pub fn connect(state: &Path, record: &Record) -> Result<LiveConn, String> {
    let conn = proto::Conn::open(&record.socket).map_err(|e| format!("live game {}: {e}", record.name))?;
    Ok(LiveConn { conn, dir: proto::work_dir(state, "live", &record.name), pid: record.pid })
}

/// The socket command of one live operation.
pub fn command_of(op: &str, a: &Args<'_>, dir: &Path) -> Result<Value, String> {
    Ok(match op {
        "ping" => json!({ "cmd": "ping" }),
        "listCities" => json!({ "cmd": "list_cities" }),
        "enterCity" => match a.0.first() {
            Some(Value::String(name)) => json!({ "cmd": "enter_city", "name": name }),
            _ => json!({ "cmd": "enter_city", "index": a.int(0, "city index")? }),
        },
        "waitFrames" => json!({ "cmd": "wait_frames", "count": a.int(0, "count")? }),
        "screenshot" => {
            let path = a.opt_str(0).map_or_else(|| proto::numbered(&dir.join("shots"), "live", "png"), PathBuf::from);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            json!({ "cmd": "screenshot", "path": path.display().to_string() })
        }
        "click" => json!({
            "cmd": "click", "x": a.int(0, "x")?, "y": a.int(1, "y")?,
            "button": a.opt_str(2).unwrap_or_else(|| "left".into()),
        }),
        "drag" => {
            let (x1, y1) = a.pair(0, "from")?;
            let (x2, y2) = a.pair(1, "to")?;
            let o = a.obj(2);
            json!({
                "cmd": "drag", "x1": x1, "y1": y1, "x2": x2, "y2": y2,
                "steps": o.get("steps").and_then(Value::as_u64).unwrap_or(8),
                "button": o.get("button").and_then(Value::as_str).unwrap_or("left"),
            })
        }
        "key" => json!({ "cmd": "key", "key": a.str(0, "key")? }),
        "zoom" => json!({ "cmd": "zoom", "delta": a.int(0, "delta")? }),
        "zoomTo" => json!({ "cmd": "zoom_to", "level": a.int(0, "level")? }),
        "pan" => json!({ "cmd": "pan", "dx": a.int(0, "dx")?, "dy": a.int(1, "dy")? }),
        "rotate" => json!({ "cmd": "rotate", "dir": a.str(0, "dir")? }),
        "inspectUi" => json!({ "cmd": "inspect_ui" }),
        "inspectCity" => json!({ "cmd": "inspect_city" }),
        "stop" => json!({ "cmd": "quit" }),
        other => return Err(format!("no live operation {other:?}: {}", LIVE_OPS.join(", "))),
    })
}

/// What a script gets back from an answer.
fn result_of(op: &str, mut answer: Map<String, Value>) -> Value {
    answer.remove("ok");
    match op {
        "listCities" => answer.remove("cities").unwrap_or(Value::Null),
        "inspectUi" => answer.remove("windows").unwrap_or(Value::Null),
        "screenshot" => answer.remove("path").unwrap_or(Value::Null),
        "ping" | "inspectCity" => Value::Object(answer),
        _ => Value::Null,
    }
}

impl LiveConn {
    pub fn op(&mut self, op: &str, args: &[Value]) -> Result<Value, String> {
        let command = command_of(op, &Args(args), &self.dir)?;
        let answer = self.conn.call_line(&command.to_string())?;
        let answer: Value = serde_json::from_str(answer.trim())
            .map_err(|e| format!("a bad answer from the live game ({e}): {answer}"))?;
        let Value::Object(answer) = answer else { return Err(format!("a bad answer from the live game: {answer}")) };
        if answer.get("ok").and_then(Value::as_bool) != Some(true) {
            let why = answer.get("error").and_then(Value::as_str).unwrap_or("failed");
            return Err(format!("{op}: {why}"));
        }
        Ok(result_of(op, answer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: each live method becomes the socket command the game's QA mode documents (`snake_case` names,
    /// x/y/x1.. fields), and a screenshot without a path gets a numbered one in the live game's folder. Why:
    /// port-only tooling; the wire format is the one of crates/avenue/src/bin/avenue/qa.rs.
    #[test]
    fn live_methods_become_socket_commands() {
        let dir = std::env::temp_dir().join(format!("av-qa-live-test-{}", std::process::id()));
        let c = |op: &str, args: Value| command_of(op, &Args(args.as_array().unwrap()), &dir).unwrap();
        assert_eq!(c("zoomTo", json!([3])), json!({ "cmd": "zoom_to", "level": 3 }));
        assert_eq!(c("click", json!([10, 20])), json!({ "cmd": "click", "x": 10, "y": 20, "button": "left" }));
        assert_eq!(
            c("drag", json!([[1, 2], [3, 4], { "steps": 2 }])),
            json!({ "cmd": "drag", "x1": 1, "y1": 2, "x2": 3, "y2": 4, "steps": 2, "button": "left" })
        );
        assert_eq!(c("enterCity", json!(["Alpha"])), json!({ "cmd": "enter_city", "name": "Alpha" }));
        assert_eq!(c("enterCity", json!([21])), json!({ "cmd": "enter_city", "index": 21 }));
        let shot = c("screenshot", json!([]));
        assert!(shot["path"].as_str().unwrap().ends_with("live-1.png"));
        assert!(command_of("fly", &Args(&[]), &dir).is_err());
        for op in LIVE_OPS {
            assert!(crate::api::API_DTS.contains(&format!(" {op}(")), "api.d.ts has no Live.{op}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
