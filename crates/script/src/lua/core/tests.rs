use super::LibcxxIntMapOrder;
use super::{
    Lua5, THREAD_FLAG_KEEP, THREAD_FLAG_PARENT_RESUME_ONLY, THREAD_FLAG_PARENTED, Thread, d2i, d2l,
    default_error_report_text, parse_flags, settop_clamp_count,
};
use crate::ids::CLSID_GZLUA5_THREAD;
use crate::lua::core::{OPEN_IO, OPEN_MATH, OPEN_STRING, OPEN_TABLE};
use crate::lua::script_server::SCRIPT_SERVER_OPEN_FLAGS;
use crate::lua::state::*;
use framework::cast::*;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

fn fnv(keys: &[i32]) -> u64 {
    let s = keys.iter().map(std::string::ToString::to_string).collect::<Vec<_>>().join(" ");
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

struct M {
    o: LibcxxIntMapOrder,
    live: HashSet<i32>,
}
impl M {
    fn new() -> Self {
        Self { o: LibcxxIntMapOrder::with_buckets(1000), live: HashSet::new() }
    }
    fn insert(&mut self, k: i32) {
        if self.live.insert(k) {
            self.o.insert(k);
        }
    }
    fn erase(&mut self, k: i32) {
        if self.live.remove(&k) {
            self.o.remove(k);
        }
    }
}

/// The expected orders come from `std::unordered_map<int, T>(1000)` built
/// with the Xcode 9.4.1 libc++ headers (clang-902.0.39.2, x86-64) running
/// the same operations: insertion, erasure, both rehashes (1009 -> 2027 ->
/// 4057 buckets) and ids >= 1009 sharing buckets with smaller ids.
#[test]
fn registry_order_matches_xcode_941_libcxx() {
    let mut m = M::new();
    assert_eq!(m.o.bucket_count(), 1009);
    let mut next = 0;
    for _ in 0..12 {
        m.insert(next);
        next += 1;
    }
    assert_eq!(m.o.keys(), vec![11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0]);
    m.erase(3);
    m.erase(0);
    m.erase(11);
    assert_eq!(m.o.keys(), vec![10, 9, 8, 7, 6, 5, 4, 2, 1]);
    for i in 0..1100 {
        m.insert(next);
        next += 1;
        if i % 3 == 0 {
            m.erase(next - 2);
        }
    }
    let k = m.o.keys();
    assert_eq!((m.o.bucket_count(), k.len()), (1009, 743));
    assert_eq!(&k[..12], &[1110, 1107, 1104, 1101, 1098, 1095, 1092, 1089, 1086, 1083, 1080, 1077]);
    assert_eq!(fnv(&k), 0xb98c_ceb1_e18e_7894);
    for _ in 0..1500 {
        m.insert(next);
        next += 1;
    }
    let k = m.o.keys();
    assert_eq!((m.o.bucket_count(), k.len()), (4057, 2243));
    assert_eq!(fnv(&k), 0xbf49_98b8_7a8b_f8bc);
    let mut drained = Vec::new();
    for _ in 0..40 {
        let f = m.o.first().unwrap();
        drained.push(f);
        m.erase(f);
    }
    assert_eq!(drained, (2572..=2611).rev().collect::<Vec<_>>());

    let mut m = M::new();
    let mut x: u64 = 88172645463325252;
    let mut rnd = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x >> 33) as u32
    };
    for next in 0..2600 {
        m.insert(next);
        if rnd() % 4 == 0 && !m.live.is_empty() {
            let skip = rnd() % m.live.len().trunc::<u32>();
            let k = m.o.keys()[skip as usize];
            m.erase(k);
        }
    }
    let k = m.o.keys();
    assert_eq!((m.o.bucket_count(), k.len()), (2027, 1941));
    assert_eq!(&k[..12], &[2599, 2598, 2596, 2593, 2592, 2591, 2590, 2584, 2583, 2581, 2579, 2577]);
    assert_eq!(fnv(&k), 0x6c3f_4a30_83cd_22bb);
}

/// A precompiled binary chunk (leading ESC) skips the compiler's checks, so both buffer loaders refuse it while the
/// plugin sandbox is active, and plain source still loads.
#[test]
fn buffer_loaders_refuse_binary_chunks_when_sandboxed() {
    if std::env::var_os("AVENUE_LUA_IO").is_some() {
        return;
    }
    let mut lua = super::Lua5::new();
    assert!(lua.open(126));
    let main = lua.main_thread();
    assert_eq!(main.load_buffer(b"\x1bLua\x50\x00", "bin"), 3);
    main.set_top(0);
    assert_eq!(main.do_buffer(b"\x1bLua\x50\x00", "bin"), 3);
    main.set_top(0);
    assert_eq!(main.do_buffer(b"x = 1", "src"), 0);
    assert_eq!(main.load_buffer(b"return 1", "src"), 0);
}

// ---------------------------------------------------------------------------
// Behaviour of the registry, the thread wrappers and the `coroutine.*` glue.

type Log = Rc<RefCell<Vec<(Option<i32>, i32, String)>>>;

/// An open VM whose error reporter records every report.
fn logged(flags: i32) -> (Lua5, Log) {
    let mut lua = Lua5::new();
    assert!(lua.open(flags));
    let log: Log = Rc::default();
    let sink = log.clone();
    lua.set_error_reporter(
        Some(Rc::new(move |id, st, msg: &str| sink.borrow_mut().push((id, st, msg.to_owned())))),
        true,
    );
    (lua, log)
}

fn run(lua: &Lua5, src: &str) {
    assert_eq!(lua.main_thread().do_string(src), 0, "{src}");
}

fn global_num(lua: &Lua5, name: &str) -> f64 {
    let m = lua.main_thread();
    m.get_global(name);
    let v = m.to_number(-1);
    m.pop(1);
    v
}

fn global_str(lua: &Lua5, name: &str) -> Option<String> {
    let m = lua.main_thread();
    m.get_global(name);
    let v = m.to_string(-1);
    m.pop(1);
    v
}

fn global_bool(lua: &Lua5, name: &str) -> bool {
    let m = lua.main_thread();
    m.get_global(name);
    let v = m.to_boolean(-1);
    m.pop(1);
    v
}

crate::lua_cfunction!(fn ret_seven(l) {
    l.push_number(7.0);
    1
});

/// `(int)double` and `(long)double` truncate toward zero; NaN and out-of-range values give the
/// minimum ("integer indefinite"), as the x86-64 conversion the game was built with does.
/// `ToUint32` keeps the low 32 bits of the 64-bit conversion, `ToSint32` uses the 32-bit one.
#[test]
fn float_to_integer_casts_truncate_and_saturate() {
    assert_eq!((d2i(1.9), d2i(-1.9), d2i(-0.0)), (1, -1, 0));
    assert_eq!((d2i(2147483647.9), d2i(-2147483648.9)), (i32::MAX, i32::MIN));
    for x in [2147483648.0, -2147483649.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(d2i(x), i32::MIN, "{x}");
    }
    assert_eq!((d2l(4294967301.5), d2l(-1.5)), (4294967301, -1));
    assert_eq!(d2l(-9.223_372_036_854_775_808e18), i64::MIN);
    for x in [9.3e18, -9.3e18, f64::NAN, f64::INFINITY] {
        assert_eq!(d2l(x), i64::MIN, "{x}");
    }

    let mut lua = Lua5::new();
    assert!(lua.open(0));
    let m = lua.main_thread();
    for (v, u, s) in [
        (-1.0, u32::MAX, -1),
        (4294967301.0, 5, i32::MIN),
        (3e9, 3_000_000_000, i32::MIN),
        (7.99, 7, 7),
        (f64::NAN, 0, i32::MIN),
        (1e20, 0, i32::MIN),
    ] {
        m.push_number(v);
        assert_eq!((m.to_uint32(-1), m.to_sint32(-1)), (u, s), "{v}");
        m.pop(1);
    }
    // Strings convert like `lua_tonumber`: surrounding spaces are allowed, trailing text is not.
    m.push_string(" 12 ");
    m.push_string("12abc");
    assert_eq!((m.to_sint32(-2), m.to_sint32(-1), m.to_uint32(-1)), (12, 0, 0));
    m.set_top(0);
}

/// The flag string of `coroutine.create` is read letter by letter: L, P and R in either case set
/// their flag, every other byte is ignored, and the running flag has no letter.
#[test]
fn thread_flag_letters_in_either_case() {
    let all = THREAD_FLAG_KEEP | THREAD_FLAG_PARENTED | THREAD_FLAG_PARENT_RESUME_ONLY;
    assert_eq!(parse_flags(b""), 0);
    assert_eq!(parse_flags(b"L"), THREAD_FLAG_KEEP);
    assert_eq!(parse_flags(b"lpr"), all);
    assert_eq!(parse_flags(b"RPL"), all);
    assert_eq!(parse_flags(b"LLLL"), THREAD_FLAG_KEEP);
    assert_eq!(parse_flags(b"aRb"), THREAD_FLAG_PARENT_RESUME_ONLY);
    assert_eq!(parse_flags(b"xyz 123 \xff\x01 Uu"), 0);
}

/// libc++ removal: a node's bucket keeps pointing at the node before its first member, a bucket
/// whose last member leaves is emptied, and a key colliding with an existing bucket (1009 with 0)
/// is linked right after that bucket's "before" node instead of at the list head.
#[test]
fn registry_order_relinks_on_removal_and_collisions() {
    let mut m = M::new();
    for k in 0..4 {
        m.insert(k);
    }
    assert_eq!(m.o.keys(), vec![3, 2, 1, 0]);
    m.insert(1009);
    m.insert(2018);
    assert_eq!(m.o.keys(), vec![3, 2, 1, 2018, 1009, 0]);
    m.erase(1009);
    assert_eq!(m.o.keys(), vec![3, 2, 1, 2018, 0]);
    m.erase(2018);
    assert_eq!(m.o.keys(), vec![3, 2, 1, 0]);
    m.erase(1);
    assert_eq!(m.o.keys(), vec![3, 2, 0]);
    // Bucket 0 now starts after node 2.
    m.insert(1009);
    assert_eq!(m.o.keys(), vec![3, 2, 1009, 0]);
    m.erase(3);
    assert_eq!((m.o.first(), m.o.keys()), (Some(2), vec![2, 1009, 0]));
    m.erase(0);
    assert_eq!(m.o.keys(), vec![2, 1009]);
    m.erase(1009);
    m.erase(2);
    assert_eq!((m.o.first(), m.o.keys()), (None, vec![]));
    // The map is reusable once empty.
    m.insert(7);
    assert_eq!(m.o.keys(), vec![7]);
}

/// `std::hash<int>` sign-extends: -1 hashes to `SIZE_MAX`, bucket 383 of 1009, so it collides with
/// key 383 (a zero-extended hash would put it in bucket 4294967295 % 1009 = 270, a different one).
#[test]
fn registry_order_hashes_negative_keys_sign_extended() {
    let mut m = M::new();
    m.insert(383);
    m.insert(0);
    assert_eq!(m.o.keys(), vec![0, 383]);
    m.insert(-1);
    assert_eq!(m.o.keys(), vec![0, -1, 383]);
    m.erase(383);
    m.erase(0);
    assert_eq!(m.o.keys(), vec![-1]);
}

/// Growth from a tiny table: 2 buckets grow to 5 (`2*bc + 1`, prime) at the third key and to 11 at
/// the sixth, keeping keys in distinct buckets in newest-first order.
#[test]
fn registry_order_grows_from_two_buckets() {
    let mut o = LibcxxIntMapOrder::with_buckets(2);
    assert_eq!(o.bucket_count(), 2);
    o.insert(0);
    o.insert(1);
    assert_eq!((o.bucket_count(), o.keys()), (2, vec![1, 0]));
    o.insert(2);
    assert_eq!((o.bucket_count(), o.keys()), (5, vec![2, 1, 0]));
    for k in 3..6 {
        o.insert(k);
    }
    assert_eq!((o.bucket_count(), o.keys()), (11, vec![5, 4, 3, 2, 1, 0]));
    let mut one = LibcxxIntMapOrder::with_buckets(1);
    assert_eq!(one.bucket_count(), 2);
    one.insert(-5);
    assert_eq!(one.keys(), vec![-5]);
}

/// `SetTop`/`Pop` through the thread wrappers: a negative index that stays inside the stack drops
/// values, `-1` on an empty stack is a no-op, and anything deeper (even `i32::MIN`, whose negation
/// would overflow) empties the stack instead of moving the top under its base.
#[test]
fn set_top_negative_edges_are_clamped_at_the_base() {
    let mut lua = Lua5::new();
    assert!(lua.open(0));
    let m = lua.main_thread();
    m.push_number(1.0);
    m.push_number(2.0);
    m.set_top(-2);
    assert_eq!((m.get_top(), m.to_number(1)), (1, 1.0));
    m.set_top(-2);
    assert_eq!(m.get_top(), 0);
    let before = settop_clamp_count();
    m.set_top(-1);
    m.pop(0);
    assert_eq!((m.get_top(), settop_clamp_count()), (0, before));
    m.set_top(-2);
    assert_eq!(m.get_top(), 0);
    assert!(settop_clamp_count() > before);
    m.set_top(3);
    assert_eq!(m.get_top(), 3);
    assert!(m.is_nil(1) && m.is_nil(3));
    m.set_top(i32::MIN);
    assert_eq!(m.get_top(), 0);
    m.push_number(5.0);
    m.pop(i32::MAX);
    assert_eq!(m.get_top(), 0);
    // The stack still works after the clamps.
    assert_eq!(m.do_string("x = 1 + 1"), 0);
    assert_eq!(global_num(&lua, "x"), 2.0);
}

/// Threads created and resumed from Rust: the function moves from the main stack into the thread,
/// a yield keeps it suspended, a finished thread without the L flag is destroyed by the resume,
/// a kept one stays dead in the registry, and every failed resume goes to the reporter.
#[test]
fn rust_side_thread_lifecycle() {
    let (lua, log) = logged(SCRIPT_SERVER_OPEN_FLAGS);
    let m = lua.main_thread();
    // Lua 5.0 chunks take no arguments (`...` is only a parameter list), so the body is a function.
    run(&lua, "function body(a) local b = coroutine.yield(a + 1) return b * 2 end");
    m.get_global("body");
    let id = lua.create_thread(0, CLSID_GZLUA5_THREAD);
    assert!(id > 0);
    assert_eq!(m.get_top(), 0, "the function moved into the thread");
    assert_eq!(lua.thread_status(id), 1);
    m.push_number(41.0);
    assert_eq!(lua.resume_thread(id, 1, true), (true, 1));
    assert_eq!(m.to_number(-1), 42.0);
    m.pop(1);
    let t = lua.get_thread(id).expect("suspended thread");
    assert!(t.is_valid());
    assert_eq!((t.id(), t.status(), lua.thread_status(id)), (id, 1, 1));
    m.push_number(5.0);
    assert_eq!(lua.resume_thread(id, 1, false), (true, 1));
    assert_eq!(m.get_top(), 0, "keep_results = false pops the results");
    assert_eq!(lua.thread_status(id), -1);
    assert!(lua.get_thread(id).is_none());
    assert_eq!(lua.thread_ids(), vec![0]);

    assert_eq!(m.load_string("return 7, 8"), 0);
    let k = lua.create_thread(THREAD_FLAG_KEEP, CLSID_GZLUA5_THREAD);
    assert_eq!(lua.resume_thread(k, 0, true), (true, 2));
    assert_eq!((m.to_number(-2), m.to_number(-1)), (7.0, 8.0));
    m.set_top(0);
    assert_eq!(lua.thread_status(k), 0, "kept, dead");
    assert!(lua.get_thread(k).is_some_and(|t| t.is_valid()));
    assert_eq!(lua.resume_thread(k, 0, false), (false, 1));
    assert_eq!(m.get_top(), 0);
    assert_eq!(lua.thread_status(k), 0);
    assert!(lua.destroy_thread(k));
    assert!(!lua.destroy_thread(k));
    assert!(lua.get_thread(k).is_none());

    // An unknown class fails after the function was taken from the main stack.
    assert_eq!(m.load_string("return 1"), 0);
    assert_eq!(lua.create_thread(0, 0xDEAD), -1);
    assert_eq!(m.get_top(), 0);
    lua.register_thread_class(0xDEAD);
    assert_eq!(m.load_string("coroutine.yield()"), 0);
    let c = lua.create_thread(0, 0xDEAD);
    assert!(c > k);
    run(&lua, &format!("cls = coroutine.class({c}); nocls = coroutine.class(12345)"));
    assert_eq!((global_num(&lua, "cls"), global_num(&lua, "nocls")), (f64::from(0xDEAD), 0.0));

    assert_eq!(lua.resume_thread(999, 0, false), (false, 1));
    assert_eq!(lua.resume_thread(0, 0, false), (false, 1));
    assert_eq!(m.get_top(), 0);
    let log = log.borrow();
    assert_eq!(
        log[..],
        [
            (Some(k), LUA_ERRRUN, "cannot resume dead coroutine".to_owned()),
            (None, LUA_ERRRUN, "Resuming Lua thread with invalid ID: 999.".to_owned()),
            (Some(0), LUA_ERRRUN, "Lua thread 0 is already running.".to_owned()),
        ]
    );
}

/// Creating a thread needs the main state; the original dereferences NULL, the port refuses loudly.
#[test]
#[should_panic(expected = "CreateThread before Open")]
fn create_thread_before_open_panics() {
    let lua = Lua5::new();
    lua.create_thread(0, CLSID_GZLUA5_THREAD);
}

#[test]
#[should_panic(expected = "ResumeThread before Open")]
fn resume_thread_before_open_panics() {
    let lua = Lua5::new();
    lua.resume_thread(1, 0, false);
}

/// `Open` refuses a second open, `Close` destroys every thread and is idempotent, and the object
/// can be opened again with a fresh main state registered as running.
#[test]
fn open_close_and_reopen() {
    let mut lua = Lua5::new();
    assert!(lua.state().is_null() && lua.main_state().is_none());
    assert!(lua.open(SCRIPT_SERVER_OPEN_FLAGS));
    assert!(!lua.open(SCRIPT_SERVER_OPEN_FLAGS), "already open");
    run(&lua, "a = coroutine.create(function() coroutine.yield() end, 'L'); coroutine.resume(a)");
    run(&lua, "b = coroutine.create(function() end, 'L')");
    assert_eq!(lua.thread_ids().len(), 3);
    assert_eq!(lua.main_state().map(|l| l.as_ptr()), Some(lua.state()));
    assert!(lua.close());
    assert!(lua.state().is_null() && lua.main_state().is_none());
    assert!(lua.thread_ids().is_empty());
    assert!(lua.shutdown_order().is_empty());
    assert!(lua.close(), "closing twice");
    assert!(lua.open(SCRIPT_SERVER_OPEN_FLAGS));
    let main = lua.main_thread();
    assert_eq!(lua.thread_ids(), vec![main.id()]);
    assert_eq!(lua.thread_status(main.id()), 2);
    assert!(main.is_valid());
    run(&lua, "x = coroutine.id()");
    assert_eq!(global_num(&lua, "x"), f64::from(main.id()));
    assert_eq!(global_str(&lua, "a"), None, "globals do not survive a close");
}

/// The collector settings go to the main state: a zero threshold collects at once and the new
/// threshold is at least the live block count.
#[test]
fn garbage_collector_controls() {
    let mut lua = Lua5::new();
    assert!(lua.open(SCRIPT_SERVER_OPEN_FLAGS));
    run(&lua, "junk = {} for i = 1, 2000 do junk[i] = {i} end junk = nil");
    let before = lua.gc_count();
    lua.set_gc_threshold(0);
    assert!(lua.gc_count() < before, "{} < {before}", lua.gc_count());
    assert!(lua.gc_count() > 0);
    assert!(lua.gc_threshold() >= lua.gc_count());
}

/// Every thread's `_ALERT` reports the string at the top of its stack (so the last argument) with
/// the thread's id, ignores non-strings, and does nothing without a reporter.
#[test]
fn alert_reports_strings_with_the_thread_id() {
    let (lua, log) = logged(SCRIPT_SERVER_OPEN_FLAGS);
    run(&lua, "_ALERT(5) _ALERT(nil) _ALERT({}) _ALERT('hi') _ALERT('a', 'b')");
    run(&lua, "co = coroutine.create(function() _ALERT('in co') end) coroutine.resume(co)");
    let co = global_num(&lua, "co");
    assert_eq!(
        log.borrow()[..],
        [(Some(0), 1, "hi".to_owned()), (Some(0), 1, "b".to_owned()), (Some(d2i(co)), 1, "in co".to_owned()),]
    );
    lua.set_error_reporter(None, false);
    assert!(lua.error_reporter().is_none());
    run(&lua, "_ALERT('nobody listens')");
    assert_ne!(lua.main_thread().do_string("error('unreported')"), 0);
    assert_eq!(log.borrow().len(), 3);
    lua.set_error_reporter(None, true);
    assert!(lua.error_reporter().is_some(), "the default reporter is installed instead");
    run(&lua, "_ALERT('to the default reporter')");
}

/// `CallProtected` without an explicit handler uses `_TRACEBACK` while a reporter exists. Without
/// the debug library that global is nil, so every error turns into "error in error handling"
/// (status 5); an explicit handler index is used as given, and without a reporter it is a plain
/// `lua_pcall`.
#[test]
fn call_protected_handler_paths() {
    let (lua, log) = logged(OPEN_IO | OPEN_STRING | OPEN_MATH | OPEN_TABLE);
    let m = lua.main_thread();
    m.get_global("_TRACEBACK");
    assert!(m.is_nil(-1));
    m.pop(1);
    assert_eq!(m.load_string("error('boom')"), 0);
    assert_eq!(m.call_protected(0, 0, 0, true), LUA_ERRERR);
    assert_eq!(m.get_top(), 0);
    assert_eq!(log.borrow().last().cloned(), Some((Some(0), LUA_ERRERR, "error in error handling".to_owned())));

    assert_eq!(m.load_string("return 1, 2"), 0);
    assert_eq!(m.call_protected(0, LUA_MULTRET, 0, true), 0);
    assert_eq!(m.get_top(), 2);
    m.set_top(0);

    run(&lua, "function h(e) return 'handled: ' .. e end");
    m.get_global("h");
    assert_eq!(m.load_string("error('boom', 0)"), 0);
    assert_eq!(m.call_protected(0, 0, 1, false), LUA_ERRRUN);
    assert_eq!((m.get_top(), m.to_string(-1).as_deref()), (2, Some("handled: boom")));
    assert_eq!(log.borrow().last().cloned(), Some((Some(0), LUA_ERRRUN, "handled: boom".to_owned())));
    m.set_top(0);

    lua.set_error_reporter(None, false);
    let reports = log.borrow().len();
    assert_eq!(m.load_string("error('plain', 0)"), 0);
    assert_eq!(m.call_protected(0, 0, 0, false), LUA_ERRRUN);
    assert_eq!((m.get_top(), m.to_string(-1).as_deref()), (1, Some("plain")));
    assert_eq!(log.borrow().len(), reports);
    m.set_top(0);
}

/// `LoadString`/`DoString` take a C string (the text up to the first NUL, also used as the chunk
/// name); `LoadBuffer` keeps the whole buffer, so a NUL reaches the lexer as an invalid control
/// character, and its name is cut at the first NUL.
#[test]
fn loaders_cut_c_strings_at_nul() {
    let (lua, log) = logged(SCRIPT_SERVER_OPEN_FLAGS);
    let m = lua.main_thread();
    assert_eq!(m.load_string("return 1\0 garbage"), 0);
    m.call(0, 1);
    assert_eq!(m.to_number(-1), 1.0);
    m.pop(1);
    assert_eq!(m.do_string("x = 1\0 x = 2"), 0);
    assert_eq!(global_num(&lua, "x"), 1.0);
    assert_eq!(m.load_buffer(b"return 1\0 garbage", "nul"), LUA_ERRSYNTAX);
    let msg = m.to_string(-1).unwrap();
    assert!(msg.starts_with("[string \"nul\"]:1:") && msg.contains("char(0)"), "{msg}");
    m.pop(1);
    assert_eq!(m.load_string("x = = 1"), LUA_ERRSYNTAX);
    assert!(m.to_string(-1).unwrap().starts_with("[string \"x = = 1\"]:1:"));
    m.pop(1);
    assert_eq!(m.load_buffer(b"x = = 1", "a\0b"), LUA_ERRSYNTAX);
    assert!(m.to_string(-1).unwrap().starts_with("[string \"a\"]:1:"));
    m.pop(1);
    assert_eq!(m.load_string(""), 0, "an empty chunk is valid");
    m.pop(1);
    assert_eq!(m.get_top(), 0);
    // Load errors are reported with their status; the empty chunk is not.
    let statuses: Vec<i32> = log.borrow().iter().map(|e| e.1).collect();
    assert_eq!(statuses, vec![LUA_ERRSYNTAX; 3]);
}

/// `SetGlobal`, `GetGlobal` and `Register` take C-string names: the name ends at the first NUL.
#[test]
fn global_names_are_cut_at_nul() {
    let (lua, _) = logged(SCRIPT_SERVER_OPEN_FLAGS);
    let m = lua.main_thread();
    m.push_number(5.0);
    m.set_global("abc\0def");
    assert_eq!(global_num(&lua, "abc"), 5.0);
    m.get_global("abc\0zzz");
    assert_eq!(m.to_number(-1), 5.0);
    m.pop(1);
    m.register(ret_seven, "seven\0x");
    run(&lua, "r = seven()");
    assert_eq!(global_num(&lua, "r"), 7.0);
    m.push_number(1.0);
    m.set_global("");
    m.get_global("");
    assert_eq!(m.to_number(-1), 1.0, "the empty name is an ordinary key");
    m.set_top(0);
}

/// The thin wrappers on a thread map one-to-one onto the Lua API: tables, raw access, traversal,
/// metatables, references, concatenation, byte strings, comparisons and type predicates.
#[test]
fn thread_wrappers_tables_refs_and_values() {
    let mut lua = Lua5::new();
    assert!(lua.open(SCRIPT_SERVER_OPEN_FLAGS));
    let m = lua.main_thread();
    m.push_new_table();
    m.push_string("k");
    m.push_number(1.5);
    m.set_table(1);
    m.push_number(9.0);
    m.raw_set_i(1, 3);
    m.push_string("r");
    m.push_boolean(true);
    m.raw_set(1);
    m.push_string("k");
    m.get_table(1);
    m.raw_get_i(1, 3);
    m.push_string("r");
    m.raw_get(1);
    assert_eq!((m.to_number(-3), m.to_number(-2), m.to_boolean(-1)), (1.5, 9.0, true));
    m.pop(3);
    m.push_nil();
    let mut pairs = 0;
    while m.next(1) != 0 {
        pairs += 1;
        m.pop(1);
    }
    assert_eq!((pairs, m.get_top()), (3, 1));

    m.push_new_table();
    m.push_string("__index");
    m.push_cclosure(ret_seven, 0);
    m.set_table(-3);
    assert_eq!(m.set_meta_table(1), 1);
    m.push_string("missing");
    m.get_table(1);
    m.push_string("missing");
    m.raw_get(1);
    assert_eq!((m.to_number(-2), m.is_nil(-1)), (7.0, true));
    m.pop(2);
    assert_eq!(m.get_meta_table(1), 1);
    assert!(m.is_table(-1));
    m.pop(1);
    m.push_number(1.0);
    assert_eq!(m.get_meta_table(-1), 0, "a number has no metatable and nothing is pushed");
    m.set_top(0);

    m.push_string("one");
    let r1 = m.r#ref();
    m.push_string("two");
    let r2 = m.r#ref();
    assert_ne!(r1, r2);
    m.get_ref(r1);
    assert_eq!(m.to_string(-1).as_deref(), Some("one"));
    m.pop(1);
    m.unref(r1);
    m.push_string("three");
    assert_eq!(m.r#ref(), r1, "a freed reference is reused");
    m.push_nil();
    assert_eq!(m.r#ref(), -1, "nil gets LUA_REFNIL");
    assert_eq!(m.get_top(), 0);

    m.push_string("a");
    m.push_number(1.0);
    m.push_string("b");
    m.concat(3);
    assert_eq!(m.to_string(-1).as_deref(), Some("a1b"));
    m.push_lstring(b"x\0y");
    m.push_string("x\0y");
    assert_eq!((m.strlen(-2), m.to_bytes(-2).as_deref()), (3, Some(&b"x\0y"[..])));
    assert_eq!(m.to_bytes(-1).as_deref(), Some(&b"x"[..]), "PushString stops at the NUL");
    m.set_top(0);

    m.push_number(1.0);
    m.push_number(2.0);
    m.push_string("1");
    assert!(m.less_than(1, 2) && !m.less_than(2, 1));
    assert!(!m.equal(1, 3) && !m.raw_equal(1, 3), "no string-number coercion in equality");
    assert!(m.raw_equal(1, 1) && m.equal(2, 2));
    assert!(m.is_number(3) && m.is_string(1), "both convert");
    m.set_top(0);

    assert_eq!(m.type_name(LUA_TTABLE), "table");
    assert_eq!(m.type_name(LUA_TNONE), "no value");
    assert!(m.is_none(50) && m.is_none_or_nil(50) && m.type_of(50) == LUA_TNONE);
    let p = m.push_new_user_data(16);
    assert!(!p.is_null() && m.is_user_data(-1) && !m.is_light_user_data(-1));
    assert_eq!(m.to_user_data(-1), p);
    let light = std::ptr::without_provenance_mut::<std::ffi::c_void>(0x40);
    m.push_light_user_data(light);
    assert!(m.is_light_user_data(-1) && m.is_user_data(-1));
    assert_eq!(m.to_user_data(-1), light);
    m.push_cclosure(ret_seven, 0);
    assert!(m.is_cfunction(-1) && m.is_function(-1) && m.to_cfunction(-1).is_some());
    m.push_boolean(false);
    assert!(m.is_boolean(-1) && m.to_cfunction(-1).is_none() && m.to_user_data(-1).is_null());
    m.set_top(0);
    assert_eq!(m.up_value_index(1), -10002);
    assert!(m.grow_stack(100));
    assert!(!m.grow_stack(i32::MAX), "past LUA_MAXCSTACK");
}

/// Function environments, stack moves between threads and the registry anchor of a coroutine.
#[test]
fn thread_wrappers_environments_and_moves() {
    let mut lua = Lua5::new();
    assert!(lua.open(SCRIPT_SERVER_OPEN_FLAGS));
    let m = lua.main_thread();
    assert_eq!(m.load_string("return x"), 0);
    m.push_new_table();
    m.push_string("x");
    m.push_number(3.0);
    m.set_table(-3);
    assert_eq!(m.set_function_environment(-2), 1);
    m.call(0, 1);
    assert_eq!(m.to_number(-1), 3.0);
    m.pop(1);
    m.push_cclosure(ret_seven, 0);
    m.get_function_environment(-1);
    m.get_global_table();
    assert!(m.raw_equal(-1, -2), "a C function's environment is the globals table");
    m.set_top(0);
    m.get_registry_table();
    assert!(m.is_table(-1));
    m.pop(1);

    assert_eq!(m.load_string("coroutine.yield()"), 0);
    let id = lua.create_thread(THREAD_FLAG_KEEP, CLSID_GZLUA5_THREAD);
    let t = lua.get_thread(id).expect("created");
    assert_eq!(t.get_top(), 1, "the thread holds its function");
    m.push_number(1.0);
    m.push_number(2.0);
    m.move_to(t.context(), 2);
    assert_eq!((m.get_top(), t.get_top()), (0, 3));
    t.move_to(m.context(), 1);
    assert_eq!((m.to_number(-1), t.get_top()), (2.0, 2));
    m.set_top(0);
    t.set_top(1);
    m.push_light_user_data(t.context().cast());
    m.raw_get(LUA_REGISTRYINDEX);
    assert_eq!(m.to_thread(-1), t.context(), "the registry anchors the coroutine");
    assert_eq!(m.type_of(-1), LUA_TTHREAD);
    m.set_top(0);
    assert!(lua.destroy_thread(id));
}

/// `Thread::of` maps a state to its thread object only for registered states: the main state, a
/// coroutine of the registry, never a bare `lua_newthread` (whose slot starts null).
#[test]
fn thread_lookup_by_state_and_user_context() {
    let mut lua = Lua5::new();
    assert!(lua.open(SCRIPT_SERVER_OPEN_FLAGS));
    let ms = lua.main_state().unwrap();
    let main = Thread::of(ms).expect("main thread object");
    assert_eq!((main.id(), main.as_ptr()), (0, lua.main_thread().as_ptr()));
    assert_eq!(main.context(), lua.state());
    main.set_user_context(77);
    assert_eq!(lua.main_thread().user_context(), 77);
    // SAFETY: null and the live main state are both accepted.
    unsafe {
        assert!(Thread::from_state(std::ptr::null_mut()).is_none());
        assert_eq!(Thread::from_state(lua.state()).map(|t| t.id()), Some(0));
    }
    for _ in 0..8 {
        let raw = ms.new_thread();
        assert!(Thread::of(raw).is_none());
        ms.pop(1);
    }
    lua.set_gc_threshold(0);
    let raw = ms.new_thread();
    assert!(Thread::of(raw).is_none(), "a reused block still starts without a thread object");
    ms.pop(1);
    assert_eq!(lua.thread_ids(), vec![0]);
}

/// A script can trap global assignment on `_G`. Creating a thread stores `_ALERT` in the globals
/// from the new thread before the thread object is attached, so the trap runs on a thread that has
/// no object yet: the glue must see "no thread" there (id -1), not stale memory.
#[test]
fn global_trap_during_thread_creation_sees_no_thread_yet() {
    let (lua, _) = logged(SCRIPT_SERVER_OPEN_FLAGS);
    run(
        &lua,
        r#"
        for i = 1, 20 do coroutine.destroy(coroutine.create(function() end, "L")) end
        collectgarbage()
        _ALERT = nil
        setmetatable(_G, {__newindex = function(t, k, v)
            if k == "_ALERT" then
                rawset(t, "seen", coroutine.id())
                rawset(t, "valid", coroutine.valid())
                rawset(t, "status", coroutine.status())
            end
            rawset(t, k, v)
        end})
        co = coroutine.create(function() return coroutine.id() end)
        ok, inner = coroutine.resume(co)
        setmetatable(_G, nil)
    "#,
    );
    assert_eq!(global_num(&lua, "seen"), -1.0);
    assert!(!global_bool(&lua, "valid"));
    assert_eq!(global_str(&lua, "status").as_deref(), Some("invalid"));
    assert_eq!(global_num(&lua, "inner"), global_num(&lua, "co"));
    assert!(global_bool(&lua, "ok"));
}

/// Edge arguments of the `coroutine.*` replacements: type errors, missing and negative ids, a flag
/// string cut at NUL, a resume of a non-number (id 0, the running main thread) and the main
/// thread's own status, parent and class.
#[test]
fn coroutine_glue_argument_edges() {
    let (lua, _) = logged(SCRIPT_SERVER_OPEN_FLAGS);
    run(
        &lua,
        r#"
        ok1, e1 = pcall(coroutine.status, "x")
        v1 = coroutine.valid(-1)
        v0 = coroutine.valid()
        d0, m0 = coroutine.destroy()
        d3, m3 = coroutine.destroy(-3)
        ok5, e5 = pcall(coroutine.create, function() end, 5)
        nul = coroutine.create(function() end, "\0L")
        rn = coroutine.resume(nul)
        snul = coroutine.status(nul)
        rs, rsm = coroutine.resume("abc")
        sm, pm, cm = coroutine.status(), coroutine.parent(), coroutine.class()
        self_ok, inner_ok, inner_msg = coroutine.resume(coroutine.create(function()
            me = coroutine.id()
            return coroutine.resume(me)
        end))
    "#,
    );
    assert!(!global_bool(&lua, "ok1"));
    assert!(global_str(&lua, "e1").unwrap().contains("numeric thread ID expected, got string"));
    assert!(!global_bool(&lua, "v1") && global_bool(&lua, "v0"));
    assert!(!global_bool(&lua, "d0"));
    assert_eq!(global_str(&lua, "m0").as_deref(), Some("Destruction of the main Lua thread is disallowed."));
    assert!(!global_bool(&lua, "d3"));
    assert_eq!(global_str(&lua, "m3").as_deref(), Some("Bad Lua thread ID: -3"));
    assert!(!global_bool(&lua, "ok5"));
    assert!(global_str(&lua, "e5").unwrap().contains("string expected, got number"));
    assert!(global_bool(&lua, "rn"));
    assert_eq!(global_str(&lua, "snul").as_deref(), Some("invalid"), "\"\\0L\" has no L flag");
    assert!(!global_bool(&lua, "rs"));
    assert_eq!(global_str(&lua, "rsm").as_deref(), Some("Lua thread 0 is already running."));
    assert_eq!(global_str(&lua, "sm").as_deref(), Some("running"));
    assert_eq!((global_num(&lua, "pm"), global_num(&lua, "cm")), (-1.0, 0.0));
    // A coroutine resuming itself gets the "already running" message; the outer resume succeeds.
    assert!(global_bool(&lua, "self_ok") && !global_bool(&lua, "inner_ok"));
    let me = global_num(&lua, "me");
    assert_eq!(global_str(&lua, "inner_msg"), Some(format!("Lua thread {me} is already running.")));
    assert_eq!(lua.thread_ids(), vec![0]);
}

/// `coroutine.resume()` with no argument pushes `false` and inserts it under the top, which with an
/// empty frame is the function's own slot: the call returns `false` and the function itself.
/// The write stays inside the Lua stack.
#[test]
fn coroutine_resume_without_arguments() {
    let (lua, _) = logged(SCRIPT_SERVER_OPEN_FLAGS);
    run(&lua, "a, b = coroutine.resume() same = rawequal(b, coroutine.resume) n = gcinfo()");
    assert!(!global_bool(&lua, "a"));
    assert!(global_bool(&lua, "same"));
    run(&lua, "for i = 1, 100 do coroutine.resume() end x = 1");
    assert_eq!(global_num(&lua, "x"), 1.0);
}

/// A coroutine that destroys itself yields at once (the resumer sees `true, true`) and its state is
/// collected later. Under `pcall` the destroy cannot yield, so the coroutine keeps running with no
/// thread object (id -1) until it yields; it can then never be resumed again.
#[test]
fn self_destroying_coroutines() {
    let (lua, _) = logged(SCRIPT_SERVER_OPEN_FLAGS);
    run(
        &lua,
        r#"
        co = coroutine.create(function() coroutine.destroy(); after = "unreachable" end)
        r1, r2 = coroutine.resume(co)
        s1 = coroutine.status(co)
        collectgarbage()
        co2 = coroutine.create(function()
            pcall(coroutine.destroy)
            idafter = coroutine.id()
            coroutine.yield()
            late = "resumed"
        end)
        q1 = coroutine.resume(co2)
        s2 = coroutine.status(co2)
        q3, q4 = coroutine.resume(co2)
        collectgarbage()
    "#,
    );
    assert!(global_bool(&lua, "r1") && global_bool(&lua, "r2"));
    assert_eq!(global_str(&lua, "after"), None);
    assert_eq!(global_str(&lua, "s1").as_deref(), Some("invalid"));
    assert_eq!(global_num(&lua, "idafter"), -1.0);
    assert!(global_bool(&lua, "q1"));
    assert_eq!(global_str(&lua, "s2").as_deref(), Some("invalid"));
    assert!(!global_bool(&lua, "q3"));
    let co2 = global_num(&lua, "co2");
    assert_eq!(global_str(&lua, "q4"), Some(format!("Resuming Lua thread with invalid ID: {co2}.")));
    assert_eq!(global_str(&lua, "late"), None);
    assert_eq!(lua.thread_ids(), vec![0]);
}

/// Two VMs do not share globals, thread ids or reporters.
#[test]
fn two_vms_are_isolated() {
    let (a, log_a) = logged(SCRIPT_SERVER_OPEN_FLAGS);
    let (b, log_b) = logged(SCRIPT_SERVER_OPEN_FLAGS);
    run(&a, "x = 'a' ca = coroutine.create(function() coroutine.yield() end) coroutine.resume(ca)");
    run(&b, "cb = coroutine.create(function() coroutine.yield() end)");
    assert_eq!(global_str(&b, "x"), None);
    assert_eq!((global_num(&a, "ca"), global_num(&b, "cb")), (1.0, 1.0));
    run(&b, "_ALERT('to b') sb = coroutine.status(1)");
    assert_eq!(global_str(&b, "sb").as_deref(), Some("suspended"));
    assert!(log_a.borrow().is_empty());
    assert_eq!(log_b.borrow().len(), 1);
    drop(b);
    run(&a, "ok = coroutine.resume(ca) sa = coroutine.status(ca)");
    assert!(global_bool(&a, "ok"));
    assert_eq!(global_str(&a, "sa").as_deref(), Some("invalid"));
}

/// The default report text names each status; 5 and unknown values are "Unknown".
#[test]
fn default_report_text_for_every_status() {
    for (st, kind) in [
        (1, "Run-time"),
        (2, "File-related"),
        (3, "Syntax"),
        (4, "Allocation"),
        (5, "Unknown"),
        (0, "Unknown"),
        (-1, "Unknown"),
    ] {
        let t = default_error_report_text(Some(-1), st, "");
        assert!(t.contains(&format!(" Error Type :\t{kind}\n")), "{st}: {t}");
        assert!(t.contains("Thread ID :\t-1\n"));
    }
    let rule = "=".repeat(91);
    assert!(default_error_report_text(None, 1, "").ends_with(&format!("{rule}\n\n{rule}\n\n")));
    assert!(default_error_report_text(None, 1, "a\nb").contains("\na\nb\n"));
}
