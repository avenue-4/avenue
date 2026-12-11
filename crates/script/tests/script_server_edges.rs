//! Edge cases of the Lua script server: command-line parsing, file helpers, script start and end,
//! pause counters, script arguments, isolation between scripts and the server's lifecycle.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use script::ids::{MSG_LUA_SCRIPT_ENDED, MSG_LUA_SCRIPT_PAUSED, MSG_LUA_SCRIPT_STARTED};
use script::lua::script_server::{cmd_line, read_file_into_string, splitpath_fname};
use script::lua::{
    CommandGenerator, CommandServer, LuaScriptServer, LuaScriptServerInterface, ParameterSet, ScriptMessage,
    ScriptServerFace,
};

struct NoCommands;

impl CommandServer for NoCommands {
    fn execute_command(&self, _: u32, _: &ParameterSet, _: &mut ParameterSet) -> i32 {
        0
    }
    fn register_command_generator(&self, _: &Rc<CommandGenerator>) -> bool {
        true
    }
    fn unregister_command_generator(&self, _: &Rc<CommandGenerator>) -> bool {
        true
    }
}

fn server() -> LuaScriptServer {
    let mut s = LuaScriptServer::new();
    assert!(s.init(Some(Rc::new(NoCommands))));
    s
}

/// A file in a fresh per-test directory (removed by the caller with `remove_dir_all`).
fn temp_file(dir_tag: &str, name: &str, bytes: &[u8]) -> (PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("script-server-edges-{}-{dir_tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    (dir, path.to_str().unwrap().to_owned())
}

fn main_value<T>(s: &LuaScriptServer, expr: &str, read: impl FnOnce(&script::lua::Thread) -> T) -> T {
    let m = s.lua().unwrap().main_thread();
    assert_eq!(m.do_string(&format!("__v = {expr}")), 0, "{expr}");
    m.get_global("__v");
    let v = read(&m);
    m.set_top(0);
    v
}

fn main_str(s: &LuaScriptServer, expr: &str) -> Option<String> {
    main_value(s, expr, |m| m.to_string(-1))
}

fn strs(v: &[&str]) -> Vec<Vec<u8>> {
    v.iter().map(|s| s.as_bytes().to_vec()).collect()
}

/// The command line splits on runs of space, tab, CR and LF outside an open quote; a token both
/// starting and ending with `"` loses those two quotes (a lone `"` becomes empty), inner quotes and
/// other control characters stay, and an unterminated quote runs to the end of the line.
#[test]
fn command_line_tokens() {
    let cases: &[(&[u8], &[&str])] = &[
        (b"", &[]),
        (b" \t\r\n ", &[]),
        (b"a b", &["a", "b"]),
        (b"  a \t\n b  ", &["a", "b"]),
        (b"\"a b\" c", &["a b", "c"]),
        (b"x\"a b\"y z", &["x\"a b\"y", "z"]),
        (b"\"a b", &["\"a b"]),
        (b"\"\"", &[""]),
        (b"\"", &[""]),
        (b"a \"\" b", &["a", "", "b"]),
        (b"\"a\" \"b\"", &["a", "b"]),
        (b"a\x0bb", &["a\x0bb"]),
        (b"\"a\"b\"", &["a\"b"]),
    ];
    for (line, want) in cases {
        assert_eq!(cmd_line(line), strs(want), "{:?}", String::from_utf8_lossy(line));
    }
    let long: Vec<u8> = (0..10_000).map(|i| format!("a{i} ")).collect::<String>().into_bytes();
    let toks = cmd_line(&long);
    assert_eq!(toks.len(), 10_000);
    assert_eq!(toks[9_999], b"a9999");
    assert_eq!(cmd_line(&[0xff, b' ', 0x00]), vec![vec![0xff], vec![0x00]]);
}

/// The script name shown in the thread's global is the file name without its last extension:
/// a dot in a directory is ignored, a leading dot leaves an empty name, and it is capped at 255
/// bytes. Only Windows also splits at `\`.
#[test]
fn file_name_of_a_path() {
    assert_eq!(splitpath_fname(b"dir/name.lua"), b"name");
    assert_eq!(splitpath_fname(b"name"), b"name");
    assert_eq!(splitpath_fname(b"dir.x/name"), b"name");
    assert_eq!(splitpath_fname(b"a/b/.hidden"), b"");
    assert_eq!(splitpath_fname(b"a.b.c"), b"a.b");
    assert_eq!(splitpath_fname(b""), b"");
    assert_eq!(splitpath_fname(b"dir/"), b"");
    let long = [b'x'; 300];
    assert_eq!(splitpath_fname(&long).len(), 255);
    let win = splitpath_fname(b"C:\\dir\\x.lua");
    if cfg!(windows) {
        assert_eq!(win, b"x");
    } else {
        assert_eq!(win, b"C:\\dir\\x");
    }
}

/// Script files are read as raw bytes, at most 1,000,000 of them; the path is a C string (cut at
/// the first NUL), and a missing path or a directory reads as nothing.
#[test]
fn reading_script_files() {
    let bytes = [b'a', 0, 0xff, b'\n', 0xfe];
    let (dir, path) = temp_file("read", "raw.lua", &bytes);
    assert_eq!(read_file_into_string(&path).as_deref(), Some(&bytes[..]));
    assert_eq!(read_file_into_string(&format!("{path}\0ignored")).as_deref(), Some(&bytes[..]));
    let (_, empty) = temp_file("read", "empty.lua", b"");
    assert_eq!(read_file_into_string(&empty), Some(vec![]));
    let (_, big) = temp_file("read", "big.lua", &vec![b'-'; 1_000_100]);
    assert_eq!(read_file_into_string(&big).map(|b| b.len()), Some(1_000_000));
    assert_eq!(read_file_into_string(dir.to_str().unwrap()), None);
    assert_eq!(read_file_into_string(&format!("{path}.missing")), None);
    assert_eq!(read_file_into_string(""), None);
    std::fs::remove_dir_all(dir).unwrap();
}

/// `RunScriptFile` gives 0 for an unreadable file, -1 for a chunk that does not compile and a
/// script id otherwise; the chunk is stored in a global named after the file's stem and the run
/// counter (which counts failed compiles too), and a name that is not a file is used as given.
#[test]
fn running_script_files_and_strings() {
    let mut s = server();
    let (dir, good) = temp_file("run", "myscript.lua", b"ran = (ran or 0) + 1");
    let (_, bad) = temp_file("run", "broken.lua", b"x = = 1");
    assert_eq!(s.run_script_file(&format!("{good}.missing"), ""), 0);
    let id = s.run_script_file(&good, "");
    assert!(id > 0);
    assert_eq!(main_str(&s, "type(_G['Main - \"myscript\" - 1'])").as_deref(), Some("function"));
    assert_eq!(s.run_script_file(&bad, ""), -1);
    let id2 = s.run_script_string("ran = (ran or 0) + 10", "inline", "");
    assert!(id2 > id);
    assert_eq!(main_str(&s, "type(_G['Main - \"inline\" - 3'])").as_deref(), Some("function"));
    assert_eq!(s.last_created_script_id(), id2);
    assert_eq!(s.script_ids(), vec![id, id2]);
    s.on_tick();
    assert_eq!(main_value(&s, "ran", |m| m.to_number(-1)), 11.0);
    assert!(s.script_ids().is_empty());
    let kinds: Vec<(u32, i32)> = s.messages.iter().map(|m| (m.msg_type, m.script_id)).collect();
    assert_eq!(
        kinds,
        vec![
            (MSG_LUA_SCRIPT_STARTED, id),
            (MSG_LUA_SCRIPT_STARTED, id2),
            (MSG_LUA_SCRIPT_ENDED, id),
            (MSG_LUA_SCRIPT_ENDED, id2)
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// Before `Init` (and after a failed one) the server has no interpreter: nothing runs and every
/// query answers like an unknown script.
#[test]
fn an_uninitialised_server_refuses_everything() {
    let mut s = LuaScriptServer::new();
    assert!(s.lua().is_none() && s.lua_object().is_none() && s.command_generator().is_none());
    assert_eq!(s.run_script_string("x = 1", "x", ""), -1);
    let (dir, path) = temp_file("uninit", "s.lua", b"x = 1");
    assert_eq!(s.run_script_file(&path, ""), -1);
    assert!(!s.kill_script(1));
    assert_eq!((s.pause_script(1), s.resume_script(1)), (0, 0));
    assert_eq!((s.pause_script(u32::MAX), s.resume_script(u32::MAX)), (1, 1));
    assert_eq!(s.script_info(1), None);
    assert!(!s.set_script_auto_yield_enabled(1, true));
    assert!(s.on_tick());
    assert_eq!((s.last_created_script_id(), s.current_running_script_id()), (-1, -1));
    assert!(s.messages.is_empty());
    assert!(s.shutdown());
    std::fs::remove_dir_all(dir).unwrap();
}

/// A failed `Init` leaves the server marked as initialised without an interpreter, so later
/// `Init` calls fail until a `Shutdown`; a factory that gives no Lua object fails `Init`.
#[test]
fn failed_init_needs_a_shutdown_before_a_retry() {
    let mut s = LuaScriptServer::new();
    s.set_lua_factory(Some(Box::new(|| None)));
    assert!(!s.init(Some(Rc::new(NoCommands))));
    s.set_lua_factory(None);
    assert!(!s.init(Some(Rc::new(NoCommands))), "still marked as initialised");
    assert!(s.lua().is_none());
    assert!(s.shutdown());
    assert!(s.init(Some(Rc::new(NoCommands))));
    assert!(s.lua().is_some());
    assert!(s.init(None), "a second Init only refreshes `arg`");
}

/// A chunk that does not compile (including a binary chunk while sandboxed) starts nothing and
/// leaves the main stack clean; a run-time error ends the script at its next tick.
#[test]
fn compile_and_runtime_errors() {
    let mut s = server();
    assert_eq!(s.run_script_string("x = = 1", "bad", ""), -1);
    if std::env::var_os("AVENUE_LUA_IO").is_none() {
        assert_eq!(s.run_script_string(b"\x1bLua\x50\x01\x04\x04\x04", "bin", ""), -1);
    }
    assert!(s.run_script_string("", "empty", "") > 0);
    assert_eq!(s.lua().unwrap().main_thread().get_top(), 0);
    let id = s.run_script_string("error('boom')", "err", "");
    let id2 = s.run_script_string("coroutine.yield() survived = true", "ok", "");
    s.on_tick();
    assert_eq!(s.script_ids(), vec![id2]);
    assert!(s.messages.contains(&ScriptMessage { msg_type: MSG_LUA_SCRIPT_ENDED, script_id: id, value: 0 }));
    s.on_tick();
    assert!(main_value(&s, "survived", |m| m.to_boolean(-1)));
    assert!(s.script_ids().is_empty());
    assert_eq!(s.lua().unwrap().thread_ids().len(), 1, "only the main thread is left");
}

/// Unbounded recursion in one script raises "stack overflow" inside that script's thread only.
#[test]
fn a_stack_overflow_ends_only_its_script() {
    let mut s = server();
    let bad = s.run_script_string("local function f() return 1 + f() end f()", "deep", "");
    let good = s.run_script_string("coroutine.yield() fine = 1", "fine", "");
    let deep_c = s.run_script_string(
        "local function g(n) return string.gsub('x', 'x', function() return g(n + 1) end) end ok_c, err_c = pcall(g, 1)",
        "deepc",
        "",
    );
    s.on_tick();
    assert_eq!(s.script_ids(), vec![good]);
    let err_c = main_str(&s, "tostring(err_c)").unwrap();
    assert!(err_c.contains("stack overflow"), "{err_c}");
    s.on_tick();
    assert_eq!(main_value(&s, "fine", |m| m.to_number(-1)), 1.0);
    assert!(bad > 0 && deep_c > good);
}

/// Pause counters: the first pause posts "paused" with value 1, nested pauses only count, the
/// resume that brings the counter back to 0 posts value 0 and counts a resume, and resuming
/// further takes the counter below zero, where the script runs again. `u32::MAX` means all scripts.
#[test]
fn pause_and_resume_counters() {
    let mut s = server();
    let id = s.run_script_string("steps = 1 coroutine.yield() steps = 2 coroutine.yield() steps = 3", "p", "");
    let u = id.cast_unsigned();
    s.messages.clear();
    assert_eq!((s.pause_script(u), s.pause_script(u)), (1, 2));
    s.on_tick();
    assert!(main_value(&s, "steps", |m| m.is_nil(-1)), "paused scripts do not run");
    assert_eq!((s.resume_script(u), s.resume_script(u)), (1, 0));
    assert_eq!(s.script_info(id), Some((0, 1, true)));
    assert_eq!(s.resume_script(u), -1);
    assert_eq!(s.script_info(id), Some((-1, 1, true)));
    s.on_tick();
    assert_eq!(main_value(&s, "steps", |m| m.to_number(-1)), 1.0, "a negative counter still runs");
    assert_eq!(s.pause_script(u), 0, "back to 0 from -1: no message");
    assert_eq!(
        s.messages,
        vec![
            ScriptMessage { msg_type: MSG_LUA_SCRIPT_PAUSED, script_id: id, value: 1 },
            ScriptMessage { msg_type: MSG_LUA_SCRIPT_PAUSED, script_id: id, value: 0 },
        ]
    );
    let id2 = s.run_script_string("coroutine.yield()", "q", "");
    assert_eq!(s.pause_script(u32::MAX), 1);
    assert_eq!((s.script_info(id).unwrap().0, s.script_info(id2).unwrap().0), (1, 1));
    assert_eq!(s.resume_script(u32::MAX), 1);
    assert_eq!((s.script_info(id).unwrap().0, s.script_info(id2).unwrap().0), (0, 0));
    assert_eq!((s.pause_script(9999), s.resume_script(9999)), (0, 0));
}

/// Killing a script removes it once (a second kill or an unknown id is refused); the end message
/// carries -1 because the thread id is read after the thread object was reset.
#[test]
fn killing_scripts() {
    let mut s = server();
    let id = s.run_script_string("coroutine.yield()", "k", "");
    assert!(!s.kill_script(id + 100));
    assert!(s.kill_script(id));
    assert!(!s.kill_script(id));
    assert_eq!(s.messages.last(), Some(&ScriptMessage { msg_type: MSG_LUA_SCRIPT_ENDED, script_id: -1, value: 0 }));
    assert_eq!(s.lua().unwrap().thread_ids().len(), 1);
    s.on_tick();
    assert!(s.script_ids().is_empty());
}

/// Script arguments: `-`/`/` prefixes are skipped, `key:value` sets `arg.key`, a bare key is
/// `true`, a trailing colon gives "", a token of only prefixes is skipped, every kept token is also
/// `arg[i]` in order, `count` is one past the last index (overriding a `count` argument), and
/// `arg[0]` is the script name cut at its first NUL. The main state sees no arguments.
#[test]
fn script_arguments() {
    let mut s = server();
    let src = r#"
        a, b, c, d, e, empty = arg.a, arg.b, arg.c, arg.d, arg.e, arg[""]
        i1, i4, i6, i7 = arg[1], arg[4], arg[6], arg[7]
        count, name, kind = arg.count, arg[0], type(arg)
    "#;
    let id = s.run_script_string(src, "na\0me", "-a:1 /b: c \"-d:x y\" --e // -:v -count:99");
    assert_eq!(s.get_script_info(id).unwrap().name, "na\0me");
    s.on_tick();
    let get = |k: &str| main_str(&s, &format!("tostring({k})")).unwrap();
    assert_eq!(
        (get("a"), get("b"), get("c"), get("d"), get("e")),
        ("1".into(), "".into(), "true".into(), "x y".into(), "true".into())
    );
    assert_eq!(get("empty"), "v");
    assert_eq!(
        (get("i1"), get("i4"), get("i6"), get("i7")),
        ("-a:1".into(), "-d:x y".into(), "-:v".into(), "-count:99".into())
    );
    assert_eq!((get("count"), get("name"), get("kind")), ("8".into(), "na".into(), "userdata".into()));
    assert_eq!(main_str(&s, "tostring(arg[0]) .. tostring(arg.count)").as_deref(), Some("nilnil"));
}

/// Each script reads its own argument table; a coroutine started by a script is another thread and
/// sees none. (The coroutine is created before any script ended: the argument tables are keyed by
/// thread-object address and never removed, so a later coroutine allocated where an ended script's
/// object was would read that script's arguments.)
#[test]
fn scripts_do_not_share_arguments() {
    let mut s = server();
    let a = s.run_script_string(
        "va = arg.v co = coroutine.create(function() inner = tostring(arg.v) end) coroutine.resume(co) coroutine.yield() va2 = arg.v",
        "a",
        "-v:one",
    );
    let b = s.run_script_string("vb = arg.v", "b", "-v:two");
    s.on_tick();
    s.on_tick();
    assert!(a > 0 && b > a);
    assert_eq!(main_str(&s, "va .. vb .. va2").as_deref(), Some("onetwoone"));
    assert_eq!(main_str(&s, "inner").as_deref(), Some("nil"));
}

/// Script text is bytes: a source that is not UTF-8 runs and keeps its bytes.
#[test]
fn non_utf8_source() {
    let mut s = server();
    let id = s.run_script_string(b"latin = \"caf\xe9\"", "latin1", "");
    assert_eq!(s.get_script_info(id).unwrap().source, b"latin = \"caf\xe9\"");
    s.on_tick();
    let bytes = main_value(&s, "latin", |m| m.to_bytes(-1));
    assert_eq!(bytes.as_deref(), Some(&b"caf\xe9"[..]));
}

/// The auto-yield flag is per script and only known scripts accept it.
#[test]
fn auto_yield_flag_per_script() {
    let mut s = server();
    let a = s.run_script_string("coroutine.yield()", "a", "");
    let b = s.run_script_string("coroutine.yield()", "b", "");
    assert!(!s.script_auto_yield_enabled(a));
    assert!(s.set_script_auto_yield_enabled(a, true));
    assert!(s.script_auto_yield_enabled(a) && !s.script_auto_yield_enabled(b));
    assert!(s.set_script_auto_yield_enabled(a, false));
    assert!(!s.script_auto_yield_enabled(a));
    assert!(!s.set_script_auto_yield_enabled(9999, true));
    assert!(!s.script_auto_yield_enabled(9999));
}

/// `Shutdown` kills every script (one end message each), drops the interpreter and can be repeated;
/// a new `Init` starts a fresh interpreter whose thread ids start over.
#[test]
fn shutdown_and_init_again() {
    let mut s = server();
    let a = s.run_script_string("coroutine.yield()", "a", "");
    let b = s.run_script_string("coroutine.yield()", "b", "");
    s.on_tick();
    s.messages.clear();
    assert!(s.shutdown());
    assert!(s.lua().is_none() && s.script_ids().is_empty());
    let ended = s.messages.iter().filter(|m| m.msg_type == MSG_LUA_SCRIPT_ENDED).count();
    assert_eq!(ended, 2);
    assert!(s.shutdown());
    assert!(s.init(Some(Rc::new(NoCommands))));
    let c = s.run_script_string("again = true", "c", "");
    assert_eq!(c, a, "a fresh interpreter hands out the first id again");
    assert!(b > a);
    s.on_tick();
    assert!(main_value(&s, "again", |m| m.to_boolean(-1)));
}

/// The debugger face forwards to the server: start a file, read its info, pause and resume, reach
/// its thread by id, and kill it; unknown ids answer false, 0, -1 or nothing.
#[test]
fn script_server_face_forwards() {
    let shared = Rc::new(RefCell::new(server()));
    let face = ScriptServerFace(shared.clone());
    let (dir, path) = temp_file("face", "face.lua", b"coroutine.yield()");
    assert_eq!(face.run_script_file(&format!("{path}.missing"), ""), 0);
    let id = face.run_script_file(&path, "-x:1");
    assert!(id > 0);
    assert_eq!(face.get_last_created_script_id(), id);
    let mut ids = vec![42];
    face.enumerate_script_ids(&mut ids);
    assert_eq!(ids, vec![42, id], "ids are appended");
    let info = face.get_script_info(id).unwrap();
    assert_eq!(
        (info.thread_id, info.name.as_str(), info.source.as_slice()),
        (id, path.as_str(), &b"coroutine.yield()"[..])
    );
    assert_eq!((info.paused, info.resume_count, info.active), (0, 0, true));
    assert_eq!(face.pause_script(id.cast_unsigned()), 1);
    assert_eq!(face.resume_script(id.cast_unsigned()), 0);
    let mut seen = -1;
    assert!(face.with_thread(id, &mut |t| seen = t.id()));
    assert_eq!(seen, id);
    assert!(!face.with_thread(9999, &mut |_| panic!("no such thread")));
    assert!(face.get_script_info(9999).is_none());
    assert!(face.kill_script(id));
    assert!(!face.kill_script(id));
    assert!(!face.with_thread(id, &mut |_| panic!("killed")));
    std::fs::remove_dir_all(dir).unwrap();
}
