//! The Lua scripting state for the game-data registry bridge: a Lua 5.0 state (`script::lua::Lua5`) plus the link to `GameDataRegistryInterface`.
//! Every registry entry becomes a Lua table (node) or a C closure (value) under the global `sc4game`, keyed in the Lua registry by the entry handle (a light userdata).
//! Fields: the embedded Lua state (`lua`), an `open` flag, two `CommandParameterSet` slots used by `GDRCallExtention`, and a `std::list<unsigned long>` that only construction and destruction touch.
//! The registry service pointer, the new command parameter sets and the stack `VariantValue` come from [`LuaEnv`] (injected), because those framework classes have no Rust port yet.
//! Light userdata values are pointers: the entry handles, the data pointer of the registry `Rc`, and the address of this object.
#![allow(non_snake_case)]

use std::cell::RefCell;
use std::ffi::{c_int, c_void};
use std::rc::{Rc, Weak};

use av_iface::*;
use script::lua::state::LuaState;
use script::lua::{Lua5, Thread};

/// `int (*)(lua_State*)` (`lua50_sys::lua_CFunction`; av_lua does not depend on lua50-sys).
pub type LuaCFunction = unsafe extern "C" fn(*mut lua_State) -> c_int;

/// Interface id for `ISCLua`; querying it returns this object's `ISCLua` view.
pub const IID_ISCLUA: u32 = 0xea10c4a2;
/// Interface id for `Lua5Interface`, as defined in the script crate.
pub const IID_IGZLUA5: u32 = script::ids::IID_IGZLUA5;
/// Interface id for `Lua5Thread`, served by the Lua state's query.
pub const IID_IGZLUA5_THREAD: u32 = 0xeb2810f1;
/// Interface id for the base unknown interface (`Object`).
pub const IID_IGZUNKNOWN: u32 = 0x00000001;
/// Class id for the Lua COM class, as registered with the COM director.
pub const CLSID_SC_LUA: u32 = 0x4b2811aa;
/// Service id under which the `GameDataRegistryInterface` service is looked up.
pub const SID_GAME_DATA_REGISTRY: u32 = 0xebe0e860;
pub const IID_GAME_DATA_REGISTRY: u32 = 0xe898ed03;
/// Parameter id that the result loop in `GDRCallExtention` skips.
pub const GDR_SKIPPED_PARAMETER_ID: u32 = 0x2b999d2b;

/// Plugin sandbox, run right after the libraries open. Opening with 126 registers `io` and `os`, which would let any
/// plugin script read/write files and run shell commands. It clears `io`, `os`, `debug`, `loadfile`, `dofile` and `require`
/// (the game's own scripts load resources through `_dofile_from_resource`, never through these) and wraps `loadstring`
/// (Lua 5.0 has no `load`) so it refuses precompiled binary chunks. Lua 5.0 source: no `#`, `%` or hex literals.
/// Setting `AVENUE_LUA_IO=1` skips it, for the cheat-box test scripts.
pub const PLUGIN_LUA_SANDBOX: &str = "io = nil; os = nil; debug = nil; loadfile = nil; dofile = nil; require = nil
local ls = loadstring
if ls then
  loadstring = function(s, n)
    if type(s) == 'string' and string.byte(s, 1) == 27 then return nil, 'binary chunks are not allowed' end
    return ls(s, n)
  end
end";

/// Lua pseudo-indices used by the original (`-10000`, `-10001`).
const LUA_REGISTRYINDEX: i32 = -10000;
const LUA_GLOBALSINDEX: i32 = -10001;
/// Lua type tags (lua.h 5.0).
const LUA_TNIL: i32 = 0;
const LUA_TBOOLEAN: i32 = 1;
const LUA_TNUMBER: i32 = 3;
const LUA_TSTRING: i32 = 4;
const LUA_TTABLE: i32 = 5;

/// What the original takes from the framework (see the module doc).
pub trait LuaEnv {
    /// `SysServPtr<GameDataRegistryInterface, 0xe898ed03, 0xebe0e860>`.
    fn game_data_registry(&self) -> Option<Rc<dyn GameDataRegistryInterface>>;
    /// `new CommandParameterSet()` (the caller's `AddRef` is the Rc).
    fn new_command_parameter_set(&self) -> Rc<dyn CommandParameterSetInterface>;
    /// A fresh `VariantValue()` (type 0).
    fn new_variant(&self) -> Rc<dyn VariantInterface>;
}

use framework::cast::*;
pub use framework::x86::cvttsd2si;

/// Thin address of an `Rc` (what the original pushes as light userdata).
fn thin<T: ?Sized>(r: &Rc<T>) -> *mut c_void {
    Rc::as_ptr(r).cast::<()>() as *mut c_void
}

thread_local! {
    /// Every cSCLua alive (for [`Lua::of_state`]).
    static LIVE: RefCell<Vec<Weak<Lua>>> = const { RefCell::new(Vec::new()) };
}

/// The plain-data state of [`Lua`].
#[derive(Clone, Copy, Default)]
struct ScLuaState {
    /// Whether the Lua state is open.
    open: bool,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<ScLuaState>();
};

pub struct Lua {
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): `AsLua5` and the GDR
    /// notification target hand the object out from `&self` interface methods.
    me: Weak<Lua>,
    /// The Lua interpreter, together with its main thread.
    lua: RefCell<Lua5>,
    /// Plain-data state; never borrowed across a call out of this object.
    st: RefCell<ScLuaState>,
    /// Input parameters of `GDRCallExtention`.
    params_in: RefCell<Option<Rc<dyn CommandParameterSetInterface>>>,
    /// Output parameters of `GDRCallExtention`.
    params_out: RefCell<Option<Rc<dyn CommandParameterSetInterface>>>,
    /// A list of unsigned integers (nobody but the ctor/dtor uses it).
    list_a8: RefCell<Vec<u64>>,
    env: RefCell<Option<Rc<dyn LuaEnv>>>,
    /// Registries whose address was pushed as light userdata (resolved back by address).
    registries: RefCell<Vec<Rc<dyn GameDataRegistryInterface>>>,
    /// B0421 (community fix, sc4-lua-extensions): where [`LuaInterface::error`] logs the message the
    /// retail build drops. `None` = stderr (`eprintln!`).
    /// This state exists only in Avenue, not in the original.
    script_error_log: RefCell<Option<ScriptErrorLog>>,
}

/// B0421: sink for the script error messages of [`LuaInterface::error`].
pub type ScriptErrorLog = Rc<dyn Fn(&str)>;

impl Lua {
    /// Creates the Lua state with `open` cleared, both parameter-set slots empty, and an empty list.
    pub fn new() -> Rc<Lua> {
        let r = Rc::new_cyclic(|me| Lua {
            me: me.clone(),
            lua: RefCell::new(Lua5::new()),
            st: RefCell::new(ScLuaState::default()),
            params_in: RefCell::new(None),
            params_out: RefCell::new(None),
            list_a8: RefCell::new(Vec::new()),
            env: RefCell::new(None),
            registries: RefCell::new(Vec::new()),
            script_error_log: RefCell::new(None),
        });
        LIVE.with(|v| {
            let mut v = v.borrow_mut();
            v.retain(|w| w.strong_count() > 0);
            v.push(Rc::downgrade(&r));
        });
        r
    }

    /// `((Object**)L)[-1]->the interface lookup (cISCLua)` for any cSCLua: the live one whose
    /// main state is `l` (a coroutine state answers None, as Lua5Thread does not give
    /// cISCLua). Port plumbing for the `L[-1]` slot the script crate owns.
    pub fn of_state(l: *mut c_void) -> Option<Rc<Lua>> {
        if l.is_null() {
            return None;
        }
        LIVE.with(|v| {
            v.borrow()
                .iter()
                .filter_map(std::rc::Weak::upgrade)
                .find(|s| s.lua.try_borrow().is_ok_and(|b| b.state().cast::<c_void>() == l))
        })
    }

    /// B0421: send the messages of [`LuaInterface::error`] to `log` instead of stderr (`None` restores
    /// stderr). Logging only: the error is raised exactly as before.
    pub fn set_script_error_log(&self, log: Option<ScriptErrorLog>) {
        *self.script_error_log.borrow_mut() = log;
    }

    /// Logs the error message before it is raised with `lua_error`.
    /// That raise unwinds the frame with a longjmp, but every Rust value here is still dropped on return, because no destructor is skipped.
    fn report_script_error(&self, msg: &str) {
        let log = self.script_error_log.borrow().clone();
        match log {
            Some(f) => f(msg),
            None => eprintln!("av-lua: Lua script error: {msg}"),
        }
    }

    pub fn set_env(&self, env: Rc<dyn LuaEnv>) {
        *self.env.borrow_mut() = Some(env);
    }

    fn env(&self) -> Rc<dyn LuaEnv> {
        self.env.borrow().clone().expect("SCLua: no SCLuaEnv injected")
    }

    /// The Lua5 base.
    pub fn lua5(&self) -> std::cell::Ref<'_, Lua5> {
        self.lua.borrow()
    }

    /// Returns the main thread of the Lua state.
    pub fn main_thread(&self) -> Thread {
        self.lua.borrow().main_thread()
    }
    fn t(&self) -> Thread {
        self.main_thread()
    }

    /// Opens the bare Lua state without the registry bridge; used by tests and the COM director.
    pub fn open_lua5(&self, flags: i32) -> bool {
        self.lua.borrow_mut().open(flags)
    }

    pub fn is_open(&self) -> bool {
        self.st.borrow().open
    }
    pub fn params_in(&self) -> Option<Rc<dyn CommandParameterSetInterface>> {
        self.params_in.borrow().clone()
    }
    pub fn params_out(&self) -> Option<Rc<dyn CommandParameterSetInterface>> {
        self.params_out.borrow().clone()
    }

    fn remember_registry(&self, r: &Rc<dyn GameDataRegistryInterface>) {
        let mut v = self.registries.borrow_mut();
        if !v.iter().any(|x| thin(x) == thin(r)) {
            v.push(r.clone());
        }
    }
    fn registry_at(&self, p: *mut c_void) -> Option<Rc<dyn GameDataRegistryInterface>> {
        self.registries.borrow().iter().find(|x| thin(x) == p).cloned()
    }

    fn as_target(&self) -> Rc<dyn GameDataRegistryNotificationTarget> {
        self.me.upgrade().expect("SCLua alive")
    }

    /// Opens the Lua libraries, then applies the plugin sandbox unless `AVENUE_LUA_IO` is set.
    /// Deliberate difference (B0432): every state opened through [`Lua::Open`], the app's and the automata's alike, is sandboxed.
    fn open_sandboxed(&self, flags: i32) -> bool {
        let ok = self.lua.borrow_mut().open(flags);
        if ok && std::env::var_os("AVENUE_LUA_IO").is_none() {
            let main = self.main_thread();
            main.do_string(PLUGIN_LUA_SANDBOX);
            main.set_top(0);
        }
        ok
    }

    /// Opens the Lua state with the given flags.
    pub fn Open(&self, flags: i32) -> bool {
        if self.st.borrow().open {
            return true;
        }
        let ok = self.open_sandboxed(flags);
        self.st.borrow_mut().open = ok;
        let env = self.env();
        // f98 / fa0 = new CommandParameterSet (AddRef new, Release old).
        *self.params_in.borrow_mut() = Some(env.new_command_parameter_set());
        *self.params_out.borrow_mut() = Some(env.new_command_parameter_set());
        // The original dereferences the service pointer unchecked.
        let reg = env.game_data_registry().expect("cRZSysServPtr<cISC4GameDataRegistry>");
        self.remember_registry(&reg);
        reg.add_notification_target(Some(&self.as_target()));
        self.st.borrow().open
    }

    /// Closes the Lua state.
    pub fn Close(&self) -> bool {
        if !self.st.borrow().open {
            return true;
        }
        // The original dereferences the service pointer unchecked; its shutdown order closes the
        // Lua before the registry goes. Unlike the original, this differs only at teardown: an
        // `SCLua` dropped with the service faces (thread-local teardown, a test without Shutdown)
        // finds no registry, and skips the `remove_notification_target` call instead of panicking
        // inside a destructor.
        if let Some(reg) = self.env().game_data_registry() {
            reg.remove_notification_target(Some(&self.as_target()));
        }
        self.st.borrow_mut().open = false;
        self.lua.borrow_mut().close();
        let a = self.params_in.borrow_mut().take();
        drop(a);
        let b = self.params_out.borrow_mut().take();
        drop(b);
        true
    }

    /// Calls the global `getn` on the value at the index through a protected call.
    /// Returns 0 if the value is not a table, if there is no global `getn`, or on error.
    /// The result is truncated from double to int.
    pub fn GetN(&self, idx: i32) -> i32 {
        let t = self.t();
        if !t.is_table(idx) {
            return 0;
        }
        let top = t.get_top();
        t.push_value(idx);
        t.push_value(-1);
        t.get_global("getn");
        let n = if t.is_function(-1) {
            t.replace(-3);
            if t.call_protected(1, 1, 0, true) == 0 { cvttsd2si(t.to_number(-1)) } else { 0 }
        } else {
            0
        };
        t.set_top(top);
        n
    }

    /// Returns the entry id (`t._e`) of the table at the index, if it is a valid entry of the registry.
    pub fn ToDataRegistryEntryID(&self, reg: Option<&Rc<dyn GameDataRegistryInterface>>, idx: i32) -> u64 {
        if !self.is_table(idx) {
            return 0;
        }
        let t = self.t();
        let top = t.get_top();
        // Known quirk kept: a negative index is resolved as `top + idx`, not with the standard Lua rule, which adds one more.
        let abs = ((idx >> 31) & top).wrapping_add(idx);
        t.push_string("_e");
        t.raw_get(abs);
        let e = t.to_user_data(-1) as u64;
        let r = if e == 0 {
            0
        } else {
            let reg = reg.expect("cSCLua::ToDataRegistryEntryID: null registry (crash in the original)");
            if reg.is_valid_entry(e) { e } else { 0 }
        };
        t.set_top(top);
        r
    }

    /// Converts the Lua value at the index into a registry node.
    pub fn ToDataRegistryNode(
        &self,
        reg: Option<&Rc<dyn GameDataRegistryInterface>>,
        idx: i32,
    ) -> Option<Rc<dyn Object>> {
        let e = self.ToDataRegistryEntryID(reg, idx);
        let reg = reg?;
        if !reg.is_valid_entry(e) || !reg.is_node_entry(e) {
            return None;
        }
        reg.get_node(e)
    }

    /// Converts the Lua value at the index into a registry value pointer.
    pub fn ToDataRegistryValue(&self, reg: Option<&Rc<dyn GameDataRegistryInterface>>, idx: i32) -> *mut c_void {
        let e = self.ToDataRegistryEntryID(reg, idx);
        let Some(reg) = reg else { return std::ptr::null_mut() };
        if !reg.is_valid_entry(e) {
            return std::ptr::null_mut();
        }
        reg.get_value(e)
    }

    /// Handles a game-data registry notification for the given entry.
    pub fn OnGameDataRegistryNotification(&self, reg: Option<&Rc<dyn GameDataRegistryInterface>>, ty: u32, entry: u64) {
        let t = self.t();
        let top = t.get_top();
        let reg = || reg.expect("cSCLua::OnGameDataRegistryNotification: null registry");
        let unregister_all = |reg: &Rc<dyn GameDataRegistryInterface>| {
            t.push_string("sc4game");
            t.push_nil();
            t.raw_set(LUA_GLOBALSINDEX);
            let ctx = VisitCtx {
                lua: std::ptr::from_ref::<Lua>(self),
                reg: std::ptr::from_ref::<Rc<dyn GameDataRegistryInterface>>(reg),
            };
            let root = reg.get_root_node_entry();
            reg.visit_breadth_first(root, GDRUnregisterNodeVisitor, &raw const ctx as *mut c_void);
            self.lua.borrow().set_gc_threshold(0);
        };
        match ty {
            3 => {
                let reg = reg();
                self.remember_registry(reg);
                if reg.get_root_node_entry() == entry {
                    t.push_new_table();
                    t.push_string("sc4game");
                    t.push_value(-2);
                    t.raw_set(LUA_GLOBALSINDEX);
                    t.push_light_user_data(entry as *mut c_void);
                    t.push_value(-2);
                    t.raw_set(LUA_REGISTRYINDEX);
                } else {
                    let parent = reg.get_parent_node_entry(entry);
                    t.push_light_user_data(parent as *mut c_void);
                    t.raw_get(LUA_REGISTRYINDEX);
                    if t.type_of(-1) == LUA_TTABLE {
                        self.push_entry_key(&t, &**reg, entry);
                        if reg.is_node_entry(entry) {
                            t.push_new_table();
                            t.push_string("_e");
                            t.push_light_user_data(entry as *mut c_void);
                            t.raw_set(-3);
                            t.push_light_user_data(entry as *mut c_void);
                            t.push_value(-2);
                            t.raw_set(LUA_REGISTRYINDEX);
                        } else {
                            let f: LuaCFunction =
                                if reg.check_entry_flags(entry, 1) { GDRCallExtention } else { GDRExchangeExtention };
                            t.push_light_user_data(thin(reg));
                            t.push_light_user_data(entry as *mut c_void);
                            t.push_light_user_data(std::ptr::from_ref::<Lua>(self) as *mut c_void);
                            LuaInterface::push_c_closure(self, f, 3);
                        }
                        t.raw_set(-3);
                    }
                }
            }
            2 => {
                let reg = reg();
                if reg.get_root_node_entry() == entry {
                    // `case 2` falls through into `case 1` when the entry is the root.
                    unregister_all(reg);
                } else {
                    let parent = reg.get_parent_node_entry(entry);
                    t.push_light_user_data(parent as *mut c_void);
                    t.raw_get(LUA_REGISTRYINDEX);
                    if t.type_of(-1) == LUA_TTABLE {
                        self.push_entry_key(&t, &**reg, entry);
                        t.push_nil();
                        t.raw_set(-3);
                        if reg.is_node_entry(entry) {
                            let ctx = VisitCtx {
                                lua: std::ptr::from_ref::<Lua>(self),
                                reg: std::ptr::from_ref::<Rc<dyn GameDataRegistryInterface>>(reg),
                            };
                            reg.visit_breadth_first(entry, GDRUnregisterNodeVisitor, &raw const ctx as *mut c_void);
                        }
                    }
                }
            }
            1 => unregister_all(reg()),
            _ => {}
        }
        t.set_top(top);
    }

    /// The key of an entry in its parent table: its name, or the handle if the name is empty.
    fn push_entry_key(&self, t: &Thread, reg: &dyn GameDataRegistryInterface, entry: u64) {
        let name = reg.get_entry_name(entry);
        match name.as_ref().map(framework::EngineString::to_char) {
            Some(s) if !s.is_empty() && s.as_bytes()[0] != 0 => t.push_string(s),
            _ => t.push_light_user_data(entry as *mut c_void),
        }
    }
}

impl Drop for Lua {
    /// Clears the list, releases the second parameter set and then the first, then tears down the Lua state.
    fn drop(&mut self) {
        self.list_a8.get_mut().clear();
        drop(self.params_out.get_mut().take());
        drop(self.params_in.get_mut().take());
    }
}

/// The opaque client pointer passed to `GDRUnregisterNodeVisitor`: a stack record pairing a field of this object with the registry.
struct VisitCtx {
    lua: *const Lua,
    reg: *const Rc<dyn GameDataRegistryInterface>,
}

/// Visitor that unregisters entries: for node entries it sets the registry slot to nil.
/// Always continues the traversal.
pub fn GDRUnregisterNodeVisitor(entry: u64, ctx: *mut c_void) -> bool {
    // SAFETY: `ctx` is the `VisitCtx` the caller passed to `visit_breadth_first`
    // (`ToDataRegistryValue`), alive for the whole visit together with the two objects it points to.
    let ctx = unsafe { &*(ctx as *const VisitCtx) };
    // SAFETY: as above (`self` and the registry borrowed by the caller of the visit).
    let lua = unsafe { &*ctx.lua };
    // SAFETY: as above, the registry the visit walks.
    let reg = unsafe { &*ctx.reg };
    let t = lua.main_thread();
    if !reg.is_node_entry(entry) {
        return true;
    }
    t.push_light_user_data(entry as *mut c_void);
    t.push_nil();
    t.raw_set(LUA_REGISTRYINDEX);
    true
}

/// The thread object stored at `L[-1]`, as used by `GDRCallExtention` and `GDRExchangeExtention`.
/// It is read without a null check, so the slot must be present.
fn thread_of_state(l: LuaState) -> Thread {
    Thread::of(l).expect("L[-1]: cGZLua5Thread")
}

/// The three upvalues of an extension closure: registry, entry, cSCLua.
fn upvalues(thread: &Thread) -> (Rc<dyn GameDataRegistryInterface>, u64, &'static Lua) {
    let r = thread.to_user_data(thread.up_value_index(1));
    let e = thread.to_user_data(thread.up_value_index(2)) as u64;
    let s = thread.to_user_data(thread.up_value_index(3)) as *const Lua;
    // SAFETY: upvalue 3 is the light userdata `ToDataRegistryValue` stored: the address of this
    // cSCLua, which keeps its extension closures alive only while it lives (the original
    // dereferences it unchecked).
    let s: &'static Lua = unsafe { &*s };
    let reg = s.registry_at(r).expect("extension upvalue 1: registry");
    (reg, e, s)
}

/// Lua argument `idx` as a VariantValue (the `switch (Type(i))` of both extensions).
fn arg_to_variant(lua: &Thread, reg: &dyn GameDataRegistryInterface, idx: i32, var: &dyn VariantInterface) {
    match lua.type_of(idx) {
        LUA_TNIL => {
            var.set_val_unknown(None);
        }
        LUA_TNUMBER => var.set_val_float64(lua.to_number(idx)),
        LUA_TBOOLEAN => {
            var.set_val_bool(lua.to_boolean(idx));
        }
        LUA_TSTRING => {
            // EngineString(char const*): the bytes up to the first NUL, read as the scripts' Windows-1252 text.
            let b = lua.to_bytes(idx).unwrap_or_default();
            let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
            var.set_val_string(&EngineString::from_str(&decode_windows_1252(&b[..n])));
        }
        LUA_TTABLE => {
            lua.push_string("_e");
            lua.raw_get(idx);
            let e = lua.to_user_data(-1) as u64;
            let node = if e != 0 && reg.is_valid_entry(e) && reg.is_node_entry(e) { reg.get_node(e) } else { None };
            var.set_val_unknown(node.as_ref());
            lua.pop(1);
        }
        _ => var.set_val_float64(0.0),
    }
}

/// Pushes a VariantValue on `L` (the `switch (GetType())` of both extensions).
fn push_variant(thread: &Thread, l: LuaState, reg: &dyn GameDataRegistryInterface, sc: &Lua, p: &dyn VariantInterface) {
    match p.get_type() {
        2..=14 | 17 => thread.push_number(p.get_val_float64_2()),
        16 => {
            let e = reg.get_entry_id(p.get_val_unknown_2().as_ref());
            if e == 0 {
                thread.push_nil();
            } else {
                let st = sc.main_thread();
                st.push_light_user_data(e as *mut c_void);
                st.raw_get(LUA_REGISTRYINDEX);
                st.state().expect("main state").xmove(l, 1);
            }
        }
        1 => thread.push_boolean(p.get_val_bool_2()),
        _ => {
            let mut s = EngineString::new();
            p.get_val_string(&mut s);
            thread.push_lstring(&encode_windows_1252(s.to_char()));
        }
    }
}

/// The characters Windows-1252 puts at the bytes 0x80 to 0x9f. The five bytes it leaves undefined (0x81, 0x8d,
/// 0x8f, 0x90, 0x9d) read as the C1 control of the same number, so every byte has a character and back.
const WINDOWS_1252_HIGH: [char; 32] = [
    '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{2c6}', '\u{2030}',
    '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}', '\u{8f}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}',
    '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}', '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}',
    '\u{17e}', '\u{178}',
];

/// A script string as text: the game's scripts are Windows-1252, one byte per character.
fn decode_windows_1252(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9f => WINDOWS_1252_HIGH[usize::from(b - 0x80)],
            _ => char::from(b),
        })
        .collect()
}

/// Text back as a script string: each character as its Windows-1252 byte, and `?` for one the code page does not
/// have (as Windows converts to an ANSI code page by default).
fn encode_windows_1252(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| match u8::try_from(u32::from(c)) {
            Ok(b) if !(0x80..=0x9f).contains(&b) || WINDOWS_1252_HIGH[usize::from(b - 0x80)] == c => b,
            _ => WINDOWS_1252_HIGH
                .iter()
                .position(|&h| h == c)
                .and_then(|i| u8::try_from(i).ok())
                .map_or(b'?', |i| 0x80 + i),
        })
        .collect()
}

// Call entry point for scripts. Arguments are passed through the first parameter set and results are read from the second, in id order.
// The skipped parameter id is not returned, and reading stops at -1.
script::lua_cfunction!(pub fn GDRCallExtention(l) {
    let v2 = thread_of_state(l);
    let (reg, entry, sc) = upvalues(&v2);
    if !reg.is_valid_entry(entry) {
        return 0;
    }
    let pin = sc.params_in().expect("f98");
    let pout = sc.params_out().expect("fa0");
    pin.set_parameter_count(0);
    pout.set_parameter_count(0);
    let n = v2.get_top();
    let env = sc.env();
    for i in 0..n {
        let var = env.new_variant();
        arg_to_variant(&v2, &*reg, i + 1, &*var);
        pin.set_parameter(i.cast_unsigned(), &*var);
    }
    reg.do_value_call(entry, Some(&pin), Some(&pout));
    let mut count = 0;
    let mut id = pout.get_first_parameter_id();
    loop {
        if id != GDR_SKIPPED_PARAMETER_ID {
            if id == u32::MAX {
                break;
            }
            match pout.get_parameter(id) {
                None => v2.push_nil(),
                Some(p) => push_variant(&v2, l, &*reg, sc, &*p),
            }
            count += 1;
        }
        id = pout.get_next_parameter_id(id);
    }
    count
});

// Value entry point: with an argument it sets the value, without one it pushes the current value.
// Always returns 1 result.
script::lua_cfunction!(pub fn GDRExchangeExtention(l) {
    let v2 = thread_of_state(l);
    let (reg, entry, sc) = upvalues(&v2);
    if !reg.is_valid_entry(entry) {
        return 1;
    }
    let n = v2.get_top();
    let var = sc.env().new_variant();
    if n > 0 {
        arg_to_variant(&v2, &*reg, 1, &*var);
    }
    reg.do_value_exchange(entry, &*var, n > 0);
    if n <= 0 {
        push_variant(&v2, l, &*reg, sc, &*var);
    }
    1
});

/// This IID of [`Lua`] exists only in Avenue, not in the binary. Unlike the original game,
/// COM's class object hands the interpreter to the Lua script server through this concrete face.
pub const IID_PORT_SCLUA: u32 = 0xffff_0d82;
impl framework::object::InterfaceId for Lua {
    const IID: u32 = IID_PORT_SCLUA;
}
framework::role_slot!(Lua);

impl Object for Lua {
    // Interfaces this object answers to: `ISCLua`, `Lua5Interface`, `Lua5Thread` and the base unknown interface (id 1).
    // The thread view has no trait in av_iface, so it is the object itself; use [`SCLua::main_thread`] to get the thread.
    framework::interfaces! { Lua {
        dyn LuaInterface,
        dyn Lua5Interface,
        id IID_IGZLUA5_THREAD => |o| framework::answer!(dyn Object, o.clone()),
        dyn Object,
        struct Lua,
    } }
}

impl Lua5Interface for Lua {}

impl GameDataRegistryNotificationTarget for Lua {
    /// Handles game-data registry notifications; the public method forwards here.
    fn on_game_data_registry_notification(
        &self,
        registry: Option<&Rc<dyn GameDataRegistryInterface>>,
        notification_type: GameDataRegistry_eNotficationType,
        entry_value: u64,
    ) {
        self.OnGameDataRegistryNotification(registry, notification_type.0, entry_value);
    }
}

impl LuaInterface for Lua {
    /// Opens the Lua state; the `ISCLua` entry point forwards here.
    fn open(&self, flags: i32) -> bool {
        self.Open(flags)
    }
    /// Closes the Lua state.
    fn close(&self) -> bool {
        self.Close()
    }
    /// Returns this object as an `Lua5Interface` interface.
    fn as_igz_lua5(&self) -> Option<Rc<dyn Lua5Interface>> {
        self.me.upgrade().map(|m| m as Rc<dyn Lua5Interface>)
    }
    /// Returns the current stack top.
    fn get_top(&self) -> i32 {
        self.t().get_top()
    }
    /// Sets the stack top to the given index, growing or trimming the stack.
    fn set_top(&self, new_top: i32) {
        self.t().set_top(new_top);
    }
    /// Pushes a copy of the value at the index onto the stack.
    fn push_value(&self, index: i32) {
        self.t().push_value(index);
    }
    /// Removes the value at the index, shifting elements down.
    fn remove(&self, index: i32) {
        self.t().remove(index);
    }
    /// Moves the top value to the index, shifting elements up.
    fn insert(&self, index: i32) {
        self.t().insert(index);
    }
    /// Pops the given number of values off the stack.
    fn pop(&self, count: i32) {
        self.t().pop(count);
    }
    /// Returns the Lua type tag of the value at the index.
    fn type_(&self, index: i32) -> i32 {
        self.t().type_of(index)
    }
    /// Returns the name of a type tag, via `lua_typename`.
    fn type_name(&self, tag: i32) -> Option<String> {
        Some(self.t().type_name(tag).to_string())
    }
    /// Returns whether the value at the index is a number.
    fn is_number(&self, index: i32) -> bool {
        self.t().is_number(index)
    }
    fn is_string(&self, index: i32) -> bool {
        self.t().is_string(index)
    }
    fn is_c_function(&self, index: i32) -> bool {
        self.t().is_cfunction(index)
    }
    fn tag(&self, index: i32) -> i32 {
        self.t().tag(index)
    }
    fn is_boolean(&self, index: i32) -> bool {
        self.t().is_boolean(index)
    }
    fn equal(&self, index1: i32, index2: i32) -> bool {
        self.t().equal(index1, index2)
    }
    fn less_than(&self, index1: i32, index2: i32) -> bool {
        self.t().less_than(index1, index2)
    }
    fn to_uint32(&self, index: i32) -> u32 {
        self.t().to_uint32(index)
    }
    fn to_sint32(&self, index: i32) -> i32 {
        self.t().to_sint32(index)
    }
    fn to_number(&self, index: i32) -> f64 {
        self.t().to_number(index)
    }
    fn to_string(&self, index: i32) -> Option<String> {
        self.t().to_string(index)
    }
    fn strlen(&self, index: i32) -> usize {
        self.t().strlen(index)
    }
    fn to_c_function(&self, index: i32) -> Option<LuaCFunction> {
        self.t().to_cfunction(index)
    }
    fn to_user_data(&self, index: i32) -> *mut c_void {
        self.t().to_user_data(index)
    }
    /// Reads the 32-bit tag stored at the value's user-data pointer.
    fn to_user_tag(&self, index: i32) -> u32 {
        (self.t().to_user_tag(index) as usize).trunc::<u32>()
    }
    fn to_boolean(&self, index: i32) -> bool {
        self.t().to_boolean(index)
    }
    fn push_nil(&self) {
        self.t().push_nil();
    }
    fn push_number(&self, number: f64) {
        self.t().push_number(number);
    }
    /// A length past the end of `a0` is clamped to the buffer's length rather than read past it.
    fn push_l_string(&self, string: &str, length: i32) {
        let b = string.as_bytes();
        self.t().push_lstring(&b[..(length.max(0).wrap::<usize>()).min(b.len())]);
    }
    fn push_string(&self, string: &str) {
        self.t().push_string(string);
    }
    fn push_c_closure(&self, function: LuaCFunction, upvalue_count: i32) {
        self.t().push_cclosure(function, upvalue_count);
    }
    fn push_user_tag(&self, subject: *mut c_void, tag: i32) -> i32 {
        self.t().push_user_tag(subject, tag)
    }
    fn push_boolean(&self, value: bool) {
        self.t().push_boolean(value);
    }
    fn get_global(&self, name: &str) {
        self.t().get_global(name);
    }
    fn get_table(&self, index: i32) {
        self.t().get_table(index);
    }
    fn raw_get(&self, index: i32) {
        self.t().raw_get(index);
    }
    fn raw_get_i(&self, index: i32, n: i32) {
        self.t().raw_get_i(index, n);
    }
    /// Pushes the global table onto the stack.
    fn get_globals(&self) {
        self.t().get_global_table();
    }
    fn get_tag_method(&self, tag: i32, name: &str) {
        self.t().get_tag_method(tag, name);
    }
    fn get_ref(&self, reference: i32) {
        self.t().get_ref(reference);
    }
    /// Pushes a new empty table onto the stack.
    fn new_table(&self) {
        self.t().push_new_table();
    }
    fn set_global(&self, name: &str) {
        self.t().set_global(name);
    }
    fn set_table(&self, table: i32) {
        self.t().set_table(table);
    }
    fn raw_set(&self, index: i32) {
        self.t().raw_set(index);
    }
    fn raw_set_i(&self, index: i32, n: i32) {
        self.t().raw_set_i(index, n);
    }
    fn set_tag_method(&self, tag: i32, method_name: &str) {
        self.t().set_tag_method(tag, method_name);
    }
    /// The argument is ignored; the reference is created by the thread's `Ref()`.
    fn ref_(&self, _a0: i32) -> i32 {
        self.t().r#ref()
    }
    /// Protected call: forwards to the thread's protected call with `0` and `true` fixed as its third and fourth arguments.
    fn call_protected(&self, num_args: i32, num_results: i32) -> i32 {
        self.t().call_protected(num_args, num_results, 0, true)
    }
    /// Calls the thread's `Call` directly.
    fn raw_call(&self, num_args: i32, num_results: i32) {
        self.t().call(num_args, num_results);
    }
    fn do_file(&self, path: &str) -> i32 {
        self.t().do_file(path)
    }
    fn do_string(&self, code: &str) -> i32 {
        self.t().do_string(code)
    }
    /// Runs a buffer as a Lua chunk. The length is clamped the same way as when pushing a Lua string.
    fn do_buffer(&self, buffer: &[u8], name: &str) -> i32 {
        self.t().do_buffer(buffer, name)
    }
    /// Returns the garbage-collector count.
    fn get_gc_count(&self) -> i32 {
        self.lua.borrow().gc_count()
    }
    /// Returns the garbage-collector threshold.
    fn get_gc_threshold(&self) -> i32 {
        self.lua.borrow().gc_threshold()
    }
    /// Sets the garbage-collector threshold.
    fn set_gc_threshold(&self, threshold: i32) {
        self.lua.borrow().set_gc_threshold(threshold);
    }
    /// Creates a new tag.
    fn new_tag(&self) -> i32 {
        self.t().new_tag()
    }
    /// Copies tag methods between tags.
    fn copy_tag_methods(&self, from_tag: i32, to_tag: i32) -> i32 {
        self.t().copy_tag_methods(from_tag, to_tag)
    }
    /// Sets the tag.
    fn set_tag(&self, tag: i32) -> i32 {
        self.t().set_tag(tag)
    }
    /// Releases a reference.
    fn unref(&self, reference: i32) {
        self.t().unref(reference);
    }
    /// Advances a table traversal to the next key and value.
    fn next(&self, index: i32) -> bool {
        self.t().next(index) != 0
    }
    /// Gets a number from the stack.
    fn get_n(&self, index: i32) -> i32 {
        self.GetN(index)
    }
    /// Raises the value at the top of the stack as a Lua error.
    /// The message text is logged first (to stderr by default, see [`Lua::set_script_error_log`]). The game's unmodified build dropped it silently, so broken advisor and mission scripts failed with no log. The raised value, the stack, and the status returned to the caller's protected call are unchanged.
    fn error(&self, message: &str) -> i32 {
        self.report_script_error(message);
        self.t().error(message)
    }
    /// Concatenates values on the stack.
    fn concat(&self, count: i32) {
        self.t().concat(count);
    }
    /// Creates a new userdata value on the stack and returns a pointer to its memory.
    fn new_user_data(&self, size: i32) -> *mut c_void {
        self.t().push_new_user_data(size)
    }
    /// Registers a C function under the given name.
    fn register(&self, c_function: LuaCFunction, name: &str) {
        self.t().register(c_function, name);
    }
    /// Pushes a userdata pointer onto the stack, tagged with the given tag.
    fn push_user_data(&self, out_pointer: *mut c_void, tag: i32) -> i32 {
        self.t().push_user_tag(out_pointer, tag)
    }
    /// Clones a tag.
    fn clone_tag(&self, tag: i32) -> i32 {
        self.t().clone_tag(tag)
    }
    /// Returns whether the stack value at the index is a function.
    fn is_function(&self, index: i32) -> bool {
        self.t().is_function(index)
    }
    /// Returns whether the stack value at the index is a table.
    fn is_table(&self, index: i32) -> bool {
        self.t().is_table(index)
    }
    /// Returns whether the stack value at the index is userdata.
    fn is_user_data(&self, index: i32) -> bool {
        self.t().is_user_data(index)
    }
    /// Returns whether the stack value at the index is nil.
    fn is_nil(&self, index: i32) -> bool {
        self.t().is_nil(index)
    }
    /// Converts the stack value at the index to a data registry entry ID.
    fn to_data_registry_entry_id(
        &self,
        game_data_registry: Option<&Rc<dyn GameDataRegistryInterface>>,
        index: i32,
    ) -> u64 {
        self.ToDataRegistryEntryID(game_data_registry, index)
    }
    /// Converts the stack value at the index to a data registry node.
    fn to_data_registry_node(
        &self,
        game_data_registry: Option<&Rc<dyn GameDataRegistryInterface>>,
        index: i32,
    ) -> Option<Rc<dyn Object>> {
        self.ToDataRegistryNode(game_data_registry, index)
    }
    /// Converts the stack value at the index to a data registry value.
    fn to_data_registry_value(
        &self,
        game_data_registry: Option<&Rc<dyn GameDataRegistryInterface>>,
        index: i32,
    ) -> u64 {
        self.ToDataRegistryValue(game_data_registry, index) as u64
    }
}

#[cfg(test)]
mod tests;

impl script::lua::script_server::LuaObject for Lua {
    fn lua5(&self) -> std::cell::Ref<'_, Lua5> {
        Lua::lua5(self)
    }
    /// Opens the Lua state with the given flags.
    fn open(&self, flags: i32) -> bool {
        self.Open(flags)
    }
    /// Closes the Lua state.
    fn close(&self) -> bool {
        self.Close()
    }
}

#[cfg(test)]
#[path = "lua/tests_extensions.rs"]
mod tests_extensions;

#[cfg(test)]
#[path = "lua/tests_script_error_log.rs"]
mod tests_script_error_log;

#[cfg(test)]
mod tests_close_gc {
    //! Shuts down the Lua state. All threads are destroyed first, the main one included, and each thread's top-of-stack slot is cleared to null before the state is closed with `lua_close`.
    //! So the "gc" tag methods that run during close see a null top-of-stack slot. The advisor's gc tag method checks for this and releases nothing.
    use super::*;

    struct Env;
    impl LuaEnv for Env {
        fn game_data_registry(&self) -> Option<Rc<dyn GameDataRegistryInterface>> {
            None
        }
        fn new_command_parameter_set(&self) -> Rc<dyn CommandParameterSetInterface> {
            unreachable!("Close does not create parameter sets")
        }
        fn new_variant(&self) -> Rc<dyn VariantInterface> {
            unreachable!("Close does not create variants")
        }
    }

    thread_local! {
        /// Whether `of_state(L)` (the port's `L[-1]` QI) resolved, once per gc call.
        static SEEN: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
    }

    /// A "gc" tag method of the same shape as the advisor system's: it queries the interface on `L[-1]` first.
    unsafe extern "C" fn gc(l: *mut lua_State) -> c_int {
        let sc = Lua::of_state(l.cast::<c_void>());
        SEEN.with(|v| v.borrow_mut().push(sc.is_some()));
        0
    }

    /// Behaviour: `Close` runs the gc tag method of every tagged userdata once, with no cSCLua behind
    /// `L` (the original's null `L[-1]`), so the advisor gc releases nothing on close.
    /// Why: an audit read the unresolved `of_state` as a port leak; the original does the same
    /// (`Shutdown` before `lua_close`, see the module doc), so the subjects and strings Lua still
    /// holds at close are not released there either. Pinned so a "fix" does not diverge silently.
    #[test]
    fn close_runs_gc_without_the_sclua_as_the_original() {
        let sc = Lua::new();
        sc.set_env(Rc::new(Env));
        assert!(sc.open_lua5(0));
        sc.st.borrow_mut().open = true;
        let tag = LuaInterface::new_tag(&*sc);
        LuaInterface::push_c_closure(&*sc, gc, 0);
        LuaInterface::set_tag_method(&*sc, tag, "gc");
        LuaInterface::push_user_data(&*sc, 0x1234 as *mut c_void, tag);
        LuaInterface::set_global(&*sc, "kept");
        SEEN.with(|v| v.borrow_mut().clear());
        assert!(sc.Close());
        assert_eq!(SEEN.with(|v| v.borrow().clone()), [false]);
        assert!(sc.lua5().state().is_null(), "the main state is gone after Close");
    }
}
