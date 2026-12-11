//! `avenue ui preview` through the built game binary, with no game data: help and usage mistakes, batch pictures and
//! the inspector's server.
#![cfg(feature = "blitz-ui")]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::Value;

/// Long enough for a debug build to draw a scene on a busy machine; only a hang reaches it.
const DEADLINE: Duration = Duration::from_secs(120);

/// A spawned `avenue`, killed when dropped so a failing test leaves nothing running.
struct Avenue(Child);

impl Drop for Avenue {
    fn drop(&mut self) {
        // Already gone is fine.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Avenue {
    /// Spawns the binary with no game data. Should the dispatch ever fall through into the game, it stays in the
    /// background, keeps its mod settings in `settings` and ends by itself.
    fn spawn(args: &[&str], settings: &tempfile::TempDir) -> Avenue {
        let child = Command::new(env!("CARGO_BIN_EXE_avenue"))
            .args(args)
            .env("AVENUE_GAMEDATA", "/nonexistent")
            .env("AVENUE_MODS_SETTINGS", settings.path())
            .env("AVENUE_BACKGROUND", "1")
            .env("AVENUE_SECONDS", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn avenue");
        Avenue(child)
    }

    /// Waits for the exit, failing instead of hanging.
    fn wait(&mut self) -> ExitStatus {
        let end = Instant::now() + DEADLINE;
        loop {
            if let Some(status) = self.0.try_wait().expect("wait for avenue") {
                return status;
            }
            assert!(Instant::now() < end, "avenue did not exit within {DEADLINE:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Reads a pipe to its end on a thread, so the child never blocks on a full one.
fn drain(pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut text = String::new();
        BufReader::new(pipe).read_to_string(&mut text).expect("read avenue's output");
        text
    })
}

/// Runs the binary to its end: exit code, stdout, stderr.
fn run(args: &[&str]) -> (Option<i32>, String, String) {
    let settings = tempfile::tempdir().unwrap();
    let mut avenue = Avenue::spawn(args, &settings);
    let stdout = drain(avenue.0.stdout.take().unwrap());
    let stderr = drain(avenue.0.stderr.take().unwrap());
    let status = avenue.wait();
    (status.code(), stdout.join().unwrap(), stderr.join().unwrap())
}

#[test]
fn preview_help_prints_the_usage() {
    let (code, stdout, stderr) = run(&["ui", "preview", "--help"]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(stdout.contains("usage: avenue ui preview"), "{stdout}");
    assert!(stdout.contains("--scene"), "{stdout}");
}

#[test]
fn unknown_ui_command_is_a_usage_mistake() {
    let (code, stdout, stderr) = run(&["ui", "unknown"]);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stderr.contains("usage: avenue ui preview"), "{stderr}");
    assert!(stdout.is_empty(), "a mistake's usage goes to stderr: {stdout}");
}

#[test]
fn preview_draws_a_scene_without_game_data() {
    let out = tempfile::tempdir().unwrap();
    let (code, _, stderr) = run(&["ui", "preview", "--scene", "mayor", "--out", out.path().to_str().unwrap()]);
    assert_eq!(code, Some(0), "{stderr}");

    let picture = std::fs::read(out.path().join("mayor.png")).expect("mayor.png");
    assert!(picture.starts_with(b"\x89PNG"), "PNG magic");
    let mut reader = png::Decoder::new(std::io::Cursor::new(picture)).read_info().expect("PNG header");
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).expect("PNG pixels");
    assert_eq!((info.width, info.height), (1440, 900));

    let report: Value =
        serde_json::from_slice(&std::fs::read(out.path().join("report.json")).expect("report.json")).unwrap();
    let scenes = report["scenes"].as_array().expect("scenes");
    assert_eq!(scenes.len(), 1, "{report}");
    assert_eq!(scenes[0]["png"], "mayor.png");
}

/// One GET: the status line's code and the body.
fn get(addr: SocketAddr, path: &str) -> (u16, Vec<u8>) {
    let mut stream = TcpStream::connect_timeout(&addr, DEADLINE).expect("connect");
    stream.set_read_timeout(Some(DEADLINE)).unwrap();
    stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n").as_bytes()).expect("send");
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).expect("answer");
    let head = answer.windows(4).position(|w| w == b"\r\n\r\n").expect("end of the headers");
    let status = std::str::from_utf8(&answer[..head])
        .ok()
        .and_then(|h| h.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .expect("status code");
    (status, answer.split_off(head + 4))
}

#[test]
fn preview_serves_the_inspector_until_killed() {
    let settings = tempfile::tempdir().unwrap();
    let mut avenue = Avenue::spawn(&["ui", "preview", "--port", "0", "--json"], &settings);
    let stderr = drain(avenue.0.stderr.take().unwrap());
    let stdout = avenue.0.stdout.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let read = BufReader::new(stdout).read_line(&mut line);
        // The test may have given up already.
        let _ = sender.send(read.map(|_| line));
    });
    let line = receiver.recv_timeout(DEADLINE).expect("the address line").expect("read the address line");
    let Ok(started) = serde_json::from_str::<Value>(&line) else {
        drop(avenue);
        panic!("not JSON: {line:?}; stderr: {}", stderr.join().unwrap());
    };
    let port = u16::try_from(started["port"].as_u64().expect("port")).expect("a port number");
    assert_ne!(port, 0, "the real port is printed");
    assert_eq!(started["url"].as_str().expect("url").trim_end_matches('/'), format!("http://127.0.0.1:{port}"));
    assert_eq!(started["pid"].as_u64(), Some(u64::from(avenue.0.id())));

    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let (status, body) = get(addr, "/api/state");
    assert_eq!(status, 200);
    let state: Value = serde_json::from_slice(&body).expect("state JSON");
    assert!(state["size"]["width"].as_u64().is_some(), "{state}");
    let (status, body) = get(addr, "/api/frame.png");
    assert_eq!(status, 200);
    assert!(body.starts_with(b"\x89PNG"), "PNG magic");

    assert!(avenue.0.try_wait().unwrap().is_none(), "still serving");
    avenue.0.kill().expect("kill");
    assert!(!avenue.wait().success(), "ended by the kill");
    assert!(TcpStream::connect_timeout(&addr, Duration::from_secs(5)).is_err(), "nothing is left listening");
}
