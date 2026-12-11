//! Static helpers for reading a Lua thread's call stack, current line, and locals and upvalues, as used by the script debugger.
//! Variable type and value are read from stack index 1 (the bottom of the thread's stack), not from the value just pushed by `lua_getlocal` / `lua_getupvalue` (-1). This known quirk is kept as-is.

use super::core::Thread;
use super::state::*;
use framework::variant::VariantValue;

/// One call-stack frame: the chunk source, the current line, the function name, and the line where the function was defined.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallStackEntry {
    pub source: String,
    pub current_line: i32,
    pub name: String,
    pub line_defined: i32,
}

/// Variable classes: 1 is local, 2 is global, 4 is upvalue.
pub const VARIABLE_CLASS_LOCAL: i32 = 1;
pub const VARIABLE_CLASS_GLOBAL: i32 = 2;
pub const VARIABLE_CLASS_UPVALUE: i32 = 4;

/// One variable entry holding its class, Lua type, name and value.
#[derive(Clone, Debug)]
pub struct VariableData {
    pub class: i32,
    pub lua_type: i32,
    pub name: String,
    pub value: VariantValue,
}

impl Default for VariableData {
    /// Default is class 0, Lua type -1, an empty name and an empty variant.
    fn default() -> Self {
        VariableData { class: 0, lua_type: -1, name: String::new(), value: VariantValue::None }
    }
}

/// Reads the value at stack index 1 of the thread's context. Nil gives an empty variant. Numbers are stored as f64, booleans as bool, and strings using their full byte length. Any other type gives `None`.
pub fn get_variant_from_lua_stack_item(t: &Thread) -> Option<VariantValue> {
    let l = t.state().expect("cGZLua5Thread used after Destroy");
    match l.type_of(1) {
        LUA_TNIL => Some(VariantValue::None),
        LUA_TNUMBER => Some(VariantValue::Float64(l.to_number(1))),
        LUA_TBOOLEAN => Some(VariantValue::Bool(l.to_boolean(1))),
        LUA_TSTRING => {
            let b = l.to_bytes(1).unwrap_or_default();
            Some(VariantValue::String(String::from_utf8_lossy(&b).into_owned()))
        }
        _ => None,
    }
}

/// Gets the source name (without a leading '@') and the current line at the given stack level. Returns false and leaves the outputs untouched if the level does not exist.
pub fn get_current_script_name_and_line(t: &Thread, level: i32, name: &mut String, line: &mut i32) -> bool {
    let l = t.state().expect("cGZLua5Thread used after Destroy");
    let mut ar = lua_Debug::default();
    if !l.get_stack(level, &mut ar) {
        return false;
    }
    l.get_info(c"Sl", &mut ar);
    let src = debug_source(&ar);
    *name = src.strip_prefix('@').map(str::to_owned).unwrap_or(src);
    *line = ar.currentline;
    true
}

/// Clears the list, then fills it with one entry per stack level starting at level 0. Each entry records the source, current line, function name and definition line. Returns false if level 0 does not exist, otherwise true.
pub fn get_call_stack_entry_list(t: &Thread, out: &mut Vec<CallStackEntry>) -> bool {
    let l = t.state().expect("cGZLua5Thread used after Destroy");
    out.clear();
    let mut ar = lua_Debug::default();
    if !l.get_stack(0, &mut ar) {
        return false;
    }
    let mut level = 1;
    loop {
        l.get_info(c"nSl", &mut ar);
        out.push(CallStackEntry {
            source: debug_source(&ar),
            current_line: ar.currentline,
            name: debug_name(&ar),
            line_defined: ar.linedefined,
        });
        let more = l.get_stack(level, &mut ar);
        level += 1;
        if !more {
            break;
        }
    }
    true
}

/// Clears the list, then fills it. With bit 0 of the flags, it adds the locals of `level` (class 1); with bit 2, it adds the upvalues of that level's function (class 4). Each entry's type is read from stack index 1, and with `with_values` its value is read the same way. Pushed values are popped afterwards. Always returns false.
pub fn get_variable_data_list(
    t: &Thread,
    level: u32,
    flags: i32,
    out: &mut Vec<VariableData>,
    with_values: bool,
) -> bool {
    let l = t.state().expect("cGZLua5Thread used after Destroy");
    out.clear();
    let mut ar = lua_Debug::default();
    if flags & 1 != 0 && l.get_stack(level.cast_signed(), &mut ar) {
        let mut n = 1;
        while let Some(name) = l.get_local(&ar, n) {
            let mut d = VariableData { class: VARIABLE_CLASS_LOCAL, lua_type: l.type_of(1), ..Default::default() };
            d.name = name.to_string_lossy().into_owned();
            if with_values {
                d.value = get_variant_from_lua_stack_item(t).unwrap_or(VariantValue::None);
            }
            out.push(d);
            l.set_top(-2);
            n += 1;
        }
    }
    if flags & 4 == 0 {
        return false;
    }
    if !l.get_stack(level.cast_signed(), &mut ar) {
        return false;
    }
    l.get_info(c"f", &mut ar);
    let mut n = 1;
    while let Some(name) = l.get_upvalue(-1, n) {
        let mut d = VariableData { class: VARIABLE_CLASS_UPVALUE, lua_type: l.type_of(1), ..Default::default() };
        d.name = name.to_string_lossy().into_owned();
        if with_values {
            d.value = get_variant_from_lua_stack_item(t).unwrap_or(VariantValue::None);
        }
        out.push(d);
        l.set_top(-2);
        n += 1;
    }
    l.set_top(-2);
    false
}

/// Converts a variable class to its display string.
pub fn variable_class_to_string(class: i32) -> &'static str {
    match class {
        VARIABLE_CLASS_LOCAL => "local",
        VARIABLE_CLASS_UPVALUE => "Upvalue",
        VARIABLE_CLASS_GLOBAL => "global",
        _ => "<unknown>",
    }
}

/// Converts a Lua type code to its name. The spellings match the game's display strings.
pub fn lua_type_to_string(t: i32) -> &'static str {
    match t {
        0 => "nil",
        1 => "boolean",
        2 => "light user data",
        3 => "number",
        4 => "string",
        5 => "table",
        6 => "function",
        7 => "user data",
        8 => "thread",
        _ => "<unknown>",
    }
}

/// Counts the levels in a thread's stack by probing successive levels until one does not exist.
pub fn stack_depth(t: &Thread) -> i32 {
    let mut ar = lua_Debug::default();
    let mut n = -1;
    loop {
        n += 1;
        if !t.state().expect("cGZLua5Thread used after Destroy").get_stack(n, &mut ar) {
            return n;
        }
    }
}

/// Returns false only for "=[C]"; all other names count as local.
pub fn is_script_name_local(name: &str) -> bool {
    !(name.len() == 4 && name == "=[C]")
}

#[cfg(test)]
mod tests;
