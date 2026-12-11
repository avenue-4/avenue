//! Provides the Lua 4 tag API on top of Lua 5.0 metatables, plus the bootstrap script `kLua5CompatWithLua4ScriptString`.
//! The script is embedded as a 4071-byte string.

use std::ffi::{CStr, c_int, c_void};
use std::sync::atomic::{AtomicI32, Ordering};

use super::core::{Thread, d2i};
use super::state::*;
use crate::ids::{LUA4_TAG_MAP_KEY, LUA4_TAG_NUMBER_KEY};
use crate::lua_cfunction;

/// `kLua5CompatWithLua4ScriptString`.
pub const COMPAT_WITH_LUA4_SCRIPT: &str = include_str!("compat_with_lua4.lua");

/// `NewTag::s_last_tag` - a function static, shared by every Lua state.
static LAST_TAG: AtomicI32 = AtomicI32::new(0);

/// `Lua4EventToMetaMehod` (sic).
pub fn lua4_event_to_meta_method(ev: &[u8]) -> Option<&'static CStr> {
    Some(match ev {
        b"index" | b"gettable" => c"__index",
        b"newindex" | b"settable" => c"__newindex",
        b"gc" => c"__gc",
        b"add" => c"__add",
        b"sub" => c"__sub",
        b"mul" => c"__mul",
        b"div" => c"__div",
        b"pow" => c"__pow",
        b"unm" => c"__unm",
        b"le" => c"__le",
        b"concat" => c"__concat",
        b"function" => c"__call",
        _ => return None,
    })
}

/// The metamethod name of the Lua 4 event at `idx` (NULL -> `None` when it is not a string or
/// has no equivalent).
fn event_cstr(l: LuaState, idx: c_int) -> Option<&'static CStr> {
    let b = l.to_bytes(idx)?;
    // The original reads a C string: the bytes up to the first NUL.
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    lua4_event_to_meta_method(&b[..n])
}

/// `PushTagMetaTableMap`: registry[1262289877.0], created on demand.
fn push_tag_meta_table_map(l: LuaState) {
    l.push_number(LUA4_TAG_MAP_KEY);
    l.raw_get(LUA_REGISTRYINDEX);
    if l.type_of(-1) == LUA_TTABLE {
        return;
    }
    l.set_top(-2);
    l.new_table();
    l.push_number(LUA4_TAG_MAP_KEY);
    l.push_value(-2);
    l.raw_set(LUA_REGISTRYINDEX);
}

/// `PushTagMetaTable(L, tag)`.
fn push_tag_meta_table(l: LuaState, tag: i32) {
    push_tag_meta_table_map(l);
    let map = l.top();
    let t = f64::from(tag);
    l.push_number(t);
    l.raw_get(map);
    if l.type_of(-1) != LUA_TTABLE {
        l.set_top(-2);
        l.new_table();
        l.push_number(t);
        l.push_value(-2);
        l.raw_set(map);
        l.push_number(LUA4_TAG_NUMBER_KEY);
        l.push_number(t);
        l.raw_set(-3);
    }
    l.replace(-2);
}

lua_cfunction!(pub fn new_tag(l) {
    l.set_top(0);
    let t = LAST_TAG.fetch_add(1, Ordering::Relaxed) + 1;
    l.push_number(f64::from(t));
    1
});

lua_cfunction!(pub fn set_tag(l) {
    l.set_top(2);
    let t = d2i(l.to_number(-1));
    l.set_top(-2);
    push_tag_meta_table(l, t);
    l.set_metatable(-2);
    1
});

lua_cfunction!(pub fn set_tag_method(l) {
    l.set_top(3);
    push_tag_meta_table(l, d2i(l.to_number(-3)));
    let ev = event_cstr(l, -3);
    if ev.is_none() {
        l.push_nil();
    } else {
        l.push_cstr_or_nil(ev);
        l.raw_get(-2);
    }
    let r = l.registry_ref();
    // the original pushes the (possibly NULL -> nil) name unconditionally
    l.push_cstr_or_nil(ev);
    l.push_value(-3);
    l.raw_set(-3);
    l.set_top(0);
    l.raw_get_i(LUA_REGISTRYINDEX, r);
    l.registry_unref(r);
    1
});

lua_cfunction!(pub fn get_tag_method(l) {
    l.set_top(2);
    if l.type_of(-1) == LUA_TNIL {
        return 1;
    }
    let ev = l.to_bytes(-1);
    let tag = d2i(l.to_number(-2));
    push_tag_meta_table_map(l);
    l.push_number(f64::from(tag));
    l.raw_get(-2);
    if l.type_of(-1) == LUA_TTABLE
        && let Some(ev) = ev {
            let n = ev.iter().position(|&c| c == 0).unwrap_or(ev.len());
            if let Some(m) = lua4_event_to_meta_method(&ev[..n]) {
                l.push_cstr(m);
                l.raw_get(-2);
                return 1;
            }
        }
    l.push_nil();
    1
});

lua_cfunction!(pub fn tag(l) {
    l.set_top(1);
    if l.get_metatable(-1) {
        l.push_number(LUA4_TAG_NUMBER_KEY);
        l.raw_get(-2);
        l.replace(-2);
        if l.is_number(-1) {
            return 1;
        }
    }
    l.set_top(0);
    l.push_number(-1.0);
    1
});

lua_cfunction!(pub fn copy_tag_methods(l) {
    l.set_top(2);
    let dst = d2i(l.to_number(-2));
    let src = d2i(l.to_number(-1));
    push_tag_meta_table(l, src);
    let si = l.top();
    push_tag_meta_table(l, dst);
    let di = l.top();
    if l.type_of(-1) == LUA_TTABLE && l.type_of(-1) == LUA_TTABLE {
        l.push_nil();
        while l.next(si) {
            if l.type_of(-2) == LUA_TSTRING {
                l.push_value(-2);
                l.push_value(-2);
                l.raw_set(di);
            }
            l.set_top(-2);
        }
    }
    l.set_top(0);
    l.push_number(f64::from(dst));
    1
});

lua_cfunction!(pub fn globals(l) {
    l.push_value(LUA_GLOBALSINDEX);
    1
});

/// `lua_SetTag(L, tag)`: pcall `SetTag(value at top, tag)`.
pub fn lua_set_tag(l: LuaState, t: i32) -> c_int {
    l.push_cclosure(set_tag, 0);
    l.push_value(-2);
    l.push_number(f64::from(t));
    l.pcall(2, 0, 0)
}

/// `lua_PushUserTag(L, p, tag)`: 8-byte userdata holding `p`, then `lua_SetTag`.
pub fn lua_push_user_tag(l: LuaState, p: *mut c_void, t: i32) -> c_int {
    let u = l.new_userdata(8).cast::<*mut c_void>();
    // SAFETY: `new_userdata(8)` returned a block of 8 bytes, aligned for a pointer (Lua allocates
    // userdata blocks with at least that alignment) and alive while the userdata is on the stack.
    unsafe { *u = p };
    lua_set_tag(l, t)
}

/// `Lua5CompatWithLua4::OpenLib`: run the bootstrap script with
/// `DoString`; only on success register the tag functions as globals.
pub fn open_lib(main: &Thread) -> bool {
    if main.do_string(COMPAT_WITH_LUA4_SCRIPT) != 0 {
        return false;
    }
    main.register(tag, "tag");
    main.register(set_tag, "settag");
    main.register(set_tag_method, "settagmethod");
    main.register(get_tag_method, "gettagmethod");
    main.register(new_tag, "newtag");
    main.register(copy_tag_methods, "copytagmethods");
    main.register(globals, "globals");
    true
}

// --- Lua5Thread Lua4 helpers -------------------------------------------

impl Thread {
    /// `Tag(idx)`: pcall `tag(value)`; returns the tag, `-1` if none/zero.
    pub fn tag(&self, idx: i32) -> i32 {
        let l = self.state().expect("cGZLua5Thread used after Destroy");
        l.push_value(idx);
        l.push_value(-1);
        l.push_cclosure(tag, 0);
        l.replace(-3);
        if self.call_protected(1, 1, 0, true) == 0 {
            let v = d2i(l.to_number(-1));
            l.set_top(-2);
            if v != 0 {
                return v;
            }
        }
        -1
    }

    /// `NewTag()`.
    pub fn new_tag(&self) -> i32 {
        let l = self.state().expect("cGZLua5Thread used after Destroy");
        l.push_cclosure(new_tag, 0);
        if self.call_protected(0, 1, 0, true) != 0 {
            return -1;
        }
        let v = d2i(l.to_number(1));
        l.set_top(-2);
        if v > 0 { v } else { -1 }
    }

    /// `SetTag(tag)` on the value at the top.
    pub fn set_tag(&self, t: i32) -> i32 {
        lua_set_tag(self.state().expect("cGZLua5Thread used after Destroy"), t)
    }

    /// `GetTagMethod(tag, event)` - leaves the method (or nil) on the stack.
    pub fn get_tag_method(&self, t: i32, event: &str) {
        let l = self.state().expect("cGZLua5Thread used after Destroy");
        l.push_cclosure(get_tag_method, 0);
        l.push_number(f64::from(t));
        super::core::push_str(l, event);
        if self.call_protected(2, 1, 0, true) != 0 {
            l.push_nil();
        }
    }

    /// `SetTagMethod(tag, event)` with the function at the top.
    pub fn set_tag_method(&self, t: i32, event: &str) {
        let l = self.state().expect("cGZLua5Thread used after Destroy");
        l.push_cclosure(set_tag_method, 0);
        l.push_number(f64::from(t));
        super::core::push_str(l, event);
        l.push_value(-4);
        self.call_protected(3, 0, 0, true);
        l.set_top(-2);
    }

    /// `CopyTagMethods(dst, src)`.
    pub fn copy_tag_methods(&self, dst: i32, src: i32) -> i32 {
        let l = self.state().expect("cGZLua5Thread used after Destroy");
        l.push_cclosure(copy_tag_methods, 0);
        l.push_number(f64::from(dst));
        l.push_number(f64::from(src));
        self.call_protected(2, 0, 0, true);
        dst
    }

    /// `PushUserTag(p, tag)`.
    pub fn push_user_tag(&self, p: *mut c_void, t: i32) -> i32 {
        lua_push_user_tag(self.state().expect("cGZLua5Thread used after Destroy"), p, t)
    }

    /// Equivalent to calling `new_tag` to create a new tag, then `copy_tag_methods` to copy the
    /// methods of `tag` into it.
    pub fn clone_tag(&self, t: i32) -> i32 {
        let new = self.new_tag();
        self.copy_tag_methods(new, t)
    }

    /// `ToUserTag(idx)` = `*(void**)ToUserData(idx)` (the original dereferences
    /// unconditionally; null here when the value is not a userdata).
    pub fn to_user_tag(&self, idx: i32) -> *mut c_void {
        let p = self.to_user_data(idx).cast::<*mut c_void>();
        // SAFETY: a non-null `to_user_data` is a full userdata block (the tag userdata of
        // `lua_push_user_tag` holds a pointer) or a light userdata pointer, as in the original,
        // which reads it without a check.
        if p.is_null() { std::ptr::null_mut() } else { unsafe { *p } }
    }
}
