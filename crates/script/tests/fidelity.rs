//! Behaviour pinned to the original after the fidelity review (each test
//! names the original function / binary detail it follows).

use std::cell::RefCell;
use std::rc::Rc;

use framework::VariantValue;
use script::ids;
use script::lua::command_generator::CommandGenerator;
use script::lua::script_server::{SCRIPT_SERVER_OPEN_FLAGS, cmd_line, splitpath_fname};
use script::lua::{CommandServer, Lua5, LuaScriptServer, ParameterSet, ScriptMessage};
use script::terp::{ScriptTarget, ScriptTerp};
use script::ui::legacy_control::get_property_coords;
use script::ui::service::{ato_uint32_hex, resolution_group};
use script::ui::{UIScriptService, WinTree};

struct NullServer;
impl CommandServer for NullServer {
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

fn lua() -> Lua5 {
    let mut lua = Lua5::new();
    assert!(lua.open(SCRIPT_SERVER_OPEN_FLAGS));
    lua
}

fn eval_str(lua: &Lua5, expr: &str) -> String {
    let m = lua.main_thread();
    assert_eq!(m.do_string(&format!("__r = tostring({expr})")), 0, "{expr}");
    m.get_global("__r");
    let v = m.to_string(-1).unwrap();
    m.pop(1);
    v
}

fn server() -> LuaScriptServer {
    let mut s = LuaScriptServer::new();
    assert!(s.init(Some(Rc::new(NullServer))));
    s
}

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("script-fidelity-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

/// The command table is looked up by pushing the name and doing a raw get on the globals table, so an `__index` metamethod on the globals is not consulted.
#[test]
fn command_generator_table_is_a_raw_global() {
    let lua = lua();
    let m = lua.main_thread();
    assert_eq!(
        m.do_string("proxy = {} setmetatable(_G, {__index = function(t, k) if k == 'app' then return proxy end end})"),
        0
    );
    let g = CommandGenerator::new();
    assert!(g.init(Rc::new(NullServer), &lua, "app"));
    assert!(g.command_registered(7, "go", ""));
    assert_eq!(eval_str(&lua, "type(rawget(_G, 'app'))"), "table");
    assert_eq!(eval_str(&lua, "type(rawget(_G, 'app').go)"), "function");
    assert_eq!(eval_str(&lua, "proxy.go"), "nil");
    assert!(g.command_unregistered(7));
    assert_eq!(eval_str(&lua, "rawget(_G, 'app').go"), "nil");
}

/// Resuming decrements the first counter with no floor. When it is already 0, it posts the pause message (id -341116482) with value 0 and increments the second counter.
/// Pausing posts the message only on the transition from 0 to 1.
#[test]
fn pause_counter_has_no_floor_and_resume_posts_at_zero() {
    let mut s = server();
    let id = s.run_script_string("n = 0 while true do n = n + 1 coroutine.yield() end", "p", "");
    let base = s.messages.len();
    assert_eq!(s.resume_script(id.cast_unsigned()), -1, "not paused: the counter goes to -1");
    assert_eq!(s.messages.len(), base);
    s.on_tick(); // a negative counter still runs (`f80 > 0` skips)
    assert_eq!(eval_str(&s.lua().unwrap(), "n"), "1");
    assert_eq!(s.pause_script(id.cast_unsigned()), 0, "-1 -> 0: no message, still running");
    assert_eq!(s.messages.len(), base);
    assert_eq!(s.pause_script(id.cast_unsigned()), 1);
    assert_eq!(
        *s.messages.last().unwrap(),
        ScriptMessage { msg_type: ids::MSG_LUA_SCRIPT_PAUSED, script_id: id, value: 1 }
    );
    s.on_tick();
    assert_eq!(eval_str(&s.lua().unwrap(), "n"), "1", "paused");
    assert_eq!(s.resume_script(id.cast_unsigned()), 0);
    assert_eq!(
        *s.messages.last().unwrap(),
        ScriptMessage { msg_type: ids::MSG_LUA_SCRIPT_PAUSED, script_id: id, value: 0 }
    );
    assert_eq!(s.script_info(id), Some((0, 1, true)));
}

/// `RunScriptString`: `FileExists(name) ? GetPathName(name) : name` names the
/// global holding the chunk; `GetPathName` keeps Splitpath's fname.
#[test]
fn script_global_name_uses_the_file_stem() {
    assert_eq!(splitpath_fname(b"/a/b.c/Hello.World.lua"), b"Hello.World");
    assert_eq!(splitpath_fname(b"/a/b.c/noext"), b"noext");
    assert_eq!(splitpath_fname(b"plain"), b"plain");
    // '\' separates folders only on Windows, where the file calls take both separators.
    let windows: &[u8] = if cfg!(windows) { b"Hello.World" } else { b"C:\\a\\Hello.World" };
    assert_eq!(splitpath_fname(b"C:\\a\\Hello.World.lua"), windows);
    let path = tmp("Hello.World.lua");
    std::fs::write(&path, "x = 1").unwrap();
    let mut s = server();
    let id = s.run_script_file(path.to_str().unwrap(), "");
    assert!(id > 0);
    let id2 = s.run_script_string("y = 1", "not/a/file.txt", "");
    assert!(id2 > 0);
    let lua = s.lua().unwrap();
    assert_eq!(eval_str(&lua, "type(rawget(_G, 'Main - \"Hello.World\" - 1'))"), "function");
    assert_eq!(eval_str(&lua, "type(rawget(_G, 'Main - \"not/a/file.txt\" - 2'))"), "function");
}

/// `ReadFileIntoString`: raw bytes (no UTF-8 repair) and at most 1,000,000.
#[test]
fn script_files_are_raw_bytes_capped_at_one_million() {
    let p = tmp("latin1.lua");
    std::fs::write(&p, b"s = \"caf\xe9\"\n").unwrap();
    let mut s = server();
    assert!(s.run_script_file(p.to_str().unwrap(), "") > 0);
    s.on_tick();
    assert_eq!(eval_str(&s.lua().unwrap(), "string.byte(s, 4)"), "233");

    let p = tmp("big.lua");
    let mut b = b"n = 1\n--".to_vec();
    b.resize(1_000_000, b'x');
    b.extend_from_slice(b"\nn = 2\n");
    std::fs::write(&p, &b).unwrap();
    assert!(s.run_script_file(p.to_str().unwrap(), "") > 0);
    s.on_tick();
    assert_eq!(eval_str(&s.lua().unwrap(), "n"), "1", "the tail past 1,000,000 bytes is not read");
    assert_eq!(s.run_script_file(tmp("missing.lua").to_str().unwrap(), ""), 0);
}

/// CmdLine(const char*) -> ConvertStringArrayToString(string, vector).
#[test]
fn command_line_split_is_rz_cmd_line() {
    let v = |s: &[u8]| cmd_line(s).into_iter().map(|t| String::from_utf8(t).unwrap()).collect::<Vec<_>>();
    assert_eq!(v(b"  -a  /b:1 \t c \r\n"), ["-a", "/b:1", "c"]);
    assert_eq!(v(b"\"x y\" z"), ["x y", "z"]);
    // only a pair enclosing the whole token goes; inner quotes stay
    assert_eq!(v(b"a\"b c\"d e"), ["a\"b c\"d", "e"]);
    assert_eq!(v(b"\"a b"), ["\"a b"]);
    assert_eq!(v(b"x \"\" y"), ["x", "", "y"]);
    assert_eq!(v(b"\""), [""]);
    // whitespace is ' ' \t \n \r only
    assert_eq!(v(b"p\x0bq\x0cr"), ["p\x0bq\x0cr"]);
    assert_eq!(v(b" \t "), [] as [std::string::String; 0]);

    let mut s = server();
    let id = s.run_script_string("a1 = arg[1] c = arg.count k = arg['a\"b c\"d']", "args", "a\"b c\"d");
    assert!(id > 0);
    s.on_tick();
    let lua = s.lua().unwrap();
    assert_eq!(eval_str(&lua, "a1"), "a\"b c\"d");
    assert_eq!(eval_str(&lua, "c"), "2");
    assert_eq!(eval_str(&lua, "k"), "true");
}

/// `cThreadRegistry::Shutdown` destroys `begin()` until empty: the libc++
/// node order of `unordered_map<int, cThread>(1000)` (newest first here).
#[test]
fn shutdown_destroys_in_unordered_map_order() {
    let lua = lua();
    let m = lua.main_thread();
    assert_eq!(m.do_string("for i = 1, 5 do coroutine.create(function() coroutine.yield() end, 'L') end"), 0);
    assert_eq!(lua.shutdown_order(), [5, 4, 3, 2, 1, 0]);
    assert!(lua.destroy_thread(3));
    assert_eq!(lua.shutdown_order(), [5, 4, 2, 1, 0]);
    assert_eq!(lua.thread_ids(), [0, 1, 2, 4, 5]);
}

/// Public `const char*` entry points see the text up to the first NUL.
#[test]
fn c_string_parameters_stop_at_nul() {
    let lua = lua();
    let m = lua.main_thread();
    assert_eq!(m.do_string("x = 1\0 y = 2"), 0);
    assert_eq!(eval_str(&lua, "x"), "1");
    assert_eq!(eval_str(&lua, "y"), "nil");
    m.push_string("ab\0cd");
    assert_eq!(m.strlen(-1), 2);
    m.push_lstring(b"ab\0cd");
    assert_eq!(m.strlen(-1), 5);
    m.pop(2);
}

/// `CloneTag` = `CopyTagMethods(NewTag()`, tag); `ToUserTag` = *(void**)`ToUserData`.
#[test]
fn clone_tag_and_user_tags() {
    let lua = lua();
    let m = lua.main_thread();
    let t = m.new_tag();
    assert!(t > 0);
    assert_eq!(m.do_string("function idx(t, k) return 'v' .. k end"), 0);
    m.get_global("idx");
    m.set_tag_method(t, "index");
    let c = m.clone_tag(t);
    assert!(c > t);
    assert_eq!(m.do_string(&format!("u = settag({{}}, {c}) r = u.q")), 0);
    assert_eq!(eval_str(&lua, "r"), "vq");
    m.push_user_tag(0x1234 as *mut std::ffi::c_void, t);
    assert_eq!(m.to_user_tag(-1), 0x1234 as *mut std::ffi::c_void);
    assert_eq!(m.tag(-1), t);
    m.pop(1);
}

#[derive(Default)]
struct Rec {
    began: bool,
}
impl ScriptTarget for Rec {
    fn script_begin(&mut self, _: &mut ScriptTerp) {
        self.began = true;
    }
}

/// A zero-length script file returns 0 before `ExecuteScript` runs, so no script begin/end events are emitted.
#[test]
fn empty_script_file_is_not_executed() {
    let p = tmp("empty.txt");
    std::fs::write(&p, b"").unwrap();
    let mut t = ScriptTerp::new();
    let mut r = Rec::default();
    assert!(!t.execute_script_file(&mut r, p.to_str().unwrap()));
    assert!(!r.began);
    std::fs::write(&p, b" ").unwrap();
    assert!(t.execute_script_file(&mut r, p.to_str().unwrap()));
    assert!(r.began);
}

/// ScriptEnd(terp, false) releases the control set; the controls that own
/// their windows (`SetParameters` sets f38) remove them from the parent.
#[test]
fn failed_script_removes_the_windows_it_made() {
    let mut host = WinTree::with_legacy_classes();
    let mut svc = UIScriptService::new();
    svc.init();
    let src = "<LEGACY clsid=GZWinFlatRect id=1 area=(0,0,10,10)><children><LEGACY clsid=GZWinText id=2></children> <\"bad\">";
    assert!(svc.execute_script_string(&mut host, src).is_none());
    assert_eq!(host.windows.len(), 2);
    assert!(host.windows.iter().all(|w| w.removed));
    assert_eq!(host.roots, [] as [usize; 0]);
}

/// `AtoUint32HexA` reads at most 8 hex digits: a 5-digit width keeps the
/// first eight, not the low 32 bits.
#[test]
fn resolution_group_reads_eight_hex_digits() {
    assert_eq!(resolution_group(800, 600), 0x0800_0600);
    assert_eq!(resolution_group(10240, 768), 0x1024_0076);
    assert_eq!(ato_uint32_hex(b"  0x1234zz"), 0x1234);
    assert_eq!(ato_uint32_hex(b"123456789"), 0x1234_5678);
    assert_eq!(ato_uint32_hex(b"0x"), 0);
}

/// sscanf: `%d` and a format space skip C `isspace`, which includes \v.
#[test]
fn property_scanf_skips_vertical_tab() {
    let p = [(259u32, Some(VariantValue::String("(\x0b5,\x0b6)".into())))];
    assert_eq!(get_property_coords(&p, 259), Some((5, 6)));
}

#[test]
fn reporter_sees_thread_wrappers() {
    let lua = lua();
    let m = lua.main_thread();
    m.push_number(5.0);
    let r = m.r#ref();
    m.get_ref(r);
    assert_eq!(m.to_number(-1), 5.0);
    m.pop(1);
    m.unref(r);
    m.get_global_table();
    assert!(m.is_table(-1));
    m.get_registry_table();
    assert!(m.raw_equal(-1, -1) && !m.raw_equal(-1, -2));
    m.pop(2);
    assert_eq!(m.type_name(5), "table");
    let log: Rc<RefCell<Vec<String>>> = Rc::default();
    let l2 = log.clone();
    lua.set_error_reporter(Some(Rc::new(move |_, _, s: &str| l2.borrow_mut().push(s.to_owned()))), true);
    assert_eq!(m.load_string("return ("), 3);
    m.pop(1);
    assert_eq!(log.borrow().len(), 1);
}
