//! Covers the breakpoint slots, `ShouldBreak`, `GetScriptInfo`, `EnumerateScriptIDs` and the face.
use super::*;
use crate::lua::command_generator::ParameterSet;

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

fn changed(s: &LuaScriptServer) -> usize {
    s.messages.iter().filter(|m| m.msg_type == MSG_LUA_BREAKPOINT_CHANGED).count()
}

#[test]
fn info_and_ids() {
    let mut s = server();
    assert!(s.get_script_info(5).is_none());
    let a = s.run_script_string("coroutine.yield()", "a.lua", "");
    let b = s.run_script_string("coroutine.yield()", "b.lua", "");
    let mut v = vec![99];
    s.enumerate_script_ids(&mut v);
    assert_eq!(v, [99, a, b]);
    s.pause_script(b.cast_unsigned());
    let i = s.get_script_info(b).unwrap();
    assert_eq!(
        (i.thread_id, i.source.as_slice(), i.name.as_str(), i.paused, i.resume_count, i.active),
        (b, &b"coroutine.yield()"[..], "b.lua", 1, 0, true)
    );
}

#[test]
fn exists_toggle_and_inverted_set() {
    let mut s = server();
    let id = s.run_script_string("coroutine.yield()", "a.lua", "").cast_unsigned();
    assert!(!s.toggle_breakpoint_exists(999, "a.lua", 3));
    assert!(s.toggle_breakpoint_exists(id, "a.lua", 3));
    assert!(s.get_breakpoint_exists(id, "A.LUA", 3), "IsEqual ignores case");
    assert!(!s.get_breakpoint_exists(id, "a.lua", 4));
    assert_eq!(changed(&s), 1);
    let e = &s.thread_data(id).unwrap().breakpoints[0];
    assert_eq!(
        *e,
        BreakpointEntry {
            thread_id: id.cast_signed(),
            script_name: "a.lua".into(),
            line: 3,
            enabled: true,
            condition: String::new()
        }
    );
    assert!(s.toggle_breakpoint_exists(id, "a.lua", 3));
    assert!(!s.get_breakpoint_exists(id, "a.lua", 3));
    assert_eq!(changed(&s), 2);
    // SetBreakpointExists(.., false) CREATES, (.., true) removes (the original's inversion)
    assert!(s.set_breakpoint_exists(id, "a.lua", 7, false));
    assert!(s.get_breakpoint_exists(id, "a.lua", 7));
    assert!(s.set_breakpoint_exists(id, "a.lua", 7, false));
    assert_eq!(changed(&s), 3, "no message when nothing changed");
    assert!(s.set_breakpoint_exists(id, "a.lua", 7, true));
    assert!(!s.get_breakpoint_exists(id, "a.lua", 7));
    assert_eq!(changed(&s), 4);
    assert!(!s.set_breakpoint_exists(999, "a.lua", 7, true));
    assert_eq!(s.messages.last().unwrap().script_id, id.cast_signed());
}

#[test]
fn enabled_condition_and_list() {
    let mut s = server();
    let id = s.run_script_string("coroutine.yield()", "a.lua", "").cast_unsigned();
    assert!(!s.get_breakpoint_enabled(id, "a.lua", 1));
    // SetBreakpointEnabled creates: posted though the flag equals the new one
    assert!(s.set_breakpoint_enabled(id, "a.lua", 1, true));
    assert_eq!(changed(&s), 1);
    assert!(s.set_breakpoint_enabled(id, "a.lua", 1, true));
    assert_eq!(changed(&s), 1);
    assert!(s.set_breakpoint_enabled(id, "a.lua", 1, false));
    assert!(!s.get_breakpoint_enabled(id, "a.lua", 1));
    assert_eq!(changed(&s), 2);
    // the condition is only written when already equal (inverted test)
    assert_eq!(s.get_breakpoint_condition(id, "a.lua", 1).as_deref(), Some(""));
    assert!(s.set_breakpoint_condition(id, "a.lua", 1, "x > 1"));
    assert_eq!(s.get_breakpoint_condition(id, "a.lua", 1).as_deref(), Some(""), "a different condition is not stored");
    assert_eq!(changed(&s), 2);
    assert!(s.set_breakpoint_condition(id, "a.lua", 1, ""));
    assert_eq!(changed(&s), 3, "the equal condition is assigned and posted");
    assert_eq!(s.get_breakpoint_condition(id, "a.lua", 9), None, "missing entry");
    s.toggle_breakpoint_exists(id, "b.lua", 2);
    s.toggle_breakpoint_exists(id, "A.lua", 5);
    let mut l = vec![];
    assert!(s.get_breakpoint_entry_list(id, "a.lua", &mut l));
    assert_eq!(l.iter().map(|b| b.line).collect::<Vec<_>>(), [1, 5]);
    assert!(!s.get_breakpoint_entry_list(999, "a.lua", &mut l));
    assert!(l.is_empty());
}

#[test]
fn should_break_holds_the_script() {
    let mut s = server();
    let src = "n = 0\nwhile true do\n  n = n + 1\n  coroutine.yield()\nend\n";
    let id = s.run_script_string(src, "loop.lua", "");
    let n = |s: &LuaScriptServer| {
        let m = s.lua().unwrap().main_thread();
        m.get_global("n");
        let v = m.to_number(-1);
        m.pop(1);
        v
    };
    s.on_tick();
    s.on_tick();
    assert_eq!(n(&s), 2.0);
    // The script is suspended in the yield on line 4.
    let (mut name, mut line) = (String::new(), 0);
    let lua = s.lua().unwrap();
    let t = lua.get_thread(id).unwrap();
    assert!(crate::lua::debug_info::get_current_script_name_and_line(&t, 1, &mut name, &mut line));
    drop(lua);
    // A breakpoint on the level-0 name/line stops the resumes.
    let (mut n0, mut l0) = (String::new(), -1);
    {
        let lua = s.lua().unwrap();
        let t = lua.get_thread(id).unwrap();
        crate::lua::debug_info::get_current_script_name_and_line(&t, 0, &mut n0, &mut l0);
    }
    s.toggle_breakpoint_exists(id.cast_unsigned(), &n0, l0);
    s.on_tick();
    assert_eq!(n(&s), 2.0, "held by the breakpoint");
    s.toggle_breakpoint_exists(id.cast_unsigned(), &n0, l0);
    s.on_tick();
    assert_eq!(n(&s), 3.0);
    // A breakpoint elsewhere does not hold it.
    s.toggle_breakpoint_exists(id.cast_unsigned(), "other.lua", l0);
    s.on_tick();
    assert_eq!(n(&s), 4.0);
}

#[test]
fn face_does_not_block_inside_a_borrow() {
    let rc = Rc::new(std::cell::RefCell::new(server()));
    let face = ScriptServerFace(rc.clone());
    let id = face.run_script_file("/nonexistent/x.lua", "");
    assert_eq!(id, 0);
    let id = rc.borrow_mut().run_script_string("coroutine.yield()", "a.lua", "");
    assert!(face.toggle_breakpoint_exists(id.cast_unsigned(), "a.lua", 1));
    let mut l = vec![];
    assert!(face.get_breakpoint_entry_list(id.cast_unsigned(), "a.lua", &mut l) && l.len() == 1);
    assert_eq!(face.get_last_created_script_id(), id);
    let mut seen = -2;
    assert!(face.with_thread(id, &mut |t| seen = t.id()));
    assert_eq!(seen, id);
    assert!(!face.with_thread(12345, &mut |_| ()));
    // Held mutably (as OnTick does): every slot answers, none panics.
    let held = rc.borrow_mut();
    assert!(face.get_script_info(id).is_none());
    assert!(!face.toggle_breakpoint_exists(id.cast_unsigned(), "a.lua", 1));
    assert_eq!(face.pause_script(id.cast_unsigned()), 0);
    assert!(!face.with_thread(id, &mut |_| ()));
    let mut v = vec![];
    face.enumerate_script_ids(&mut v);
    assert!(v.is_empty());
    assert_eq!(face.run_script_file("x", ""), -1);
    drop(held);
    assert!(face.kill_script(id));
    assert!(face.get_script_info(id).is_none());
}
