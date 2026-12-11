//! av_qa end to end: the MCP server over an in-process stdio pipe, and sessions on a real headless game.
//!
//! The game tests boot the game in a session host (this package's `av_qa-host`) and need the game data; they are
//! ignored by default: `cargo test -p av-qa --test it -- --ignored`. The live test also needs an avenue with the
//! QA mode in the same target dir and `SC4QA_LIVE_TEST=1`.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use av_qa::engine::Engine;
use av_qa::script::Limits;

/// The session host cargo built with these tests.
const HOST: &str = env!("CARGO_BIN_EXE_av-qa-host");

/// A fresh state folder (records, work folders) for one test.
fn state(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("av-qa-it-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs a script; its JSON answer, or a panic with the whole outcome.
fn exec(engine: &Arc<Engine>, session: &str, code: &str) -> Value {
    let out =
        engine.execute(code, session, &Limits { timeout: std::time::Duration::from_mins(30), ..Limits::default() });
    assert!(out.ok, "the script failed:\n{}\n--- logs:\n{}", out.answer, out.logs.join("\n"));
    serde_json::from_str(&out.answer).unwrap_or(Value::String(out.answer))
}

/// The options of a session on this build's host, as script text.
fn host_opts() -> String {
    format!("{{ host: {}, idleMinutes: 10 }}", serde_json::to_string(HOST).unwrap())
}

fn have_game_data() -> bool {
    // Under AVENUE_NO_SKIP, `game_data` already panics when the data is missing.
    let ok = av_test::game_data().is_some();
    if !ok {
        eprintln!("no GameData: skipped");
    }
    ok
}

/// Ends a test's sessions even when it fails.
struct Closer(Arc<Engine>, Vec<&'static str>);

impl Drop for Closer {
    fn drop(&mut self) {
        for name in &self.1 {
            let _ = self.0.close(name);
        }
    }
}

/// Behaviour: the MCP server answers initialize, lists one tool (`execute`) and the two resources, serves the
/// API declarations, runs a script and returns its answer, and marks a failing script as an error with its
/// line. Why: port-only tooling; this is the face agents use (av_qa mcp).
#[test]
fn mcp_serves_execute_over_stdio() {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    rt.block_on(async {
        use rmcp::ServiceExt as _;
        let (client, server) = tokio::io::duplex(1 << 20);
        let engine = Arc::new(Engine::new(state("mcp")));
        let serving = tokio::spawn(async move {
            let running = av_qa::mcp::Server::new(engine).serve(server).await.expect("the server starts");
            let _ = running.waiting().await;
        });
        let (read, mut write) = tokio::io::split(client);
        let mut lines = BufReader::new(read).lines();
        let mut ask = async |msg: Value| -> Value {
            write.write_all(format!("{msg}\n").as_bytes()).await.unwrap();
            write.flush().await.unwrap();
            if msg.get("id").is_none() {
                return Value::Null;
            }
            loop {
                let line = lines.next_line().await.unwrap().expect("an answer");
                let v: Value = serde_json::from_str(&line).unwrap();
                if v.get("id") == msg.get("id") {
                    return v;
                }
            }
        };
        let init = ask(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": { "name": "it", "version": "0" } } }))
        .await;
        assert_eq!(init["result"]["serverInfo"]["name"], "av-qa", "{init}");
        ask(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await;
        let tools = ask(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).await;
        let list = tools["result"]["tools"].as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["name"], "execute");
        assert!(list[0]["description"].as_str().unwrap().contains("runMonths"));
        let res = ask(json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/list" })).await;
        let uris: Vec<&str> = res["result"]["resources"].as_array().unwrap().iter().filter_map(|r| r["uri"].as_str()).collect();
        assert_eq!(uris, vec!["av-qa://api.d.ts", "av-qa://sessions"]);
        let dts = ask(json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/read", "params": { "uri": "av-qa://api.d.ts" } })).await;
        assert!(dts["result"]["contents"][0]["text"].as_str().unwrap().contains("interface Session"));
        let ok = ask(json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {
            "name": "execute", "arguments": { "code": "const n: number = 20;\nconsole.log('hi');\n({ n: n + 1 })" } } }))
        .await;
        assert_ne!(ok["result"]["isError"], json!(true), "{ok}");
        let text = ok["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.starts_with("hi\n\n") && text.contains("\"n\": 21"), "{text}");
        let bad = ask(json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {
            "name": "execute", "arguments": { "code": "const a = 1;\nnope();" } } }))
        .await;
        assert_eq!(bad["result"]["isError"], json!(true), "{bad}");
        assert!(bad["result"]["content"][0]["text"].as_str().unwrap().contains("script line 2"), "{bad}");
        drop(write);
        serving.abort();
    });
}

/// Behaviour: a session started by one call (one engine) is still there for the next call from another
/// engine (another `av_qa run`), with its state; `qa.sessions()` lists it and `qa.close` ends it. Why: port-only
/// tooling; a fixer reproduces once and looks many times.
#[test]
#[ignore = "boots a headless game: cargo test -p av-qa --test it -- --ignored"]
fn sessions_persist_across_calls() {
    if !have_game_data() {
        return;
    }
    let state = state("persist");
    let first = Arc::new(Engine::new(state.clone()));
    let _closer = Closer(first.clone(), vec!["persist"]);
    let code = format!(
        "qa.session('persist', {});\ngame.template('flatEmpty');\ngame.setFunds(424242);\ngame.funds()",
        host_opts()
    );
    assert_eq!(exec(&first, "persist", &code), json!(424242));
    let second = Arc::new(Engine::new(state.clone()));
    let answer = exec(&second, "persist", "({ funds: game.funds(), list: qa.sessions().map((s: any) => s.name) })");
    assert_eq!(answer, json!({ "funds": 424242, "list": ["persist"] }));
    assert_eq!(exec(&second, "persist", "qa.close('persist')"), json!(true));
    assert_eq!(exec(&second, "other", "qa.sessions()"), json!([]));
}

/// Behaviour: every group of the session API works on a real headless game (time and reads, input, places,
/// dumps and invariants, save, reload and saveDiff, mods, expect and the journal), and the
/// journal records into an e2e test with the same calls. Why: port-only tooling; each group is a fixer's tool.
#[test]
#[ignore = "boots a headless game: cargo test -p av-qa --test it -- --ignored"]
fn every_api_group_works_on_a_headless_game() {
    if !have_game_data() {
        return;
    }
    let state = state("groups");
    let engine = Arc::new(Engine::new(state.clone()));
    let _closer = Closer(engine.clone(), vec!["groups"]);
    let code = format!(
        "qa.session('groups', {});\n\
         const r: any = {{}};\n\
         game.template('flatEmpty');\n\
         r.inCity = game.inCity();\n\
         game.pause();\n\
         r.paused = game.paused();\n\
         const d0 = game.date();\n\
         game.resume();\n\
         game.setSpeed(2);\n\
         r.ran = game.runDays(3).days >= 3;\n\
         r.later = game.date().dayNumber > d0.dayNumber;\n\
         game.setFunds(500000);\n\
         r.funds = game.funds();\n\
         game.placeZone('ResLow', 20, 20, 23, 23);\n\
         r.zone = game.zoneAt(21, 21);\n\
         game.placeNetwork('Road', 19, 20, 19, 26);\n\
         const inv = game.checkInvariants();\n\
         r.invariants = inv.ok === true || typeof inv.problems === 'string';\n\
         r.invariantProblems = inv.problems || null;\n\
         r.dumpLines = game.dump().length > 0;\n\
         r.snapshot = typeof game.snapshot();\n\
         r.windows = game.windows().length > 0;\n\
         game.openMenu('ZoneR');\n\
         game.cancel();\n\
         r.fundsBeforeSave = game.funds();\n\
         const first = game.save();\n\
         game.reload();\n\
         r.fundsAfterReload = game.funds();\n\
         r.diff = game.saveDiff(first).length;\n\
         game.setFunds(5000);\n\
         r.mods = Array.isArray(game.mods.list());\n\
         r.expect = game.expect('funds', '>=', 400000).pass;\n\
         r.journal = game.journal().map((s: any) => s.op);\n\
         r",
        host_opts()
    );
    let r = exec(&engine, "groups", &code);
    eprintln!("invariants on the placed city: {}", r["invariantProblems"]);
    assert_eq!(r["inCity"], json!(true), "{r}");
    assert_eq!(r["paused"], json!(true), "{r}");
    assert_eq!(r["ran"], json!(true), "{r}");
    assert_eq!(r["later"], json!(true), "{r}");
    assert_eq!(r["funds"], json!(500000), "{r}");
    assert_eq!(r["zone"], json!("ResLow"), "{r}");
    assert_eq!(r["invariants"], json!(true), "{r}");
    assert_eq!(r["dumpLines"], json!(true), "{r}");
    assert_eq!(r["snapshot"], json!("object"), "{r}");
    assert_eq!(r["windows"], json!(true), "{r}");
    assert_eq!(r["fundsAfterReload"], r["fundsBeforeSave"], "{r}");
    assert_eq!(r["mods"], json!(true), "{r}");
    assert_eq!(r["expect"], json!(true), "{r}");
    let journal: Vec<&str> = r["journal"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(&journal[..4], ["template", "pause", "resume", "setSpeed"], "{r}");
    assert!(journal.contains(&"save") && journal.contains(&"setFunds") && journal.ends_with(&["expect"]), "{r}");

    // The journal as a test, written into a scratch checkout.
    let repo = state.join("repo");
    let tests = repo.join("crates/av-e2e/tests");
    std::fs::create_dir_all(&tests).unwrap();
    std::fs::write(repo.join("crates/av-e2e/Cargo.toml"), "[package]\n").unwrap();
    std::fs::write(tests.join("it.rs"), "#[path = \"a.rs\"]\nmod a;\n").unwrap();
    let code = format!(
        "qa.record('groups_smoke', game, {{ repo: {}, behaviour: 'B', why: 'W' }})",
        serde_json::to_string(&repo).unwrap()
    );
    let rec = exec(&engine, "groups", &code);
    assert!(rec["command"].as_str().unwrap().contains("--test it qa_groups_smoke::"), "{rec}");
    let text = std::fs::read_to_string(tests.join("qa_groups_smoke.rs")).unwrap();
    assert!(text.contains("g.load_template(Template::FlatEmpty)?;"), "{text}");
    assert!(text.contains("g.setup().place_zone(Zone::ResLow, 20, 20, 23, 23)?;"), "{text}");
    assert!(text.contains("qa::expect_read(g, \"funds\", None, \">=\", \"400000\")?;"), "{text}");
    let it = std::fs::read_to_string(tests.join("it.rs")).unwrap();
    assert!(it.contains("#[path = \"qa_groups_smoke.rs\"]\nmod qa_groups_smoke;\n"), "{it}");
}

/// Behaviour: a hidden live game starts with the QA socket, answers ping and the window list, takes a
/// screenshot and quits on stop. Why: port-only tooling; the live mode is what shows the drawn frame.
#[test]
#[ignore = "starts a hidden avenue: SC4QA_LIVE_TEST=1 cargo test -p av-qa --test it -- --ignored"]
fn a_live_game_answers_and_stops() {
    if std::env::var_os("SC4QA_LIVE_TEST").is_none() || !have_game_data() {
        eprintln!("SC4QA_LIVE_TEST is not set: skipped");
        return;
    }
    let engine = Arc::new(Engine::new(state("live")));
    let _closer = Closer(engine.clone(), vec!["itlive"]);
    let profile = if cfg!(debug_assertions) { "debug" } else { "release" };
    let code = format!(
        "const l = qa.live('itlive', {{ profile: '{profile}', idleMinutes: 5 }});\n\
         const p = l.ping();\n\
         l.waitFrames(5);\n\
         const shot = l.screenshot();\n\
         const windows = l.inspectUi();\n\
         l.stop();\n\
         ({{ mode: p.mode, shot, windows: Array.isArray(windows) || typeof windows === 'object' }})"
    );
    let r = exec(&engine, "default", &code);
    assert!(r["mode"].is_string(), "{r}");
    assert!(std::path::Path::new(r["shot"].as_str().unwrap()).is_file(), "{r}");
    assert_eq!(r["windows"], json!(true), "{r}");
    assert_eq!(engine.sessions(), json!([]));
}
