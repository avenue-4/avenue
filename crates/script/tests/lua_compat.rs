//! The Lua 4 compatibility layer: the tag API emulated with Lua 5.0 metatables, its Rust helpers on
//! `Thread`, and the globals of the bootstrap script.

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

use script::lua::compat::lua4_event_to_meta_method;
use script::lua::script_server::SCRIPT_SERVER_OPEN_FLAGS;
use script::lua::{Lua5, Thread};

type Log = Rc<RefCell<Vec<(Option<i32>, i32, String)>>>;

fn lua_with_log() -> (Lua5, Log) {
    let mut lua = Lua5::new();
    assert!(lua.open(SCRIPT_SERVER_OPEN_FLAGS));
    let log: Log = Rc::default();
    let sink = log.clone();
    lua.set_error_reporter(
        Some(Rc::new(move |id, st, msg: &str| sink.borrow_mut().push((id, st, msg.to_owned())))),
        true,
    );
    (lua, log)
}

fn run(m: &Thread, src: &str) {
    assert_eq!(m.do_string(src), 0, "{src}");
}

fn num(m: &Thread, name: &str) -> f64 {
    m.get_global(name);
    let v = m.to_number(-1);
    m.pop(1);
    v
}

fn text(m: &Thread, name: &str) -> Option<String> {
    m.get_global(name);
    let v = m.to_string(-1);
    m.pop(1);
    v
}

fn truth(m: &Thread, name: &str) -> bool {
    m.get_global(name);
    let v = m.to_boolean(-1);
    m.pop(1);
    v
}

/// The Lua 4 event names with a Lua 5.0 metamethod; `gettable`/`settable` alias `index`/`newindex`
/// and `function` is `__call`. Names are matched exactly (case, no trailing bytes) and events
/// without a counterpart in the table (`lt`, `eq`, `getglobal`, ...) have none.
#[test]
fn lua4_event_names_map_to_metamethods() {
    let pairs: [(&[u8], &str); 14] = [
        (b"index", "__index"),
        (b"gettable", "__index"),
        (b"newindex", "__newindex"),
        (b"settable", "__newindex"),
        (b"gc", "__gc"),
        (b"add", "__add"),
        (b"sub", "__sub"),
        (b"mul", "__mul"),
        (b"div", "__div"),
        (b"pow", "__pow"),
        (b"unm", "__unm"),
        (b"le", "__le"),
        (b"concat", "__concat"),
        (b"function", "__call"),
    ];
    for (ev, meta) in pairs {
        assert_eq!(lua4_event_to_meta_method(ev).map(|c| c.to_str().unwrap()), Some(meta), "{ev:?}");
    }
    for ev in
        [&b""[..], b"lt", b"eq", b"getglobal", b"setglobal", b"Index", b"INDEX", b"index\0", b" index", b"__index"]
    {
        assert_eq!(lua4_event_to_meta_method(ev), None, "{ev:?}");
    }
}

/// `NewTag` hands out increasing positive numbers from one counter shared by every VM; `SetTag`
/// leaves the value on the stack, and `Tag` reads it back, giving -1 for values without a tag
/// (plain tables, numbers, nil) and for tag 0.
#[test]
fn tags_from_rust() {
    let (a, _) = lua_with_log();
    let (b, _) = lua_with_log();
    let m = a.main_thread();
    let t1 = m.new_tag();
    let t2 = b.main_thread().new_tag();
    let t3 = m.new_tag();
    assert!(t1 > 0 && t2 > t1 && t3 > t2, "{t1} {t2} {t3}");
    m.push_new_table();
    assert_eq!(m.set_tag(t1), 0);
    assert_eq!((m.get_top(), m.tag(-1)), (1, t1));
    assert_eq!(m.get_top(), 1, "Tag leaves the stack as it was");
    m.push_new_table();
    assert_eq!(m.tag(-1), -1);
    m.push_new_table();
    assert_eq!(m.set_tag(0), 0);
    assert_eq!(m.tag(-1), -1, "tag 0 reads as none");
    m.push_number(5.0);
    assert_eq!(m.set_tag(t1), 0, "numbers take no metatable, without an error");
    assert_eq!(m.tag(-1), -1);
    m.push_nil();
    assert_eq!(m.tag(-1), -1);
    assert_eq!(m.get_top(), 5);
    m.set_top(0);
}

/// `SetTagMethod`/`GetTagMethod` from Rust: a method set under a Lua 4 event is found under its
/// alias, unknown events and tags read as nil, and an unknown event on set (a raw set with a nil
/// key, an error inside the call) is reported while the stack stays balanced.
#[test]
fn tag_methods_from_rust() {
    let (lua, log) = lua_with_log();
    let m = lua.main_thread();
    let tg = m.new_tag();
    assert_eq!(m.load_string("return function(t, k) return 'idx:' .. k end"), 0);
    m.call(0, 1);
    m.set_tag_method(tg, "index");
    assert_eq!(m.get_top(), 0, "the method is consumed");
    m.get_tag_method(tg, "gettable");
    assert!(m.is_function(-1));
    m.get_tag_method(tg, "bogus");
    m.get_tag_method(i32::MAX, "index");
    assert!(m.is_nil(-1) && m.is_nil(-2));
    m.set_top(0);
    m.push_new_table();
    m.set_tag(tg);
    m.push_string("key");
    m.get_table(-2);
    assert_eq!(m.to_string(-1).as_deref(), Some("idx:key"));
    m.set_top(0);

    let before = log.borrow().len();
    m.push_boolean(true);
    m.set_tag_method(tg, "bogus");
    assert_eq!(m.get_top(), 0);
    let log = log.borrow();
    assert_eq!(log.len(), before + 1);
    assert!(log[before].2.contains("table index is nil"), "{}", log[before].2);
}

/// The Lua side of the tag API: `settagmethod` returns the previous method, the methods drive the
/// matching metamethods (`add`, `function` as `__call`, `concat`), an unknown event raises
/// "table index is nil", and `gettagmethod` gives nil for a nil or unknown event and unknown tags.
#[test]
fn tag_api_from_lua() {
    let (lua, _) = lua_with_log();
    let m = lua.main_thread();
    run(
        &m,
        r#"
        tg = newtag()
        f1 = function() return 1 end
        f2 = function(a, b) return 2 end
        old1 = settagmethod(tg, "add", f1)
        old2 = settagmethod(tg, "add", f2)
        same = rawequal(old2, f1)
        u = settag({}, tg)
        sum = u + 1
        settagmethod(tg, "function", function(self, a) return a * 3 end)
        called = u(4)
        settagmethod(tg, "concat", function(a, b) return "cat" end)
        cat = u .. "x"
        okb, eb = pcall(settagmethod, tg, "bogus", f1)
        gnil = gettagmethod(tg)
        gnum = gettagmethod(tg, 5)
        gunk = gettagmethod(987654321, "index")
        gset = (gettagmethod(tg, "add") == f2)
        sn = settag(5, tg)
        ss = settag("s", tg)
        ts = tag("s")
    "#,
    );
    assert_eq!(text(&m, "old1"), None);
    assert!(truth(&m, "same"));
    assert_eq!(num(&m, "sum"), 2.0);
    assert_eq!(num(&m, "called"), 12.0);
    assert_eq!(text(&m, "cat").as_deref(), Some("cat"));
    assert!(!truth(&m, "okb"));
    assert!(text(&m, "eb").unwrap().contains("table index is nil"));
    for name in ["gnil", "gnum", "gunk"] {
        m.get_global(name);
        assert!(m.is_nil(-1), "{name}");
        m.pop(1);
    }
    assert!(truth(&m, "gset"));
    assert_eq!(num(&m, "sn"), 5.0, "settag returns its value");
    assert_eq!(text(&m, "ss").as_deref(), Some("s"));
    // Strings share one metatable that `settag` cannot change; they have no tag.
    assert_eq!(num(&m, "ts"), -1.0);
}

/// `copytagmethods(dst, src)` copies the event methods (string keys) of `src` into `dst` and
/// returns `dst`; the tag number is not copied. An unknown source copies nothing, and copying a
/// tag onto itself keeps its methods. `CloneTag` is a new tag plus the copy.
#[test]
fn copy_and_clone_tags() {
    let (lua, _) = lua_with_log();
    let m = lua.main_thread();
    run(
        &m,
        r#"
        src = newtag()
        settagmethod(src, "index", function(t, k) return k end)
        dst = newtag()
        r = copytagmethods(dst, src)
        v = settag({}, dst).hello
        tdst = tag(settag({}, dst))
        empty = newtag()
        r2 = copytagmethods(empty, 876543210)
        none = settag({}, empty).hello
        r3 = copytagmethods(src, src)
        still = settag({}, src).again
    "#,
    );
    let dst = num(&m, "dst");
    assert_eq!(num(&m, "r"), dst);
    assert_eq!(text(&m, "v").as_deref(), Some("hello"));
    assert_eq!(num(&m, "tdst"), dst);
    assert_eq!(num(&m, "r2"), num(&m, "empty"));
    assert_eq!(text(&m, "none"), None);
    assert_eq!(text(&m, "still").as_deref(), Some("again"));

    let src = num(&m, "src") as i32;
    let clone = m.clone_tag(src);
    assert!(clone > src);
    m.push_new_table();
    m.set_tag(clone);
    m.push_string("zz");
    m.get_table(-2);
    assert_eq!(m.to_string(-1).as_deref(), Some("zz"));
    m.pop(1);
    assert_eq!(m.tag(-1), clone);
    m.set_top(0);
    assert_eq!(m.copy_tag_methods(clone, 123_456_789), clone);
    assert_eq!(m.get_top(), 0);
}

/// `PushUserTag` boxes a pointer in a tagged userdata; `ToUserTag` reads it back, and gives null
/// for values that are not userdata.
#[test]
fn user_tags_round_trip_a_pointer() {
    let (lua, _) = lua_with_log();
    let m = lua.main_thread();
    let tg = m.new_tag();
    let mut target = 0u64;
    let p = (&raw mut target).cast::<c_void>();
    assert_eq!(m.push_user_tag(p, tg), 0);
    assert!(m.is_user_data(-1) && !m.is_light_user_data(-1));
    assert_eq!(m.to_user_tag(-1), p);
    assert_eq!(m.tag(-1), tg);
    m.set_global("ud");
    run(&m, "tu = tag(ud) kind = type(ud)");
    assert_eq!(num(&m, "tu"), f64::from(tg));
    assert_eq!(text(&m, "kind").as_deref(), Some("userdata"));
    assert_eq!(m.push_user_tag(std::ptr::null_mut(), tg), 0);
    assert!(m.to_user_tag(-1).is_null());
    m.push_number(1.0);
    m.push_string("x");
    m.push_new_table();
    m.push_nil();
    for i in -4..=-1 {
        assert!(m.to_user_tag(i).is_null(), "{i}");
    }
    m.set_top(0);
}

/// The bootstrap script defines the Lua 4 globals on top of the 5.0 libraries: string, table and
/// math aliases (trigonometry in degrees), `getglobal`/`setglobal`, and `dostring`, which prints
/// errors and returns nil instead of raising.
#[test]
fn lua4_globals_from_the_bootstrap() {
    let (lua, _) = lua_with_log();
    let m = lua.main_thread();
    run(
        &m,
        r#"
        n = strlen("abc")
        t = {} tinsert(t, 5) tinsert(t, 1, 4) first, cnt = t[1], getn(t)
        setglobal("y", 2) gy = getglobal("y")
        md = mod(7, 3)
        sub = strsub("hello", 2, 3)
        f = format("%d-%s", 4, "x")
        c = floor(cos(180) - 0.5)
        ds = dostring("return 41 + 1")
        bad = dostring("x = = 1")
        err = dostring("error('e')")
        g = (globals() == _G)
    "#,
    );
    assert_eq!(num(&m, "n"), 3.0);
    assert_eq!((num(&m, "first"), num(&m, "cnt")), (4.0, 2.0));
    assert_eq!(num(&m, "gy"), 2.0);
    assert_eq!(num(&m, "md"), 1.0);
    assert_eq!(text(&m, "sub").as_deref(), Some("el"));
    assert_eq!(text(&m, "f").as_deref(), Some("4-x"));
    assert_eq!(num(&m, "c"), -2.0);
    assert_eq!(num(&m, "ds"), 42.0);
    for name in ["bad", "err"] {
        m.get_global(name);
        assert!(m.is_nil(-1), "{name}");
        m.pop(1);
    }
    assert!(truth(&m, "g"));
}
