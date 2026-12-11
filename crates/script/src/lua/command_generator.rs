//! Exposes the app command server to Lua as `<tableName>.<command>(...)` (`sc4app.*` in game).
//! The command server itself lives outside this layer; it is reached through [`CommandServer`].
//! Parameter sets are maps from parameter id to value (status at id `731487531`), not the Vec-based `framework::CommandParameterSet`.

use framework::collections::HashMap;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::{c_int, c_void};
use std::rc::Rc;

use super::core::{Lua5, Thread, c_prefix_str, d2i, push_str, slot};
use super::state::*;
use crate::ids::COMMAND_STATUS_PARAMETER_ID;
use crate::lua_cfunction;
use framework::VariantValue;
use framework::cast::*;

#[derive(Clone, Debug, Default)]
pub struct ParameterSet {
    params: BTreeMap<u32, VariantValue>,
}

impl ParameterSet {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn count(&self) -> usize {
        self.params.len()
    }
    /// Resets the parameter set to zero entries, which is how it is cleared.
    pub fn clear(&mut self) {
        self.params.clear();
    }
    pub fn get(&self, id: u32) -> Option<&VariantValue> {
        self.params.get(&id)
    }
    pub fn set(&mut self, id: u32, v: VariantValue) {
        self.params.insert(id, v);
    }
    /// `AppendParameter`: id = last id + 1 (0 when empty).
    pub fn append(&mut self, v: VariantValue) -> u32 {
        let id = self.params.keys().next_back().map_or(0, |k| k.wrapping_add(1));
        self.params.insert(id, v);
        id
    }
    pub fn set_status(&mut self, status: i32) {
        self.params.insert(COMMAND_STATUS_PARAMETER_ID, VariantValue::Sint32(status));
    }
    /// `GetFirstParameterID` (-1 when empty).
    pub fn first_id(&self) -> i32 {
        self.params.keys().next().map_or(-1, |&k| k.cast_signed())
    }
    /// `GetNextParameterID(id)`: -1 unless `id` exists and has a successor.
    pub fn next_id(&self, id: u32) -> i32 {
        if !self.params.contains_key(&id) || id == u32::MAX {
            return -1;
        }
        self.params.range(id + 1..).next().map_or(-1, |(&k, _)| k.cast_signed())
    }
}

/// The part of CommandServerInterface the generator uses.
pub trait CommandServer {
    /// Runs the command with the given id, passing the parameters and collecting the results.
    /// Returns the status.
    fn execute_command(&self, cmd_id: u32, params: &ParameterSet, results: &mut ParameterSet) -> i32;
    /// `RegisterCommandGenerator` registers the generator's command-generator interface with the server. From then on the server calls its `CommandRegistered` / `CommandUnregistered` for every command, and replays the commands already registered.
    fn register_command_generator(&self, generator: &Rc<CommandGenerator>) -> bool;
    fn unregister_command_generator(&self, generator: &Rc<CommandGenerator>) -> bool;
}

#[derive(Clone, Default)]
struct CommandInfo {
    cmd_id: u32,
    /// The Lua field name of the first string argument.
    name: String,
    /// The second string argument.
    group: String,
}

/// The list of commands, the list of free slots and the map from command id to slot.
#[derive(Default)]
struct Slots {
    commands: Vec<CommandInfo>,
    free_list: VecDeque<i32>,
    by_id: HashMap<u32, i32>,
}

/// Members sit behind `Cell`/`RefCell` and every method takes `&self`, because the command server calls `CommandRegistered` / `CommandUnregistered` on the generator re-entrantly, from inside a command a script runs through `command_lua_extension` (a `LoadCity` creates the city view, whose Init registers the `View3DWin` commands).
pub struct CommandGenerator {
    /// `f20`: main thread of the Lua instance (upvalue 3 must match it).
    lua_main: Cell<*const c_void>,
    main: Cell<Option<Thread>>,
    slots: RefCell<Slots>,
    /// The parameter sets that every call reuses: `params` and `results`.
    params: RefCell<ParameterSet>,
    results: RefCell<ParameterSet>,
    /// The command server.
    server: RefCell<Option<Rc<dyn CommandServer>>>,
    /// The name of the global table.
    table_name: RefCell<String>,
}

impl CommandGenerator {
    /// Creates the generator with 500 empty command slots. It lives in an `Rc` so that the generator (upvalue 2 of every command closure) stays at a stable address and the server can hold it.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            lua_main: Cell::new(std::ptr::null()),
            main: Cell::new(None),
            slots: RefCell::new(Slots {
                commands: vec![CommandInfo::default(); 500],
                free_list: VecDeque::new(),
                by_id: HashMap::default(),
            }),
            params: RefCell::new(ParameterSet::new()),
            results: RefCell::new(ParameterSet::new()),
            server: RefCell::new(None),
            table_name: RefCell::new(String::new()),
        })
    }

    /// Returns false for an empty name. Otherwise registers this generator with the server, failing if registration fails. Then looks up the global table `name` without metamethods: it is created when absent, and any other non-table value unregisters the generator again and fails.
    /// On success it stores `f20`, the server, the name and two fresh parameter sets, and empties every container.
    /// Registration happens before `f20` is set, so commands the server already has are replayed into `CommandRegistered` while `f20` is still null. That replay returns false here, and those commands are dropped by the clear below. In practice no command exists yet when the script server initialises.
    pub fn init(self: &Rc<Self>, server: Rc<dyn CommandServer>, lua: &Lua5, name: &str) -> bool {
        if name.is_empty() {
            return false;
        }
        if !server.register_command_generator(self) {
            return false;
        }
        let m = lua.main_thread();
        // Pushes the name and reads the global of that name with a raw get, so no `__index` is
        // used.
        m.push_string(name);
        m.raw_get(LUA_GLOBALSINDEX);
        let t = m.type_of(-1);
        m.pop(1);
        if t == LUA_TNIL {
            m.push_string(name);
            m.push_new_table();
            m.set_table(LUA_GLOBALSINDEX);
        } else if t != LUA_TTABLE {
            server.unregister_command_generator(self);
            return false;
        }
        self.lua_main.set(m.as_ptr());
        self.main.set(Some(m));
        *self.server.borrow_mut() = Some(server);
        *self.table_name.borrow_mut() = name.to_owned();
        self.params.borrow_mut().clear();
        self.results.borrow_mut().clear();
        // every cCommandInfo destroyed (end = begin): the 500 slots of the
        // constructor are gone, CommandRegistered grows the vector by 20.
        let mut s = self.slots.borrow_mut();
        s.commands.clear();
        s.free_list.clear();
        s.by_id.clear();
        true
    }

    /// Shuts the generator down. With a server, it unregisters the generator and releases the server; the unregister result is the return value. Without a server it returns true.
    /// Then clears `f20`, the two parameter sets and every container.
    pub fn shutdown(self: &Rc<Self>) -> bool {
        let server = self.server.borrow_mut().take();
        let ok = match server {
            Some(s) => s.unregister_command_generator(self),
            None => true,
        };
        self.main.set(None);
        self.lua_main.set(std::ptr::null());
        self.params.borrow_mut().clear();
        self.results.borrow_mut().clear();
        let mut s = self.slots.borrow_mut();
        s.commands.clear();
        s.free_list.clear();
        s.by_id.clear();
        ok
    }

    /// Registers command `id`. The name becomes the Lua field `<table>[name]`, set to a closure over `command_lua_extension` with the slot, this generator and `f20`. Re-registering an existing id returns whether the name matches.
    pub fn command_registered(&self, cmd_id: u32, name: &str, group: &str) -> bool {
        let slot = {
            let mut s = self.slots.borrow_mut();
            if s.free_list.is_empty() {
                let start = s.commands.len().trunc::<i32>();
                s.commands.resize(start.wrap::<usize>() + 20, CommandInfo::default());
                for i in start..start + 20 {
                    s.free_list.push_back(i);
                }
            }
            if let Some(&slot) = s.by_id.get(&cmd_id)
                && slot >= 0
                && (slot.wrap::<usize>()) < s.commands.len()
            {
                let c = &s.commands[slot.wrap::<usize>()];
                if c.cmd_id == cmd_id {
                    return c.name == name;
                }
            }
            let slot = s.free_list.pop_front().expect("refilled above");
            s.by_id.insert(cmd_id, slot);
            s.commands[slot.wrap::<usize>()] = CommandInfo { cmd_id, name: name.to_owned(), group: group.to_owned() };
            slot
        };
        // Unlike the original game, which calls through a null function pointer here when a command
        // is replayed before initialisation, this returns false.
        let Some(m) = self.main.get() else { return false };
        let table = self.table_name.borrow().clone();
        let top = m.get_top();
        m.push_string(&table);
        m.raw_get(LUA_GLOBALSINDEX);
        let ok = m.type_of(-1) == LUA_TTABLE;
        if ok {
            m.push_string(name);
            m.push_number(f64::from(slot));
            m.push_light_user_data(std::ptr::from_ref::<Self>(self) as *mut c_void);
            m.push_light_user_data(self.lua_main.get().cast_mut());
            m.push_cclosure(command_lua_extension, 3);
            m.set_table(-3);
        }
        m.set_top(top);
        ok
    }

    /// Field name and group stored for a registered command id.
    pub fn command_info(&self, cmd_id: u32) -> Option<(String, String)> {
        let s = self.slots.borrow();
        let &slot = s.by_id.get(&cmd_id)?;
        let c = s.commands.get(slot.wrap::<usize>())?;
        Some((c.name.clone(), c.group.clone()))
    }

    /// Unregistering command `id` returns its slot to the free list and sets `<table>[name]` to nil.
    pub fn command_unregistered(&self, cmd_id: u32) -> bool {
        let name = {
            let mut s = self.slots.borrow_mut();
            let Some(&slot) = s.by_id.get(&cmd_id) else { return false };
            if slot < 0 || slot.wrap::<usize>() >= s.commands.len() || s.commands[slot.wrap::<usize>()].cmd_id != cmd_id
            {
                return false;
            }
            s.free_list.push_front(slot);
            s.by_id.remove(&cmd_id);
            s.commands[slot.wrap::<usize>()].name.clone()
        };
        let Some(m) = self.main.get() else { return true };
        let table = self.table_name.borrow().clone();
        m.push_string(&table);
        m.raw_get(LUA_GLOBALSINDEX);
        if m.type_of(-1) == LUA_TTABLE {
            m.push_string(&name);
            m.push_nil();
            m.set_table(-3);
        }
        m.pop(1);
        true
    }
}

/// Lua number for variant types `2..=14` and `17` (`UintPtr`), boolean for 1,
/// string otherwise (`GetValString` + `PushString(ToChar())`, cut at the
/// first NUL). The number is `GetValFloat64`; `UintPtr` only converts through
/// the string path (empty), hence 0.
fn push_variant(l: LuaState, v: &VariantValue) {
    match v.type_id() {
        1 => l.push_boolean(v.get_bool().unwrap_or(false)),
        2..=14 | 17 => l.push_number(v.get_f64().unwrap_or(0.0)),
        _ => push_str(l, c_prefix_str(&v.get_string())),
    }
}

/// A Lua string argument as the original's `std::string(const char*)` sees it
/// (cut at the first NUL). Bytes that are not UTF-8 cannot be held by the
/// framework's string variant and are replaced (U+FFFD).
fn lua_string_to_c(l: LuaState, idx: c_int) -> String {
    let Some(b) = l.to_bytes(idx) else { return String::new() };
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..n]).into_owned()
}

// The Lua C function behind `<table>.<name>(...)`. Upvalues: the slot, the generator and `f20`. The arguments become parameters 0.. (string, float64, bool, anything else 0.0). `ExecuteCommand` runs synchronously and returns the status plus every result except the status parameter.
// If the generator is wrong, the call is not on the main thread, or the slot is out of range, it returns just the number 2.
lua_cfunction!(fn command_lua_extension(l) {
    let genp = l.to_userdata(lua_upvalueindex(2)) as *const CommandGenerator;
    let lua_main = l.to_userdata(lua_upvalueindex(3)).cast_const();
    let _ = slot(l);
    // SAFETY: upvalue 2 is the light userdata `register` stored: the address of the boxed
    // generator that registered this function. It unregisters its functions (and the Lua state
    // is closed) before it is dropped; the original dereferences it unchecked as well.
    let genref = unsafe { genp.as_ref() };
    if let Some(g) = genref
        && g.server.borrow().is_some() && g.lua_main.get() == lua_main {
            let idx = d2i(l.to_number(lua_upvalueindex(1)));
            let cmd_id = {
                let s = g.slots.borrow();
                (idx >= 0 && idx.wrap::<usize>() < s.commands.len()).then(|| s.commands[idx.wrap::<usize>()].cmd_id)
            };
            if let Some(cmd_id) = cmd_id {
                {
                    let mut p = g.params.borrow_mut();
                    p.clear();
                    g.results.borrow_mut().clear();
                    let n = l.top();
                    for i in 0..n {
                        let a = i + 1;
                        let v = match l.type_of(a) {
                            // std::string(ToString(i)): strlen, so the text up to the first NUL.
                            LUA_TSTRING => VariantValue::String(lua_string_to_c(l, a)),
                            LUA_TNUMBER => VariantValue::Float64(l.to_number(a)),
                            LUA_TBOOLEAN => VariantValue::Bool(l.to_boolean(a)),
                            _ => VariantValue::Float64(0.0),
                        };
                        p.set(i.cast_unsigned(), v);
                    }
                }
                let server = g.server.borrow().clone().expect("checked");
                // No borrow is held across ExecuteCommand: the command may re-enter the
                // generator (CommandRegistered/Unregistered) or run another sc4app call.
                let status = {
                    let p = g.params.borrow().clone();
                    let mut r = ParameterSet::new();
                    let st = server.execute_command(cmd_id, &p, &mut r);
                    *g.results.borrow_mut() = r;
                    st
                };
                l.push_number(f64::from(status));
                let r = g.results.borrow().clone();
                let mut count = 1;
                let mut id = r.first_id();
                loop {
                    if id.cast_unsigned() != COMMAND_STATUS_PARAMETER_ID {
                        if id == -1 {
                            break;
                        }
                        match r.get(id.cast_unsigned()) {
                            None => l.push_nil(),
                            Some(v) => push_variant(l, v),
                        }
                        count += 1;
                    }
                    id = r.next_id(id.cast_unsigned());
                }
                return count;
            }
        }
    l.push_number(2.0);
    1
});
