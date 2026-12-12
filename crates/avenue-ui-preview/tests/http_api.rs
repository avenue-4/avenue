//! The preview's HTTP API end to end: a real server on a port the system picks, the real engine behind it (Blitz and
//! the Console theme), and a plain socket for a client. Also the command line's batch mode and the binary itself.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use avenue_ui_preview::Engine;
use avenue_ui_preview::api::EngineConfig;
use avenue_ui_preview::scenes::SCENES;
use avenue_ui_preview::server::{Server, ServerConfig};
use serde_json::{Value, json};

/// One HTTP answer.
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }
}

fn read_answer(stream: TcpStream) -> Answer {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let status = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut headers = Vec::new();
    loop {
        line.clear();
        reader.read_line(&mut line).unwrap();
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.push((k.trim().to_owned(), v.trim().to_owned()));
        }
    }
    let mut body = Vec::new();
    reader.read_to_end(&mut body).unwrap();
    Answer { status, headers, body }
}

fn connect(addr: SocketAddr) -> TcpStream {
    let stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    stream
}

fn send(addr: SocketAddr, raw: &[u8]) -> Answer {
    let mut stream = connect(addr);
    stream.write_all(raw).unwrap();
    read_answer(stream)
}

fn get(addr: SocketAddr, path: &str) -> Answer {
    send(addr, format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n").as_bytes())
}

fn post(addr: SocketAddr, path: &str, body: &Value) -> Answer {
    let body = body.to_string();
    let raw = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    send(addr, raw.as_bytes())
}

fn start(scene: &str) -> Server {
    let config = ServerConfig { port: 0, ..ServerConfig::default() };
    let scene = scene.to_owned();
    Server::start(config, move || {
        Engine::new(EngineConfig { width: 1280, height: 800, scene, ..EngineConfig::default() })
    })
    .expect("the server starts")
}

fn decode_png(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().expect("a PNG");
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).expect("one frame");
    buffer.truncate(info.buffer_size());
    (info.width, info.height, buffer)
}

/// The page, the state and the frame are served; a click on a real HUD button changes the state and the frame.
#[test]
fn click_a_real_hud_button_changes_state_and_frame() {
    let server = start("mayor");
    let addr = server.addr();
    assert_ne!(addr.port(), 0, "the real port");

    let page = get(addr, "/");
    assert_eq!(page.status, 200);
    assert!(page.header("content-type").unwrap().starts_with("text/html"));
    assert!(String::from_utf8_lossy(&page.body).contains("/api/frame.png"));

    let state = get(addr, "/api/state");
    assert_eq!(state.status, 200);
    let state = state.json();
    assert_eq!(state["scene"], "mayor");
    assert_eq!(state["size"]["pixelWidth"], 1280);
    let speed = state["snapshot"]["speed"].as_u64().unwrap();
    assert_ne!(speed, 3, "the sample does not run at speed 3 already");

    let first = get(addr, "/api/frame.png");
    assert_eq!(first.status, 200);
    assert_eq!(first.header("content-type"), Some("image/png"));
    let (width, height, pixels) = decode_png(&first.body);
    assert_eq!((width, height), (1280, 800));
    assert!(pixels.chunks_exact(4).all(|p| p[3] == 255), "opaque");
    let first_tag = first.header("etag").unwrap().to_owned();

    let clicked = post(addr, "/api/click", &json!({ "selector": "[data-speed=\"3\"]" }));
    assert_eq!(clicked.status, 200, "{}", String::from_utf8_lossy(&clicked.body));
    let clicked = clicked.json();
    assert_eq!(clicked["calls"][0]["name"], "sim.setSpeed");
    assert_eq!(clicked["disposition"], "ui");
    assert_eq!(get(addr, "/api/state").json()["snapshot"]["speed"], 3);

    let second = get(addr, "/api/frame.png");
    assert_ne!(second.header("etag").unwrap(), first_tag, "a newer frame");
    assert_ne!(decode_png(&second.body).2, pixels, "the picture changed");
    let unchanged = send(
        addr,
        format!(
            "GET /api/frame.png HTTP/1.1\r\nHost: {addr}\r\nIf-None-Match: {}\r\n\r\n",
            second.header("etag").unwrap()
        )
        .as_bytes(),
    );
    assert_eq!(unchanged.status, 304);

    let missing = post(addr, "/api/click", &json!({ "selector": ".no-such-thing" }));
    assert_eq!(missing.status, 404);
    server.stop();
}

/// A click at a point goes through the backend's hit-test: the point comes from the hitboxes.
#[test]
fn pixel_click_goes_through_the_hit_test() {
    let server = start("mayor");
    let addr = server.addr();
    let boxes = get(addr, "/api/hitboxes").json();
    let zones = boxes
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["actions"].as_array().unwrap().iter().any(|a| a.as_str().unwrap().contains("\"zones\"")))
        .expect("the zones key")
        .clone();
    let rect: Vec<f64> = zones["rect"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    let (x, y) = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
    let clicked = post(addr, "/api/click", &json!({ "x": x, "y": y }));
    assert_eq!(clicked.status, 200);
    assert_eq!(clicked.json()["disposition"], "ui");
    // The key now closes its menu (its action no longer names it): find it where it was.
    let after = get(addr, "/api/hitboxes").json();
    let key = after.as_array().unwrap().iter().find(|b| b["rect"] == zones["rect"]).expect("the key is still there");
    assert!(key["class"].as_str().unwrap().split_whitespace().any(|c| c == "on"), "the zones key is lit: {key}");
    assert!(after.as_array().unwrap().iter().any(|b| b["actions"].to_string().contains("ToolSelect")), "the tray");
    server.stop();
}

/// Keys and typing: a digit sets the speed; in the options' number box a typed quantity is stored on Enter.
#[test]
fn keys_type_and_actions_mutate_state() {
    let server = start("options-mods");
    let addr = server.addr();
    let digit = post(addr, "/api/key", &json!({ "key": "1" }));
    assert_eq!(digit.status, 200);
    assert_eq!(digit.json()["disposition"], "game");
    assert_eq!(get(addr, "/api/state").json()["snapshot"]["speed"], 1);

    let numbox = ".mod-detail .field[data-setting='sample_a.interval'] .numbox";
    assert_eq!(post(addr, "/api/click", &json!({ "selector": numbox })).status, 200);
    assert_eq!(post(addr, "/api/type", &json!({ "text": "45" })).status, 200);
    let enter = post(addr, "/api/key", &json!({ "key": "Enter" }));
    assert_eq!(enter.json()["calls"][0]["name"], "mod.setSetting");
    let state = get(addr, "/api/state").json();
    let autosave = state["snapshot"]["modSettings"].as_array().unwrap().iter().find(|m| m["id"] == "sample_a").unwrap();
    let interval = autosave["controls"].as_array().unwrap().iter().find(|c| c["key"] == "interval").unwrap();
    assert_eq!(interval["value"], 45);

    let funds = post(addr, "/api/action", &json!({ "action": "funds", "balance": 777 }));
    assert_eq!(funds.status, 200);
    assert_eq!(get(addr, "/api/state").json()["snapshot"]["funds"]["balance"], 777);
    let call = post(addr, "/api/action", &json!({ "action": "call", "name": "sim.setSpeed", "args": [9] }));
    assert_eq!(call.status, 400, "the call's own checks");
    let unknown = post(addr, "/api/action", &json!({ "action": "funds", "balance": 1, "extra": true }));
    assert_eq!(unknown.status, 400, "unknown fields are refused");
    let input = post(addr, "/api/input", &json!([{ "type": "move", "x": 10.0, "y": 10.0 }, { "type": "leave" }]));
    assert_eq!(input.status, 200);
    let scenes = get(addr, "/api/scenes").json();
    assert_eq!(scenes.as_array().unwrap().len(), SCENES.len());
    server.stop();
}

/// Reads the event stream until an event named `name` arrives, or panics after `within`.
fn wait_event(reader: &mut BufReader<TcpStream>, name: &str, within: Duration) -> String {
    let until = Instant::now() + within;
    let mut line = String::new();
    let mut current = String::new();
    while Instant::now() < until {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => panic!("the stream ended"),
            Ok(_) => {}
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
            Err(e) => panic!("{e}"),
        }
        if let Some(event) = line.strip_prefix("event: ") {
            current = event.trim().to_owned();
        } else if let Some(data) = line.strip_prefix("data: ")
            && current == name
        {
            return data.trim().to_owned();
        }
    }
    panic!("no {name} event within {within:?}");
}

fn events(addr: SocketAddr) -> BufReader<TcpStream> {
    let mut stream = connect(addr);
    stream.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    stream.write_all(format!("GET /events HTTP/1.1\r\nHost: {addr}\r\n\r\n").as_bytes()).unwrap();
    BufReader::new(stream)
}

/// The event stream tells of new frames, the calls made, and reloads.
#[test]
fn the_event_stream_emits_frame_log_and_reload_events() {
    let server = start("mayor");
    let addr = server.addr();
    let mut stream = events(addr);
    wait_event(&mut stream, "frame", Duration::from_secs(5));
    assert_eq!(post(addr, "/api/click", &json!({ "selector": "[data-speed=\"2\"]" })).status, 200);
    let log: Value = serde_json::from_str(&wait_event(&mut stream, "log", Duration::from_secs(10))).unwrap();
    assert_eq!(log["name"], "sim.setSpeed");
    let frame: Value = serde_json::from_str(&wait_event(&mut stream, "frame", Duration::from_secs(10))).unwrap();
    assert!(frame["version"].as_u64().unwrap() > 1);
    assert_eq!(post(addr, "/api/action", &json!({ "action": "reload" })).status, 200);
    let reload: Value = serde_json::from_str(&wait_event(&mut stream, "reload", Duration::from_secs(10))).unwrap();
    assert_eq!(reload["reloads"], 1);
    assert_eq!(reload["errors"], json!([]));
    server.stop();
}

/// Requests over the limits are refused with a 4xx, and the server keeps serving.
#[test]
fn oversized_requests_are_refused() {
    let server = start("mayor");
    let addr = server.addr();
    let long = format!("GET /{} HTTP/1.1\r\nHost: {addr}\r\n\r\n", "a".repeat(10 * 1024));
    assert_eq!(send(addr, long.as_bytes()).status, 414);
    let big = "x".repeat(70 * 1024);
    let raw = format!(
        "POST /api/type HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{big}",
        big.len()
    );
    assert_eq!(send(addr, raw.as_bytes()).status, 413);
    let typed = post(addr, "/api/type", &json!({ "text": "x".repeat(300) }));
    assert_eq!(typed.status, 400, "too many characters at once");
    let foreign = send(addr, b"GET /api/state HTTP/1.1\r\nHost: evil.example\r\n\r\n");
    assert_eq!(foreign.status, 421);
    assert_eq!(get(addr, "/api/state").status, 200, "still serving");
    server.stop();
}

/// True when a PNG's pixels are not all one colour.
fn has_detail(pixels: &[u8]) -> bool {
    let first = &pixels[..4];
    pixels.chunks_exact(4).any(|p| p != first)
}

/// Batch mode draws every scene to a PNG plus a report, and exits 0 for the built-in theme.
#[test]
fn batch_all_scenes_writes_distinct_pngs_and_a_report() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("shots");
    let args: Vec<String> = ["--scene", "all", "--out", out.to_str().unwrap(), "--width", "960", "--height", "600"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    assert_eq!(avenue_ui_preview::cli::run_subcommand(&args, None), 0);
    let mut seen = std::collections::BTreeMap::new();
    for scene in SCENES {
        let path = out.join(format!("{}.png", scene.name));
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let (width, height, pixels) = decode_png(&bytes);
        assert_eq!((width, height), (960, 600), "{}", scene.name);
        assert!(has_detail(&pixels), "{} is not blank", scene.name);
        if let Some(other) = seen.insert(pixels, scene.name) {
            panic!("{} looks exactly like {other}", scene.name);
        }
    }
    let report: Value = serde_json::from_slice(&std::fs::read(out.join("report.json")).unwrap()).unwrap();
    let scenes = report["scenes"].as_array().unwrap();
    assert_eq!(scenes.len(), SCENES.len());
    for scene in scenes {
        assert_eq!(scene["errors"], json!([]), "{}", scene["name"]);
        assert_eq!(scene["unmatched"], json!([]), "{}", scene["name"]);
    }
}

/// A broken theme makes batch mode exit 3, unless errors are allowed.
#[test]
fn batch_exits_3_on_theme_errors() {
    let theme = tempfile::tempdir().unwrap();
    std::fs::write(theme.path().join("theme.toml"), "id = \"broken\"\nextends = \"default\"\ncss = [\"bad.scss\"]\n")
        .unwrap();
    std::fs::write(theme.path().join("bad.scss"), ".a { color: ; }}}").unwrap();
    let out = tempfile::tempdir().unwrap();
    let args = |extra: &[&str]| {
        let mut list: Vec<String> = ["--theme", path(theme.path()), "--scene", "mayor", "--out", path(out.path())]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        list.extend(extra.iter().map(|s| (*s).to_owned()));
        list
    };
    assert_eq!(avenue_ui_preview::cli::run_subcommand(&args(&[]), None), 3);
    let report: Value = serde_json::from_slice(&std::fs::read(out.path().join("report.json")).unwrap()).unwrap();
    assert!(report["scenes"][0]["errors"].as_array().unwrap().iter().any(|e| e["file"] == "bad.scss"));
    assert_eq!(avenue_ui_preview::cli::run_subcommand(&args(&["--allow-errors"]), None), 0);
}

fn path(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// The binary on port 0 prints the port it got (as JSON for agents) and serves the API there.
#[test]
fn the_binary_prints_its_real_port_and_serves() {
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_ui-preview"))
        .args(["--port", "0", "--json", "--width", "800", "--height", "600"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let announced: Value = serde_json::from_str(&line).unwrap_or_else(|e| {
        // No announcement: the binary ended; what it said on stderr is the reason.
        let _ = child.kill();
        let status = child.wait();
        let mut stderr = String::new();
        let _ = child.stderr.take().map(|mut s| s.read_to_string(&mut stderr));
        panic!("{e}: {line:?}; the binary ended with {status:?}, saying: {stderr}")
    });
    let port = announced["port"].as_u64().unwrap();
    assert_ne!(port, 0);
    assert_eq!(announced["url"], format!("http://127.0.0.1:{port}"));
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let state = get(addr, "/api/state");
    child.kill().unwrap();
    let _ = child.wait();
    assert_eq!(state.status, 200);
    assert_eq!(state.json()["size"]["pixelWidth"], 800);
}
