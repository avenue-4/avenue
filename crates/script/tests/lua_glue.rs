//! Behaviour of the `Lua5` glue on the embedded Lua 5.0.

use std::cell::RefCell;
use std::rc::Rc;

use framework::VariantValue;
use script::lua::core::{OPEN_COMPAT_LUA4, THREAD_FLAG_KEEP};
use script::lua::script_server::SCRIPT_SERVER_OPEN_FLAGS;
use script::lua::{CommandGenerator, CommandServer, Lua5, LuaScriptServer, ParameterSet, default_error_report_text};

type Log = Rc<RefCell<Vec<(Option<i32>, i32, String)>>>;

fn lua_with_log() -> (Lua5, Log) {
    let mut lua = Lua5::new();
    assert!(lua.open(SCRIPT_SERVER_OPEN_FLAGS));
    let log: Log = Rc::default();
    let l2 = log.clone();
    lua.set_error_reporter(
        Some(Rc::new(move |id, st, msg: &str| l2.borrow_mut().push((id, st, msg.to_owned())))),
        true,
    );
    (lua, log)
}

fn eval_num(lua: &Lua5, expr: &str) -> f64 {
    let m = lua.main_thread();
    assert_eq!(m.do_string(&format!("__r = {expr}")), 0, "{expr}");
    m.get_global("__r");
    let v = m.to_number(-1);
    m.pop(1);
    v
}

fn eval_str(lua: &Lua5, expr: &str) -> String {
    let m = lua.main_thread();
    assert_eq!(m.do_string(&format!("__r = tostring({expr})")), 0, "{expr}");
    m.get_global("__r");
    let v = m.to_string(-1).unwrap();
    m.pop(1);
    v
}

#[test]
fn lua_is_5_0_and_main_thread_is_registered() {
    let (lua, _) = lua_with_log();
    // the binary embeds Lua 5.0 (not 5.0.x): `strings` finds "Lua 5.0"
    assert_eq!(eval_str(&lua, "_VERSION"), "Lua 5.0");
    assert_eq!(lua.thread_ids(), vec![0]);
    assert_eq!(lua.main_thread().id(), 0);
    assert!(lua.main_thread().is_valid());
    // main thread is flagged running forever
    assert_eq!(lua.thread_status(0), 2);
    assert_eq!(eval_num(&lua, "coroutine.id()"), 0.0);
    assert_eq!(eval_str(&lua, "coroutine.status(0)"), "running");
    // 5.0-only API present
    assert!(lua.gc_count() > 0);
    assert_eq!(eval_str(&lua, "type(gcinfo)"), "function");
    assert_eq!(eval_str(&lua, "type(_TRACEBACK)"), "function");
}

#[test]
fn coroutine_replacement_ids_flags_and_status() {
    let (lua, _) = lua_with_log();
    let m = lua.main_thread();
    let src = r#"
        log = {}
        local f = function(a) table.insert(log, a); local b = coroutine.yield(a + 1); table.insert(log, b); return "done" end
        t = coroutine.create(f)
        r1, v1 = coroutine.resume(t, 10)
        s1 = coroutine.status(t)
        r2, v2 = coroutine.resume(t, 20)
        s2 = coroutine.status(t)     -- auto-destroyed (no L flag)
        ok3, e3 = coroutine.resume(t)
        k = coroutine.create(function() coroutine.yield() end, "L")
        coroutine.resume(k); coroutine.resume(k)
        sk = coroutine.status(k)     -- kept: dead
        cls = coroutine.class(k)
        par = coroutine.parent(k)
        dmain, emain = coroutine.destroy(0)
        dbad, ebad = coroutine.destroy(999)
        okc, ec = pcall(coroutine.create, print)
    "#;
    assert_eq!(m.do_string(src), 0);
    assert_eq!(eval_num(&lua, "t"), 1.0);
    assert_eq!(eval_str(&lua, "r1"), "true");
    assert_eq!(eval_num(&lua, "v1"), 11.0);
    assert_eq!(eval_str(&lua, "s1"), "suspended");
    assert_eq!(eval_str(&lua, "v2"), "done");
    assert_eq!(eval_str(&lua, "s2"), "invalid");
    assert_eq!(eval_str(&lua, "ok3"), "false");
    assert_eq!(eval_str(&lua, "e3"), "Resuming Lua thread with invalid ID: 1.");
    assert_eq!(eval_num(&lua, "k"), 2.0);
    assert_eq!(eval_str(&lua, "sk"), "dead");
    assert_eq!(eval_num(&lua, "cls"), 724046071.0);
    assert_eq!(eval_num(&lua, "par"), -1.0);
    assert_eq!(eval_str(&lua, "emain"), "Destruction of the main Lua thread is disallowed.");
    assert_eq!(eval_str(&lua, "ebad"), "Bad Lua thread ID: 999");
    assert_eq!(eval_str(&lua, "ec"), "Lua function is expected as the first parameter.");
    assert_eq!(lua.thread_ids(), vec![0, 2]);
}

#[test]
fn parented_threads_and_resume_rules() {
    let (lua, _) = lua_with_log();
    let m = lua.main_thread();
    // From the main state a "P" thread is created (main has a thread object).
    let src = r#"
        inner_id = -2
        outer = coroutine.create(function()
            inner_id = coroutine.create(function() coroutine.yield() end, "PR")
            parent_seen = coroutine.parent(inner_id)
            coroutine.resume(inner_id)
            coroutine.yield()
        end, "L")
        coroutine.resume(outer)
        okr, er = coroutine.resume(inner_id)     -- R: only the parent may resume
        okd, ed = coroutine.destroy(inner_id)    -- P: only itself or parent
        coroutine.destroy(outer)                 -- kills the child too
        valid_after = coroutine.valid(inner_id)
    "#;
    assert_eq!(m.do_string(src), 0);
    assert_eq!(eval_num(&lua, "parent_seen"), eval_num(&lua, "outer"));
    assert_eq!(eval_str(&lua, "okr"), "false");
    assert_eq!(
        eval_str(&lua, "er"),
        format!("Lua thread {} is only resumable by its parent.", eval_num(&lua, "inner_id"))
    );
    assert_eq!(eval_str(&lua, "okd"), "false");
    assert!(eval_str(&lua, "ed").ends_with("can only be killed by itlself or its parent."));
    assert_eq!(eval_str(&lua, "valid_after"), "false");
    assert_eq!(lua.thread_ids(), vec![0]);
}

#[test]
fn wrap_and_create_class_quirk() {
    let (lua, _) = lua_with_log();
    let m = lua.main_thread();
    assert_eq!(m.do_string("w = coroutine.wrap(function(a) local b = coroutine.yield(a*2) return b+1 end)"), 0);
    assert_eq!(m.do_string("a = w(5); b = w(7)"), 0);
    assert_eq!(eval_num(&lua, "a"), 10.0);
    assert_eq!(eval_num(&lua, "b"), 8.0);
    // Faithful bug: the class argument is read from index 2 (the flag string).
    assert_eq!(eval_num(&lua, "coroutine.create(function() end, 'L', 724046071)"), -1.0);
}

#[test]
fn compat_lua4_bootstrap_and_tags() {
    let (lua, _) = lua_with_log();
    assert!(
        script::lua::compat::COMPAT_WITH_LUA4_SCRIPT
            .starts_with("-------------------------------------------------------------------\n-- Real globals")
    );
    assert_eq!(script::lua::compat::COMPAT_WITH_LUA4_SCRIPT.len(), 4071);
    // functions from the bootstrap script
    assert_eq!(eval_num(&lua, "getn({1,2,3})"), 3.0);
    assert_eq!(eval_str(&lua, "strupper('abc')"), "ABC");
    assert_eq!(eval_num(&lua, "floor(sin(90) + 0.5)"), 1.0); // degrees
    assert_eq!(eval_num(&lua, "dostring('return 5')"), 5.0);
    // tag API
    let src = r#"
        tg = newtag()
        u = settag({}, tg)
        tg_of = tag(u)
        notag = tag({})
        settagmethod(tg, "index", function(t, k) return k .. "!" end)
        idx = u.foo
        gm = type(gettagmethod(tg, "gettable"))
        unknown = gettagmethod(tg, "bogus")
        same = (globals() == _G)
    "#;
    assert_eq!(lua.main_thread().do_string(src), 0);
    let tg = eval_num(&lua, "tg");
    assert!(tg >= 1.0);
    assert_eq!(eval_num(&lua, "tg_of"), tg);
    assert_eq!(eval_num(&lua, "notag"), -1.0);
    assert_eq!(eval_str(&lua, "idx"), "foo!");
    assert_eq!(eval_str(&lua, "gm"), "function");
    assert_eq!(eval_str(&lua, "unknown"), "nil");
    assert_eq!(eval_str(&lua, "same"), "true");
}

#[test]
fn compat_needs_io_lib() {
    // Without io (no `os` table in 5.0) the bootstrap fails and tags are not registered.
    let mut lua = Lua5::new();
    assert!(lua.open(OPEN_COMPAT_LUA4 | 0x4 | 0x8 | 0x20));
    let m = lua.main_thread();
    m.get_global("newtag");
    assert_eq!(m.type_of(-1), 0);
}

#[test]
fn error_reporting_paths() {
    let (lua, log) = lua_with_log();
    let m = lua.main_thread();
    // LoadString reports syntax errors (status 3) when the message is a string
    assert_eq!(m.load_string("x = = 1"), 3);
    m.pop(1);
    // DoString errors go to _ALERT -> reporter with status 1
    assert_ne!(m.do_string("error('boom')"), 0);
    // CallProtected installs _TRACEBACK when a reporter exists
    assert_eq!(m.load_string("local t = nil; return t.x"), 0);
    assert_eq!(m.call_protected(0, 0, 0, true), 1);
    // ResumeThread reports with the thread id
    m.load_string("error('in thread')");
    m.push_nil(); // registry moves 2 values: function and new thread; the nil is consumed
    m.pop(1);
    let id = lua.create_thread(THREAD_FLAG_KEEP, script::ids::CLSID_GZLUA5_THREAD);
    assert!(id > 0);
    let (ok, _) = lua.resume_thread(id, 0, false);
    assert!(!ok);
    let log = log.borrow();
    assert_eq!(log[0].1, 3);
    assert_eq!(log[1].1, 1);
    assert!(log[1].2.contains("boom"));
    assert_eq!(log[2].1, 1);
    assert!(log[2].2.contains("stack traceback"), "{}", log[2].2);
    assert_eq!(log[3], (Some(id), 1, log[3].2.clone()));
    assert!(log[3].2.contains("in thread"));
}

#[test]
fn default_error_text() {
    let t = default_error_report_text(Some(3), 3, "msg");
    let rule = "=".repeat(91);
    assert_eq!(
        t,
        format!("GZLua5 script error !\n\n  Thread ID :\t3\n Error Type :\tSyntax\n\n{rule}\nmsg\n{rule}\n\n")
    );
    assert!(default_error_report_text(None, 9, "x").contains("Thread ID :\tUnknown\n Error Type :\tUnknown\n"));
}

struct FakeServer {
    calls: RefCell<Vec<(u32, Vec<VariantValue>)>>,
}

impl CommandServer for FakeServer {
    fn execute_command(&self, cmd_id: u32, params: &ParameterSet, results: &mut ParameterSet) -> i32 {
        let mut v = Vec::new();
        let mut id = params.first_id();
        while id != -1 {
            v.push(params.get(id.cast_unsigned()).unwrap().clone());
            id = params.next_id(id.cast_unsigned());
        }
        self.calls.borrow_mut().push((cmd_id, v));
        results.set_status(0);
        results.append(VariantValue::Float64(1.5));
        results.append(VariantValue::Bool(true));
        results.append(VariantValue::String("hi".into()));
        results.append(VariantValue::Uint32(7));
        0
    }
    fn register_command_generator(&self, _: &Rc<CommandGenerator>) -> bool {
        true
    }
    fn unregister_command_generator(&self, _: &Rc<CommandGenerator>) -> bool {
        true
    }
}

#[test]
fn script_server_runs_threads_with_app_commands() {
    let server = Rc::new(FakeServer { calls: RefCell::default() });
    let mut s = LuaScriptServer::new();
    assert!(!LuaScriptServer::new().init(None), "no command server -> Init fails");
    assert!(s.init(Some(server.clone())));
    assert!(s.command_generator().unwrap().command_registered(0x1234, "dothing", "grp"));
    // re-registration with the same name is accepted, with another name not
    assert!(s.command_generator().unwrap().command_registered(0x1234, "dothing", "x"));
    assert!(!s.command_generator().unwrap().command_registered(0x1234, "other", "x"));

    let src = r#"
        out = {}
        out.name = arg[0]
        out.flag = arg.fast
        out.size = arg.size
        out.count = arg.count
        st, a, b, c, d = sc4app.dothing("s", 2, true, {})
        out.st = st; out.a = a; out.b = b; out.c = c; out.d = d
        coroutine.yield()
        out.after = true
    "#;
    let id = s.run_script_string(src, "test.lua", "-fast /size:12");
    assert!(id > 0);
    assert_eq!(s.messages[0].msg_type, script::ids::MSG_LUA_SCRIPT_STARTED);
    s.on_tick(); // runs to the yield
    let m = s.lua().unwrap().main_thread();
    let get = |k: &str| {
        m.do_string(&format!("__r = tostring(out.{k})"));
        m.get_global("__r");
        let v = m.to_string(-1).unwrap();
        m.pop(1);
        v
    };
    assert_eq!(get("name"), "test.lua");
    assert_eq!(get("flag"), "true");
    assert_eq!(get("size"), "12");
    assert_eq!(get("count"), "3");
    assert_eq!(get("st"), "0");
    assert_eq!(get("a"), "1.5");
    assert_eq!(get("b"), "true");
    assert_eq!(get("c"), "hi");
    assert_eq!(get("d"), "7");
    assert_eq!(get("after"), "nil");
    let calls = server.calls.borrow();
    assert_eq!(calls[0].0, 0x1234);
    assert!(
        matches!(&calls[0].1[..], [VariantValue::String(s), VariantValue::Float64(n), VariantValue::Bool(true), VariantValue::Float64(z)] if s == "s" && *n == 2.0 && *z == 0.0)
    );
    drop(calls);
    s.on_tick(); // finishes
    assert_eq!(get("after"), "true");
    assert_eq!(s.script_ids(), [] as [i32; 0]);
    assert_eq!(s.messages.last().unwrap().msg_type, script::ids::MSG_LUA_SCRIPT_ENDED);
    assert_eq!(s.messages.last().unwrap().script_id, id);
}

#[test]
fn auto_yield_hook_steps_lines() {
    let server = Rc::new(FakeServer { calls: RefCell::default() });
    let mut s = LuaScriptServer::new();
    assert!(s.init(Some(server)));
    let id = s.run_script_string("n = 1\nn = 2\nn = 3\n", "steps", "");
    assert!(s.set_script_auto_yield_enabled(id, true));
    let lua_n = |s: &LuaScriptServer| {
        let m = s.lua().unwrap().main_thread();
        m.get_global("n");
        let v = m.to_number(-1);
        m.pop(1);
        v
    };
    s.on_tick();
    let first = lua_n(&s);
    s.on_tick();
    let second = lua_n(&s);
    assert!(second > first || second == 3.0, "{first} {second}");
    for _ in 0..5 {
        s.on_tick();
    }
    assert_eq!(lua_n(&s), 3.0);
    assert_eq!(s.script_ids(), [] as [i32; 0]);
    // kill message carries -1 (id read after OnDestroy)
    let id2 = s.run_script_string("coroutine.yield()", "k", "");
    assert!(s.kill_script(id2));
    assert_eq!(
        *s.messages.last().unwrap(),
        script::lua::ScriptMessage { msg_type: script::ids::MSG_LUA_SCRIPT_ENDED, script_id: -1, value: 0 }
    );
}

/// A command server that, from inside the running script, reads the running script id and
/// turns its auto-yield on through the re-entrant accessors (what MiscCommandSystemSupport's
/// SetScriptAutoYield(-1, true) does while the server is borrowed by `OnTick`).
struct AutoYieldServer {
    seen: RefCell<Vec<(i32, bool, bool)>>,
}

impl CommandServer for AutoYieldServer {
    fn execute_command(&self, _cmd_id: u32, _params: &ParameterSet, results: &mut ParameterSet) -> i32 {
        let id = script::lua::script_server::running_script_id();
        let other = script::lua::script_server::set_running_script_auto_yield(id + 1000, true);
        let own = script::lua::script_server::set_running_script_auto_yield(id, true);
        self.seen.borrow_mut().push((id, other, own));
        results.set_status(0);
        0
    }
    fn register_command_generator(&self, _: &Rc<CommandGenerator>) -> bool {
        true
    }
    fn unregister_command_generator(&self, _: &Rc<CommandGenerator>) -> bool {
        true
    }
}

#[test]
fn running_script_accessors_reach_the_script_being_resumed() {
    use script::lua::script_server::{running_script_id, set_running_script_auto_yield};
    let server = Rc::new(AutoYieldServer { seen: RefCell::default() });
    let mut s = LuaScriptServer::new();
    assert!(s.init(Some(server.clone())));
    assert!(s.command_generator().unwrap().command_registered(0x77, "autoyield", "grp"));
    // Outside OnTick there is no running script.
    assert_eq!(running_script_id(), -1);
    assert!(!set_running_script_auto_yield(-1, true));
    let id = s.run_script_string("sc4app.autoyield()\nn = 1\nn = 2\nn = 3\n", "ay", "");
    assert!(id > 0);
    assert_eq!(running_script_id(), -1, "RunScriptString does not resume");
    s.on_tick();
    assert_eq!(*server.seen.borrow(), vec![(id, false, true)]);
    assert_eq!(running_script_id(), -1, "restored after the resume");
    // Auto-yield is on: the script stopped at a line change instead of running to the end.
    assert_eq!(s.script_ids(), vec![id]);
    for _ in 0..8 {
        s.on_tick();
    }
    assert_eq!(s.script_ids(), [] as [i32; 0]);
}

/// Init registers the Lua script server with the framework tick, but only on the first call; a second Init does nothing.
/// Shutdown removes the server from the framework tick.
#[test]
fn script_server_init_adds_itself_to_the_framework_tick() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let l = log.clone();
    let mut s = LuaScriptServer::new();
    s.set_framework_tick(Some(Box::new(move |add| l.borrow_mut().push(add))));
    assert!(s.init(Some(Rc::new(FakeServer { calls: RefCell::default() }))));
    assert!(s.init(Some(Rc::new(FakeServer { calls: RefCell::default() }))));
    assert_eq!(*log.borrow(), vec![true]);
    assert!(s.shutdown());
    assert_eq!(*log.borrow(), vec![true, false]);
}

/// A pop or `set_top` below the stack base leaves the stack empty, and the next push lands at the base.
/// That is undefined behaviour and is not reproduced here: `Thread::pop` and `Thread::set_top` clamp the top to the base instead.
#[test]
fn pop_below_the_base_empties_the_stack_instead_of_going_under_it() {
    use script::lua::core::settop_clamp_count;
    let mut lua = Lua5::new();
    assert!(lua.open(SCRIPT_SERVER_OPEN_FLAGS));
    let m = lua.main_thread();
    assert_eq!(m.get_top(), 0);
    let c0 = settop_clamp_count();
    m.pop(1);
    m.pop(3);
    m.set_top(-5);
    assert_eq!(m.get_top(), 0, "the top never goes under the base");
    assert_eq!(settop_clamp_count() - c0, 3);
    m.push_number(7.0);
    assert_eq!(m.get_top(), 1);
    assert_eq!(m.to_number(-1), 7.0);
    m.pop(1);
    assert_eq!(m.get_top(), 0);
    assert_eq!(settop_clamp_count() - c0, 3, "a balanced pop is not clamped");
    assert!(lua.close());
}
