use super::*;

#[test]
fn version_and_extraspace() {
    #[allow(clippy::multiple_unsafe_ops_per_block, reason = "a test script of dependent FFI calls on one state")]
    // SAFETY: `L` comes from lua_open, is checked non-null and used only on this thread until lua_close; every C
    // string passed is a NUL-terminated literal that outlives the call.
    unsafe {
        // The original game's lua_version()/_VERSION string ("Lua 5.0").
        let v = std::ffi::CStr::from_ptr(lua_version()).to_str().unwrap();
        assert_eq!(v, "Lua 5.0");
        assert_eq!(av_lua_extraspace(), 16);
        let L = lua_open();
        assert!(!L.is_null());
        assert_eq!(av_lua_mainthread(L), L);
        luaopen_base(L);
        let src = c"x = 1 + 2";
        assert_eq!(lua_dostring(L, src.as_ptr()), 0);
        lua_pushstring(L, c"x".as_ptr());
        lua_gettable(L, LUA_GLOBALSINDEX);
        assert_eq!(lua_tonumber(L, -1), 3.0);
        lua_close(L);
    }
}

/// Runs `src` (which must set the global `r`) and returns `tostring(r)`.
///
/// # Safety
/// Nothing beyond the FFI contract: `src` is a valid chunk; the state is opened and closed inside.
unsafe fn eval(src: &std::ffi::CStr) -> String {
    #[allow(clippy::multiple_unsafe_ops_per_block, reason = "a test script of dependent FFI calls on one state")]
    // SAFETY: `L` comes from lua_open and is used only here until lua_close; `src` and the literals are
    // NUL-terminated; the string returned by lua_tostring is copied before the state is closed.
    unsafe {
        let L = lua_open();
        luaopen_base(L);
        assert_eq!(lua_dostring(L, src.as_ptr()), 0);
        lua_pushstring(L, c"tostring".as_ptr());
        lua_gettable(L, LUA_GLOBALSINDEX);
        lua_pushstring(L, c"r".as_ptr());
        lua_gettable(L, LUA_GLOBALSINDEX);
        lua_call(L, 1, 1);
        let s = std::ffi::CStr::from_ptr(lua_tostring(L, -1)).to_string_lossy().into_owned();
        lua_close(L);
        s
    }
}

/// Behaviour that tells the original 5.0 apart from the 5.0.1-5.0.3 bug-fix
/// releases; the game ships 5.0, bugs included.
#[test]
fn behaves_like_lua_5_0_not_5_0_3() {
    #[allow(clippy::multiple_unsafe_ops_per_block, reason = "a test script of dependent FFI calls on one state")]
    // SAFETY: `eval` is safe to call with any NUL-terminated chunk (own state per call).
    unsafe {
        assert_eq!(eval(c"r = _VERSION"), "Lua 5.0");
        // 5.0 luaB_rawget has no lua_settop(L, 2): the key is the top value.
        // (5.0.3: 1)
        assert_eq!(eval(c"local t = {a = 1, b = 2} r = rawget(t, 'a', 'b')"), "2");
        // 5.0 lcode.c (jumponcond/luaK_patchlistaux before the 5.0.1 fix)
        // keeps the value of `not c` in this jump list. (5.0.3: true)
        assert_eq!(eval(c"local b, c = false, 2 r = ((not c) and not b) or ((not nil) or (b or 1))"), "2");
        // ... and this one is right in 5.0 but folded wrongly by 5.0.3's
        // removevalues (5.0.3: false).
        assert_eq!(eval(c"local b, c = false, 2 r = (b and false) or (true or c)"), "true");
        assert_eq!(eval(c"local a, c = nil, 2 r = (not not (not c)) ~= not (not (a and true))"), "true");
    }
}

/// Behaviour: a Lua number that is NaN prints as `nan` whatever its sign, through `tostring` and through `..`, while
/// the infinities print as `inf` and `-inf`. Why: the Mac release prints Lua numbers with the Mac C library's
/// `%.14g`, which writes every NaN as `nan` with no sign; the Microsoft C runtime writes the negative NaN (the x86
/// result of `0/0`) as `-nan(ind)` and glibc as `-nan`, so the text must not depend on the host's C library.
#[test]
fn a_nan_prints_as_nan_on_every_host() {
    #[allow(clippy::multiple_unsafe_ops_per_block, reason = "a test script of dependent FFI calls on one state")]
    // SAFETY: `eval` is safe to call with any NUL-terminated chunk (own state per call).
    unsafe {
        assert_eq!(eval(c"r = 0/0"), "nan");
        assert_eq!(eval(c"r = -(0/0)"), "nan");
        assert_eq!(eval(c"local n = 0/0 r = 'a' .. n .. 'b' .. (-n)"), "ananbnan");
        assert_eq!(eval(c"r = 1/0"), "inf");
        assert_eq!(eval(c"r = -1/0"), "-inf");
        assert_eq!(eval(c"r = -(0 * 1)"), "-0");
    }
}

// B0284 proof: a hook-yield resumed from another C stack depth.
thread_local! {
    static LINES: std::cell::RefCell<Vec<c_int>> = const { std::cell::RefCell::new(Vec::new()) };
    static YIELDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Records every line event and yields once on g's body (line 2), like
/// LuaScriptServer's `LuaYieldHook` (auto-yield on a line change).
///
/// # Safety
/// Called by the Lua engine as a line hook: `L` is the running thread and `ar` a valid activation record.
unsafe extern "C" fn yield_on_g(L: *mut lua_State, ar: *mut lua_Debug) {
    #[allow(clippy::multiple_unsafe_ops_per_block, reason = "a test script of dependent FFI calls on one state")]
    // SAFETY: the engine passes a live `L` and an `ar` valid for the hook's duration (lua_getinfo fills it); the
    // thread-local cells are only touched from this thread.
    unsafe {
        lua_getinfo(L, c"l".as_ptr(), ar);
        let line = (*ar).currentline;
        LINES.with(|l| l.borrow_mut().push(line));
        if line == 2 && !YIELDED.with(|y| y.replace(true)) {
            lua_yield(L, 0);
        }
    }
}

/// Runs `f` (which calls `g`) as a coroutine with [`yield_on_g`]: the first resume
/// `depth` frames of 4 KB deeper than the second (0: both at the same depth). Returns the line events and f's result.
///
/// # Safety
/// Nothing beyond the FFI contract: the state is opened and closed inside.
unsafe fn run_split_resume(depth: usize) -> (Vec<c_int>, f64) {
    #[inline(never)]
    unsafe fn deep(co: *mut lua_State, n: usize) -> c_int {
        let pad = std::hint::black_box([0u8; 4096]);
        // SAFETY: `co` is the live coroutine the caller passed (see run_split_resume), resumed once per call.
        let r = if n == 0 { unsafe { lua_resume(co, 0) } } else { unsafe { deep(co, n - 1) } };
        std::hint::black_box(&pad);
        r
    }
    #[allow(clippy::multiple_unsafe_ops_per_block, reason = "a test script of dependent FFI calls on one state")]
    // SAFETY: `L` and `co` come from lua_open/lua_newthread and live until lua_close at the end; `co` belongs to
    // `L`; literals are NUL-terminated; the hook is an `extern "C"` fn with the signature lua_Hook expects.
    unsafe {
        LINES.with(|l| l.borrow_mut().clear());
        YIELDED.with(|y| y.set(false));
        let L = lua_open();
        luaopen_base(L);
        let src = c"function g()\n  local x = 1\n  return x\nend\nfunction f()\n  local a = g()\n  local b = 2\n  return a + b\nend\n";
        assert_eq!(lua_dostring(L, src.as_ptr()), 0);
        let co = lua_newthread(L);
        lua_sethook(co, Some(yield_on_g), LUA_MASKLINE, 0);
        lua_pushstring(co, c"f".as_ptr());
        lua_gettable(co, LUA_GLOBALSINDEX);
        assert_eq!(deep(co, depth), 0, "first resume (yields in g)");
        assert!(YIELDED.with(std::cell::Cell::get));
        assert_eq!(deep(co, 0), 0, "second resume (g returns into f, f ends)");
        let r = lua_tonumber(co, -1);
        let lines = LINES.with(|l| l.borrow().clone());
        lua_close(L);
        (lines, r)
    }
}

/// A coroutine that yields from a line hook inside `g` (called by the Lua function `f`) resumes correctly after `g` returns into `f`, producing the same line events and result whether it is resumed from the same C stack depth or a shallower one.
/// Previously, `f`'s frame kept a pointer to the interpreter loop of the first resume, which had already returned, so the line hook read a stale stack slot. A script resumed from a modal dialog's loop crashed with SIGBUS because of this.
/// The fix is safe because at equal depth the stale slot is the same address, so the same-depth run gives the same result as before.
#[test]
fn hook_yield_resumed_from_another_stack_depth() {
    #[allow(clippy::multiple_unsafe_ops_per_block, reason = "a test script of dependent FFI calls on one state")]
    // SAFETY: run_split_resume opens and closes its own state each call.
    unsafe {
        let (same, r_same) = run_split_resume(0);
        assert_eq!(r_same, 3.0);
        let (split, r_split) = run_split_resume(64);
        assert_eq!(r_split, 3.0);
        assert_eq!(split, same, "line events after a resume from another depth");
        assert!(same.contains(&7) && same.contains(&8), "f's lines after g returns: {same:?}");
    }
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn srand(seed: u32);
    fn rand() -> std::ffi::c_int;
}

/// The portable generator Windows uses must equal macOS libc `rand()` value for value, so Lua scripts draw the same
/// numbers on both platforms.
#[cfg(target_os = "macos")]
#[test]
fn portable_rand_matches_macos_libc() {
    for seed in [0u32, 1, 42, 123_456, 0x7fff_ffff, 0xffff_ffff] {
        // SAFETY: plain libc/C calls with no pointers; the generators are per-process state and this test is the only
        // user of `rand` (run with --test-threads=1 like the rest of the suite).
        unsafe {
            srand(seed);
            avenue_lua_srand(seed);
            for i in 0..1000 {
                assert_eq!(avenue_lua_rand(), rand(), "seed {seed} draw {i}");
            }
        }
    }
}

/// Known first draws of the portable generator (independent of the host libc).
#[test]
fn portable_rand_known_values() {
    // SAFETY: plain C calls without pointers.
    unsafe {
        avenue_lua_srand(1);
        assert_eq!([avenue_lua_rand(), avenue_lua_rand(), avenue_lua_rand()], [16807, 282_475_249, 1_622_650_073]);
        avenue_lua_srand(0);
        assert_eq!(avenue_lua_rand(), 520_932_930);
        avenue_lua_srand(42);
        assert_eq!(avenue_lua_rand(), 705_894);
        // A seed >= 2^31 must not overflow a 32-bit `long` (MSVC); 0xFFFFFFFF is 1 modulo 2^31 - 1.
        avenue_lua_srand(0xffff_ffff);
        assert_eq!([avenue_lua_rand(), avenue_lua_rand()], [16807, 282_475_249]);
    }
}
