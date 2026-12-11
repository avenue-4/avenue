//! Logs the error message, then raises the value at the top of the stack with `lua_error`.
//! The logging does not change the raised value or the status of the protected call.

use super::*;
use std::cell::Cell;

thread_local! {
    /// The cSCLua the test C functions act on (a raw pointer: `lua_error` leaves those frames with
    /// a C `longjmp`, so they must not own anything with a destructor).
    static TARGET: Cell<*const Lua> = const { Cell::new(std::ptr::null()) };
}

/// Pushes "raised value" and calls `ISCLua::error` with a different message (the fixed path).
unsafe extern "C" fn raise_through_sclua(_: *mut lua_State) -> c_int {
    // SAFETY: TARGET points at the SCLua the test keeps alive for the whole call.
    let sc = unsafe { &*TARGET.with(Cell::get) };
    LuaInterface::push_string(sc, "raised value");
    LuaInterface::error(sc, "advisor script: bad trigger")
}

/// Raises the value at the top of the stack with `lua_error` without logging the message.
unsafe extern "C" fn raise_unlogged(_: *mut lua_State) -> c_int {
    // SAFETY: as above.
    let sc = unsafe { &*TARGET.with(Cell::get) };
    LuaInterface::push_string(sc, "raised value");
    sc.main_thread().error("advisor script: bad trigger")
}

fn lua_str(sc: &Lua, code: &str) -> String {
    assert_eq!(LuaInterface::do_string(sc, &format!("r = tostring({code})")), 0);
    LuaInterface::get_global(sc, "r");
    let s = LuaInterface::to_string(sc, -1).unwrap();
    LuaInterface::set_top(sc, 0);
    s
}

/// The value `pcall(f)` caught (`select` is Lua 5.1; this is 5.0).
fn raised(sc: &Lua, f: &str) -> String {
    assert_eq!(LuaInterface::do_string(sc, &format!("local ok, e = pcall({f}) r = tostring(e)")), 0);
    LuaInterface::get_global(sc, "r");
    let s = LuaInterface::to_string(sc, -1).unwrap();
    LuaInterface::set_top(sc, 0);
    s
}

fn opened_with_log() -> (Rc<Lua>, Rc<RefCell<Vec<String>>>) {
    let sc = Lua::new();
    assert!(sc.open_lua5(0));
    let log = Rc::new(RefCell::new(Vec::new()));
    let sink = log.clone();
    sc.set_script_error_log(Some(Rc::new(move |m: &str| sink.borrow_mut().push(m.to_string()))));
    TARGET.with(|t| t.set(Rc::as_ptr(&sc)));
    LuaInterface::register(&*sc, raise_through_sclua, "raise_logged");
    LuaInterface::register(&*sc, raise_unlogged, "raise_unlogged");
    (sc, log)
}

#[test]
fn error_message_reaches_the_log() {
    let (sc, log) = opened_with_log();
    assert_eq!(lua_str(&sc, "pcall(raise_logged)"), "false");
    assert_eq!(*log.borrow(), ["advisor script: bad trigger"]);
    TARGET.with(|t| t.set(std::ptr::null()));
}

#[test]
fn raised_value_and_status_are_unchanged_by_the_log() {
    let (sc, log) = opened_with_log();
    // Same pcall result and the same raised value (the top of the stack, not the message).
    let fixed = raised(&sc, "raise_logged");
    let before = raised(&sc, "raise_unlogged");
    assert_eq!(fixed, "raised value");
    assert_eq!(fixed, before);
    // Same status from a script that does not catch it (`lua_dostring`: Lua 5.0 LUA_ERRRUN = 1), with an
    // `_ALERT` that keeps the test output quiet.
    assert_eq!(LuaInterface::do_string(&*sc, "function _ALERT(m) end"), 0);
    let st_fixed = LuaInterface::do_string(&*sc, "raise_logged()");
    let st_before = LuaInterface::do_string(&*sc, "raise_unlogged()");
    assert_eq!(st_fixed, 1);
    assert_eq!(st_fixed, st_before);
    assert_eq!(LuaInterface::get_top(&*sc), 0, "the stack is left as before the fix");
    // Only the path through ISCLua::error logs.
    assert_eq!(log.borrow().len(), 2);
    TARGET.with(|t| t.set(std::ptr::null()));
}

#[test]
fn clearing_the_log_restores_stderr() {
    let (sc, log) = opened_with_log();
    sc.set_script_error_log(None);
    // Goes to stderr now; the raise is the same.
    assert_eq!(raised(&sc, "raise_logged"), "raised value");
    assert!(log.borrow().is_empty());
    TARGET.with(|t| t.set(std::ptr::null()));
}
