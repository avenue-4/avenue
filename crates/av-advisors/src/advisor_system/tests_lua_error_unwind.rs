//! A Lua error raised inside an extension (Lua 5.0 raises with `longjmp`) must not cross a Rust frame
//! that owns a value with a destructor: on Windows `longjmp` unwinds the stack and runs those
//! cleanups (a double free), elsewhere it skips them (a leak). The extension thunk is the frame
//! between Lua and the extension, so it must hold no reference to the scripting interface.
use super::*;
use av_iface::prelude::ctx;
use av_testkit::api::FakeLuaInterface;
use script::lua::Lua5;

/// The scripting interface over a real Lua 5.0 state: the calls the `print` extension makes.
struct RealLua {
    lua: Lua5,
}
impl Object for RealLua {}
impl FakeLuaInterface for RealLua {
    fn get_top(&self) -> i32 {
        self.lua.main_thread().get_top()
    }
    fn get_global(&self, name: &str) {
        self.lua.main_thread().get_global(name);
    }
    fn push_value(&self, index: i32) {
        self.lua.main_thread().push_value(index);
    }
    fn raw_call(&self, num_args: i32, num_results: i32) {
        self.lua.main_thread().call(num_args, num_results);
    }
    fn to_string(&self, index: i32) -> Option<String> {
        self.lua.main_thread().to_string(index)
    }
    fn error(&self, message: &str) -> i32 {
        self.lua.main_thread().error(message)
    }
    fn pop(&self, count: i32) {
        self.lua.main_thread().pop(count);
    }
}

/// Opens a Lua state, registers the advisor `print` thunk as the global `print`, installs a resolver
/// that answers the interface for any state, runs `prelude` and then `chunk`, and returns the status
/// of `chunk` and the interface's strong count before and after it.
fn run_print(prelude: &str, chunk: &str) -> (i32, usize, usize) {
    let mut lua = Lua5::new();
    assert!(lua.open(0));
    let real = Rc::new(RealLua { lua });
    let resolver = real.clone();
    ctx().set_sclua_of_state_statics(Some(Rc::new(move |_: *mut av_iface::lua_State| {
        Some(resolver.clone() as Rc<dyn LuaInterface>)
    })));
    let print = crate::advice_api::with_g_lua_extensions(|v| v.iter().position(|e| e.name == "print"))
        .expect("print is an advisor extension");
    let t = real.lua.main_thread();
    t.register(lua_extension_trampoline(print), "print");
    assert_eq!(t.do_string(prelude), 0);
    let before = Rc::strong_count(&real);
    let status = t.do_string(chunk);
    let after = Rc::strong_count(&real);
    ctx().set_sclua_of_state_statics(None);
    (status, before, after)
}

/// Behaviour: `print` whose `tostring` raises a Lua error propagates the error to the protected
/// call and leaves the interface's reference count as it was.
/// Why: the original's `print` calls `tostring` with an unprotected `lua_call`, so the script's
/// error unwinds through the extension's C function with `longjmp`; a reference held by that
/// frame is skipped (a leak) or released by the unwinder after the frame's state is gone (a double
/// free on Windows).
#[test]
fn print_with_a_raising_tostring_keeps_no_reference() {
    let (status, before, after) = run_print("tostring = function(v) error('boom') end", "print(1)");
    assert_ne!(status, 0, "the error reaches the protected call");
    assert_eq!(after, before);
}

/// Behaviour: `print` whose `tostring` returns no string raises its own error, which reaches the
/// protected call, and the interface's reference count is unchanged.
/// Why: the original's `print` raises "`tostring' must return a string to `print'" with
/// `lua_error` from inside the extension's C function.
#[test]
fn print_raising_its_own_error_keeps_no_reference() {
    let (status, before, after) = run_print("tostring = function(v) return nil end", "print(1)");
    assert_ne!(status, 0, "the error reaches the protected call");
    assert_eq!(after, before);
}

/// Behaviour: a `print` that does not raise returns normally with the count unchanged.
/// Why: the thunk's lookup reference is released on the normal path as well.
#[test]
fn print_without_an_error_keeps_no_reference() {
    let (status, before, after) = run_print("x = 1", "print(1, 'a')");
    assert_eq!(status, 0);
    assert_eq!(after, before);
}
