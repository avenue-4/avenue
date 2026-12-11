//! The safe layer over the vendored Lua 5.0 C API (`lua50-sys`).
//!
//! Every `unsafe` call into Lua of the glue (Lua5, the Lua 4 compatibility library, the debug
//! interface, the command generator, the script server and `SCLua`) goes through [`LuaState`], so
//! the glue itself reads as safe Rust. The behaviour is the C API's, call for call; nothing here
//! changes what Lua 5.0 does.
//!
//! # The safety model
//!
//! * **Validity of the handle.** A [`LuaState`] is a `Copy` handle to a `lua_State`. It is valid
//!   while its VM is open. Handles come from three places, all of which keep that true: [`LuaVm`]
//!   (the owner; closing it ends the VM), [`LuaState::from_raw`] (`unsafe`: the caller vouches for
//!   a live state, which is what every `lua_CFunction` receives) and the handles the methods
//!   return for the same VM ([`LuaState::to_thread`], [`LuaState::main_thread`]). Handles that
//!   outlive their VM are the one thing the type system cannot see, as with the raw pointers they
//!   replace; the glue clears them when the VM closes (`Core::rt_shutdown`).
//! * **Stack headroom.** Lua guarantees `LUA_MINSTACK` (20) free slots to a C function and to a
//!   fresh thread; the glue pushes a handful of values. [`LuaState::check_stack`] grows the stack
//!   when more is needed. Index arguments follow the C API (`api_check` is compiled out of the
//!   vendored build, as in the original): an index that is not acceptable reads as `none`/nil.
//!   Where an operation would corrupt memory on a wrong type (`raw_get`, `raw_set`, `raw_get_i`,
//!   `raw_set_i`, `next` need a table at `idx`; `get_fenv`/`set_fenv`/`set_metatable` need their
//!   operands), the wrapper checks the type first and panics rather than invoking undefined
//!   behaviour; every caller of the glue satisfies the check (the C code would have crashed).
//! * **Errors that unwind with `longjmp`.** Lua 5.0 reports errors with `longjmp`. The methods that
//!   can raise are listed in their docs ("May raise"): [`error`](LuaState::error),
//!   [`call`](LuaState::call), [`get_table`](LuaState::get_table),
//!   [`set_table`](LuaState::set_table) (metamethods), [`concat`](LuaState::concat),
//!   [`next`](LuaState::next) (invalid key), [`yield_`](LuaState::yield_),
//!   [`type_error`](LuaState::type_error), [`check_type`](LuaState::check_type),
//!   [`raise`](LuaState::raise), [`equal`](LuaState::equal) and [`less_than`](LuaState::less_than)
//!   (metamethods). They are meant for the places the original calls them: inside a C function
//!   running under Lua, or inside [`pcall`](LuaState::pcall)/[`resume`](LuaState::resume). The
//!   frames a raise jumps over must hold only plain data (no destructors, no live `Rc`, `String`,
//!   `Vec` or borrow guard): on Windows `longjmp` unwinds the stack and runs the cleanups of every
//!   frame it crosses, so a value already dropped is freed twice, and on other hosts the cleanups
//!   are skipped (a leak). A C function that needs owned values does that work in a separate
//!   never-inlined function that has returned before it raises, or resolves what it needs as plain
//!   pointers.
//!
//! The `extern "C"` entry points (the `lua_CFunction`s and hooks the glue registers) are written
//! with [`lua_cfunction!`] and [`lua_hook!`], which hold the one `unsafe` that turns the raw
//! pointer Lua passes into a handle.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr::NonNull;

use lua50_sys as sys;
pub use lua50_sys::{
    LUA_ERRERR, LUA_ERRFILE, LUA_ERRMEM, LUA_ERRRUN, LUA_ERRSYNTAX, LUA_GLOBALSINDEX, LUA_MASKCALL, LUA_MASKCOUNT,
    LUA_MASKLINE, LUA_MASKRET, LUA_MULTRET, LUA_REGISTRYINDEX, LUA_TBOOLEAN, LUA_TFUNCTION, LUA_TLIGHTUSERDATA,
    LUA_TNIL, LUA_TNONE, LUA_TNUMBER, LUA_TSTRING, LUA_TTABLE, LUA_TTHREAD, LUA_TUSERDATA, lua_CFunction,
    lua_Chunkreader, lua_Debug, lua_Hook, lua_State, lua_upvalueindex,
};

/// Defines a `lua_CFunction` (`unsafe extern "C" fn(*mut lua_State) -> c_int`) whose body works on
/// a [`LuaState`] handle: `lua_cfunction!(pub fn name(l) { ... })`.
#[macro_export]
macro_rules! lua_cfunction {
    ($(#[$m:meta])* $vis:vis fn $name:ident($l:ident) $body:block) => {
        $(#[$m])*
        #[doc = "# Safety\n\nOnly Lua may call this, with its own live state."]
        $vis unsafe extern "C" fn $name(raw: *mut $crate::lua::state::lua_State) -> ::std::ffi::c_int {
            // SAFETY: Lua calls a C function with its own live state.
            let $l = unsafe { $crate::lua::state::LuaState::from_raw(raw) };
            $body
        }
    };
}

/// Defines a `lua_Hook`: `lua_hook!(fn name(l, ar) { ... })` with `ar: &mut lua_Debug`.
#[macro_export]
macro_rules! lua_hook {
    ($(#[$m:meta])* $vis:vis fn $name:ident($l:ident, $ar:ident) $body:block) => {
        $(#[$m])*
        #[doc = "# Safety\n\nOnly Lua may call this, as a hook with its own live state and activation record."]
        $vis unsafe extern "C" fn $name(raw: *mut $crate::lua::state::lua_State, ar: *mut $crate::lua::state::lua_Debug) {
            // SAFETY: Lua calls a hook with its own live state and a live activation record.
            let $l = unsafe { $crate::lua::state::LuaState::from_raw(raw) };
            // SAFETY: as above, `ar` is the live activation record Lua passed to the hook, used only for its duration.
            let $ar = unsafe { &mut *ar };
            $body
        }
    };
}

/// A handle to a `lua_State` (see the module docs for the safety model).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct LuaState(NonNull<lua_State>);

/// The chunk source (`ar.source`) filled by `get_info("S")`, lossily decoded; "" when absent.
pub fn debug_source(ar: &DebugInfo) -> String {
    c_string_field(ar.source)
}

/// The function name (`ar.name`) filled by `get_info("n")`, lossily decoded; "" when absent.
pub fn debug_name(ar: &DebugInfo) -> String {
    c_string_field(ar.name)
}

fn c_string_field(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: the pointer was set by `lua_getinfo` to a NUL-terminated string of the function's
    // prototype (or a static one), which outlives the call that produced `ar`.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// `lua_Debug`'s `ar` after `get_stack`/`get_info` (the C struct, owned by the caller).
pub type DebugInfo = lua_Debug;

/// The owner of a main state: `lua_open` on creation, `lua_close` on drop.
pub struct LuaVm {
    state: LuaState,
}

impl LuaVm {
    /// `lua_open()`: a new state with no library loaded, or `None` when allocation fails.
    ///
    /// The engine slot of the main state starts null: Lua allocates states without clearing
    /// them, so the slot would otherwise hold whatever the heap block held before.
    pub fn open() -> Option<LuaVm> {
        // SAFETY: lua_open has no preconditions; a null result is the failure.
        let p = unsafe { sys::lua_open() };
        NonNull::new(p).map(|p| {
            let state = LuaState(p);
            state.set_user_slot(std::ptr::null_mut());
            LuaVm { state }
        })
    }

    /// The main state of this VM.
    pub fn state(&self) -> LuaState {
        self.state
    }
}

impl Drop for LuaVm {
    fn drop(&mut self) {
        // SAFETY: the VM is open (only this owner closes it) and no handle is used afterwards.
        unsafe { sys::lua_close(self.state.as_ptr()) }
    }
}

/// `lua_pushfstring`-free replacement for the messages the glue formats: Lua's own formatter and
/// `format!` give the same bytes for the `%d` and literal text the glue uses.
fn c_prefix(s: &[u8]) -> CString {
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    CString::new(&s[..n]).expect("no NUL before n")
}

impl LuaState {
    /// The handle of a raw state.
    ///
    /// # Safety
    /// `l` must be a live `lua_State` (non-null) that stays open for as long as the handle is used.
    pub unsafe fn from_raw(l: *mut lua_State) -> LuaState {
        LuaState(NonNull::new(l).expect("lua_State is null"))
    }

    /// Like [`from_raw`](Self::from_raw), `None` for null.
    ///
    /// # Safety
    /// Same as [`from_raw`](Self::from_raw) when `l` is not null.
    pub unsafe fn from_raw_opt(l: *mut lua_State) -> Option<LuaState> {
        NonNull::new(l).map(LuaState)
    }

    /// The raw pointer (for the public API that still hands `*mut lua_State` to other crates).
    pub fn as_ptr(self) -> *mut lua_State {
        self.0.as_ptr()
    }

    fn p(self) -> *mut lua_State {
        self.0.as_ptr()
    }

    /// Panics unless `idx` holds a table (the C API would read garbage).
    fn need_table(self, idx: c_int) {
        assert_eq!(self.type_of(idx), LUA_TTABLE, "Lua API: a table is required at index {idx}");
    }

    // ---- the engine's per-state slot and the main thread ----------------------------------------

    /// `((void**)L)[-1]`: the engine's owner pointer (the last 8 bytes of the 16-byte
    /// `LUA_USERSTATE` block in front of every state).
    pub fn user_slot(self) -> *mut c_void {
        // SAFETY: every state is allocated with the extra block in front (av_lua_extraspace).
        let slot = unsafe { sys::userstate_slot(self.p()) };
        // SAFETY: `slot` points into that block, a pointer-sized, aligned cell, initialised when
        // the state is created (`LuaVm::open`, `new_thread`).
        unsafe { *slot }
    }

    /// Stores the engine's owner pointer in the slot.
    pub fn set_user_slot(self, p: *mut c_void) {
        // SAFETY: as in `user_slot`.
        let slot = unsafe { sys::userstate_slot(self.p()) };
        // SAFETY: as in `user_slot`; the cell is only written through this handle on the VM's thread.
        unsafe { *slot = p }
    }

    /// `G(L)->mainthread`.
    pub fn main_thread(self) -> LuaState {
        // SAFETY: a live state has a main thread, which is a live state of the same VM.
        LuaState(NonNull::new(unsafe { sys::av_lua_mainthread(self.p()) }).expect("main thread"))
    }

    /// `L->nCcalls`: the nesting of C calls (0 when a yield is allowed).
    pub fn nccalls(self) -> u16 {
        // SAFETY: reads a field of a live state.
        unsafe { sys::av_lua_nccalls(self.p()) }
    }

    // ---- libraries ------------------------------------------------------------------------------

    pub fn open_base(self) {
        // SAFETY: opens the library on a live state.
        unsafe { sys::luaopen_base(self.p()) };
    }
    pub fn open_io(self) {
        // SAFETY: as above.
        unsafe { sys::luaopen_io(self.p()) };
    }
    pub fn open_string(self) {
        // SAFETY: as above.
        unsafe { sys::luaopen_string(self.p()) };
    }
    pub fn open_math(self) {
        // SAFETY: as above.
        unsafe { sys::luaopen_math(self.p()) };
    }
    pub fn open_debug(self) {
        // SAFETY: as above.
        unsafe { sys::luaopen_debug(self.p()) };
    }
    pub fn open_table(self) {
        // SAFETY: as above.
        unsafe { sys::luaopen_table(self.p()) };
    }

    // ---- stack ----------------------------------------------------------------------------------

    /// `lua_gettop`.
    pub fn top(self) -> c_int {
        // SAFETY: stack query on a live state.
        unsafe { sys::lua_gettop(self.p()) }
    }

    /// `lua_settop` (not clamped: see `core::settop_clamped` for the Lua5Thread wrappers).
    pub fn set_top(self, idx: c_int) {
        // SAFETY: the C call; a negative index below the base is the caller's to avoid, as in C.
        unsafe { sys::lua_settop(self.p(), idx) }
    }

    /// `lua_pop(n)` = `settop(-n - 1)`.
    pub fn pop(self, n: c_int) {
        self.set_top(-n - 1);
    }

    pub fn push_value(self, idx: c_int) {
        // SAFETY: stack operation on a live state.
        unsafe { sys::lua_pushvalue(self.p(), idx) }
    }
    pub fn remove(self, idx: c_int) {
        // SAFETY: as above.
        unsafe { sys::lua_remove(self.p(), idx) }
    }
    pub fn insert(self, idx: c_int) {
        // SAFETY: as above.
        unsafe { sys::lua_insert(self.p(), idx) }
    }
    pub fn replace(self, idx: c_int) {
        // SAFETY: as above.
        unsafe { sys::lua_replace(self.p(), idx) }
    }
    /// `lua_checkstack`: true when `n` more slots are available.
    pub fn check_stack(self, n: c_int) -> bool {
        // SAFETY: may reallocate the stack of a live state.
        unsafe { sys::lua_checkstack(self.p(), n) != 0 }
    }
    /// `lua_xmove(self, to, n)`: moves `n` values to another thread of the same VM.
    pub fn xmove(self, to: LuaState, n: c_int) {
        // SAFETY: both are live states of one VM (handles of one VM only meet in the glue).
        unsafe { sys::lua_xmove(self.p(), to.p(), n) }
    }

    // ---- access ---------------------------------------------------------------------------------

    /// `lua_type`: `LUA_TNONE` (-1) for an unacceptable index.
    pub fn type_of(self, idx: c_int) -> c_int {
        // SAFETY: type query on a live state.
        unsafe { sys::lua_type(self.p(), idx) }
    }
    /// `lua_typename`.
    pub fn type_name(self, t: c_int) -> &'static str {
        // SAFETY: returns a pointer into a static table of the library.
        let p = unsafe { sys::lua_typename(self.p(), t) };
        if p.is_null() {
            return "";
        }
        // SAFETY: non-null, NUL-terminated, static.
        unsafe { CStr::from_ptr(p) }.to_str().unwrap_or("")
    }
    pub fn is_number(self, idx: c_int) -> bool {
        // SAFETY: query on a live state.
        unsafe { sys::lua_isnumber(self.p(), idx) != 0 }
    }
    pub fn is_string(self, idx: c_int) -> bool {
        // SAFETY: as above.
        unsafe { sys::lua_isstring(self.p(), idx) != 0 }
    }
    pub fn is_cfunction(self, idx: c_int) -> bool {
        // SAFETY: as above.
        unsafe { sys::lua_iscfunction(self.p(), idx) != 0 }
    }
    /// Full or light userdata.
    pub fn is_userdata(self, idx: c_int) -> bool {
        // SAFETY: as above.
        unsafe { sys::lua_isuserdata(self.p(), idx) != 0 }
    }
    /// `lua_equal`. May raise (an `__eq` metamethod).
    pub fn equal(self, a: c_int, b: c_int) -> bool {
        // SAFETY: query on a live state.
        unsafe { sys::lua_equal(self.p(), a, b) != 0 }
    }
    pub fn raw_equal(self, a: c_int, b: c_int) -> bool {
        // SAFETY: as above.
        unsafe { sys::lua_rawequal(self.p(), a, b) != 0 }
    }
    /// `lua_lessthan`. May raise (an `__lt` metamethod, or a comparison of unlike types).
    pub fn less_than(self, a: c_int, b: c_int) -> bool {
        // SAFETY: as above.
        unsafe { sys::lua_lessthan(self.p(), a, b) != 0 }
    }

    pub fn to_number(self, idx: c_int) -> f64 {
        // SAFETY: conversion on a live state.
        unsafe { sys::lua_tonumber(self.p(), idx) }
    }
    pub fn to_boolean(self, idx: c_int) -> bool {
        // SAFETY: as above.
        unsafe { sys::lua_toboolean(self.p(), idx) != 0 }
    }
    /// `lua_strlen`.
    pub fn str_len(self, idx: c_int) -> usize {
        // SAFETY: as above.
        unsafe { sys::lua_strlen(self.p(), idx) }
    }
    /// `lua_tostring` + `lua_strlen`: a copy of the string's bytes (a number is converted in place,
    /// as the C call does), `None` for a value that is neither string nor number.
    pub fn to_bytes(self, idx: c_int) -> Option<Vec<u8>> {
        // SAFETY: `self` is a live state (handle invariant); an out-of-range index yields NULL.
        let p = unsafe { sys::lua_tostring(self.p(), idx) };
        if p.is_null() {
            return None;
        }
        // SAFETY: as above; the value is still on the stack (nothing ran in between).
        let n = unsafe { sys::lua_strlen(self.p(), idx) };
        // SAFETY: `p` points at `n` bytes of the string, valid while the value stays on the stack, i.e. until the
        // copy below completes.
        Some(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n) }.to_vec())
    }
    /// The same as text; bytes that are not UTF-8 become U+FFFD (see `core::to_str`).
    pub fn to_string_lossy(self, idx: c_int) -> Option<String> {
        self.to_bytes(idx).map(|b| String::from_utf8_lossy(&b).into_owned())
    }
    pub fn to_cfunction(self, idx: c_int) -> Option<lua_CFunction> {
        // SAFETY: query on a live state.
        unsafe { sys::lua_tocfunction(self.p(), idx) }
    }
    /// `lua_touserdata`: the block of a full userdata or the pointer of a light one (null when the
    /// value is neither). The pointer is only as long-lived as the value.
    pub fn to_userdata(self, idx: c_int) -> *mut c_void {
        // SAFETY: as above.
        unsafe { sys::lua_touserdata(self.p(), idx) }
    }
    /// `lua_tothread`.
    pub fn to_thread(self, idx: c_int) -> Option<LuaState> {
        // SAFETY: a thread value is a live state of the same VM.
        NonNull::new(unsafe { sys::lua_tothread(self.p(), idx) }).map(LuaState)
    }

    // ---- push -----------------------------------------------------------------------------------

    pub fn push_nil(self) {
        // SAFETY: push on a live state (headroom: see the module docs).
        unsafe { sys::lua_pushnil(self.p()) }
    }
    pub fn push_number(self, n: f64) {
        // SAFETY: as above.
        unsafe { sys::lua_pushnumber(self.p(), n) }
    }
    pub fn push_boolean(self, b: bool) {
        // SAFETY: as above.
        unsafe { sys::lua_pushboolean(self.p(), c_int::from(b)) }
    }
    /// `lua_pushlstring`: embedded NULs are kept.
    pub fn push_bytes(self, s: &[u8]) {
        // SAFETY: pointer and length of a live slice; Lua copies the bytes.
        unsafe { sys::lua_pushlstring(self.p(), s.as_ptr().cast::<c_char>(), s.len()) }
    }
    /// `lua_pushstring(str)`: the text up to the first NUL.
    pub fn push_str(self, s: &str) {
        let b = s.as_bytes();
        let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        self.push_bytes(&b[..n]);
    }
    /// `lua_pushstring(cstr)`.
    pub fn push_cstr(self, s: &CStr) {
        // `lua_pushstring` measures with `strlen`, so the bytes up to the NUL are exactly what is pushed.
        self.push_bytes(s.to_bytes())
    }
    /// `lua_pushstring(p)` where `p` may be NULL (which pushes nil).
    pub fn push_cstr_or_nil(self, s: Option<&CStr>) {
        match s {
            Some(s) => self.push_cstr(s),
            None => self.push_nil(),
        }
    }
    // The pointer is only stored as a value; nothing is dereferenced.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub fn push_light_userdata(self, p: *mut c_void) {
        // SAFETY: a light userdata is just the pointer value; nothing is dereferenced.
        unsafe { sys::lua_pushlightuserdata(self.p(), p) }
    }
    pub fn push_cclosure(self, f: lua_CFunction, nupvalues: c_int) {
        // SAFETY: `f` is a valid C function; the upvalues are on the stack (as in C).
        unsafe { sys::lua_pushcclosure(self.p(), f, nupvalues) }
    }
    pub fn push_cfunction(self, f: lua_CFunction) {
        self.push_cclosure(f, 0);
    }
    /// `lua_newuserdata`: a block owned by Lua, alive while the userdata is.
    pub fn new_userdata(self, size: usize) -> *mut c_void {
        // SAFETY: allocation on a live state.
        unsafe { sys::lua_newuserdata(self.p(), size) }
    }
    /// `lua_newtable`.
    pub fn new_table(self) {
        // SAFETY: as above.
        unsafe { sys::lua_newtable(self.p()) }
    }
    /// The text Lua's `lua_pushfstring` would build for `%d`/literal formats, pushed as a string.
    pub fn push_message(self, msg: &str) {
        self.push_bytes(msg.as_bytes());
    }

    // ---- tables ---------------------------------------------------------------------------------

    /// `lua_gettable`: `t[k]` with `t` at `idx` and `k` on top (replaced by the value). May raise
    /// (an `__index` metamethod).
    pub fn get_table(self, idx: c_int) {
        // SAFETY: the C call; see the module docs for raises.
        unsafe { sys::lua_gettable(self.p(), idx) }
    }
    /// `lua_settable`: `t[k] = v` with `t` at `idx`, `k` and `v` on top (popped). May raise (an
    /// `__newindex` metamethod).
    pub fn set_table(self, idx: c_int) {
        // SAFETY: as above.
        unsafe { sys::lua_settable(self.p(), idx) }
    }
    /// `lua_rawget`. The value at `idx` must be a table.
    pub fn raw_get(self, idx: c_int) {
        self.need_table(idx);
        // SAFETY: a table is at `idx` (checked) and the key is on top.
        unsafe { sys::lua_rawget(self.p(), idx) }
    }
    /// `lua_rawset`. The value at `idx` must be a table.
    pub fn raw_set(self, idx: c_int) {
        self.need_table(idx);
        // SAFETY: a table is at `idx` (checked) and key and value are on top.
        unsafe { sys::lua_rawset(self.p(), idx) }
    }
    /// `lua_rawgeti`. The value at `idx` must be a table.
    pub fn raw_get_i(self, idx: c_int, n: c_int) {
        self.need_table(idx);
        // SAFETY: a table is at `idx` (checked).
        unsafe { sys::lua_rawgeti(self.p(), idx, n) }
    }
    /// `lua_rawseti`. The value at `idx` must be a table.
    pub fn raw_set_i(self, idx: c_int, n: c_int) {
        self.need_table(idx);
        // SAFETY: a table is at `idx` (checked) and the value is on top.
        unsafe { sys::lua_rawseti(self.p(), idx, n) }
    }
    /// `lua_next`. The value at `idx` must be a table. May raise (a key that is not in the table).
    pub fn next(self, idx: c_int) -> bool {
        self.need_table(idx);
        // SAFETY: a table is at `idx` (checked), the previous key is on top.
        unsafe { sys::lua_next(self.p(), idx) != 0 }
    }
    /// `lua_getmetatable`: pushes it and returns true, or returns false and pushes nothing.
    pub fn get_metatable(self, idx: c_int) -> bool {
        // SAFETY: query on a live state.
        unsafe { sys::lua_getmetatable(self.p(), idx) != 0 }
    }
    /// `lua_setmetatable`: pops a table (or nil) and sets it as the metatable of the value at
    /// `idx`; the C call's result is returned.
    pub fn set_metatable(self, idx: c_int) -> c_int {
        let t = self.type_of(-1);
        assert!(t == LUA_TTABLE || t == LUA_TNIL, "Lua API: a table or nil is required on top");
        // SAFETY: the top is a table or nil (checked).
        unsafe { sys::lua_setmetatable(self.p(), idx) }
    }
    /// `lua_getfenv`: the environment of the function/userdata/thread at `idx`.
    pub fn get_fenv(self, idx: c_int) {
        // SAFETY: the C call (an unsuitable value pushes nil).
        unsafe { sys::lua_getfenv(self.p(), idx) }
    }
    /// `lua_setfenv`: pops a table and makes it the environment of the value at `idx`; the C
    /// result (0 when the value cannot have one) is returned.
    pub fn set_fenv(self, idx: c_int) -> c_int {
        assert_eq!(self.type_of(-1), LUA_TTABLE, "Lua API: a table is required on top");
        // SAFETY: the top is a table (checked).
        unsafe { sys::lua_setfenv(self.p(), idx) }
    }
    /// `luaL_ref(L, t)` over the registry: pops the value and returns its reference.
    pub fn registry_ref(self) -> c_int {
        // SAFETY: the registry is a table.
        unsafe { sys::luaL_ref(self.p(), LUA_REGISTRYINDEX) }
    }
    /// `luaL_unref(L, REGISTRY, r)`.
    pub fn registry_unref(self, r: c_int) {
        // SAFETY: as above.
        unsafe { sys::luaL_unref(self.p(), LUA_REGISTRYINDEX, r) }
    }

    // ---- load and call --------------------------------------------------------------------------

    /// `lua_call` (unprotected). May raise.
    pub fn call(self, nargs: c_int, nresults: c_int) {
        // SAFETY: the function and its arguments are on the stack (as in C); see the module docs.
        unsafe { sys::lua_call(self.p(), nargs, nresults) }
    }
    /// `lua_pcall`: 0 or an error code with the message on the stack.
    pub fn pcall(self, nargs: c_int, nresults: c_int, errfunc: c_int) -> c_int {
        // SAFETY: protected call of the function on the stack.
        unsafe { sys::lua_pcall(self.p(), nargs, nresults, errfunc) }
    }
    /// `lua_load` with a chunk reader.
    ///
    /// # Safety
    /// `reader` is called with `data` and must follow the `lua_Chunkreader` contract; `data` must
    /// stay valid for the call.
    pub unsafe fn load(self, reader: lua_Chunkreader, reader_data: *mut c_void, name: &str) -> c_int {
        let n = c_prefix(name.as_bytes());
        // SAFETY: forwarded from the caller.
        unsafe { sys::lua_load(self.p(), reader, reader_data, n.as_ptr()) }
    }
    /// `luaL_loadbuffer(L, buf, len, name)`.
    pub fn load_buffer(self, buf: &[u8], name: &CStr) -> c_int {
        // SAFETY: pointer and length of a live slice; the name is NUL-terminated.
        unsafe { sys::luaL_loadbuffer(self.p(), buf.as_ptr().cast::<c_char>(), buf.len(), name.as_ptr()) }
    }
    /// `luaL_loadfile`.
    pub fn load_file(self, path: &CStr) -> c_int {
        // SAFETY: NUL-terminated path.
        unsafe { sys::luaL_loadfile(self.p(), path.as_ptr()) }
    }
    /// `lua_dostring`.
    pub fn do_string(self, s: &CStr) -> c_int {
        // SAFETY: NUL-terminated chunk.
        unsafe { sys::lua_dostring(self.p(), s.as_ptr()) }
    }
    /// `lua_dobuffer`.
    pub fn do_buffer(self, buf: &[u8], name: &CStr) -> c_int {
        // SAFETY: pointer and length of a live slice; the name is NUL-terminated.
        unsafe { sys::lua_dobuffer(self.p(), buf.as_ptr().cast::<c_char>(), buf.len(), name.as_ptr()) }
    }
    /// `lua_dofile`.
    pub fn do_file(self, path: &CStr) -> c_int {
        // SAFETY: NUL-terminated path.
        unsafe { sys::lua_dofile(self.p(), path.as_ptr()) }
    }

    // ---- coroutines and errors ------------------------------------------------------------------

    /// `lua_resume(L, nargs)`: runs the thread; 0, `LUA_YIELD`-style status or an error code.
    pub fn resume(self, nargs: c_int) -> c_int {
        // SAFETY: the thread's function and arguments are on its stack.
        unsafe { sys::lua_resume(self.p(), nargs) }
    }
    /// `lua_yield(L, nresults)`; the result is what a C function returns. May raise (a yield across
    /// a C call boundary).
    pub fn yield_(self, nresults: c_int) -> c_int {
        // SAFETY: the C call; see the module docs.
        unsafe { sys::lua_yield(self.p(), nresults) }
    }
    /// `lua_error`: raises the value on top. May raise (always).
    pub fn error(self) -> c_int {
        // SAFETY: the C call; see the module docs.
        unsafe { sys::lua_error(self.p()) }
    }
    /// `luaL_error(L, "%s", msg)`: raises with the message (never formatted by Lua). May raise.
    pub fn raise(self, msg: &CStr) -> c_int {
        // SAFETY: the format is a literal `%s` with one matching string argument.
        unsafe { sys::luaL_error(self.p(), c"%s".as_ptr(), msg.as_ptr()) }
    }
    /// `luaL_typerror(L, narg, tname)`. May raise (always).
    pub fn type_error(self, narg: c_int, tname: &CStr) -> c_int {
        // SAFETY: NUL-terminated name; see the module docs.
        unsafe { sys::luaL_typerror(self.p(), narg, tname.as_ptr()) }
    }
    /// `luaL_checktype(L, narg, t)`. May raise.
    pub fn check_type(self, narg: c_int, t: c_int) {
        // SAFETY: the C call; see the module docs.
        unsafe { sys::luaL_checktype(self.p(), narg, t) }
    }
    /// `lua_concat(n)`. May raise (values that cannot be concatenated).
    pub fn concat(self, n: c_int) {
        // SAFETY: `n` values are on the stack (as in C).
        unsafe { sys::lua_concat(self.p(), n) }
    }
    /// `lua_newthread`: pushes a new thread and returns its handle.
    ///
    /// The new thread's engine slot starts null (see [`LuaVm::open`]), so code that runs on the
    /// thread before its owner is stored finds no owner instead of stale heap contents.
    pub fn new_thread(self) -> LuaState {
        // SAFETY: allocation on a live state; the new thread is live in the same VM.
        let th = LuaState(NonNull::new(unsafe { sys::lua_newthread(self.p()) }).expect("lua_newthread"));
        th.set_user_slot(std::ptr::null_mut());
        th
    }

    // ---- gc -------------------------------------------------------------------------------------

    pub fn gc_count(self) -> c_int {
        // SAFETY: query on a live state.
        unsafe { sys::lua_getgccount(self.p()) }
    }
    pub fn gc_threshold(self) -> c_int {
        // SAFETY: as above.
        unsafe { sys::lua_getgcthreshold(self.p()) }
    }
    pub fn set_gc_threshold(self, n: c_int) {
        // SAFETY: as above.
        unsafe { sys::lua_setgcthreshold(self.p(), n) }
    }

    // ---- debug ----------------------------------------------------------------------------------

    /// `lua_getstack(L, level, &ar)`: true (and `ar` filled) when the level exists.
    pub fn get_stack(self, level: c_int, ar: &mut DebugInfo) -> bool {
        // SAFETY: `ar` is a live record.
        unsafe { sys::lua_getstack(self.p(), level, ar) != 0 }
    }
    /// `lua_getinfo(L, what, &ar)`.
    pub fn get_info(self, what: &CStr, ar: &mut DebugInfo) -> bool {
        // SAFETY: NUL-terminated option string; `ar` is a live record (from `get_stack`, or the one
        // a hook receives).
        unsafe { sys::lua_getinfo(self.p(), what.as_ptr(), ar) != 0 }
    }
    /// `lua_getlocal(L, &ar, n)`: pushes the local and returns its name, `None` when there is none.
    pub fn get_local(self, ar: &DebugInfo, n: c_int) -> Option<&'static CStr> {
        // SAFETY: `ar` came from `get_stack`; the name is a NUL-terminated string owned by the
        // function prototype, alive while the function is (the glue copies it at once).
        let p = unsafe { sys::lua_getlocal(self.p(), ar, n) };
        // SAFETY: `p` is non-null and NUL-terminated (see above).
        if p.is_null() { None } else { Some(unsafe { CStr::from_ptr(p) }) }
    }
    /// `lua_getupvalue(L, funcindex, n)`: pushes the upvalue and returns its name, `None` when there
    /// is none (`funcindex` must hold a function).
    pub fn get_upvalue(self, funcindex: c_int, n: c_int) -> Option<&'static CStr> {
        // SAFETY: as `get_local`; a non-function pushes nothing and returns NULL.
        let p = unsafe { sys::lua_getupvalue(self.p(), funcindex, n) };
        // SAFETY: `p` is non-null and NUL-terminated, owned by the function prototype (see above).
        if p.is_null() { None } else { Some(unsafe { CStr::from_ptr(p) }) }
    }
    /// `lua_sethook`.
    pub fn set_hook(self, f: Option<lua_Hook>, mask: c_int, count: c_int) {
        // SAFETY: `f` is a valid hook (written with `lua_hook!`).
        unsafe { sys::lua_sethook(self.p(), f, mask, count) };
    }
}

#[cfg(test)]
mod tests;
