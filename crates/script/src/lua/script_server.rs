//! LuaScriptServer (Tools/LuaScriptServer): runs Lua scripts as
//! registry threads, resumed once per tick, with the `arg` table and the
//! line-hook auto-yield, plus the breakpoint list each script keeps (slots 11-18) that the
//! debugger windows (av_win's `lua_script` module) edit through [`LuaScriptServerInterface`].

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::rc::Rc;

use super::command_generator::{CommandGenerator, CommandServer};
use super::core::{Lua5, OPEN_COMPAT_LUA4, OPEN_DEBUG, OPEN_IO, OPEN_MATH, OPEN_STRING, OPEN_TABLE, Thread, slot};
use super::state::*;
use crate::ids;
use crate::thread_state::THREAD_STATE;
use crate::{lua_cfunction, lua_hook};

/// LuaScriptServer opens Lua with `126` (io+string+math+debug+table+compat4).
pub const SCRIPT_SERVER_OPEN_FLAGS: i32 =
    OPEN_IO | OPEN_STRING | OPEN_MATH | OPEN_DEBUG | OPEN_TABLE | OPEN_COMPAT_LUA4;

/// Plugin sandbox for a Lua state the script server opens itself. It clears `io`, `os`, `debug`, `loadfile`, `dofile` and
/// `require`, and wraps `loadstring` (Lua 5.0 has no `load`) so it refuses precompiled binary chunks.
/// Lua 5.0 source: no `#`, `%` or hex literals.
pub const PLUGIN_LUA_SANDBOX: &str = "io = nil; os = nil; debug = nil; loadfile = nil; dofile = nil; require = nil
local ls = loadstring
if ls then
  loadstring = function(s, n)
    if type(s) == 'string' and string.byte(s, 1) == 27 then return nil, 'binary chunks are not allowed' end
    return ls(s, n)
  end
end";

/// Applies [`PLUGIN_LUA_SANDBOX`] to a freshly opened state unless `AVENUE_LUA_IO` is set.
fn apply_plugin_sandbox(lua: &Lua5) {
    if std::env::var_os("AVENUE_LUA_IO").is_some() {
        return;
    }
    let main = lua.main_thread();
    main.do_string(PLUGIN_LUA_SANDBOX);
    main.set_top(0);
}

/// A message posted through MessageServer2Interface by `PostScriptChangeMessage`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScriptMessage {
    pub msg_type: u32,
    pub script_id: i32,
    pub value: i32,
}

pub struct LuaThreadData {
    thread_id: i32,
    /// `f8`: the chunk text (a byte string, like the original EngineString).
    pub source: Vec<u8>,
    /// `f30`: the name (`arg[0]`, chunk name).
    pub name: String,
    /// `f58`: the argument line.
    pub args: String,
    /// pause counter (`f80`); `ResumeScript` decrements it unconditionally,
    /// so it can go below zero (and a negative counter still runs).
    pub paused: i32,
    /// `f84`: incremented by `ResumeScript` each time the counter reaches 0
    /// (reported by `GetScriptInfo`).
    pub resume_count: i32,
    /// `f88`
    pub active: bool,
    /// `f89`: the line hook only yields when set
    pub auto_yield: std::cell::Cell<bool>,
    /// `f8c`
    pub last_line: std::cell::Cell<i32>,
    /// Breakpoints for this script, kept in insertion order (new entries are pushed to the back).
    pub breakpoints: Vec<BreakpointEntry>,
}

/// Each entry holds the thread ID, the script name, the line, an enabled flag and a condition string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreakpointEntry {
    pub thread_id: i32,
    pub script_name: String,
    pub line: i32,
    pub enabled: bool,
    pub condition: String,
}

/// Sent when a script's breakpoints change; the script ID goes in the message's first data slot.
pub const MSG_LUA_BREAKPOINT_CHANGED: u32 = 0x8bd1_3ee2;

/// The script info reports the thread (by ID, see [`LuaScriptServerInterface::with_thread`]) and the script's stored fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptInfo {
    pub thread_id: i32,
    pub source: Vec<u8>,
    pub name: String,
    pub paused: i32,
    pub resume_count: i32,
    pub active: bool,
}

/// Compares names: equal length and same bytes, ignoring ASCII case.
fn name_eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Init obtains the Lua interpreter component from the component registry and keeps it, calling its Open and Close. The server keeps the underlying Lua5 that drives the threads.
pub trait LuaObject: framework::Object {
    fn lua5(&self) -> std::cell::Ref<'_, Lua5>;
    fn open(&self, flags: i32) -> bool;
    fn close(&self) -> bool;
}

/// The server's interpreter: the COM object, or (with no factory, the tests
/// of this crate) a bare [`Lua5`] the server owns.
enum LuaHandle {
    Own(Lua5),
    Com(Rc<dyn LuaObject>),
}

/// A borrowed [`Lua5`] of either [`LuaHandle`].
pub enum LuaGuard<'a> {
    Own(&'a Lua5),
    Com(std::cell::Ref<'a, Lua5>),
}

impl std::ops::Deref for LuaGuard<'_> {
    type Target = Lua5;
    fn deref(&self) -> &Lua5 {
        match self {
            LuaGuard::Own(l) => l,
            LuaGuard::Com(r) => r,
        }
    }
}

fn guard_of(h: &LuaHandle) -> LuaGuard<'_> {
    match h {
        LuaHandle::Own(l) => LuaGuard::Own(l),
        LuaHandle::Com(o) => LuaGuard::Com(o.lua5()),
    }
}

fn guard(h: Option<&LuaHandle>) -> Option<LuaGuard<'_>> {
    match h? {
        LuaHandle::Own(l) => Some(LuaGuard::Own(l)),
        LuaHandle::Com(o) => Some(LuaGuard::Com(o.lua5())),
    }
}

/// `COM()->GetClassObject(0x4b2811aa, 0x6b2811a6, &lua)` (Init).
pub type LuaFactory = Box<dyn Fn() -> Option<Rc<dyn LuaObject>>>;

/// Init registers the server's tick callback with the framework (true); Shutdown removes it (false).
pub type FrameworkTick = Box<dyn Fn(bool)>;

/// `GetCurrentRunningScriptID()` for a caller inside the running script, while the server is
/// borrowed by `OnTick`: the id of the script being resumed, or -1 (none).
pub fn running_script_id() -> i32 {
    THREAD_STATE.with(|tls| tls.running.get().0)
}

/// SetScriptAutoYieldEnabled(id, on) for a caller inside the running script (see [`RUNNING`]):
/// sets the flag when `id` is the script being resumed, as the original's map lookup would;
/// false otherwise (another script cannot be reached while the server is borrowed).
pub fn set_running_script_auto_yield(id: i32, on: bool) -> bool {
    let (sid, d) = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.running));
    if d.is_null() || sid == -1 || sid != id {
        return false;
    }
    // The LuaThreadData stays in `scripts` (boxed) until tick_script returns; the line hook
    // writes the same object through the thread's user context.
    // SAFETY: `d` was set by `tick_script` from the boxed entry and is cleared (restored to the
    // previous value) before that call returns, so the entry is alive here.
    unsafe { &*d }.auto_yield.set(on);
    true
}

/// LuaScriptServer.
pub struct LuaScriptServer {
    inited: bool,
    tick_guard: i32,
    counter: i32,
    generator: Option<Rc<CommandGenerator>>,
    lua: Option<LuaHandle>,
    /// Where Init gets the interpreter (see [`LuaFactory`]).
    lua_factory: Option<LuaFactory>,
    /// The framework's tick list (see [`FrameworkTick`]); none in this crate's tests.
    framework_tick: Option<FrameworkTick>,
    scripts: BTreeMap<i32, Box<LuaThreadData>>,
    current: Option<i32>,
    last_created: i32,
    /// Messages that would go to the message server, in order.
    pub messages: Vec<ScriptMessage>,
}

impl Default for LuaScriptServer {
    fn default() -> Self {
        Self::new()
    }
}

impl LuaScriptServer {
    pub fn new() -> Self {
        Self {
            inited: false,
            tick_guard: 0,
            counter: 0,
            generator: None,
            lua: None,
            lua_factory: None,
            framework_tick: None,
            scripts: BTreeMap::new(),
            current: None,
            last_created: -1,
            messages: Vec::new(),
        }
    }

    pub fn lua(&self) -> Option<LuaGuard<'_>> {
        guard(self.lua.as_ref())
    }
    /// The component-system Lua object, or None when the server holds a bare [`Lua5`].
    pub fn lua_object(&self) -> Option<Rc<dyn LuaObject>> {
        match self.lua.as_ref()? {
            LuaHandle::Com(o) => Some(o.clone()),
            LuaHandle::Own(_) => None,
        }
    }
    /// The COM lookup Init does for its interpreter.
    pub fn set_lua_factory(&mut self, f: Option<LuaFactory>) {
        self.lua_factory = f;
    }
    /// How Init / Shutdown reach `GetFramework()`'s `AddToTick` / `RemoveFromTick`.
    pub fn set_framework_tick(&mut self, f: Option<FrameworkTick>) {
        self.framework_tick = f;
    }
    pub fn command_generator(&self) -> Option<&CommandGenerator> {
        self.generator.as_deref()
    }

    /// `Init()`: cSCLua (here a plain [`Lua5`]) opened with 126, the command
    /// generator bound to `sc4app`. Without a command server the generator's
    /// Init fails and so does the whole server, as in the original.
    pub fn init(&mut self, command_server: Option<Rc<dyn CommandServer>>) -> bool {
        if !self.inited {
            self.inited = true;
            if self.lua.is_none() {
                // Creates the Lua object via the factory and opens it with argument 126. No object or a failed open gives false. Without a factory (in tests) a bare Lua5 is used.
                let handle = if let Some(f) = &self.lua_factory {
                    let Some(o) = f() else { return false };
                    if !o.open(SCRIPT_SERVER_OPEN_FLAGS) {
                        return false;
                    }
                    LuaHandle::Com(o)
                } else {
                    let mut lua = Lua5::new();
                    if !lua.open(SCRIPT_SERVER_OPEN_FLAGS) {
                        return false;
                    }
                    apply_plugin_sandbox(&lua);
                    LuaHandle::Own(lua)
                };
                // The command generator is initialised with the server, the Lua object and the name "sc4app", and registers itself with the command server.
                let generator = CommandGenerator::new();
                let ok = match command_server {
                    Some(s) => {
                        let g = guard_of(&handle);
                        generator.init(s, &g, "sc4app")
                    }
                    None => false,
                };
                if !ok {
                    // Close and release.
                    match handle {
                        LuaHandle::Own(mut lua) => {
                            lua.close();
                        }
                        LuaHandle::Com(o) => {
                            o.close();
                        }
                    }
                    return false;
                }
                self.generator = Some(generator);
                self.lua = Some(handle);
            }
            // Registers the tick callback with the framework so on_tick resumes the scripts once per tick.
            if let Some(t) = &self.framework_tick {
                t(true);
            }
        }
        self.script_arg_setup()
    }

    /// `ScriptArgSetup()`: global `arg` = userdata whose metatable `__index`
    /// reads the per-thread argument table from the registry.
    fn script_arg_setup(&self) -> bool {
        let Some(lua) = guard(self.lua.as_ref()) else { return false };
        let m = lua.main_thread();
        let l = m.state().expect("main state");
        let top = l.top();
        l.push_cstr(c"arg");
        l.new_userdata(1);
        l.push_value(-1);
        l.insert(-3);
        l.set_table(LUA_GLOBALSINDEX);
        l.new_table();
        l.push_cstr(c"__index");
        l.push_cclosure(script_arg_index_event_handler, 0);
        l.set_table(-3);
        l.set_metatable(-2);
        l.set_top(top);
        true
    }

    pub fn shutdown(&mut self) -> bool {
        if !self.inited {
            return true;
        }
        self.inited = false;
        // Removes the tick callback from the framework on shutdown.
        if let Some(t) = &self.framework_tick {
            t(false);
        }
        while let Some(&id) = self.scripts.keys().next() {
            self.kill_script(id);
        }
        if let Some(g) = self.generator.take() {
            // Shutdown unregisters the command generator from the command server.
            g.shutdown();
        }
        match self.lua.take() {
            Some(LuaHandle::Own(mut lua)) => {
                lua.close();
            }
            Some(LuaHandle::Com(o)) => {
                o.close();
            }
            None => {}
        }
        true
    }

    fn post(&mut self, script_id: i32, msg_type: u32, value: i32) {
        self.messages.push(ScriptMessage { msg_type, script_id, value });
    }

    /// `RunScriptString(source, name, args)` -> script id or -1.
    pub fn run_script_string(&mut self, source: impl AsRef<[u8]>, name: &str, args: &str) -> i32 {
        let source = source.as_ref();
        let Some(lua) = guard(self.lua.as_ref()) else { return -1 };
        self.counter += 1;
        let mut data = Box::new(LuaThreadData {
            thread_id: -1,
            source: source.to_vec(),
            name: name.to_owned(),
            args: String::new(),
            paused: 0,
            resume_count: 0,
            active: false,
            auto_yield: std::cell::Cell::new(false),
            last_line: std::cell::Cell::new(-1),
            breakpoints: Vec::new(),
        });
        let m = lua.main_thread();
        if m.load_buffer(source, name) != 0 {
            m.pop(1);
            return -1;
        }
        // If the name is an existing file, the global is set to its bare file name (no directory, no extension). Otherwise the name is used as given.
        let shown: std::borrow::Cow<str> = if file_exists(name) {
            String::from_utf8_lossy(splitpath_fname(name.as_bytes()))
        } else {
            std::borrow::Cow::Borrowed(name)
        };
        let thread_name = format!("Main - \"{}\" - {}", shown, self.counter);
        m.push_string(&thread_name);
        m.push_value(-2);
        m.set_table(LUA_GLOBALSINDEX);
        let id = lua.create_thread(super::core::THREAD_FLAG_KEEP, ids::CLSID_GZLUA5_THREAD);
        if id == -1 {
            return -1;
        }
        let t = lua.get_thread(id).expect("just created");
        data.thread_id = id;
        t.set_user_context(&raw const *data as usize);
        self.last_created = id;
        data.args = args.to_owned();
        script_arg_setup_thread_arguments(&t, &data);
        data.active = true;
        self.scripts.insert(id, data);
        t.state().expect("thread just created").set_hook(Some(lua_yield_hook), LUA_MASKLINE, 0);
        drop(lua);
        self.post(id, ids::MSG_LUA_SCRIPT_STARTED, 0);
        id
    }

    /// `RunScriptFile(path, args)`: `ReadFileIntoString` (the raw bytes, at
    /// most 1,000,000 of them) then `RunScriptString(text, path, args)`; 0
    /// when the file cannot be read.
    pub fn run_script_file(&mut self, path: &str, args: &str) -> i32 {
        match read_file_into_string(path) {
            Some(b) => self.run_script_string(&b, path, args),
            None => 0,
        }
    }

    /// `KillScript(id)`. The end message carries the id read *after*
    /// `DestroyThread`, i.e. `-1` (`OnDestroy` resets it) - as in the original.
    pub fn kill_script(&mut self, id: i32) -> bool {
        let Some(data) = self.scripts.remove(&id) else { return false };
        let mut after = -1;
        if let Some(lua) = guard(self.lua.as_ref()) {
            let tid = lua.get_thread(data.thread_id).map_or(-1, |t| t.id());
            lua.destroy_thread(tid);
            after = lua.get_thread(data.thread_id).map_or(-1, |t| t.id());
        }
        self.post(after, ids::MSG_LUA_SCRIPT_ENDED, 0);
        true
    }

    /// `PauseScript(id)` (`u32::MAX` = all). Posts the pause message on 0 -> 1.
    pub fn pause_script(&mut self, id: u32) -> i32 {
        if id == u32::MAX {
            let ids: Vec<i32> = self.scripts.keys().copied().collect();
            for i in ids {
                self.pause_script(i.cast_unsigned());
            }
            return 1;
        }
        let Some(d) = self.scripts.get_mut(&(id.cast_signed())) else { return 0 };
        let before = d.paused;
        d.paused += 1;
        let now = d.paused;
        if before == 0 {
            self.post(id.cast_signed(), ids::MSG_LUA_SCRIPT_PAUSED, now);
        }
        now
    }

    /// `ResumeScript(id)` (`u32::MAX` = all): `--f80` with no floor; when it
    /// reaches 0 the pause message is posted with value 0 and `f84` counts it.
    pub fn resume_script(&mut self, id: u32) -> i32 {
        if id == u32::MAX {
            let ids: Vec<i32> = self.scripts.keys().copied().collect();
            for i in ids {
                self.resume_script(i.cast_unsigned());
            }
            return 1;
        }
        let Some(d) = self.scripts.get_mut(&(id.cast_signed())) else { return 0 };
        d.paused -= 1;
        if d.paused != 0 {
            return d.paused;
        }
        self.post(id.cast_signed(), ids::MSG_LUA_SCRIPT_PAUSED, 0);
        let d = self.scripts.get_mut(&(id.cast_signed())).expect("present");
        d.resume_count += 1;
        d.paused
    }

    /// `GetScriptInfo(id)`: `(pause counter f80, resume count f84, active f88)`.
    pub fn script_info(&self, id: i32) -> Option<(i32, i32, bool)> {
        self.scripts.get(&id).map(|d| (d.paused, d.resume_count, d.active))
    }

    /// Returns the stored info for script `id`, or None if there is no such script.
    pub fn get_script_info(&self, id: i32) -> Option<ScriptInfo> {
        self.scripts.get(&id).map(|d| ScriptInfo {
            thread_id: d.thread_id,
            source: d.source.clone(),
            name: d.name.clone(),
            paused: d.paused,
            resume_count: d.resume_count,
            active: d.active,
        })
    }

    /// Appends every script ID, in key order, to `out`.
    pub fn enumerate_script_ids(&self, out: &mut Vec<i32>) {
        out.extend(self.scripts.keys().copied());
    }

    /// The script's `LuaThreadData` (the `f58` map lookup every breakpoint slot starts with).
    pub fn thread_data(&self, id: u32) -> Option<&LuaThreadData> {
        self.scripts.get(&(id.cast_signed())).map(|d| &**d)
    }

    /// Reports whether a breakpoint exists for this script with the given name (case-insensitive) and line.
    pub fn get_breakpoint_exists(&self, id: u32, name: &str, line: i32) -> bool {
        self.thread_data(id)
            .is_some_and(|d| d.breakpoints.iter().any(|b| name_eq(&b.script_name, name) && b.line == line))
    }

    /// Returns the index of the entry matching name and line. If none exists and `create` is set, a new entry is pushed to the back with the thread's ID (-1 when there is no thread), the name, the line, enabled, and an empty condition, and `created` is set.
    fn entry_index(&mut self, id: u32, name: &str, line: i32, create: bool, created: &mut bool) -> Option<usize> {
        *created = false;
        let thread_id = self.thread_data(id)?.thread_id;
        let lua_id = guard(self.lua.as_ref()).and_then(|l| l.get_thread(thread_id).map(|t| t.id())).unwrap_or(-1);
        let d = self.scripts.get_mut(&(id.cast_signed()))?;
        if let Some(i) = d.breakpoints.iter().position(|b| name_eq(&b.script_name, name) && b.line == line) {
            return Some(i);
        }
        if !create {
            return None;
        }
        d.breakpoints.push(BreakpointEntry {
            thread_id: lua_id,
            script_name: name.to_owned(),
            line,
            enabled: true,
            condition: String::new(),
        });
        *created = true;
        Some(d.breakpoints.len() - 1)
    }

    /// Erases the first entry matching name and line. Returns whether one was removed.
    fn remove_breakpoint_entry(&mut self, id: u32, name: &str, line: i32) -> bool {
        let Some(d) = self.scripts.get_mut(&(id.cast_signed())) else { return false };
        match d.breakpoints.iter().position(|b| name_eq(&b.script_name, name) && b.line == line) {
            Some(i) => {
                d.breakpoints.remove(i);
                true
            }
            None => false,
        }
    }

    /// Sends the breakpoint-changed message for script `id`.
    fn post_breakpoint_changed_message(&mut self, id: u32) {
        self.post(id.cast_signed(), MSG_LUA_BREAKPOINT_CHANGED, 0);
    }

    /// The flag is deliberately inverted: `true` removes the entry, and `false` creates it and sets it enabled. The message is posted only if the list changed. Returns true for a known script.
    pub fn set_breakpoint_exists(&mut self, id: u32, name: &str, line: i32, remove: bool) -> bool {
        if self.thread_data(id).is_none() {
            return false;
        }
        let changed = if remove {
            self.remove_breakpoint_entry(id, name, line)
        } else {
            let mut created = false;
            if let Some(i) = self.entry_index(id, name, line, true, &mut created) {
                self.scripts.get_mut(&(id.cast_signed())).expect("known").breakpoints[i].enabled = true;
            }
            created
        };
        if changed {
            self.post_breakpoint_changed_message(id);
        }
        true
    }

    /// Removes the entry, or creates it when there was none. The message is posted when either happened.
    pub fn toggle_breakpoint_exists(&mut self, id: u32, name: &str, line: i32) -> bool {
        if self.thread_data(id).is_none() {
            return false;
        }
        if !self.remove_breakpoint_entry(id, name, line) {
            let mut created = false;
            self.entry_index(id, name, line, true, &mut created);
            if !created {
                return true;
            }
        }
        self.post_breakpoint_changed_message(id);
        true
    }

    pub fn get_breakpoint_enabled(&self, id: u32, name: &str, line: i32) -> bool {
        self.thread_data(id)
            .and_then(|d| d.breakpoints.iter().find(|b| name_eq(&b.script_name, name) && b.line == line))
            .is_some_and(|b| b.enabled)
    }

    /// Finds or creates the entry, writes the new enabled flag, and posts the message if the flag changed or the entry was just created.
    pub fn set_breakpoint_enabled(&mut self, id: u32, name: &str, line: i32, enabled: bool) -> bool {
        if self.thread_data(id).is_none() {
            return false;
        }
        let mut created = false;
        let i = self.entry_index(id, name, line, true, &mut created).expect("created");
        let b = &mut self.scripts.get_mut(&(id.cast_signed())).expect("known").breakpoints[i];
        let changed = if b.enabled == enabled {
            created
        } else {
            b.enabled = enabled;
            true
        };
        if changed {
            self.post_breakpoint_changed_message(id);
        }
        true
    }

    /// Returns a copy of the entry's condition, or `None` when the entry does not exist.
    pub fn get_breakpoint_condition(&self, id: u32, name: &str, line: i32) -> Option<String> {
        self.thread_data(id)
            .and_then(|d| d.breakpoints.iter().find(|b| name_eq(&b.script_name, name) && b.line == line))
            .map(|b| b.condition.clone())
    }

    /// Finds or creates the entry. The check is inverted: the condition is assigned, and the message posted, only when the stored condition already equals the new one (case-sensitive). A different stored condition is left alone, and then the message is posted only if the entry was just created.
    pub fn set_breakpoint_condition(&mut self, id: u32, name: &str, line: i32, condition: &str) -> bool {
        if self.thread_data(id).is_none() {
            return false;
        }
        let mut created = false;
        let i = self.entry_index(id, name, line, true, &mut created).expect("created");
        let b = &mut self.scripts.get_mut(&(id.cast_signed())).expect("known").breakpoints[i];
        let changed = if b.condition == condition {
            b.condition = condition.to_owned();
            true
        } else {
            created
        };
        if changed {
            self.post_breakpoint_changed_message(id);
        }
        true
    }

    /// Clears `out`, then adds the entries whose name matches (any line). Returns whether the script exists.
    pub fn get_breakpoint_entry_list(&self, id: u32, name: &str, out: &mut Vec<BreakpointEntry>) -> bool {
        out.clear();
        let Some(d) = self.thread_data(id) else { return false };
        out.extend(d.breakpoints.iter().filter(|b| name_eq(&b.script_name, name)).cloned());
        true
    }

    pub fn script_auto_yield_enabled(&self, id: i32) -> bool {
        self.scripts.get(&id).is_some_and(|d| d.auto_yield.get())
    }
    pub fn set_script_auto_yield_enabled(&mut self, id: i32, on: bool) -> bool {
        match self.scripts.get_mut(&id) {
            Some(d) => {
                d.auto_yield.set(on);
                true
            }
            None => false,
        }
    }
    pub fn last_created_script_id(&self) -> i32 {
        self.last_created
    }
    pub fn current_running_script_id(&self) -> i32 {
        self.current.unwrap_or(-1)
    }
    pub fn script_ids(&self) -> Vec<i32> {
        self.scripts.keys().copied().collect()
    }

    /// One step of `OnTick` for the script `sid`.
    fn tick_script(&mut self, sid: i32) {
        let Some(d) = self.scripts.get(&sid) else { return };
        if d.paused > 0 || !d.active {
            return;
        }
        let tid = d.thread_id;
        let Some(lua) = guard(self.lua.as_ref()) else { return };
        let status = |lua: &Lua5| lua.get_thread(tid).map_or(-1, |t| t.status());
        // Only a suspended script (status 1) is checked for breakpoints.
        if status(&lua) == 1 && !self.scripts.get(&sid).is_some_and(|d| should_break(&lua, d)) {
            self.current = Some(sid);
            let data = self.scripts.get_mut(&sid).map_or(std::ptr::null(), |d| &raw const **d);
            let prev = THREAD_STATE.with(|tls| tls.running.replace((sid, data)));
            lua.resume_thread(tid, 0, false);
            THREAD_STATE.with(|tls| tls.running.set(prev));
            self.current = None;
        }
        let st = status(&lua);
        if st != 1 {
            // The end message carries GetID() read before DestroyThread.
            let id_now = lua.get_thread(tid).map_or(-1, |t| t.id());
            drop(lua);
            self.post(id_now, ids::MSG_LUA_SCRIPT_ENDED, 0);
            if st == 0
                && let Some(lua) = guard(self.lua.as_ref())
            {
                lua.destroy_thread(id_now);
            }
            self.scripts.remove(&sid);
        }
    }

    /// `OnTick()`: resume every active, unpaused, suspended script once;
    /// scripts that stop being suspended post the end message and are removed
    /// (destroyed when dead).
    pub fn on_tick(&mut self) -> bool {
        let guard = self.tick_guard;
        self.tick_guard += 1;
        if guard == 0 {
            // std::map iteration: the successor is looked up after each step,
            // so entries inserted/erased meanwhile are seen like the original.
            let mut cur = self.scripts.keys().next().copied();
            while let Some(sid) = cur {
                self.tick_script(sid);
                cur = if sid == i32::MAX { None } else { self.scripts.range(sid + 1..).next().map(|(k, _)| *k) };
            }
        }
        self.tick_guard -= 1;
        true
    }
}

impl Drop for LuaScriptServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Returns whether any breakpoint matches the thread's script name and current line at call level 0. The name is compared ignoring case and the line must be equal; the enabled flag is not checked.
/// If level 0 does not exist, the line stays -1 rather than being read uninitialised.
fn should_break(lua: &Lua5, d: &LuaThreadData) -> bool {
    if d.breakpoints.is_empty() {
        return false;
    }
    let Some(t) = lua.get_thread(d.thread_id) else { return false };
    let (mut name, mut line) = (String::new(), -1);
    super::debug_info::get_current_script_name_and_line(&t, 0, &mut name, &mut line);
    d.breakpoints.iter().any(|b| name_eq(&b.script_name, &name) && b.line == line)
}

/// LuaScriptServerInterface (IID 0x4bd10129, service 0x4bd10133): the slots the debugger windows call,
/// in vtable order (`tools/sc4skel.py --rust-iface LuaScriptServerInterface=LuaScriptServer`).
pub trait LuaScriptServerInterface {
    fn run_script_file(&self, path: &str, args: &str) -> i32;
    fn kill_script(&self, id: i32) -> bool;
    fn pause_script(&self, id: u32) -> i32;
    fn resume_script(&self, id: u32) -> i32;
    fn get_breakpoint_exists(&self, id: u32, name: &str, line: i32) -> bool;
    fn set_breakpoint_exists(&self, id: u32, name: &str, line: i32, remove: bool) -> bool;
    fn toggle_breakpoint_exists(&self, id: u32, name: &str, line: i32) -> bool;
    fn get_breakpoint_enabled(&self, id: u32, name: &str, line: i32) -> bool;
    fn set_breakpoint_enabled(&self, id: u32, name: &str, line: i32, enabled: bool) -> bool;
    fn get_breakpoint_condition(&self, id: u32, name: &str, line: i32) -> Option<String>;
    fn set_breakpoint_condition(&self, id: u32, name: &str, line: i32, condition: &str) -> bool;
    fn get_breakpoint_entry_list(&self, id: u32, name: &str, out: &mut Vec<BreakpointEntry>) -> bool;
    fn enumerate_script_ids(&self, out: &mut Vec<i32>);
    fn get_script_info(&self, id: i32) -> Option<ScriptInfo>;
    fn get_last_created_script_id(&self) -> i32;
    /// The thread that `get_script_info` hands out, used at once: `f` runs on the live thread of
    /// that ID (false when there is none). Unlike the original game, whose windows keep a
    /// ref-counted handle to the thread, the windows here keep the ID and reach the thread through
    /// here for each use.
    fn with_thread(&self, thread_id: i32, f: &mut dyn FnMut(&Thread)) -> bool;
}

/// The face of the game's `RefCell<LuaScriptServer>` (registered by avenue's services).
///
/// Unlike the original game, the tick handler holds the server borrowed while a script runs, and
/// a window could be reached from inside it (a script command). Every slot here uses
/// `try_borrow`/`try_borrow_mut`: inside that borrow it answers like a server that does not know
/// the script (0 / false / -1 / nothing) instead of panicking on a second borrow.
pub struct ScriptServerFace(pub Rc<std::cell::RefCell<LuaScriptServer>>);

impl LuaScriptServerInterface for ScriptServerFace {
    fn run_script_file(&self, path: &str, args: &str) -> i32 {
        self.0.try_borrow_mut().map_or(-1, |mut s| s.run_script_file(path, args))
    }
    fn kill_script(&self, id: i32) -> bool {
        self.0.try_borrow_mut().is_ok_and(|mut s| s.kill_script(id))
    }
    fn pause_script(&self, id: u32) -> i32 {
        self.0.try_borrow_mut().map_or(0, |mut s| s.pause_script(id))
    }
    fn resume_script(&self, id: u32) -> i32 {
        self.0.try_borrow_mut().map_or(0, |mut s| s.resume_script(id))
    }
    fn get_breakpoint_exists(&self, id: u32, name: &str, line: i32) -> bool {
        self.0.try_borrow().is_ok_and(|s| s.get_breakpoint_exists(id, name, line))
    }
    fn set_breakpoint_exists(&self, id: u32, name: &str, line: i32, remove: bool) -> bool {
        self.0.try_borrow_mut().is_ok_and(|mut s| s.set_breakpoint_exists(id, name, line, remove))
    }
    fn toggle_breakpoint_exists(&self, id: u32, name: &str, line: i32) -> bool {
        self.0.try_borrow_mut().is_ok_and(|mut s| s.toggle_breakpoint_exists(id, name, line))
    }
    fn get_breakpoint_enabled(&self, id: u32, name: &str, line: i32) -> bool {
        self.0.try_borrow().is_ok_and(|s| s.get_breakpoint_enabled(id, name, line))
    }
    fn set_breakpoint_enabled(&self, id: u32, name: &str, line: i32, enabled: bool) -> bool {
        self.0.try_borrow_mut().is_ok_and(|mut s| s.set_breakpoint_enabled(id, name, line, enabled))
    }
    fn get_breakpoint_condition(&self, id: u32, name: &str, line: i32) -> Option<String> {
        self.0.try_borrow().ok().and_then(|s| s.get_breakpoint_condition(id, name, line))
    }
    fn set_breakpoint_condition(&self, id: u32, name: &str, line: i32, condition: &str) -> bool {
        self.0.try_borrow_mut().is_ok_and(|mut s| s.set_breakpoint_condition(id, name, line, condition))
    }
    fn get_breakpoint_entry_list(&self, id: u32, name: &str, out: &mut Vec<BreakpointEntry>) -> bool {
        out.clear();
        self.0.try_borrow().is_ok_and(|s| s.get_breakpoint_entry_list(id, name, out))
    }
    fn enumerate_script_ids(&self, out: &mut Vec<i32>) {
        if let Ok(s) = self.0.try_borrow() {
            s.enumerate_script_ids(out);
        }
    }
    fn get_script_info(&self, id: i32) -> Option<ScriptInfo> {
        self.0.try_borrow().ok()?.get_script_info(id)
    }
    fn get_last_created_script_id(&self) -> i32 {
        self.0.try_borrow().map_or(-1, |s| s.last_created_script_id())
    }
    fn with_thread(&self, thread_id: i32, f: &mut dyn FnMut(&Thread)) -> bool {
        let Ok(s) = self.0.try_borrow() else { return false };
        let Some(lua) = s.lua() else { return false };
        match lua.get_thread(thread_id) {
            Some(t) if t.is_valid() => {
                f(&t);
                true
            }
            _ => false,
        }
    }
}

/// `ScriptArgSetupThreadArguments`: `registry[thread] = { [0]=name,
/// <key>=<value|true|"">..., [i]=argv[i]..., count=N+1 }`.
fn script_arg_setup_thread_arguments(t: &Thread, d: &LuaThreadData) {
    let l = t.state().expect("thread just created");
    l.push_light_userdata(t.as_ptr().cast_mut());
    l.new_table();
    l.push_number(0.0);
    l.push_bytes(super::core::c_prefix_str(&d.name).as_bytes());
    l.set_table(-3);
    let mut n = 1.0;
    let args = super::core::c_prefix_str(&d.args).as_bytes();
    if !args.is_empty() {
        for a in cmd_line(args) {
            // first char that is neither '-' nor '/' (`(c | 2) != '/'`)
            let Some(start) = a.iter().position(|&c| (c | 2) != b'/') else { continue };
            let colon = a[start..].iter().position(|&c| c == b':').map(|p| p + start);
            // Mid(start, colon - start) / Mid(colon + 1, len - colon - 1)
            l.push_bytes(&a[start..colon.unwrap_or(a.len())]);
            let value: &[u8] = colon.map_or(&[], |c| &a[c + 1..]);
            if value.is_empty() {
                if colon.is_none() {
                    l.push_boolean(true);
                } else {
                    l.push_cstr(c"");
                }
            } else {
                l.push_bytes(value);
            }
            l.set_table(-3);
            l.push_number(n);
            l.push_bytes(&a);
            l.set_table(-3);
            n += 1.0;
        }
    }
    l.push_cstr(c"count");
    l.push_number(n);
    l.set_table(-3);
    l.set_table(LUA_REGISTRYINDEX);
}

/// Splits a command line into arguments. Whitespace is only space, tab, newline and carriage return. The line is trimmed and split on whitespace runs, except inside an open quote (an odd number of `"` seen so far in the token). A token that both starts and ends with `"` loses those two characters; inner quotes stay.
pub fn cmd_line(line: &[u8]) -> Vec<Vec<u8>> {
    let ws = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r');
    let mut v = line;
    while let Some((&c, rest)) = v.split_last() {
        if !ws(c) {
            break;
        }
        v = rest;
    }
    while let Some((&c, rest)) = v.split_first() {
        if !ws(c) {
            break;
        }
        v = rest;
    }
    let mut out = Vec::new();
    if v.is_empty() {
        return out;
    }
    let token = |t: &[u8]| {
        let mut t = t.to_vec();
        if t.first() == Some(&b'"') && t.last() == Some(&b'"') {
            t.pop();
            if !t.is_empty() {
                t.remove(0);
            }
        }
        t
    };
    let (mut start, mut i, mut quotes) = (0usize, 0usize, 0u32);
    loop {
        let c = v[i];
        if ws(c) {
            if quotes & 1 == 0 {
                out.push(token(&v[start..i]));
                while i + 1 < v.len() && ws(v[i + 1]) {
                    i += 1;
                }
                start = i + 1;
                quotes = 0;
            }
        } else {
            quotes += u32::from(c == b'"');
        }
        i += 1;
        if i >= v.len() {
            break;
        }
    }
    out.push(token(&v[start..i]));
    out
}

/// True when `stat` succeeds on the path.
fn file_exists(path: &str) -> bool {
    !path.is_empty() && std::fs::metadata(super::core::c_prefix_str(path)).is_ok()
}

/// Returns the file name part of a path: the bytes after the last separator (`/`, and `\` on
/// Windows, see [`framework::file::is_path_separator`]), cut before the last `.` if that dot falls
/// in the file name, and capped at 255 bytes.
pub fn splitpath_fname(path: &[u8]) -> &[u8] {
    let file = framework::file::file_name_start(path);
    let end = match path.iter().rposition(|&c| c == b'.') {
        Some(d) if d >= file => d,
        _ => path.len(),
    };
    &path[file..end.min(file + 255)]
}

/// `ReadFileIntoString(path, out, ..)`: open, `min(Length(), 1000000)` bytes,
/// read; `None` when the file cannot be opened or read.
pub fn read_file_into_string(path: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut f = std::fs::File::open(super::core::c_prefix_str(path)).ok()?;
    let len = f.metadata().ok()?.len().min(1_000_000) as usize;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

// `ScriptArgIndexEventHandler`: `__index` of the global `arg` userdata.
lua_cfunction!(fn script_arg_index_event_handler(l) {
    let t = slot(l);
    if t.is_null() || l.top() <= 0 {
        return 0;
    }
    l.push_light_userdata(t as *mut c_void);
    l.raw_get(LUA_REGISTRYINDEX);
    if l.type_of(-1) == LUA_TTABLE {
        l.push_value(-2);
        l.raw_get(-2);
        return 1;
    }
    l.push_nil();
    1
});

/// The script data of a thread: `SetUserContext` holds the boxed [`LuaThreadData`] address.
fn thread_data<'a>(t: &Thread) -> Option<&'a LuaThreadData> {
    // SAFETY: the user context is set by `create_script` to the boxed entry of `scripts`, which
    // lives until the script is destroyed (the thread dies first); 0 is `None`.
    unsafe { (t.user_context() as *const LuaThreadData).as_ref() }
}

lua_hook!(
    /// `LuaYieldHook`: with auto-yield on, yield whenever the current line changes.
    fn lua_yield_hook(l, ar) {
        let Some(t) = Thread::of(l) else { return };
        let Some(d) = thread_data(&t) else { return };
        if l.nccalls() != 0 || !d.auto_yield.get() {
            return;
        }
        l.get_info(c"l", ar);
        if d.last_line.get() == ar.currentline {
            return;
        }
        d.last_line.set(ar.currentline);
        l.yield_(0);
    }
);

#[cfg(test)]
mod breakpoint_tests;
#[cfg(test)]
mod sandbox_tests;
