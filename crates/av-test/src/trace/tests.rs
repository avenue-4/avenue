use super::*;

// Sample lines in the dylib's output format.
#[test]
fn numbers_are_c_percent_14g() {
    assert_eq!(fmt_number(0.0), "0");
    assert_eq!(fmt_number(-0.0), "-0");
    assert_eq!(fmt_number(2453833.0), "2453833");
    assert_eq!(fmt_number(64.0), "64");
    assert_eq!(fmt_number(0.1), "0.1");
    assert_eq!(fmt_number(1.0 / 3.0), "0.33333333333333");
    assert_eq!(fmt_number(1e15), "1e+15");
    assert_eq!(fmt_number(123456789012345.0), "1.2345678901234e+14");
    assert_eq!(fmt_number(33554434.0), "33554434");
    assert_eq!(fmt_number(f64::INFINITY), "inf");
}

#[test]
fn strings_are_quoted_and_escaped() {
    assert_eq!(quote(b"Kensington"), "\"Kensington\"");
    assert_eq!(quote(b"Rect:64 64 80 160 "), "\"Rect:64\\s64\\s80\\s160\\s\"");
    assert_eq!(quote(b"a\"b\\c\nd\te"), "\"a\\\"b\\\\c\\nd\\te\"");
    assert_eq!(quote(&[0x01, b'x', 0xe9, 0x7f]), "\"\\x01x\\xe9\\x7f\"");
    assert_eq!(quote(b""), "\"\"");
}

#[test]
fn step_lines_match_the_dylib() {
    // step <seq> <name> <args...> -> <results...> | sim=<n> day=<n> frame=<n>
    assert_eq!(
        step_line(3, "LoadCity", " \"Kensington\" \"any\"", " 0 \"Kensington\"", " | sim=- day=- frame=812"),
        "step 3 LoadCity \"Kensington\" \"any\" -> 0 \"Kensington\" | sim=- day=- frame=812"
    );
    assert_eq!(
        step_line(7, "sc4test.funds", "", " 100000", " | sim=12 day=732401 frame=900"),
        "step 7 sc4test.funds -> 100000 | sim=12 day=732401 frame=900"
    );
    assert_eq!(full_name("sc4app", "GetCitySize"), "GetCitySize");
    assert_eq!(full_name("sc4test", "lot_ids"), "sc4test.lot_ids");
}

/// A bare state with a fake `sc4app` and `sc4test`, traced into `dir`.
fn run_traced(dir: &Path, src: &str) -> String {
    // SAFETY: a fresh Lua state owned by this function until `lua_close`.
    let l = unsafe { lua_open() };
    // SAFETY: `l` is the live state opened above.
    unsafe { luaopen_base(l) };
    // SAFETY: `l` is the live state opened above.
    unsafe { luaopen_string(l) };
    let pre = c"sc4app = { Add = function(a, b) return 0, a + b end, Name = function() return 0, 'K ville' end }
                sc4test = { funds = function() return 100000 end, lot_ids = function() return {1, 2} end,
                            not_ported = function() return 0 end }";
    // SAFETY: `l` is live and `pre` is a NUL-terminated chunk.
    assert_eq!(unsafe { lua_dostring(l, pre.as_ptr()) }, 0);
    // SAFETY: `l` is live and has the base library installed.
    unsafe { install_into(l) };
    begin(dir).unwrap();
    let s = std::ffi::CString::new(src).unwrap();
    // SAFETY: `l` is live and `s` is a NUL-terminated chunk.
    let rc = unsafe { lua_dostring(l, s.as_ptr()) };
    end();
    // SAFETY: `l` is live and not used afterwards.
    unsafe { lua_close(l) };
    assert_eq!(rc, 0, "chunk failed");
    std::fs::read_to_string(dir.join("steps.txt")).unwrap()
}

#[test]
fn wrapped_calls_write_one_step_each() {
    let dir = std::env::temp_dir().join(format!("sc4trace-{}", std::process::id()));
    set_timing(Some(Box::new(|| " | sim=- day=- frame=0".into())));
    let got = run_traced(
        &dir,
        "sc4app.Add(2, 0.5) sc4app.Name() sc4test.funds() sc4test.lot_ids() sc4test.not_ported()
             sc4app.Late = function(x) return x, nil, true end  -- registered later: __newindex wraps it
             sc4app.Late('a b') sc4app.Late = nil
             pcall(sc4app.Add, {}, 1)  -- an error inside: no line, the number is used
             sc4app.Add(1, 1)",
    );
    set_timing(None);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        got,
        "step 1 Add 2 0.5 -> 0 2.5 | sim=- day=- frame=0\n\
             step 2 Name -> 0 \"K\\sville\" | sim=- day=- frame=0\n\
             step 3 sc4test.funds -> 100000 | sim=- day=- frame=0\n\
             step 4 sc4test.lot_ids -> <table> | sim=- day=- frame=0\n\
             step 5 Late \"a\\sb\" -> \"a\\sb\" nil true | sim=- day=- frame=0\n\
             step 7 Add 1 1 -> 0 2 | sim=- day=- frame=0\n"
    );
}

#[test]
fn install_is_idempotent_and_passes_through_without_a_trace() {
    // SAFETY: a fresh Lua state owned by this test until `lua_close`.
    let l = unsafe { lua_open() };
    // SAFETY: `l` is the live state opened above; every call below uses it and NUL-terminated C strings.
    unsafe { luaopen_base(l) };
    // SAFETY: as above.
    assert_eq!(unsafe { lua_dostring(l, c"sc4app = { A = function() return 0, 7 end, n = 3 }".as_ptr()) }, 0);
    // SAFETY: as above.
    assert_eq!(unsafe { install_into(l) }, 2);
    // SAFETY: as above.
    assert_eq!(unsafe { install_into(l) }, 2);
    // SAFETY: as above.
    assert_eq!(unsafe { lua_dostring(l, c"local s, v = sc4app.A() r = s + v".as_ptr()) }, 0);
    // SAFETY: as above.
    unsafe { lua_pushstring(l, c"r".as_ptr()) };
    // SAFETY: as above.
    unsafe { lua_gettable(l, LUA_GLOBALSINDEX) };
    // SAFETY: as above; index -1 holds the pushed value.
    assert_eq!(unsafe { lua_tonumber(l, -1) }, 7.0);
    // SAFETY: as above.
    assert_eq!(unsafe { lua_dostring(l, c"assert(sc4app.n == 3)".as_ptr()) }, 0);
    // SAFETY: `l` is live and not used afterwards.
    unsafe { lua_close(l) };
}
