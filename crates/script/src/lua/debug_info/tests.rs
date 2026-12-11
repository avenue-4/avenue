use super::*;
use crate::lua::core::{Lua5, OPEN_STRING, THREAD_FLAG_KEEP};

/// Runs `src` (chunk name "@test.lua") on a registry thread; `check` reads that thread's
/// stack from inside the C function `probe` the chunk calls.
fn with_stack(src: &str, check: fn(&Thread)) {
    let mut lua = Lua5::new();
    assert!(lua.open(OPEN_STRING));
    let m = lua.main_thread();
    thread_local! { static CHECK: std::cell::Cell<Option<fn(&Thread)>> = const { std::cell::Cell::new(None) }; }
    CHECK.with(|c| c.set(Some(check)));
    crate::lua_cfunction!(fn probe(l) {
        let t = Thread::of(l).expect("thread");
        CHECK.with(|c| (c.get().unwrap())(&t));
        0
    });
    m.register(probe, "probe");
    let id = lua.create_thread(THREAD_FLAG_KEEP, crate::ids::CLSID_GZLUA5_THREAD);
    let t = lua.get_thread(id).unwrap();
    assert_eq!(t.load_buffer(src.as_bytes(), "@test.lua"), 0);
    t.call(0, 0);
}

#[test]
fn call_stack_name_and_line() {
    with_stack("local function f(a, b)\n  probe()\nend\nf(1, 2)\n", |t| {
        let mut v = Vec::new();
        assert!(get_call_stack_entry_list(t, &mut v));
        // level 0 is the C function probe, 1 is f, 2 the main chunk
        assert_eq!(v[0].source, "=[C]");
        assert_eq!(v[1].source, "@test.lua");
        assert_eq!(v[1].current_line, 2);
        assert_eq!(v[1].line_defined, 1);
        assert_eq!(v[1].name, "f");
        assert_eq!(v[2].name, "");
        let (mut name, mut line) = (String::new(), 0);
        assert!(get_current_script_name_and_line(t, 1, &mut name, &mut line));
        assert_eq!((name.as_str(), line), ("test.lua", 2));
        assert!(!get_current_script_name_and_line(t, 9, &mut name, &mut line));
        assert_eq!((name.as_str(), line), ("test.lua", 2));
    });
}

#[test]
fn variables_read_index_one() {
    with_stack("local up = 7\nlocal function f(a, b)\n  local c = up\n  probe()\nend\nf('x', true)\n", |t| {
        let mut v = Vec::new();
        assert!(!get_variable_data_list(t, 1, 255, &mut v, true));
        let names: Vec<_> = v.iter().map(|d| (d.class, d.name.as_str())).collect();
        assert_eq!(names, [(1, "a"), (1, "b"), (1, "c"), (4, "up")]);
        // Type and value come from index 1 of probe's (empty) frame: for a local that is
        // the value lua_getlocal just pushed, for an upvalue the function lua_getinfo("f")
        // pushed first - the original's index-1 bug shows on the upvalues.
        let types: Vec<_> = v.iter().map(|d| d.lua_type).collect();
        assert_eq!(types, [LUA_TSTRING, LUA_TBOOLEAN, LUA_TNUMBER, LUA_TFUNCTION]);
        assert!(matches!(&v[0].value, VariantValue::String(s) if s == "x"));
        assert!(matches!(v[1].value, VariantValue::Bool(true)));
        assert!(matches!(v[2].value, VariantValue::Float64(x) if x == 7.0));
        assert!(matches!(v[3].value, VariantValue::None), "the function is not a readable value");
        // only locals with flags 1, nothing with flags 0
        assert!(!get_variable_data_list(t, 1, 1, &mut v, false));
        assert_eq!(v.len(), 3);
        assert!(matches!(v[0].value, VariantValue::None));
        get_variable_data_list(t, 1, 0, &mut v, true);
        assert!(v.is_empty());
        // the stack is balanced afterwards
        let top = t.get_top();
        get_variable_data_list(t, 1, 255, &mut v, true);
        assert_eq!(t.get_top(), top);
    });
}

#[test]
fn variant_of_index_one() {
    let mut lua = Lua5::new();
    assert!(lua.open(0));
    let m = lua.main_thread();
    m.set_top(0);
    m.push_nil();
    assert!(matches!(get_variant_from_lua_stack_item(&m), Some(VariantValue::None)));
    m.set_top(0);
    m.push_number(2.5);
    assert!(matches!(get_variant_from_lua_stack_item(&m), Some(VariantValue::Float64(x)) if x == 2.5));
    m.set_top(0);
    m.push_boolean(true);
    assert!(matches!(get_variant_from_lua_stack_item(&m), Some(VariantValue::Bool(true))));
    m.set_top(0);
    m.push_lstring(b"hi\0x");
    assert!(matches!(&get_variant_from_lua_stack_item(&m), Some(VariantValue::String(s)) if s == "hi\0x"));
    m.set_top(0);
    m.push_new_table();
    assert!(get_variant_from_lua_stack_item(&m).is_none());
    m.set_top(0);
}

#[test]
fn strings() {
    assert_eq!([0, 1, 2, 3, 4].map(variable_class_to_string), ["<unknown>", "local", "global", "<unknown>", "Upvalue"]);
    let t: Vec<_> = (-1..10).map(lua_type_to_string).collect();
    assert_eq!(
        t,
        [
            "<unknown>",
            "nil",
            "boolean",
            "light user data",
            "number",
            "string",
            "table",
            "function",
            "user data",
            "thread",
            "<unknown>"
        ]
    );
    assert!(!is_script_name_local("=[C]"));
    assert!(is_script_name_local("=[c]") && is_script_name_local("") && is_script_name_local("a.lua"));
    let d = VariableData::default();
    assert_eq!((d.class, d.lua_type, d.name.as_str()), (0, -1, ""));
}
