//! Tests of the safe Lua layer: typed push/get, the stack, tables, registry refs, protected calls,
//! loading, coroutines, userdata, the debug interface and the callback macros.

use super::*;
use std::ffi::c_int;

fn vm() -> LuaVm {
    let vm = LuaVm::open().expect("lua_open");
    vm.state().open_base();
    // The library leaves its table on the stack, so the stack is reset to empty here.
    vm.state().set_top(0);
    vm
}

#[test]
fn push_and_read_typed_values() {
    let vm = vm();
    let l = vm.state();
    l.push_number(2.5);
    l.push_boolean(true);
    l.push_str("hello");
    l.push_bytes(b"a\0b");
    l.push_nil();
    assert_eq!(l.top(), 5);
    assert_eq!([1, 2, 3, 4, 5].map(|i| l.type_of(i)), [LUA_TNUMBER, LUA_TBOOLEAN, LUA_TSTRING, LUA_TSTRING, LUA_TNIL]);
    assert_eq!(l.type_of(6), LUA_TNONE);
    assert_eq!(l.to_number(1), 2.5);
    assert!(l.to_boolean(2));
    assert_eq!(l.to_bytes(3).unwrap(), b"hello");
    assert_eq!(l.to_bytes(4).unwrap(), b"a\0b"); // embedded NUL kept by push_bytes
    assert_eq!(l.str_len(4), 3);
    assert_eq!(l.to_bytes(5), None);
    assert_eq!(l.to_string_lossy(3).as_deref(), Some("hello"));
    // a number converts to its string in place
    assert_eq!(l.to_bytes(1).unwrap(), b"2.5");
    assert_eq!(l.type_of(1), LUA_TSTRING);
    assert_eq!(l.type_name(LUA_TTABLE), "table");
}

#[test]
fn push_str_stops_at_the_first_nul_like_lua_pushstring() {
    let vm = vm();
    let l = vm.state();
    l.push_str("ab\0cd");
    assert_eq!(l.to_bytes(-1).unwrap(), b"ab");
    l.push_cstr(c"xyz");
    assert_eq!(l.to_bytes(-1).unwrap(), b"xyz");
    l.push_cstr_or_nil(None);
    assert_eq!(l.type_of(-1), LUA_TNIL);
    l.push_cstr_or_nil(Some(c"q"));
    assert_eq!(l.to_bytes(-1).unwrap(), b"q");
}

#[test]
fn stack_manipulation_follows_the_c_api() {
    let vm = vm();
    let l = vm.state();
    for n in 1..=4 {
        l.push_number(f64::from(n));
    }
    l.insert(1); // 4 1 2 3
    assert_eq!((1..=4).map(|i| l.to_number(i)).collect::<Vec<_>>(), [4.0, 1.0, 2.0, 3.0]);
    l.remove(2); // 4 2 3
    l.push_value(1); // 4 2 3 4
    l.replace(2); // 4 4 3
    assert_eq!((1..=3).map(|i| l.to_number(i)).collect::<Vec<_>>(), [4.0, 4.0, 3.0]);
    assert!(l.raw_equal(1, 2));
    assert!(!l.raw_equal(1, 3));
    l.pop(1);
    assert_eq!(l.top(), 2);
    l.set_top(0);
    assert_eq!(l.top(), 0);
    assert!(l.check_stack(100));
}

#[test]
fn tables_registry_and_globals() {
    let vm = vm();
    let l = vm.state();
    l.new_table();
    l.push_str("k");
    l.push_number(7.0);
    l.raw_set(1);
    l.push_str("k");
    l.raw_get(1);
    assert_eq!(l.to_number(-1), 7.0);
    l.pop(1);
    l.push_str("seq");
    l.raw_set_i(1, 3);
    l.raw_get_i(1, 3);
    assert_eq!(l.to_bytes(-1).unwrap(), b"seq");
    l.pop(1);
    // iteration visits each pair once
    let mut seen = 0;
    l.push_nil();
    while l.next(1) {
        seen += 1;
        l.pop(1);
    }
    assert_eq!(seen, 2);
    assert_eq!(l.top(), 1);
    // globals through gettable/settable
    l.push_str("g");
    l.push_number(11.0);
    l.set_table(LUA_GLOBALSINDEX);
    l.push_str("g");
    l.get_table(LUA_GLOBALSINDEX);
    assert_eq!(l.to_number(-1), 11.0);
    // registry refs
    l.pop(1);
    l.push_str("ref me");
    let r = l.registry_ref();
    l.raw_get_i(LUA_REGISTRYINDEX, r);
    assert_eq!(l.to_bytes(-1).unwrap(), b"ref me");
    l.registry_unref(r);
}

#[test]
#[should_panic(expected = "a table is required")]
fn raw_get_on_a_non_table_panics_instead_of_corrupting_memory() {
    let vm = vm();
    let l = vm.state();
    l.push_number(1.0);
    l.push_number(2.0);
    l.raw_get(1);
}

#[test]
fn metatables_and_environments() {
    let vm = vm();
    let l = vm.state();
    l.new_table(); // t
    assert!(!l.get_metatable(1));
    l.new_table(); // mt
    assert_eq!(l.set_metatable(1), 1);
    assert!(l.get_metatable(1));
    assert_eq!(l.type_of(-1), LUA_TTABLE);
    l.pop(1);
    l.push_cstr(c"x");
    assert!(!l.new_userdata(0).is_null());
    l.get_fenv(LUA_GLOBALSINDEX);
    assert_eq!(l.type_of(-1), LUA_TTABLE);
}

lua_cfunction!(
    /// `add(a, b)` as a C function.
    fn add(l) {
        l.push_number(l.to_number(1) + l.to_number(2));
        1
    }
);

lua_cfunction!(fn failing(l) {
    l.raise(c"boom")
});

#[test]
fn c_functions_pcall_and_errors() {
    let vm = vm();
    let l = vm.state();
    l.push_cfunction(add);
    l.push_number(2.0);
    l.push_number(3.0);
    assert_eq!(l.pcall(2, 1, 0), 0);
    assert_eq!(l.to_number(-1), 5.0);
    l.set_top(0);
    assert!(l.is_cfunction(-1) || l.top() == 0);

    l.push_cfunction(failing);
    assert_eq!(l.pcall(0, 0, 0), LUA_ERRRUN);
    assert_eq!(l.to_string_lossy(-1).as_deref(), Some("boom"));
    l.set_top(0);

    // upvalues through push_cclosure
    l.push_number(10.0);
    l.push_cclosure(upvalue_plus_arg, 1);
    l.push_number(5.0);
    assert_eq!(l.pcall(1, 1, 0), 0);
    assert_eq!(l.to_number(-1), 15.0);
}

lua_cfunction!(fn upvalue_plus_arg(l) {
    l.push_number(l.to_number(lua_upvalueindex(1)) + l.to_number(1));
    1
});

#[test]
fn load_and_run_chunks() {
    let vm = vm();
    let l = vm.state();
    assert_eq!(l.do_string(c"x = 1 + 2"), 0);
    l.push_str("x");
    l.get_table(LUA_GLOBALSINDEX);
    assert_eq!(l.to_number(-1), 3.0);
    l.pop(1);
    assert_eq!(l.load_buffer(b"return 40 + 2", c"chunk"), 0);
    assert_eq!(l.pcall(0, 1, 0), 0);
    assert_eq!(l.to_number(-1), 42.0);
    l.pop(1);
    assert_eq!(l.load_buffer(b"this is not lua", c"bad"), LUA_ERRSYNTAX);
    assert_eq!(l.type_of(-1), LUA_TSTRING);
    l.pop(1);
    assert_eq!(l.do_buffer(b"error('x')", c"e"), LUA_ERRRUN);
    l.set_top(0);
    assert_eq!(l.load_file(c"/nonexistent/file.lua"), LUA_ERRFILE);
}

#[test]
fn coroutines_resume_and_yield() {
    let vm = vm();
    let l = vm.state();
    assert_eq!(l.load_buffer(b"return function(a) coroutine.yield(a + 1); return a + 10 end", c"co"), 0);
    assert_eq!(l.pcall(0, 1, 0), 0);
    let th = l.new_thread();
    // [chunk, thread] on l; move the function to the thread
    l.insert(-2);
    l.xmove(th, 1);
    assert_eq!(th.top(), 1);
    th.push_number(5.0);
    assert_eq!(th.resume(1), 0); // Lua 5.0: 0 for a yield too
    assert_eq!(th.to_number(-1), 6.0);
    assert_eq!(l.to_thread(-1), Some(th));
    assert_eq!(th.main_thread(), l);
    assert_eq!(l.main_thread(), l);
    assert_eq!(l.nccalls(), 0);
}

#[test]
fn user_slot_is_per_state() {
    let vm = vm();
    let l = vm.state();
    let mut x = 5u8;
    l.set_user_slot((&raw mut x).cast::<c_void>());
    assert_eq!(l.user_slot().cast::<u8>(), &raw mut x);
    // a new thread has a slot of its own
    let th = l.new_thread();
    th.set_user_slot(std::ptr::null_mut());
    assert_eq!(l.user_slot().cast::<u8>(), &raw mut x);
    assert!(th.user_slot().is_null());
    l.set_user_slot(std::ptr::null_mut());
}

lua_hook!(fn line_hook(l, ar) {
    l.get_info(c"l", ar);
    COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
});
static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[test]
fn debug_stack_locals_and_hooks() {
    let vm = vm();
    let l = vm.state();
    let mut ar = DebugInfo::default();
    assert!(!l.get_stack(0, &mut ar), "no function is running");
    l.set_hook(Some(line_hook), LUA_MASKLINE, 0);
    assert_eq!(l.do_string(c"local y = 1\ny = y + 1\n"), 0);
    l.set_hook(None, 0, 0);
    let n = COUNT.load(std::sync::atomic::Ordering::Relaxed);
    assert!(n >= 1, "line hook fired {n} times");
    // a Lua function with an upvalue: name and value
    assert_eq!(l.do_string(c"local u = 9; function getu() return u end"), 0);
    l.push_str("getu");
    l.get_table(LUA_GLOBALSINDEX);
    assert_eq!(l.get_upvalue(-1, 1).map(std::ffi::CStr::to_bytes), Some(&b"u"[..]));
    assert_eq!(l.to_number(-1), 9.0);
    assert!(l.get_upvalue(-2, 2).is_none());
}

#[test]
fn gc_counters_answer() {
    let vm = vm();
    let l = vm.state();
    assert!(l.gc_count() > 0);
    let t = l.gc_threshold();
    l.set_gc_threshold(t + 1);
    assert_eq!(l.gc_threshold(), t + 1);
}

/// Type predicates follow the C API (a numeric string is a number, a number is a string, full and
/// light userdata are both userdata) and every type has its Lua 5.0 name.
#[test]
fn type_predicates_and_names() {
    let vm = vm();
    let l = vm.state();
    let mut cell = 0u8;
    l.push_str("12");
    l.push_number(3.0);
    l.push_cfunction(add);
    l.push_light_userdata((&raw mut cell).cast::<c_void>());
    assert!(!l.new_userdata(4).is_null());
    l.new_table();
    assert!(l.is_number(1), "a numeric string is a number");
    assert_eq!(l.type_of(1), LUA_TSTRING, "and is not converted by the check");
    assert!(l.is_string(2), "a number is a string");
    assert!(!l.is_number(6));
    assert!(l.is_cfunction(3));
    assert!(!l.is_cfunction(1));
    assert!(l.to_cfunction(3).is_some());
    assert!(l.is_userdata(4) && l.is_userdata(5) && !l.is_userdata(6));
    assert_eq!(l.type_of(4), LUA_TLIGHTUSERDATA);
    assert_eq!(l.type_of(5), LUA_TUSERDATA);
    assert_eq!(l.to_userdata(4).cast::<u8>(), &raw mut cell);
    let names = [
        (LUA_TNIL, "nil"),
        (LUA_TBOOLEAN, "boolean"),
        (LUA_TLIGHTUSERDATA, "userdata"),
        (LUA_TNUMBER, "number"),
        (LUA_TSTRING, "string"),
        (LUA_TTABLE, "table"),
        (LUA_TFUNCTION, "function"),
        (LUA_TUSERDATA, "userdata"),
        (LUA_TTHREAD, "thread"),
        (LUA_TNONE, "no value"),
    ];
    for (t, n) in names {
        assert_eq!(l.type_name(t), n);
    }
}

/// Conversions of unsuitable values give the C API's neutral answers instead of failing: 0, false
/// (only nil and false are false; 0 is true), no bytes, null pointers.
#[test]
fn conversions_of_unsuitable_values() {
    let vm = vm();
    let l = vm.state();
    l.push_str("not a number");
    l.new_table();
    l.push_number(0.0);
    l.push_nil();
    l.push_boolean(false);
    l.push_str("  42  ");
    l.push_str("1e2");
    assert_eq!(l.to_number(1), 0.0);
    assert_eq!(l.to_number(2), 0.0);
    assert_eq!(l.to_number(30), 0.0, "an index above the top");
    assert_eq!(l.to_number(6), 42.0, "surrounding blanks are allowed");
    assert_eq!(l.to_number(7), 100.0);
    assert!(l.to_boolean(3), "0 is true in Lua");
    assert!(!l.to_boolean(4));
    assert!(!l.to_boolean(5));
    assert!(!l.to_boolean(30));
    assert_eq!(l.to_bytes(2), None);
    assert_eq!(l.to_bytes(30), None);
    assert_eq!(l.str_len(2), 0);
    assert!(l.to_cfunction(1).is_none());
    assert!(l.to_userdata(3).is_null());
    assert!(l.to_thread(3).is_none());
    assert_eq!(l.top(), 7, "nothing was pushed or popped");
}

/// Comparisons and concatenation: an unacceptable index compares false, `concat(0)` pushes the
/// empty string and `concat(1)` leaves the value alone.
#[test]
fn comparisons_and_concatenation() {
    let vm = vm();
    let l = vm.state();
    l.push_number(1.0);
    l.push_number(2.0);
    l.push_str("a");
    l.push_str("b");
    l.push_str("a");
    assert!(l.less_than(1, 2));
    assert!(!l.less_than(2, 1));
    assert!(l.less_than(3, 4));
    assert!(l.equal(3, 5));
    assert!(l.raw_equal(3, 5));
    assert!(!l.equal(1, 3));
    assert!(!l.equal(1, 30));
    assert!(!l.less_than(1, 30));
    l.set_top(0);
    l.push_str("a");
    l.push_number(1.0);
    l.push_str("b");
    l.concat(3);
    assert_eq!(l.top(), 1);
    assert_eq!(l.to_bytes(-1).unwrap(), b"a1b");
    l.concat(1);
    assert_eq!(l.top(), 1);
    l.concat(0);
    assert_eq!(l.top(), 2);
    assert_eq!(l.to_bytes(-1).unwrap(), b"");
}

lua_cfunction!(fn compare_args(l) {
    let r = l.less_than(1, 2);
    l.push_boolean(r);
    1
});

lua_cfunction!(fn concat_args(l) {
    l.concat(2);
    1
});

lua_cfunction!(fn raise_top(l) {
    l.error()
});

lua_cfunction!(fn want_table(l) {
    l.check_type(1, LUA_TTABLE);
    l.push_boolean(true);
    1
});

lua_cfunction!(fn widget_error(l) {
    l.type_error(2, c"widget")
});

fn pcall_message(l: LuaState, nargs: c_int) -> (c_int, String) {
    let st = l.pcall(nargs, 1, 0);
    let msg = l.to_string_lossy(-1).unwrap_or_default();
    l.set_top(0);
    (st, msg)
}

/// Errors raised inside C functions (comparison of unlike types, concatenation of a table,
/// argument checks, `lua_error` with a non-string value) unwind to the protected call.
#[test]
fn errors_raised_in_c_functions_reach_pcall() {
    let vm = vm();
    let l = vm.state();
    l.push_cfunction(compare_args);
    l.push_number(1.0);
    l.push_str("x");
    let (st, msg) = pcall_message(l, 2);
    assert_eq!(st, LUA_ERRRUN);
    assert!(msg.contains("attempt to compare"), "{msg}");

    l.push_cfunction(concat_args);
    l.new_table();
    l.push_str("x");
    let (st, msg) = pcall_message(l, 2);
    assert_eq!(st, LUA_ERRRUN);
    assert!(msg.contains("concatenate"), "{msg}");

    l.push_cfunction(want_table);
    l.push_number(1.0);
    let (st, msg) = pcall_message(l, 1);
    assert_eq!(st, LUA_ERRRUN);
    assert!(msg.contains("table expected, got number"), "{msg}");
    l.push_cfunction(want_table);
    l.new_table();
    assert_eq!(l.pcall(1, 1, 0), 0);
    assert!(l.to_boolean(-1));
    l.set_top(0);

    l.push_cfunction(widget_error);
    let (st, msg) = pcall_message(l, 0);
    assert_eq!(st, LUA_ERRRUN);
    assert!(msg.contains("widget expected"), "{msg}");

    // The raised value may be any value: here a table.
    l.push_cfunction(raise_top);
    l.new_table();
    assert_eq!(l.pcall(1, 0, 0), LUA_ERRRUN);
    assert_eq!(l.type_of(-1), LUA_TTABLE);
    assert_eq!(l.top(), 1);
}

/// A message handler rewrites the error; a handler slot that holds no function turns any error
/// into `LUA_ERRERR`.
#[test]
fn pcall_message_handlers() {
    let vm = vm();
    let l = vm.state();
    assert_eq!(l.load_buffer(b"return function(m) return 'H:' .. m end", c"h"), 0);
    assert_eq!(l.pcall(0, 1, 0), 0);
    assert_eq!(l.load_buffer(b"error('x', 0)", c"e"), 0);
    assert_eq!(l.pcall(0, 1, 1), LUA_ERRRUN);
    assert_eq!(l.to_bytes(-1).unwrap(), b"H:x");
    l.set_top(0);
    l.push_number(7.0);
    assert_eq!(l.load_buffer(b"error('y')", c"e"), 0);
    assert_eq!(l.pcall(0, 0, 1), LUA_ERRERR);
    assert_eq!(l.to_bytes(-1).unwrap(), b"error in error handling");
}

/// Unbounded Lua recursion and unbounded C recursion (an `__index` that indexes itself) both stop
/// with a "stack overflow" error that pcall catches, and the state keeps working afterwards.
#[test]
fn lua_and_c_stack_overflows_are_caught() {
    let vm = vm();
    let l = vm.state();
    assert_eq!(l.load_buffer(b"local function f() return 1 + f() end return f()", c"rec"), 0);
    let (st, msg) = pcall_message(l, 0);
    assert_eq!(st, LUA_ERRRUN);
    assert!(msg.contains("stack overflow"), "{msg}");
    let src = b"local t = setmetatable({}, {}) getmetatable(t).__index = function(t, k) return t[k] end return t.x";
    assert_eq!(l.load_buffer(src, c"cstack"), 0);
    let (st, msg) = pcall_message(l, 0);
    assert_eq!(st, LUA_ERRRUN);
    assert!(msg.contains("stack overflow"), "{msg}");
    assert_eq!(l.load_buffer(b"return 2 + 2", c"after"), 0);
    assert_eq!(l.pcall(0, 1, 0), 0);
    assert_eq!(l.to_number(-1), 4.0);
}

/// A coroutine that raises reports the error from `resume` and is dead afterwards; a yield from
/// inside a pcall is refused (C-call boundary) and the refusal is an ordinary error value.
#[test]
fn coroutine_errors_dead_resume_and_yield_across_pcall() {
    let vm = vm();
    let l = vm.state();
    assert_eq!(l.load_buffer(b"return function() error('in co', 0) end", c"co"), 0);
    assert_eq!(l.pcall(0, 1, 0), 0);
    let th = l.new_thread();
    l.insert(-2);
    l.xmove(th, 1);
    assert_eq!(th.resume(0), LUA_ERRRUN);
    assert_eq!(th.to_bytes(-1).unwrap(), b"in co");
    th.set_top(0);
    assert_eq!(th.resume(0), LUA_ERRRUN);
    assert!(th.to_string_lossy(-1).unwrap().contains("cannot resume dead coroutine"));

    l.set_top(0);
    assert_eq!(l.load_buffer(b"return function() return pcall(coroutine.yield, 1) end", c"co2"), 0);
    assert_eq!(l.pcall(0, 1, 0), 0);
    let th2 = l.new_thread();
    l.insert(-2);
    l.xmove(th2, 1);
    assert_eq!(th2.resume(0), 0);
    assert_eq!(th2.top(), 2);
    assert!(!th2.to_boolean(1));
    assert!(th2.to_string_lossy(2).unwrap().contains("yield across"));
}

/// Userdata blocks keep their bytes; metatables go on tables and userdata (not numbers) and nil
/// removes them; environments belong to Lua functions only, and a C function reports the globals.
#[test]
fn userdata_metatables_and_function_environments() {
    let vm = vm();
    let l = vm.state();
    let p = l.new_userdata(16).cast::<u8>();
    for i in 0..16u8 {
        // SAFETY: `p` is the 16-byte block of the userdata on the stack.
        unsafe { *p.add(usize::from(i)) = i };
    }
    assert_eq!(l.to_userdata(-1).cast::<u8>(), p);
    // SAFETY: as above.
    assert_eq!(unsafe { *p.add(15) }, 15);
    l.new_table();
    assert_eq!(l.set_metatable(-2), 1);
    assert!(l.get_metatable(-1));
    l.pop(1);
    l.push_nil();
    assert_eq!(l.set_metatable(-2), 1);
    assert!(!l.get_metatable(-1), "nil removed it");
    l.push_number(1.0);
    l.new_table();
    assert_eq!(l.set_metatable(-2), 0, "a number has no metatable of its own");

    l.set_top(0);
    assert_eq!(l.load_buffer(b"return x", c"env"), 0);
    l.new_table();
    l.push_str("x");
    l.push_number(5.0);
    l.raw_set(-3);
    assert_eq!(l.set_fenv(1), 1);
    l.get_fenv(1);
    l.push_str("x");
    l.raw_get(-2);
    assert_eq!(l.to_number(-1), 5.0);
    l.set_top(1);
    assert_eq!(l.pcall(0, 1, 0), 0);
    assert_eq!(l.to_number(-1), 5.0, "the function reads its own environment");

    l.set_top(0);
    l.push_cfunction(add);
    l.new_table();
    assert_eq!(l.set_fenv(1), 0);
    l.get_fenv(1);
    l.push_value(LUA_GLOBALSINDEX);
    assert!(l.raw_equal(-1, -2));
}

/// `luaL_ref`: nil has the fixed reference -1 (and is popped), references are distinct, a freed
/// reference is reused, and unref of -1 is a no-op.
#[test]
fn registry_references_are_reused() {
    let vm = vm();
    let l = vm.state();
    let top = l.top();
    l.push_nil();
    assert_eq!(l.registry_ref(), -1);
    assert_eq!(l.top(), top);
    l.push_str("a");
    let r1 = l.registry_ref();
    l.push_str("b");
    let r2 = l.registry_ref();
    assert!(r1 > 0 && r2 > 0 && r1 != r2);
    l.registry_unref(r1);
    l.push_str("c");
    let r3 = l.registry_ref();
    assert_eq!(r3, r1, "a freed reference is reused");
    l.registry_unref(-1);
    l.raw_get_i(LUA_REGISTRYINDEX, r3);
    l.raw_get_i(LUA_REGISTRYINDEX, r2);
    assert_eq!(l.to_bytes(-2).unwrap(), b"c");
    assert_eq!(l.to_bytes(-1).unwrap(), b"b");
    assert_eq!(l.top(), top + 2);
}

/// `lua_checkstack` refuses growth past the C stack limit and grants reasonable requests, which
/// then hold hundreds of values.
#[test]
fn check_stack_limits_and_deep_stacks() {
    let vm = vm();
    let l = vm.state();
    assert!(!l.check_stack(1_000_000));
    assert!(l.check_stack(1000));
    for i in 0..1000 {
        l.push_number(f64::from(i));
    }
    assert_eq!(l.top(), 1000);
    assert_eq!(l.to_number(1000), 999.0);
    assert_eq!(l.to_number(-1000), 0.0);
    l.pop(1000);
    assert_eq!(l.top(), 0);
}

struct Pieces {
    parts: Vec<&'static [u8]>,
    next: usize,
}

unsafe extern "C" fn pieces_reader(_l: *mut lua_State, ud: *mut c_void, sz: *mut usize) -> *const c_char {
    // SAFETY: `ud` is the `Pieces` handed to `load`, alive for the call.
    let p = unsafe { &mut *ud.cast::<Pieces>() };
    let part = p.parts.get(p.next).copied();
    p.next += 1;
    let (ptr, n) = part.map_or((std::ptr::null(), 0), |b| (b.as_ptr().cast::<c_char>(), b.len()));
    // SAFETY: `sz` is the size out-parameter Lua passes to the reader.
    unsafe { *sz = n };
    ptr
}

/// `lua_load` with a chunk reader that hands the source over in pieces; the chunk name is cut at
/// its first NUL and names the chunk in syntax errors.
#[test]
fn load_with_a_chunk_reader() {
    let vm = vm();
    let l = vm.state();
    let mut ok = Pieces { parts: vec![b"return 6 ", b"* 7"], next: 0 };
    // SAFETY: the reader follows the chunk-reader contract and `ok` outlives the call.
    let st = unsafe { l.load(pieces_reader, (&raw mut ok).cast::<c_void>(), "=pieces\0ignored") };
    assert_eq!(st, 0);
    assert_eq!(l.pcall(0, 1, 0), 0);
    assert_eq!(l.to_number(-1), 42.0);
    l.set_top(0);
    let mut bad = Pieces { parts: vec![b"x = = 1"], next: 0 };
    // SAFETY: as above.
    let st = unsafe { l.load(pieces_reader, (&raw mut bad).cast::<c_void>(), "=mychunk\0ignored") };
    assert_eq!(st, LUA_ERRSYNTAX);
    let msg = l.to_string_lossy(-1).unwrap();
    assert!(msg.starts_with("mychunk:1:"), "{msg}");
}

/// Files: `dofile` runs a chunk, `loadfile` reports syntax errors, and a missing file is a file
/// error that leaves the stack as it was.
#[test]
fn files_run_load_and_fail() {
    let vm = vm();
    let l = vm.state();
    let dir = std::env::temp_dir();
    let good = dir.join(format!("state_good_{}.lua", std::process::id()));
    let bad = dir.join(format!("state_bad_{}.lua", std::process::id()));
    std::fs::write(&good, b"result = 6 * 7").unwrap();
    std::fs::write(&bad, b"x = = 1").unwrap();
    let c = |p: &std::path::Path| CString::new(p.to_str().unwrap()).unwrap();
    assert_eq!(l.do_file(&c(&good)), 0);
    l.push_str("result");
    l.get_table(LUA_GLOBALSINDEX);
    assert_eq!(l.to_number(-1), 42.0);
    l.set_top(0);
    assert_eq!(l.load_file(&c(&bad)), LUA_ERRSYNTAX);
    l.set_top(0);
    let missing = dir.join(format!("state_missing_{}.lua", std::process::id()));
    assert_eq!(l.do_file(&c(&missing)), LUA_ERRFILE);
    assert_eq!(l.top(), 0);
    let _ = std::fs::remove_file(&good);
    let _ = std::fs::remove_file(&bad);
}

static COUNT_EVENTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static CALL_EVENTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

lua_hook!(fn count_hook(_l, _ar) {
    COUNT_EVENTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
});

lua_hook!(fn call_hook(_l, _ar) {
    CALL_EVENTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
});

/// Count hooks fire every N instructions and call/return hooks on calls; removing the hook stops
/// them.
#[test]
fn count_and_call_hooks() {
    use std::sync::atomic::Ordering::Relaxed;
    let vm = vm();
    let l = vm.state();
    l.set_hook(Some(count_hook), LUA_MASKCOUNT, 1);
    assert_eq!(l.do_string(c"local s = 0 for i = 1, 100 do s = s + i end"), 0);
    l.set_hook(None, 0, 0);
    let n = COUNT_EVENTS.load(Relaxed);
    assert!(n >= 100, "{n}");
    assert_eq!(l.do_string(c"local s = 0 for i = 1, 100 do s = s + i end"), 0);
    assert_eq!(COUNT_EVENTS.load(Relaxed), n);
    l.set_hook(Some(call_hook), LUA_MASKCALL | LUA_MASKRET, 0);
    assert_eq!(l.do_string(c"local function f() end f() f()"), 0);
    l.set_hook(None, 0, 0);
    assert!(CALL_EVENTS.load(Relaxed) >= 4);
}

lua_cfunction!(
    /// Reports what the debug interface sees from inside a C function: the first local of the
    /// calling chunk (value and name), the chunk source and line, and its own name.
    fn probe(l) {
        let mut ar = DebugInfo::default();
        if !l.get_stack(1, &mut ar) {
            return 0;
        }
        l.get_info(c"Sl", &mut ar);
        let line = ar.currentline;
        let name = l.get_local(&ar, 1);
        if name.is_none() {
            l.push_nil();
        }
        l.push_cstr_or_nil(name);
        l.push_str(&debug_source(&ar));
        l.push_number(f64::from(line));
        let mut here = DebugInfo::default();
        l.get_stack(0, &mut here);
        l.get_info(c"n", &mut here);
        l.push_str(&debug_name(&here));
        5
    }
);

/// From a C function: level 1 is the calling chunk (source, current line, its locals), level 0
/// is the C function under the global name it was called by; a cleared record reads as "".
#[test]
fn debug_interface_from_a_c_function() {
    let vm = vm();
    let l = vm.state();
    l.push_str("probe");
    l.push_cfunction(probe);
    l.set_table(LUA_GLOBALSINDEX);
    let src = b"local alpha = 3\nv, n, src, line, me = probe()";
    assert_eq!(l.load_buffer(src, c"=probe_chunk"), 0);
    assert_eq!(l.pcall(0, 0, 0), 0);
    let global = |k: &str| {
        l.push_str(k);
        l.get_table(LUA_GLOBALSINDEX);
        let v = l.to_string_lossy(-1).unwrap_or_default();
        l.pop(1);
        v
    };
    assert_eq!(global("v"), "3");
    assert_eq!(global("n"), "alpha");
    assert_eq!(global("src"), "=probe_chunk");
    assert_eq!(global("line"), "2");
    assert_eq!(global("me"), "probe");
    let empty = DebugInfo::default();
    assert_eq!(debug_source(&empty), "");
    assert_eq!(debug_name(&empty), "");
}

/// A C closure's upvalues have the empty name; a missing upvalue or a non-function gives none.
#[test]
fn c_closure_upvalues() {
    let vm = vm();
    let l = vm.state();
    l.push_number(10.0);
    l.push_cclosure(upvalue_plus_arg, 1);
    assert_eq!(l.get_upvalue(-1, 1).map(CStr::to_bytes), Some(&b""[..]));
    assert_eq!(l.to_number(-1), 10.0);
    l.pop(1);
    assert!(l.get_upvalue(-1, 2).is_none());
    l.push_number(1.0);
    assert!(l.get_upvalue(-1, 1).is_none());
    assert_eq!(l.top(), 2);
    // SAFETY: null is allowed for the optional form.
    assert!(unsafe { LuaState::from_raw_opt(std::ptr::null_mut()) }.is_none());
    // SAFETY: the state is live.
    assert_eq!(unsafe { LuaState::from_raw_opt(l.as_ptr()) }, Some(l));
}

#[test]
#[should_panic(expected = "a table or nil is required on top")]
fn set_metatable_needs_a_table_or_nil_on_top() {
    let vm = vm();
    let l = vm.state();
    l.new_table();
    l.push_number(1.0);
    l.set_metatable(1);
}

#[test]
#[should_panic(expected = "a table is required on top")]
fn set_fenv_needs_a_table_on_top() {
    let vm = vm();
    let l = vm.state();
    assert_eq!(l.load_buffer(b"return 1", c"f"), 0);
    l.push_number(1.0);
    l.set_fenv(1);
}

#[test]
#[should_panic(expected = "a table is required")]
fn next_on_a_non_table_panics_instead_of_corrupting_memory() {
    let vm = vm();
    let l = vm.state();
    l.push_number(1.0);
    l.push_nil();
    l.next(1);
}

#[test]
#[should_panic(expected = "a table is required")]
fn raw_set_i_on_a_non_table_panics_instead_of_corrupting_memory() {
    let vm = vm();
    let l = vm.state();
    l.push_str("s");
    l.push_number(1.0);
    l.raw_set_i(1, 1);
}

fn _assert_c_int(_: c_int) {}

/// A new thread's engine slot starts null. Lua allocates states without clearing them, so a slot
/// left as allocated holds whatever a reused heap block contained (a freed thread's owner pointer,
/// or allocator bookkeeping), which the glue would read as a Lua5Thread. On macOS,
/// `MallocScribble=1` fills fresh blocks with 0xAA and makes a missing clear fail here.
#[test]
fn new_threads_start_with_a_null_engine_slot() {
    let fresh = LuaVm::open().expect("lua_open");
    assert!(fresh.state().user_slot().is_null(), "the main state of a new VM");
    drop(fresh);
    let vm = vm();
    let l = vm.state();
    let mut sentinel = 0u8;
    for i in 0..64 {
        let th = l.new_thread();
        assert!(th.user_slot().is_null(), "thread {i} starts with slot {:p}", th.user_slot());
        th.set_user_slot((&raw mut sentinel).cast::<c_void>());
        l.pop(1);
        // Collect now, so the thread's block goes back to the allocator for the next one.
        l.set_gc_threshold(0);
    }
}
