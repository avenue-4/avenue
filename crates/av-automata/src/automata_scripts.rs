//! tKeyEffect: port of the original game module (sheet R3-O0-07).

use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use framework::string::EngineString;

/// Key effect record holding three strings and an integer.
pub struct KeyEffect {
    pub fx: EngineString,
    pub bone: EngineString,
    pub controller: EngineString,
    pub flags: i32,
}

impl KeyEffect {
    pub fn new() -> Self {
        Self { fx: EngineString::new(), bone: EngineString::new(), controller: EngineString::new(), flags: 0 }
    }
}

impl Default for KeyEffect {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for KeyEffect {
    /// Clones each string, with the copy's reference count starting at 0, then copies the trailing integer.
    fn clone(&self) -> Self {
        let copy = |s: &EngineString| {
            let mut r = EngineString::new();
            r.copy_from(s);
            r
        };
        Self { fx: copy(&self.fx), bone: copy(&self.bone), controller: copy(&self.controller), flags: self.flags }
    }
}

use av_iface::*;
use framework::libcxx::UnorderedMap;
use std::cell::RefCell;
use std::ffi::{CString, c_void};
use std::rc::{Rc, Weak};

/// Class identifier of the automata script system.
pub const CLSID_AUTOMATA_SCRIPT_SYSTEM: u32 = 0x4a1b664e;
/// Message type that `do_message_2` accepts.
pub const DO_MESSAGE_TYPE: u32 = 0x87163754;
/// Type tag of controller templates that `link_controller_templates` links to occupant groups.
pub const CONTROLLER_TYPE_LINKED_A: u32 = 0x4a1628c5;
pub const CONTROLLER_TYPE_LINKED_B: u32 = 0x6a1628ba;
/// GDR parameter IID of the occupant the attach/detach commands read (OccupantInterface).
pub const GDR_OCCUPANT_IID: u32 = 0x26bb767e;

/// Drive parameters: float fields filled in order by the airplane, helicopter and watercraft importers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutomataDriveParams {
    pub f: [f32; 40],
}

impl Default for AutomataDriveParams {
    fn default() -> Self {
        Self { f: [0.0; 40] }
    }
}

/// Plain-data members of [`AutomataScriptSystem`], kept in one `RefCell` so they are `Send + Sync`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScriptSystemState {
    /// Whether the system is initialized (Init/Shutdown).
    pub initialized: bool,
    /// Reference count.
    pub ref_count: i32,
    /// Used by Init and `ExecuteScripts`.
    pub flag_30: bool,
}

plain_state_accessors!(AutomataScriptSystem, st, {
    initialized / put_initialized: bool,
    ref_count / put_ref_count: i32,
    flag_30 / put_flag_30: bool,
});

/// The automata script system. Its trait impls are listed below.
pub struct AutomataScriptSystem {
    pub me: Weak<AutomataScriptSystem>,
    /// The plain-data members (initialized flag, reference count, `flag_30`).
    pub st: RefCell<ScriptSystemState>,
    /// The Lua scripting interface.
    pub lua: RefCell<Option<Rc<dyn LuaInterface>>>,
    /// A map of string to group template: every group by name.
    pub occupant_groups_by_name: RefCell<UnorderedMap<String, Rc<OccupantGroupTemplate>>>,
    /// A map of string to group template: automata groups by name.
    pub automata_groups: RefCell<UnorderedMap<String, Rc<OccupantGroupTemplate>>>,
    /// A map of u32 to group template: groups with a nonzero ID.
    pub occupant_groups_by_id: RefCell<UnorderedMap<u32, Rc<OccupantGroupTemplate>>>,
    /// A list of group templates: groups created with ID 0 (`push_back`).
    pub special_filter_groups: RefCell<Vec<Rc<OccupantGroupTemplate>>>,
    /// A map of string to controller template.
    pub controller_templates: RefCell<UnorderedMap<String, Rc<tControllerTemplate>>>,
    /// A list of u32: track building group IDs (`push_back`).
    pub track_building_groups: RefCell<Vec<u32>>,
    /// A map of u32 to `Automaton_ePlayerDriveCommand`: key code -> command.
    pub drive_commands: RefCell<UnorderedMap<u32, Automaton_ePlayerDriveCommand>>,
}

impl AutomataScriptSystem {
    /// Creates an empty system: counters at zero, and empty maps (max load factor 1.0) and lists.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(ScriptSystemState::default()),
            lua: RefCell::new(None),
            occupant_groups_by_name: RefCell::new(UnorderedMap::new()),
            automata_groups: RefCell::new(UnorderedMap::new()),
            occupant_groups_by_id: RefCell::new(UnorderedMap::new()),
            special_filter_groups: RefCell::new(Vec::new()),
            controller_templates: RefCell::new(UnorderedMap::new()),
            track_building_groups: RefCell::new(Vec::new()),
            drive_commands: RefCell::new(UnorderedMap::new()),
        })
    }

    fn lua(&self) -> Rc<dyn LuaInterface> {
        // The original calls the Lua interface without a null check, so it crashes when that is
        // null.
        self.lua.borrow().clone().expect("cSC4AutomataScriptSystem: +0x28 cISCLua is null (the original crashes)")
    }

    /// Creates the built-in 'vehicle' and 'pedestrian' automata groups and sets each one's class ID.
    /// A null group would be dereferenced, so both creations are assumed to succeed.
    pub fn create_default_occupant_groups(&self) {
        let v = self.create_occupant_group(&EngineString::from_str("vehicle"), 0x4002, true);
        v.expect("CreateOccupantGroup(vehicle) null: the original crashes").class_id.set(0x896e714a);
        let p = self.create_occupant_group(&EngineString::from_str("pedestrian"), 0x4001, true);
        p.expect("CreateOccupantGroup(pedestrian) null: the original crashes").class_id.set(0x896e75af);
    }

    /// Removes all controller templates; the map drops each one as it is cleared.
    pub fn clear_templates(&self) {
        self.controller_templates.borrow_mut().clear();
    }

    /// Drops the references held by the occupant-group containers (name map, automata map, id map and ordered list), then empties each container. Each container's single reference is its `Rc`.
    pub fn clear_occupant_groups(&self) {
        self.occupant_groups_by_name.borrow_mut().clear();
        self.automata_groups.borrow_mut().clear();
        self.occupant_groups_by_id.borrow_mut().clear();
        self.special_filter_groups.borrow_mut().clear();
    }

    /// Writes version 1 as a u16 and returns whether the stream reports no error.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        !s.get_error()
    }

    /// Reads a u16 version. Returns false unless it is 1; otherwise returns whether the stream reports no error. The version starts at 0, so a failed read does not use uninitialized data.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), ::av_lib::load_save_help::LoadError> {
        use ::av_lib::load_save_help::LoadError;
        let mut version: u16 = 0;
        s.get_uint16(&mut version);
        if version != 1 {
            return Err(LoadError::UnsupportedVersion { expected: 1, got: u32::from(version) });
        }
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }

    /// Boolean form of [`Self::read_checked`] for the stream contract.
    pub fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    /// Accepts any message and returns true. The message is expected to be non-null.
    pub fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        msg.get_type();
        true
    }

    /// Returns true for messages of type 0x87163754.
    pub fn do_message_2(&self, msg: &av_win::message::Message) -> bool {
        msg.msg_type == DO_MESSAGE_TYPE
    }

    /// Looks up an automata group by name.
    pub fn get_automata_group_by_name(&self, name: &EngineString) -> Option<Rc<OccupantGroupTemplate>> {
        self.automata_groups.borrow().get(name.as_str()).cloned()
    }

    /// Known quirk kept: looks up by id through the occupant-group lookup, not the automata-group map.
    pub fn get_automata_group_by_id(&self, id: u32) -> Option<Rc<OccupantGroupTemplate>> {
        self.get_occupant_group_by_id(id)
    }

    /// Looks up a controller template by name.
    pub fn get_controller_template(&self, name: &EngineString) -> Option<Rc<tControllerTemplate>> {
        self.controller_templates.borrow().get(name.as_str()).cloned()
    }

    /// Looks up an occupant group by name.
    pub fn get_occupant_group_by_name(&self, name: &EngineString) -> Option<Rc<OccupantGroupTemplate>> {
        self.occupant_groups_by_name.borrow().get(name.as_str()).cloned()
    }

    /// Looks up an occupant group by id.
    pub fn get_occupant_group_by_id(&self, id: u32) -> Option<Rc<OccupantGroupTemplate>> {
        self.occupant_groups_by_id.borrow().get(&id).cloned()
    }

    /// Creates an occupant group with the given name, id and automata flag. Returns None, discarding the error text, if the name is already taken; the new group is dropped.
    /// Otherwise the group is registered by name and, when `automata` is set, also in the automata map. Id 0 is appended to the ordered list; other ids are registered unless already present.
    /// References taken for an already-present name or id are dropped rather than leaked. Map inserts use `UnorderedMap::insert`.
    pub fn create_occupant_group(
        &self,
        name: &EngineString,
        id: u32,
        automata: bool,
    ) -> Option<Rc<OccupantGroupTemplate>> {
        let g = Rc::new(OccupantGroupTemplate::new());
        g.group_id.set(id);
        if !self.occupant_groups_by_name.borrow_mut().insert(name.as_str().to_string(), g.clone()) {
            return None;
        }
        if automata {
            self.automata_groups.borrow_mut().insert(name.as_str().to_string(), g.clone());
        }
        if id == 0 {
            self.special_filter_groups.borrow_mut().push(g.clone());
        } else {
            self.occupant_groups_by_id.borrow_mut().insert(id, g.clone());
        }
        Some(g)
    }

    /// Opens the Lua scripting interface if it is not already present. Registers the `print` and `dofile_from_resource` functions, sets `IN_GAME`, `FINAL_RELEASE` and `MASTER_RELEASE` to 1.0, and sets `BETA_BUILD` and `MASTER_DEBUG` to nil. Returns true.
    pub fn init_scripts(&self) -> bool {
        if self.lua.borrow().is_none() {
            let lua = gzcom_create_sclua();
            *self.lua.borrow_mut() = lua;
            self.lua().open(126);
        }
        let lua = self.lua();
        // Register(LUAExtension_print, "print"), Register(LUAExtension_dofile_from_resource, ...).
        register_sclua_help_extensions(&*lua);
        lua.push_number(1.0);
        lua.set_global("_IN_GAME");
        lua.push_number(1.0);
        lua.set_global("_FINAL_RELEASE");
        lua.push_number(1.0);
        lua.set_global("_MASTER_RELEASE");
        lua.push_nil();
        lua.set_global("_BETA_BUILD");
        lua.push_nil();
        lua.set_global("_MASTER_DEBUG");
        true
    }

    /// For each controller template of the linkable types, in map order, clears its linked-group list. Then, for each queued group name from front to back, looks up the group and records its id on the template. Clears the name queue and returns true.
    pub fn link_controller_templates(&self) -> bool {
        let templates: Vec<Rc<tControllerTemplate>> = self.controller_templates.borrow().values().cloned().collect();
        for t in templates {
            let t: &ControllerTemplateRecord = &t;
            if t.controller_type == CONTROLLER_TYPE_LINKED_A || t.controller_type == CONTROLLER_TYPE_LINKED_B {
                let (groups, names) = template_link_lists(t);
                groups.borrow_mut().clear();
                // The walk, then the list's clear: nothing reads the list in between.
                let list = std::mem::take(&mut *names.borrow_mut());
                for name in &list {
                    if let Some(g) = self.get_automata_group_by_name(name) {
                        groups.borrow_mut().push(g.group_id.get());
                    }
                }
            }
        }
        true
    }

    /// The group a `__group_handle` userdata refers to.
    /// Unlike the original game, the Lua trait returns a u32, but the userdata stores a 64-bit word.
    /// The handle is matched against the low 32 bits of the groups in the name map, and a handle that
    /// matches no group gives no parent. Changing the trait would break its other implementors.
    fn group_from_handle(&self, handle: u32) -> Option<Rc<OccupantGroupTemplate>> {
        if handle == 0 {
            return None;
        }
        self.occupant_groups_by_name
            .borrow()
            .values()
            .find(|g| (Rc::as_ptr(g) as usize).trunc::<u32>() == handle)
            .cloned()
    }

    /// Resolves parent links and group handles between occupant groups. Returns true; an empty map returns true immediately.
    /// 1. For groups holding a Lua reference: fetch the referenced table. If it has a `__group_handle` field, set the group's parent to that handle's group and pop the field. Then unref and clear the reference.
    /// 2. The same for the second reference, but the table's `__group_handle` is set to nil.
    /// 3. If the name queue is non-empty, each name found with a nonzero id pushes that id onto the back of a second id list. The name queue is cleared, even when empty.
    pub fn link_occupant_groups(&self) -> bool {
        let groups: Vec<Rc<OccupantGroupTemplate>> = self.occupant_groups_by_name.borrow().values().cloned().collect();
        if groups.is_empty() {
            return true;
        }
        for g in &groups {
            let r = g.value_a2.get().cast_signed();
            if r != -2 {
                let lua = self.lua();
                lua.get_ref(i32::from(r));
                if !lua.is_nil(-1) {
                    let t = i32::from(lua.get_top().trunc::<i16>());
                    if lua.is_table(t) && ::av_lib::lua_help::LuaHelp::get_field(&*lua, "__group_handle", t) {
                        let h = lua.to_user_tag(-1);
                        *g.parent.borrow_mut() = self.group_from_handle(h);
                        lua.pop(1);
                    }
                    lua.pop(1);
                }
                lua.unref(i32::from(g.value_a2.get().cast_signed()));
                g.value_a2.set(0xfffe);
            }
        }
        for g in &groups {
            let r = g.value_a0.get().cast_signed();
            if r != -2 {
                let lua = self.lua();
                lua.get_ref(i32::from(r));
                if !lua.is_nil(-1) {
                    let t = i32::from(lua.get_top().trunc::<i16>());
                    if lua.is_table(t) {
                        lua.push_string("__group_handle");
                        lua.push_nil();
                        lua.raw_set(t);
                    }
                    lua.pop(1);
                }
                lua.unref(i32::from(g.value_a0.get().cast_signed()));
                g.value_a0.set(0xfffe);
            }
        }
        for g in &groups {
            let names = std::mem::take(&mut *g.rz_strings.borrow_mut());
            for name in &names {
                let found = self.occupant_groups_by_name.borrow().get(name.as_str()).cloned();
                if let Some(other) = found {
                    let id = other.group_id.get();
                    if id != 0 {
                        g.uint_list_a8.borrow_mut().push(id);
                    }
                }
            }
        }
        true
    }

    /// Rebuilds the drive-command key map. Clears it, loads the key-binding resource and an accelerator from it, then maps up to 8 keys for each of commands 0 to 13 (unique keys). Releases both objects. Returns true even when either is missing.
    pub fn import_drive_command_key_map(&self) -> bool {
        self.drive_commands.borrow_mut().clear();
        if let Some(accel) = load_drive_key_accelerator() {
            for cmd in 0u32..13 {
                let mut keys = Vec::with_capacity(8);
                let n = accel.get_keys_for_accelerator(cmd, &mut keys, 8);
                for &k in keys.iter().take(n as usize) {
                    self.drive_commands.borrow_mut().insert(k, Automaton_ePlayerDriveCommand(cmd));
                }
            }
        }
        true
    }

    /// Reads the `track_buildings` Lua table. Numbers are taken as ids, strings are parsed as hex and truncated to 32 bits, and other values are skipped. Nonzero ids are appended to the track building list. Returns true.
    pub fn import_track_building_groups(&self) -> bool {
        let lua = self.lua();
        let mut t = sclua_table_ref_named(lua.clone(), "track_buildings");
        sclua_table_ref_begin(&mut t);
        while !t.at_end {
            let id: u32 = if lua.is_number(-1) {
                lua.to_uint32(-1)
            } else if lua.is_string(-1) {
                // A string with an embedded NUL reads as empty here.
                let c = CString::new(lua.to_string(-1).unwrap_or_default()).unwrap_or_default();
                av_core::cstr::strtoul(c.as_bytes(), 16).0.trunc::<u32>()
            } else {
                0
            };
            if id != 0 {
                self.track_building_groups.borrow_mut().push(id);
            }
            sclua_table_ref_next(&mut t);
        }
        true
    }

    /// Reads the 18 float fields of the airplane table at `idx` into the params, in order. Does nothing if the table reference is invalid or `idx` is -1. Returns true.
    pub fn import_airplane_params(&self, idx: i32, p: &mut AutomataDriveParams) -> bool {
        const FIELDS: [&str; 18] = [
            "Mass",
            "WingArea",
            "TakeOffSpeed",
            "MaxSpeed",
            "ElevatorMax",
            "ElevatorChangeRate",
            "AileronMax",
            "AileronChangeRate",
            "RudderMax",
            "RudderChangeRate",
            "ThrottleMax",
            "ThrottleChangeRate",
            "FlapsMax",
            "FlapsChangeRate",
            "StallAngle",
            "LiftFactorLevelFlight",
            "LiftFactorMaxClimb",
            "LiftFactorFullStall",
        ];
        let t = ::av_lib::lua_help::LuaTableRef::new(self.lua(), idx);
        if !t.at_end {
            for (i, name) in FIELDS.iter().enumerate() {
                if t.index == -1 {
                    break;
                }
                ::av_lib::lua_help::LuaHelp::read_table_field_f32(&*t.lua, name, &mut p.f[i], t.index);
            }
        }
        true
    }
}

// ---------------------------------------------------------------------------------------------
// R8-O0-15: Shutdown, the template importers, ImportSingleOccupantGroup and FinalRelease.
// ---------------------------------------------------------------------------------------------

use framework::cast::*;
use framework::x86::cvttsd2si64;

/// Looks up the game data registry service through the framework. Returns None without a framework, without the service, or when its interface cannot be cast to the registry trait object. Other registry users in the crate can use this too.
pub(crate) fn gdr_service() -> Option<Rc<dyn GameDataRegistryInterface>> {
    av_iface::services::ctx().try_game_data_registry()
}

/// Adds a named node to the game data registry. Returns 0 when the owner or registry is absent.
/// The parent entry is the root entry; if a parent object is given, its entry id is used instead (0 if it has none). The child entry is then added with the name, parent, priority and data.
pub fn gdr_add_node(
    gdr: &dyn GameDataRegistryInterface,
    owner: Option<&Rc<dyn Object>>,
    name: &str,
    parent: Option<&Rc<dyn Object>>,
    prio: i32,
    child_data: *mut c_void,
) -> u64 {
    let Some(owner) = owner else { return 0 };
    let mut entry = gdr.get_root_node_entry();
    if let Some(p) = parent {
        entry = gdr.get_entry_id(Some(p));
        if entry == 0 {
            return 0;
        }
    }
    gdr.add_child_entry(Some(owner), name, entry, prio, child_data)
}

/// Adds a value entry to the game data registry. Returns 0 without a registry. The parent is the root entry or, with an owner, the owner's entry id (0 returns 0). The child is added with priority `prio | 1`.
pub fn gdr_add_value(
    gdr: &dyn GameDataRegistryInterface,
    value_data: *mut c_void,
    name: &str,
    f: GameDataRegistry_ValueCallFn,
    owner: Option<&Rc<dyn Object>>,
    prio: i32,
    ctx: *mut c_void,
) -> u64 {
    let mut entry = gdr.get_root_node_entry();
    if let Some(o) = owner {
        entry = gdr.get_entry_id(Some(o));
    }
    if entry == 0 {
        return 0;
    }
    gdr.add_child_entry_call(value_data, name, f, entry, prio | 1, ctx)
}

macro_rules! gdr_call_adapter {
    ($name:ident, $f:ident) => {
        /// The `GameDataRegistryInterface` call entry for the static of the same name (the original
        /// registers the static itself; the parameter sets are not null-checked).
        fn $name(
            d: *mut c_void,
            i: Option<&Rc<dyn CommandParameterSetInterface>>,
            o: Option<&Rc<dyn CommandParameterSetInterface>>,
            g: &dyn GameDataRegistryInterface,
        ) -> bool {
            AutomataScriptSystem::$f(d, &**i.expect("in set"), &**o.expect("out set"), g)
        }
    };
}
gdr_call_adapter!(gdr_call_create_automaton, s_create_automaton);
gdr_call_adapter!(gdr_call_create_controller, s_create_controller);
gdr_call_adapter!(gdr_call_attach_controller, s_attach_controller);
gdr_call_adapter!(gdr_call_attach_controller_group, s_attach_controller_group);
gdr_call_adapter!(gdr_call_detach_controller, s_detach_controller);
gdr_call_adapter!(gdr_call_detach_controller_group, s_detach_controller_group);
gdr_call_adapter!(gdr_call_get_source_building_count, s_get_source_building_count);

impl AutomataScriptSystem {
    /// Creates a controller template of the given type under `name` and stores it in the controller map. Returns None if creation fails.
    /// If the name is already present, the new template is dropped, the error text is built and discarded, and None is returned.
    pub fn create_controller_template(&self, name: &EngineString, ty: u32) -> Option<Rc<tControllerTemplate>> {
        let t = create_template_instance(name, ty)?;
        if self.controller_templates.borrow_mut().insert(name.as_str().to_string(), t.clone()) { Some(t) } else { None }
    }

    /// The template in `controller_templates` by name, mutable: the importers write it in place
    /// (the original writes through the pointer the map holds). During the import only the map
    /// holds it.
    fn with_template_mut<R>(&self, name: &str, f: impl FnOnce(&mut ControllerTemplateRecord) -> R) -> R {
        let mut map = self.controller_templates.borrow_mut();
        let rc = map.get_mut(name).expect("tControllerTemplate of +0xc8");
        let t = Rc::get_mut(rc).expect("tControllerTemplate shared while importing");
        f(t)
    }

    /// GetControllerTemplate(name), else CreateControllerTemplate(name, type). A template of another
    /// type is kept (the original only builds and discards "Couldn't create <kind> template \"%s\",
    /// it already exists of type %d!").
    fn get_or_create_template(&self, name: &EngineString, ty: u32) -> Option<Rc<tControllerTemplate>> {
        match self.get_controller_template(name) {
            None => self.create_controller_template(name, ty),
            Some(t) => Some(t),
        }
    }

    /// Runs the import steps shared by the attractor and generator importers, in order, after the group name list.
    fn import_template_common(&self, idx: i32, t: &mut ControllerTemplateRecord) {
        self.import_time_of_day_curve(idx, t);
        self.import_calendar_field(idx, t);
        let mut behaviors = Vec::new();
        self.import_behavior_table(idx, &mut behaviors);
        t.behavior_templates = behaviors.into_iter().map(Rc::new).collect();
        self.import_effect_trigger_list(idx, t);
        self.import_controller_lifetime(idx, t);
        self.import_lot_flags(idx, t);
        self.import_sfx_list(idx, t);
        self.import_ignore_state_list(idx, t);
    }

    /// Initializes the system once; returns true if already initialized.
    /// Registers the system as a tickable object, creates the default occupant groups, resets a second state field to zero, and runs the scripts.
    /// Then registers the `automata` node and its seven functions in the game data registry, with priority 0: `create_automaton`, `create_controller`, `attach_controller`, `attach_controller_group`, `detach_controller`, `detach_controller_group` and `get_source_building_count`. Marks the system initialized and returns true.
    pub fn init(&self) -> bool {
        if self.initialized() {
            return true;
        }
        if let Some(atm) = ::av_lib::sl_accessor::atm_typed() {
            let atm = &atm;
            atm.add_tickable_object(Some(&self.target2()), 0xc0);
        }
        self.create_default_occupant_groups();
        self.put_flag_30(false);
        self.execute_scripts();
        let ctx = std::ptr::from_ref::<Self>(self) as *mut c_void;
        if let Some(gdr) = gdr_service() {
            gdr_add_node(&*gdr, self.as_unknown().as_ref(), "automata", None, 0, std::ptr::null_mut());
        }
        let calls: [(&str, GameDataRegistry_ValueCallFn); 7] = [
            ("create_automaton", gdr_call_create_automaton),
            ("create_controller", gdr_call_create_controller),
            ("attach_controller", gdr_call_attach_controller),
            ("attach_controller_group", gdr_call_attach_controller_group),
            ("detach_controller", gdr_call_detach_controller),
            ("detach_controller_group", gdr_call_detach_controller_group),
            ("get_source_building_count", gdr_call_get_source_building_count),
        ];
        for (name, f) in calls {
            if let Some(gdr) = gdr_service() {
                gdr_add_value(&*gdr, f as *mut c_void, name, f, self.as_unknown().as_ref(), 0, ctx);
            }
        }
        self.put_initialized(true);
        true
    }

    /// The interface lookup (1) of the system (its Object face), as AddNode/AddValue take it:
    /// [`Object::query_rc`] below (the Rc clone stands in for the reference-count increment).
    fn as_unknown(&self) -> Option<Rc<dyn Object>> {
        // self handle: the object's `Rc` as its Object face
        self.me.upgrade().map(|m| m as Rc<dyn Object>)
    }

    /// The message target 2 face that the automata tick uses: the object itself (its
    /// `framework::message2::MessageTarget2Interface` impl below).
    fn target2(&self) -> framework::message2::TargetRef {
        self.me.upgrade().expect("cSC4AutomataScriptSystem alive") as framework::message2::TargetRef
    }

    /// Does nothing unless initialized; returns true in that case.
    /// Otherwise removes this system's registry entry, unregisters it as a tickable object, closes and releases the Lua interface, clears the templates and occupant groups, and marks the system uninitialized. Returns true.
    pub fn shutdown(&self) -> bool {
        if !self.initialized() {
            return true;
        }
        if let Some(gdr) = gdr_service() {
            // The interface lookup (1) of this, RemoveChildEntry, Release of the QI's
            // reference (the Rc drop).
            let unknown = self.as_unknown();
            gdr.remove_child_entry(unknown.as_ref());
        }
        if let Some(atm) = ::av_lib::sl_accessor::atm_typed() {
            let atm = &atm;
            atm.remove_tickable_object(Some(&self.target2()), 0xc0);
        }
        let lua = self.lua.borrow().clone();
        if let Some(lua) = lua {
            lua.close();
            *self.lua.borrow_mut() = None;
        }
        self.clear_templates();
        self.clear_occupant_groups();
        self.put_initialized(false);
        true
    }

    /// Shuts the system down, then destroys it. Here the drop of the `Rc` does the destroying.
    pub fn final_release(&self) {
        self.shutdown();
    }

    /// Imports the `attractor` Lua table. Each key is a template name and each value a sub-table. The template is looked up or created as an attractor and gets its name and `radius`.
    /// Its strength curve: without `strength`, the points are (0, 100) and (radius, 0). With an array v of n >= 2 values, the points are (`x_i`, v[i]), with x accumulated in f32 steps of radius / (n - 1). Otherwise the points are (0, v[0]) and (radius, v[0]).
    /// Then reads the group names, the common fields, `exclusive_radius` (default 0) and `max_count` (default 0). Returns true.
    /// If a generator template already has that name, only the base fields are written; the attractor fields are discarded.
    pub fn import_attractor_templates(&self) -> bool {
        let lua = self.lua();
        let mut t = sclua_table_ref_named(lua.clone(), "attractor");
        sclua_table_ref_begin(&mut t);
        while !t.at_end {
            let key = lua.to_string(-2).unwrap_or_default();
            let name = EngineString::from_str(&key);
            let r = LuaTableRef::new(lua.clone(), -1).index;
            if self.get_or_create_template(&name, CONTROLLER_TYPE_LINKED_B).is_some() {
                self.with_template_mut(name.as_str(), |template| {
                    template.name.copy_from(&name);
                    LuaHelp::read_table_field_f32(&*lua, "radius", &mut template.radius, r);
                    let radius = template.radius;
                    let mut pts: Vec<GridPoint<f32>> = Vec::new();
                    if LuaHelp::get_field(&*lua, "strength", r) {
                        let mut v: Vec<f32> = Vec::new();
                        LuaHelp::read_table_as_array_f32(&*lua, &mut v, -1);
                        let n = v.len().trunc::<u32>();
                        if n >= 2 {
                            let step = radius / (n - 1).to_f32_lossy();
                            let mut x = 0.0f32;
                            for &y in &v {
                                pts.push(GridPoint { x, y });
                                x += step;
                            }
                        } else {
                            let y0 = *v.first().expect("strength = {}: the original reads a null vector");
                            pts.push(GridPoint { x: 0.0, y: y0 });
                            pts.push(GridPoint { x: radius, y: y0 });
                        }
                        lua.pop(1);
                    } else {
                        pts.push(GridPoint { x: 0.0, y: f32::from_bits(0x42c80000) });
                        pts.push(GridPoint { x: radius, y: 0.0 });
                    }
                    if let Some(crate::automata_controller::ControllerTemplateExt::Attractor(ext)) =
                        template.ext.as_mut()
                    {
                        ext.response_curve.set_response_curve_data(&pts);
                        self.import_automata_group_name_list(r, &mut ext.group_names.borrow_mut());
                    }
                    self.import_template_common(r, template);
                    template.exclusion_radius = 0.0;
                    LuaHelp::read_table_field_f32(&*lua, "exclusive_radius", &mut template.exclusion_radius, r);
                    if !LuaHelp::read_table_field_u32(&*lua, "max_count", &mut template.capacity, r) {
                        template.capacity = 0;
                    }
                });
            }
            sclua_table_ref_next(&mut t);
        }
        lua.pop(1);
        true
    }

    /// Imports the `generator` Lua table, which works like the attractor import: name, group names, common fields, and `exclusive_radius` (default 0).
    /// `radius`: a table supplies the first two values (a short table is not guarded against). A number sets both.
    /// The first present of `population_pct` (kind 2), `occupancy_pct` (kind 1) or `count` (kind 0) sets the value and kind. If none is present, both are 0.
    /// Then `max_count` (default 0), `rate`, `rate_scale` (default 0), `event` (default 0), `random_chance` (default 1.0), `lifetime_count` (default 0), and the `group_count` range (default (1, 1)).
    /// `priority` is a byte: 25 when missing, otherwise the value capped at 255. Returns true.
    pub fn import_generator_templates(&self) -> bool {
        use crate::automata_controller::GeneratorTemplateExt;
        fn gen_ext(t: &mut ControllerTemplateRecord) -> Option<&mut GeneratorTemplateExt> {
            match t.ext.as_mut() {
                Some(crate::automata_controller::ControllerTemplateExt::Generator(g)) => Some(g),
                _ => None,
            }
        }
        let lua = self.lua();
        let mut t = sclua_table_ref_named(lua.clone(), "generator");
        sclua_table_ref_begin(&mut t);
        while !t.at_end {
            let key = lua.to_string(-2).unwrap_or_default();
            let name = EngineString::from_str(&key);
            let r = LuaTableRef::new(lua.clone(), -1).index;
            if self.get_or_create_template(&name, CONTROLLER_TYPE_LINKED_A).is_some() {
                self.with_template_mut(name.as_str(), |template| {
                    template.name.copy_from(&name);
                    if let Some(g) = gen_ext(template) {
                        self.import_automata_group_name_list(r, &mut g.group_names.borrow_mut());
                    }
                    self.import_template_common(r, template);
                    template.exclusion_radius = 0.0;
                    LuaHelp::read_table_field_f32(&*lua, "exclusive_radius", &mut template.exclusion_radius, r);
                    if LuaHelp::get_field(&*lua, "radius", r) {
                        let (a, b) = if lua.is_table(-1) {
                            let mut v: Vec<f32> = Vec::new();
                            LuaHelp::read_table_as_array_f32(&*lua, &mut v, -1);
                            let a = *v.first().expect("radius = {}: the original reads a null vector");
                            let b = *v.get(1).expect("radius = {x}: the original reads past the vector");
                            (a, b)
                        } else {
                            let x = lua.to_number(-1).to_f32_lossy();
                            (x, x)
                        };
                        template.radius = a;
                        if let Some(g) = gen_ext(template) {
                            g.radius = b;
                        }
                        lua.pop(1);
                    }
                    let mut amount = (0.0f32, 0u32);
                    for (field, kind) in [("population_pct", 2u32), ("occupancy_pct", 1), ("count", 0)] {
                        if LuaHelp::get_field(&*lua, field, r) {
                            amount = (lua.to_number(-1).to_f32_lossy(), kind);
                            lua.pop(1);
                            break;
                        }
                    }
                    if let Some(g) = gen_ext(template) {
                        (g.amount, g.amount_kind) = amount;
                    }
                    if !LuaHelp::read_table_field_u32(&*lua, "max_count", &mut template.capacity, r) {
                        template.capacity = 0;
                    }
                    let Some(g) = gen_ext(template) else { return };
                    LuaHelp::read_table_field_f32(&*lua, "rate", &mut g.rate, r);
                    let mut scale = 0u32;
                    LuaHelp::read_table_field_u32(&*lua, "rate_scale", &mut scale, r);
                    g.rate_scale = scale;
                    let mut event = 0u32;
                    if !LuaHelp::read_table_field_u32(&*lua, "event", &mut event, r) {
                        event = 0;
                    }
                    g.event = event;
                    if !LuaHelp::read_table_field_f32(&*lua, "random_chance", &mut g.random_chance, r) {
                        g.random_chance = 1.0;
                    }
                    g.lifetime_automata_count = 0;
                    LuaHelp::read_table_field_u32(&*lua, "lifetime_count", &mut g.lifetime_automata_count, r);
                    let mut range = [1i32, 1i32];
                    LuaHelp::read_table_range_i32(&*lua, "group_count", &mut range, r);
                    (g.range_min, g.range_max) = (range[0], range[1]);
                    let mut prio = 0u32;
                    g.priority = if !LuaHelp::read_table_field_u32(&*lua, "priority", &mut prio, r) {
                        25
                    } else if prio > 254 {
                        255
                    } else {
                        prio.trunc::<u8>()
                    };
                });
            }
            sclua_table_ref_next(&mut t);
        }
        lua.pop(1);
        true
    }

    /// A number (`ToNumber`, `(long)` truncation stored in an int) or else a hex string (strtoul(s, 0,
    /// 16)) at -1: "`group_id`" and "`class_id`" of `ImportSingleOccupantGroup`.
    fn number_or_hex(lua: &dyn LuaInterface) -> u32 {
        if lua.is_number(-1) {
            cvttsd2si64(lua.to_number(-1)).trunc::<u32>()
        } else {
            strtoul16(&lua.to_string(-1).unwrap_or_default())
        }
    }

    /// Reads one occupant group from the table at `idx`. Gets the group by name or creates it, with the id from `group_id` (a number or hex string, default 0). Returns None if creation fails.
    /// `percentage` defaults to 1.0. `controllers` names whose template exists are appended to the controller list; otherwise the list is cleared. `models` is read as a GUID table, and cleared if missing.
    /// The anims list is cleared, then each `anims` entry is inserted as name to number or hex string (0 for anything else), keeping the first for a repeated key.
    /// `_parent` replaces the stored reference to the parent value. `class_id` defaults to 0.
    /// Stores a `__group_handle` userdata for the group in the table and releases the previous group reference. Takes a new reference to the table and returns the group.
    pub fn import_single_occupant_group(&self, name: &EngineString, idx: i16) -> Option<Rc<OccupantGroupTemplate>> {
        let lua = self.lua();
        let a3 = i32::from(idx);
        let mut id = 0u32;
        if LuaHelp::get_field(&*lua, "group_id", a3) {
            id = Self::number_or_hex(&*lua);
            lua.pop(1);
        }
        let found = self.occupant_groups_by_name.borrow().get(name.as_str()).cloned();
        let g = match found {
            Some(g) => g,
            None => self.create_occupant_group(name, id, false)?,
        };
        if LuaHelp::get_field(&*lua, "percentage", a3) {
            let p = lua.to_number(-1).to_f32_lossy();
            g.include_probability.set(p);
            lua.pop(1);
        } else {
            g.include_probability.set(1.0);
        }
        if LuaHelp::get_field(&*lua, "controllers", a3) {
            let mut v: Vec<String> = Vec::new();
            LuaHelp::read_table_as_array_string(&*lua, &mut v, -1);
            for s in &v {
                if let Some(t) = self.get_controller_template(&EngineString::from_str(s)) {
                    g.controllers.borrow_mut().push(t);
                }
            }
            lua.pop(1);
        } else {
            g.controllers.borrow_mut().clear();
        }
        if LuaHelp::get_field(&*lua, "models", a3) {
            self.read_guid_table(-1, &mut g.persist_keys.borrow_mut());
            lua.pop(1);
        } else {
            g.persist_keys.borrow_mut().clear();
        }
        let anims = LuaHelp::get_field(&*lua, "anims", a3);
        g.anim_offsets.borrow_mut().clear();
        if anims {
            let mut r = LuaTableRef::new(lua.clone(), -1);
            sclua_table_ref_begin(&mut r);
            while !r.at_end {
                let key = lua.to_string(-2).unwrap_or_default();
                let v = if lua.is_number(-1) {
                    cvttsd2si64(lua.to_number(-1)).trunc::<u32>()
                } else if lua.is_string(-1) {
                    strtoul16(&lua.to_string(-1).unwrap_or_default())
                } else {
                    0
                };
                g.anim_offsets.borrow_mut().insert(key, v);
                sclua_table_ref_next(&mut r);
            }
            lua.pop(1);
        }
        if LuaHelp::get_field(&*lua, "_parent", a3) {
            if g.value_a2.get().cast_signed() != -2 {
                lua.unref(i32::from(g.value_a2.get().cast_signed()));
            }
            g.value_a2.set(lua.ref_(0).trunc::<u16>());
        }
        if LuaHelp::get_field(&*lua, "class_id", a3) {
            let c = Self::number_or_hex(&*lua);
            g.class_id.set(c);
            lua.pop(1);
        } else {
            g.class_id.set(0);
        }
        lua.push_string("__group_handle");
        lua.push_user_data(Rc::as_ptr(&g) as *mut c_void, 0);
        lua.raw_set(a3);
        if g.value_a0.get().cast_signed() != -2 {
            lua.unref(i32::from(g.value_a0.get().cast_signed()));
        }
        lua.push_value(a3);
        g.value_a0.set(lua.ref_(0).trunc::<u16>());
        Some(g)
    }
}

/// Destructor: the maps and lists are freed. The groups are dropped through their `Rc`s, and the Lua interface reference is released.
impl Object for AutomataScriptSystem {
    // The interface lookup hands out this object under these interface IDs, each with a reference-count increment:
    // 0x452294aa (message target 2), 1, 0xe4fda3d4 (serializable), and 0x8a1b6647 (the automata script system itself).
    // 0xe98b2f57 (message target) is not offered: no trait exists for it yet and no caller requests it.
    framework::interfaces! { AutomataScriptSystem {
        dyn framework::message2::MessageTarget2Interface,
        dyn Object,
        dyn Serializable,
        dyn AutomataScriptSystemInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // AddRef increments the reference count and returns the new count.
            framework::refcount::Op::AddRef => {
                let v = self.ref_count().wrapping_add(1);
                self.put_ref_count(v);
                v.cast_unsigned()
            }
            // Release decrements the count when it is 2 or more (unsigned comparison) and returns the new count. Otherwise it calls FinalRelease, which frees the object once the owner's last Rc is dropped, and returns 0 with the count left unchanged.
            framework::refcount::Op::Release => {
                let n = self.ref_count().cast_unsigned();
                if n >= 2 {
                    let v = n - 1;
                    self.put_ref_count(v.cast_signed());
                    return v;
                }
                self.final_release();
                0
            }
            framework::refcount::Op::Get => self.ref_count().cast_unsigned(),
        }
    }
}

/// The serializable subobject: thunks of Write/Read/GetCLSID.
impl Serializable for AutomataScriptSystem {
    fn write(&self, ostream: &dyn OStream) -> bool {
        AutomataScriptSystem::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        AutomataScriptSystem::read(self, istream)
    }
    fn get_gzclsid(&self) -> u32 {
        AutomataScriptSystem::get_gzclsid(self)
    }
}

/// Each slot of the interface forwards to the inherent method of the same name.
impl AutomataScriptSystemInterface for AutomataScriptSystem {
    fn init(&self) -> bool {
        AutomataScriptSystem::init(self)
    }
    fn shutdown(&self) -> bool {
        AutomataScriptSystem::shutdown(self)
    }
    fn get_automata_group_map(&self) -> std::cell::Ref<'_, UnorderedMap<String, Rc<OccupantGroupTemplate>>> {
        AutomataScriptSystem::get_automata_group_map(self)
    }
    fn get_automata_group_by_name(&self, name: &EngineString) -> Option<Rc<OccupantGroupTemplate>> {
        AutomataScriptSystem::get_automata_group_by_name(self, name)
    }
    fn get_automata_group_by_id(&self, id: u32) -> Option<Rc<OccupantGroupTemplate>> {
        AutomataScriptSystem::get_automata_group_by_id(self, id)
    }
    fn get_occupant_group_name_map(&self) -> std::cell::Ref<'_, UnorderedMap<String, Rc<OccupantGroupTemplate>>> {
        AutomataScriptSystem::get_occupant_group_name_map(self)
    }
    fn get_occupant_group_id_map(&self) -> std::cell::Ref<'_, UnorderedMap<u32, Rc<OccupantGroupTemplate>>> {
        AutomataScriptSystem::get_occupant_group_id_map(self)
    }
    fn get_special_filter_occupant_groups(&self) -> std::cell::Ref<'_, Vec<Rc<OccupantGroupTemplate>>> {
        AutomataScriptSystem::get_special_filter_occupant_groups(self)
    }
    fn get_occupant_group_by_name(&self, name: &EngineString) -> Option<Rc<OccupantGroupTemplate>> {
        AutomataScriptSystem::get_occupant_group_by_name(self, name)
    }
    fn get_occupant_group_by_id(&self, id: u32) -> Option<Rc<OccupantGroupTemplate>> {
        AutomataScriptSystem::get_occupant_group_by_id(self, id)
    }
    fn create_occupant_group(
        &self,
        name: &EngineString,
        id: u32,
        create_if_missing: bool,
    ) -> Option<Rc<OccupantGroupTemplate>> {
        AutomataScriptSystem::create_occupant_group(self, name, id, create_if_missing)
    }
    fn get_drive_command(&self, id: u32) -> Automaton_ePlayerDriveCommand {
        AutomataScriptSystem::get_drive_command(self, id)
    }
    fn get_controller_template_map(&self) -> std::cell::Ref<'_, UnorderedMap<String, Rc<tControllerTemplate>>> {
        AutomataScriptSystem::get_controller_template_map(self)
    }
    fn create_controller_template(&self, name: &EngineString, template_type: u32) -> Option<Rc<tControllerTemplate>> {
        AutomataScriptSystem::create_controller_template(self, name, template_type)
    }
    fn get_controller_template(&self, name: &EngineString) -> Option<Rc<tControllerTemplate>> {
        AutomataScriptSystem::get_controller_template(self, name)
    }
    fn get_track_building_groups(&self) -> std::cell::Ref<'_, Vec<u32>> {
        AutomataScriptSystem::get_track_building_groups(self)
    }
    fn write(&self, ostream: &dyn OStream) -> bool {
        AutomataScriptSystem::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        AutomataScriptSystem::read(self, istream)
    }
    fn get_gzclsid(&self) -> i32 {
        AutomataScriptSystem::get_gzclsid(self).cast_signed()
    }
    /// Calls `GetType` on the message (result unused) and returns true. A null message is not guarded and would crash.
    /// This face takes the `framework::message` type, so the inherent `do_message` body is repeated here.
    fn do_message(&self, message: Option<&Rc<dyn Message2>>) -> bool {
        message.expect("DoMessage(nullptr): the original crashes").get_type();
        true
    }
    fn do_message_2(&self, out_message: &mut Message) -> bool {
        AutomataScriptSystem::do_message_2(self, out_message)
    }
}

impl framework::message2::MessageTarget2Interface for AutomataScriptSystem {
    fn as_unknown(&self) -> Option<std::rc::Rc<dyn framework::Object>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn framework::Object>)
    }
    /// The message target 2 face, a thunk to the message handler above.
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        AutomataScriptSystem::do_message(self, msg)
    }
}

impl Drop for AutomataScriptSystem {
    fn drop(&mut self) {
        self.lua.borrow_mut().take();
    }
}

/// The script-engine CLSID, given as -367999838 (0xea10c4a2). `InitScripts` asks COM for it twice.
pub const CLSID_SCLUA_INTERPRETER: u32 = 0xea10_c4a2;

/// Gets the Lua script class from COM's class-object factory and takes its `ISCLua` face, storing it in the owning Rc. `GetClassObject`'s reference is released once the Rc holds the object. Shutdown and `ExecuteScripts` drop the Rc.
/// Returns None when there is no framework or no director creates the class. In that case `InitScripts` would call Open on a null field; here `lua()` panics instead.
fn gzcom_create_sclua() -> Option<Rc<dyn LuaInterface>> {
    let fw = ctx().try_fw()?;
    let o = fw.com_ref().get_class_object(CLSID_SCLUA_INTERPRETER, ::av_lib::lua_help::K_IID_ISCLUA)?;
    // the class object asked through an `Rc` of its own (the box moves into it); GetClassObject's
    // Release is the drop of that `Rc` once the face holds the object
    let o: Rc<dyn Object> = Rc::from(o);
    framework::object::role::<dyn LuaInterface, _>(&o)
}

/// `((Object**)L)[-1]->the interface lookup (0xEA10C4A2)` of the two extensions: the resolver the owner
/// of the cSCLua objects installs (`ctx().sclua_of_state_statics()`). The original dereferences the
/// result without a check.
fn sclua_of_state(l: *mut av_iface::lua_State) -> Rc<dyn LuaInterface> {
    av_iface::sclua_of_state(l).expect("L[-1]->InterfaceLookup(cISCLua) failed: the original reads a null")
}

/// [`sclua_of_state`] as a plain pointer: the reference the lookup returns is released here, before
/// the caller uses the pointer. The two C functions below then own nothing with a destructor while
/// their body may raise a Lua error: Lua 5.0 raises with `longjmp`, which on Windows unwinds the
/// stack and runs the cleanups of every frame it crosses (freeing a value twice), and elsewhere
/// skips them (leaking the reference). Never inlined, so the reference lives and dies in a frame
/// that has returned before the body runs.
#[inline(never)]
fn sclua_ptr_of_state(l: *mut av_iface::lua_State) -> std::ptr::NonNull<dyn LuaInterface> {
    std::ptr::NonNull::from(&*sclua_of_state(l))
}

/// Registered as a `lua_CFunction`. The body is the `lua_help` print implementation, which raises a
/// Lua error when `tostring` fails or returns no string.
unsafe extern "C" fn lua_extension_print(l: *mut av_iface::lua_State) -> std::ffi::c_int {
    let lua = sclua_ptr_of_state(l);
    // SAFETY: the interface is the interpreter that owns the running Lua state; its owner (this
    // system or the script server) keeps it alive while any of its scripts run.
    ::av_lib::lua_help::LuaHelp::lua_extension_print(unsafe { lua.as_ref() })
}

/// Lua C function that runs a script file loaded from a resource. Registered as a `lua_CFunction`; the body is in `lua_help`.
unsafe extern "C" fn lua_extension_dofile_from_resource(l: *mut av_iface::lua_State) -> std::ffi::c_int {
    let lua = sclua_ptr_of_state(l);
    // SAFETY: as in `lua_extension_print`.
    ::av_lib::lua_help::LuaHelp::lua_extension_dofile_from_resource(unsafe { lua.as_ref() })
}

/// Registers the two helper functions with the Lua state, in order: "print", then "_`dofile_from_resource`".
fn register_sclua_help_extensions(lua: &dyn LuaInterface) {
    lua.register(lua_extension_print, "print");
    lua.register(lua_extension_dofile_from_resource, "_dofile_from_resource");
}

fn sclua_table_ref_named(lua: Rc<dyn LuaInterface>, name: &str) -> ::av_lib::lua_help::LuaTableRef {
    ::av_lib::lua_help::LuaTableRef::new_named(lua, name)
}

fn sclua_table_ref_begin(t: &mut ::av_lib::lua_help::LuaTableRef) {
    t.begin();
}

fn sclua_table_ref_next(t: &mut ::av_lib::lua_help::LuaTableRef) {
    t.next();
}

/// Loads the drive-command key accelerator from the resource manager's private resource {0xa2e3d533, 0x6a231eaa, 0x0c0eaad0} (type 0x42e3ea4b).
/// If it loads, gets the accelerator class object from COM (0x42e967be, 0xe2c1b3c4) and, if that succeeds, calls `RegisterResources` on the resource with it. Returns None when either step is missing.
fn load_drive_key_accelerator() -> Option<Rc<dyn av_win::key_accelerator::WinKeyAcceleratorInterface>> {
    use av_win::key_accelerator::{WinKeyAcceleratorInterface, WinKeyAcceleratorResInterface};
    let key = av_iface::PersistResourceKey { type_id: 0xa2e3_d533, group_id: 0x6a23_1eaa, instance_id: 0x0c0e_aad0 };
    let rm = ctx().rm();
    let mut out = None;
    if !rm.get_private_resource(&key, 0x42e3_ea4b, &mut out, 0, None) {
        return None;
    }
    let res = out?.role::<dyn WinKeyAcceleratorResInterface>()?;
    let acc = match av_win::com::get_class_object(
        av_win::ids::CLSID_GZWIN_KEY_ACCELERATOR,
        av_win::ids::IID_IGZWINKEYACCELERATOR,
    )? {
        av_win::com::WinObject::KeyAccelerator(a) => a as Rc<dyn WinKeyAcceleratorInterface>,
        _ => return None,
    };
    res.register_resources(&*acc);
    Some(acc)
}

/// Wraps an unknown or uint value as `VariantInterface`. The framework `VariantValue` does not implement `VariantInterface` yet, so this is a todo, the same gap as in the property module.
fn variant_unknown(v: Option<Rc<dyn Object>>) -> Rc<dyn VariantInterface> {
    ::av_lib::property::VariantCom::from_unknown(v).into_rc()
}
fn variant_u32(v: u32) -> Rc<dyn VariantInterface> {
    ::av_lib::property::VariantCom::from_uint32(v).into_rc()
}

/// The context of the GDR entry (`gdr->GetEntryContext(gdr->GetEntryID(data))`, slots 9 and 18) and
/// `SL::spCity->GetAutomataControllerManager()` (slot 47; spCity is not tested for null in the original).
fn gdr_context_and_acm(
    entry_data: *mut c_void,
    gdr: &dyn GameDataRegistryInterface,
) -> (*mut c_void, Option<Rc<dyn AutomataControllerManagerInterface>>) {
    let ctx = gdr.get_entry_context(gdr.get_entry_id_value(entry_data));
    let city = av_iface::prelude::ctx().city();
    (ctx, city.get_automata_controller_manager())
}

fn param(p: &dyn CommandParameterSetInterface, i: u32) -> Rc<dyn VariantInterface> {
    p.index(i).expect("cIGZCommandParameterSet[i] null: the original crashes")
}

fn param_occupant(p: &dyn CommandParameterSetInterface) -> Option<Rc<dyn OccupantInterface>> {
    let mut u: Option<Rc<dyn Object>> = None;
    param(p, 1).get_val_unknown(GDR_OCCUPANT_IID, &mut u);
    u.and_then(|u| av_iface::handle_occupant(&u))
}

impl AutomataScriptSystem {
    /// With an entry context and a controller manager: name is input[0], read as a string. Position is inputs 1..3, read as floats (zeros used first). It then calls `AddControllerFromTemplateName` with no parent, the name, and the position.
    /// Output[1] is set to a variant holding the controller, or null. Returns true.
    pub fn s_create_controller(
        entry_data: *mut c_void,
        input: &dyn CommandParameterSetInterface,
        out: &dyn CommandParameterSetInterface,
        gdr: &dyn GameDataRegistryInterface,
    ) -> bool {
        let (ctx, acm) = gdr_context_and_acm(entry_data, gdr);
        let mut ctl: Option<Rc<dyn Object>> = None;
        if let (false, Some(acm)) = (ctx.is_null(), acm) {
            let mut name = EngineString::new();
            let mut pos = [0f32; 3];
            param(input, 0).get_val_string(&mut name);
            param(input, 1).get_val_float32(&mut pos[0]);
            param(input, 2).get_val_float32(&mut pos[1]);
            param(input, 3).get_val_float32(&mut pos[2]);
            ctl = acm.add_controller_from_template_name(None, &name, Some(&pos)).map(|c| c as Rc<dyn Object>);
        }
        out.set_parameter(1, &*variant_unknown(ctl));
        true
    }

    /// Attaches a controller, built from a named template, to an occupant.
    /// With an occupant, adds the controller from the template name and then releases the occupant. The second output is the controller, or null. Always returns true.
    pub fn s_attach_controller(
        entry_data: *mut c_void,
        input: &dyn CommandParameterSetInterface,
        out: &dyn CommandParameterSetInterface,
        gdr: &dyn GameDataRegistryInterface,
    ) -> bool {
        let (ctx, acm) = gdr_context_and_acm(entry_data, gdr);
        let mut ctl: Option<Rc<dyn Object>> = None;
        if let (false, Some(acm)) = (ctx.is_null(), acm) {
            let mut name = EngineString::new();
            param(input, 0).get_val_string(&mut name);
            if let Some(occ) = param_occupant(input) {
                ctl = acm.add_controller_from_template_name(Some(&occ), &name, None).map(|c| c as Rc<dyn Object>);
            }
        }
        out.set_parameter(1, &*variant_unknown(ctl));
        true
    }

    /// Adds all controllers from the named occupant group to the occupant. Always returns true.
    pub fn s_attach_controller_group(
        entry_data: *mut c_void,
        input: &dyn CommandParameterSetInterface,
        _out: &dyn CommandParameterSetInterface,
        gdr: &dyn GameDataRegistryInterface,
    ) -> bool {
        let (ctx, acm) = gdr_context_and_acm(entry_data, gdr);
        let (false, Some(acm)) = (ctx.is_null(), acm) else { return true };
        let mut name = EngineString::new();
        param(input, 0).get_val_string(&mut name);
        if let Some(occ) = param_occupant(input) {
            acm.add_controllers_from_occupant_group_by_name(&name, Some(&occ), None);
        }
        true
    }

    /// Removes the named controller from the occupant. Always returns true.
    pub fn s_detach_controller(
        entry_data: *mut c_void,
        input: &dyn CommandParameterSetInterface,
        _out: &dyn CommandParameterSetInterface,
        gdr: &dyn GameDataRegistryInterface,
    ) -> bool {
        let (ctx, acm) = gdr_context_and_acm(entry_data, gdr);
        let (false, Some(acm)) = (ctx.is_null(), acm) else { return true };
        let mut name = EngineString::new();
        param(input, 0).get_val_string(&mut name);
        if let Some(occ) = param_occupant(input) {
            acm.remove_controller(Some(&occ), &name);
        }
        true
    }

    /// Removes all controllers belonging to the named occupant group from the occupant. Always returns true.
    pub fn s_detach_controller_group(
        entry_data: *mut c_void,
        input: &dyn CommandParameterSetInterface,
        _out: &dyn CommandParameterSetInterface,
        gdr: &dyn GameDataRegistryInterface,
    ) -> bool {
        let (ctx, acm) = gdr_context_and_acm(entry_data, gdr);
        let (false, Some(acm)) = (ctx.is_null(), acm) else { return true };
        let mut name = EngineString::new();
        param(input, 0).get_val_string(&mut name);
        if let Some(occ) = param_occupant(input) {
            acm.remove_controllers_from_occupant_group_by_name(&name, Some(&occ));
        }
        true
    }

    /// Returns the source building count from the first of the vehicle, pedestrian, aircraft and watercraft managers that reports a nonzero count. Missing managers are skipped; otherwise returns 0.
    /// Only applies with an entry context. The id is read as a 32-bit unsigned value and the result is returned as an unsigned int. Always returns true.
    pub fn s_get_source_building_count(
        entry_data: *mut c_void,
        input: &dyn CommandParameterSetInterface,
        out: &dyn CommandParameterSetInterface,
        gdr: &dyn GameDataRegistryInterface,
    ) -> bool {
        let ctx = gdr.get_entry_context(gdr.get_entry_id_value(entry_data));
        let managers = [
            av_iface::prelude::ctx().try_vehicle_manager(),
            av_iface::prelude::ctx().try_pedestrian_manager(),
            av_iface::prelude::ctx().try_aircraft_manager(),
            av_iface::prelude::ctx().try_watercraft_manager(),
        ];
        let mut n = 0i32;
        if !ctx.is_null() {
            let mut id = 0u32;
            param(input, 0).get_val_uint32(&mut id);
            for m in managers.iter().flatten() {
                n = m.get_source_building_count(id);
                if n != 0 {
                    break;
                }
            }
        }
        out.set_parameter(1, &*variant_u32(n.cast_unsigned()));
        true
    }
}

// ---------------------------------------------------------------------------------------------
// R7-O0-12b: the Import* readers of the script tables.
// ---------------------------------------------------------------------------------------------

use ::av_lib::lua_help::{LuaHelp, LuaTableRef};

/// The tControllerTemplate record (av_iface; R7-O0-11a): the Import* functions fill its base part
/// by offset.
pub type ControllerTemplateRecord = crate::automata_controller::ControllerTemplate;

/// Link lists of a generator or attractor template: the vector and the list hold that template's part of the record.
fn template_link_lists(t: &ControllerTemplateRecord) -> (&RefCell<Vec<u32>>, &RefCell<Vec<EngineString>>) {
    use crate::automata_controller::ControllerTemplateExt;
    match t.ext.as_ref().expect("tControllerTemplate of a linked type without its derived part") {
        ControllerTemplateExt::Generator(g) => (&g.groups, &g.group_names),
        ControllerTemplateExt::Attractor(a) => (&a.groups, &a.group_names),
    }
}

/// Player drive parameters. `MinZoom` and `StartingZoom` are ints; the remaining fields are floats. `f[i]` is the float at offset 0x8 + 4*i, up to 0x90.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutomataPlayerDriveParams {
    pub min_zoom: i32,
    pub starting_zoom: i32,
    pub f: [f32; 35],
}

impl Default for AutomataPlayerDriveParams {
    fn default() -> Self {
        Self { min_zoom: 0, starting_zoom: 0, f: [0.0; 35] }
    }
}

/// `strtoul(s, 0, 16)` stored in an `int` (the low 32 bits); the C string ends at the first NUL.
fn strtoul16(s: &str) -> u32 {
    av_core::cstr::strtoul(s.as_bytes(), 16).0.trunc::<u32>()
}

/// tBehaviorTemplate state (low dword of the av_iface `f0`) and radius (high dword).
fn behavior_set_state(b: &mut tBehaviorTemplate, state: u32) {
    b.qword_0 = (b.qword_0 & 0xffff_ffff_0000_0000) | u64::from(state);
}
fn behavior_radius(b: &tBehaviorTemplate) -> f32 {
    f32::from_bits((b.qword_0 >> 32) as u32)
}
fn behavior_set_radius(b: &mut tBehaviorTemplate, r: f32) {
    b.qword_0 = (b.qword_0 & 0xffff_ffff) | (u64::from(r.to_bits()) << 32);
}
/// A [f32; 2] range stored in a u64 field (the idle delay).
fn range_from_u64(v: u64) -> [f32; 2] {
    [f32::from_bits(v.trunc::<u32>()), f32::from_bits((v >> 32) as u32)]
}
fn range_to_u64(r: [f32; 2]) -> u64 {
    u64::from(r[0].to_bits()) | (u64::from(r[1].to_bits()) << 32)
}

impl AutomataScriptSystem {
    /// The `if (t.index != -1) ReadTableField(float)` chain of the Import*Params functions: the
    /// index never changes, so every field is read in order, or none.
    fn read_float_fields(t: &LuaTableRef, fields: &[&str], f: &mut [f32]) {
        if !t.at_end && t.index != -1 {
            for (i, name) in fields.iter().enumerate() {
                LuaHelp::read_table_field_f32(&*t.lua, name, &mut f[i], t.index);
            }
        }
    }

    /// Imports helicopter drive parameters from the Lua table at idx into `p`.
    /// Requires a valid table reference and idx not -1. Then reads 13 float fields into offsets 0x0..0x30. Returns true.
    pub fn import_helicopter_params(&self, idx: i32, p: &mut AutomataDriveParams) -> bool {
        const FIELDS: [&str; 13] = [
            "Mass",
            "Power",
            "SpeedMultiplier",
            "MaxSpeed",
            "DragFactor",
            "RotationalDragFactor",
            "BankMax",
            "BankChangeRate",
            "PitchMax",
            "PitchChangeRate",
            "YawRateMax",
            "BankMultiplier",
            "PitchMultiplier",
        ];
        let t = LuaTableRef::new(self.lua(), idx);
        Self::read_float_fields(&t, &FIELDS, &mut p.f);
        true
    }

    /// Imports watercraft drive parameters the same way as `import_helicopter_params`, reading 40 floats into offsets 0x0..0x9c. Returns true.
    pub fn import_watercraft_params(&self, idx: i32, p: &mut AutomataDriveParams) -> bool {
        const FIELDS: [&str; 40] = [
            "DecelPerSecond",
            "TurnsPerSecond",
            "RestoreTurnsPerSecond",
            "DecaySpeedPerSecond",
            "SpeedModifier",
            "SwitchTurnDirectionsModifier",
            "MinSpeed",
            "MaxSpeed",
            "MinTurn",
            "MaxTurn",
            "MaxSpeedChangePerMillisecond",
            "BaseForwardTurnRadius",
            "BaseBackwardTurnRadius",
            "AIMaxSpeedChangePerMillisecond",
            "AIMaxTurnChangePerMillisecond",
            "AICrashSpeedAnimateCollisionThreshold",
            "AICrashSpeedInanimateCollisionThreshold",
            "ForwardMotionPitchModifier",
            "ForwardMotionPitchMaxAngle",
            "SideMotionPitchModifier",
            "SideMotionPitchMaxAngle",
            "CrashSequenceMillisecondMax",
            "CrashPitchTotal",
            "CrashRunAgroundSpeedReductionModifier",
            "CrashRunAgroundRollTotal",
            "CrashClimableTerrainAngleThreshold",
            "CrashMaxAltitudeIncrease",
            "CrashSpeedAnimateCollisionThreshold",
            "CrashSpeedInanimateCollisionThreshold",
            "CrashAnimateCollisionSpeedScalingFactor",
            "MinAcceleration",
            "MaxAcceleration",
            "ReverseInertialTime",
            "ForwardInertialTime",
            "TurnInPlacePerSec",
            "MaxMillisecondDelta",
            "FerryQueueDistance",
            "FerryDockDistance",
            "FerryMaxDockingOrientationChangePerMillisecond",
            "FerryMaxDockingPositionChangePerMillisecond",
        ];
        let t = LuaTableRef::new(self.lua(), idx);
        Self::read_float_fields(&t, &FIELDS, &mut p.f);
        true
    }

    /// Imports player drive parameters from the Lua table at idx.
    /// When the table is valid and idx is not -1, reads `MinZoom` and `StartingZoom` as ints and 33 float fields by offset. Note that the field at 0x18 is read after the one at 0x44.
    /// Then reads the `OffRoadTurnAngleRange` field from the table. A float vector sets the value at offset 0x24 from its first entry and, with two or more entries, the value at 0x28 from its second. The table is popped. Returns true.
    pub fn import_player_drive_params(&self, idx: i32, p: &mut AutomataPlayerDriveParams) -> bool {
        const FIELDS: [(&str, usize); 33] = [
            ("MaxSpeed", 0x8),
            ("MinSpeed", 0xc),
            ("AccelPerSecond", 0x10),
            ("DecelPerSecond", 0x14),
            ("DecaySpeedPerSec", 0x1c),
            ("MaxTurnAngle", 0x20),
            ("TurnPerSec", 0x2c),
            ("RestoreTurnPerSec", 0x30),
            ("TurnAngleThreshhold", 0x34),
            ("GripPercentage", 0x38),
            ("GuardrailDotTolerance", 0x3c),
            ("GuardrailDistance", 0x40),
            ("GuardrailPercentage", 0x44),
            ("OffRoadSpeedModifier", 0x18),
            ("RelativeDensity", 0x48),
            ("TrainDerailmentThrottleDuration", 0x4c),
            ("TrainFullThrottlePitchMax", 0x50),
            ("MaxTapDuration", 0x54),
            ("TankTurnInPlace", 0x58),
            ("HitPoints", 0x5c),
            ("AccelRate", 0x60),
            ("BankRate", 0x64),
            ("ClimbRate", 0x68),
            ("DiveRate", 0x6c),
            ("RudderRate", 0x70),
            ("ReturnToCenterFactor", 0x74),
            ("MinThrottle", 0x78),
            ("FlapRateClimb", 0x7c),
            ("FlapRateDive", 0x80),
            ("LandingThrottle", 0x84),
            ("LandingElevator", 0x88),
            ("TrimRate", 0x8c),
            ("MaxTrim", 0x90),
        ];
        let lua = self.lua();
        let t = LuaTableRef::new(lua.clone(), idx);
        if !t.at_end {
            if t.index != -1 {
                LuaHelp::read_table_field_i32(&*lua, "MinZoom", &mut p.min_zoom, t.index);
                LuaHelp::read_table_field_i32(&*lua, "StartingZoom", &mut p.starting_zoom, t.index);
                for (name, off) in FIELDS {
                    LuaHelp::read_table_field_f32(&*lua, name, &mut p.f[(off - 8) / 4], t.index);
                }
            }
            if LuaHelp::get_field(&*lua, "OffRoadTurnAngleRange", t.index) {
                let mut v: Vec<f32> = Vec::new();
                LuaHelp::read_table_as_array_f32(&*lua, &mut v, -1);
                if !v.is_empty() {
                    p.f[(0x24 - 8) / 4] = v[0];
                }
                if v.len() >= 2 {
                    p.f[(0x28 - 8) / 4] = v[1];
                }
                lua.pop(1);
            }
        }
        true
    }

    /// Imports the key effects table at idx into the occupant group template. Each value that is a table is read as one entry, using its index when that index is not -1.
    /// Reads `cmd` (unsigned) and `fx`. A non-empty `fx` sets flag 0x10. Non-empty `bone` and `controller` set flag 0x20. Boolean fields add flags: 1, `one_shot` 2, `hard_transition` 4, override 8.
    /// A non-empty `fx` inserts the command (as u8) mapped to {fx, bone, controller, flags}. An existing key is kept, because insert does not overwrite. Returns true.
    pub fn import_key_effects_table(&self, idx: i32, g: &OccupantGroupTemplate) -> bool {
        let lua = self.lua();
        let mut t = LuaTableRef::new(lua.clone(), idx);
        sclua_table_ref_begin(&mut t);
        // The "cmd" stack slot keeps its value across entries when an entry's index is -1 (never
        // written before the first entry in the original: 0 here).
        let mut cmd: u32 = 0;
        while !t.at_end {
            if lua.is_table(-1) {
                let e = LuaTableRef::new(lua.clone(), -1);
                let (mut fx, mut bone, mut controller) = (String::new(), String::new(), String::new());
                let mut flags: u32 = 0;
                if e.index != -1 {
                    LuaHelp::read_table_field_u32(&*lua, "cmd", &mut cmd, e.index);
                    LuaHelp::read_table_field_string(&*lua, "fx", &mut fx, e.index);
                }
                if !fx.is_empty() {
                    flags |= 0x10;
                }
                if e.index != -1 {
                    LuaHelp::read_table_field_string(&*lua, "bone", &mut bone, e.index);
                    LuaHelp::read_table_field_string(&*lua, "controller", &mut controller, e.index);
                }
                if !controller.is_empty() {
                    flags |= 0x20;
                }
                if e.index != -1 {
                    for (name, bit) in [("hold", 1), ("one_shot", 2), ("hard_transition", 4), ("override", 8)] {
                        let mut b = false;
                        LuaHelp::read_table_field_bool(&*lua, name, &mut b, e.index);
                        if b {
                            flags |= bit;
                        }
                    }
                }
                if !fx.is_empty() {
                    let k = tKeyEffect { s0: fx, s28: bone, s50: controller, last_tick: flags };
                    g.key_effects.borrow_mut().insert(cmd.trunc::<u8>(), k);
                }
            }
            sclua_table_ref_next(&mut t);
        }
        true
    }

    /// Reads a GUID table at idx into `out`, clearing it first. Each value is read as an array of strings, and the first three (type, group, instance) are parsed as hex and appended.
    /// Fewer than three strings panics here.
    pub fn read_guid_table(&self, idx: i16, out: &mut Vec<PersistResourceKey>) -> bool {
        out.clear();
        let lua = self.lua();
        let mut t = LuaTableRef::new(lua.clone(), i32::from(idx));
        sclua_table_ref_begin(&mut t);
        while !t.at_end {
            let mut v: Vec<String> = Vec::new();
            LuaHelp::read_table_as_array_string(&*lua, &mut v, -1);
            let (type_id, group_id, instance_id) = (strtoul16(&v[0]), strtoul16(&v[1]), strtoul16(&v[2]));
            out.push(PersistResourceKey { type_id, group_id, instance_id });
            sclua_table_ref_next(&mut t);
        }
        true
    }

    /// Fills `names` from the 'automata' field at idx. If the field is missing, the list is cleared. Otherwise the list is read (which clears it first) and the table is popped. Returns true.
    pub fn import_automata_group_name_list(&self, idx: i32, names: &mut Vec<EngineString>) -> bool {
        let lua = self.lua();
        if !LuaHelp::get_field(&*lua, "automata", idx) {
            names.clear();
            return true;
        }
        let mut v: Vec<String> = Vec::new();
        LuaHelp::read_table_as_list_string(&*lua, &mut v, -1);
        *names = v.iter().map(|s| EngineString::from_str(s)).collect();
        lua.pop(1);
        true
    }

    /// Imports the time-of-day response curve. With no `time_of_day` field, the curve is the two points (0, 1) and (24, 1).
    /// Otherwise each pair becomes a point (x, y) as floats, inserted before the first point with x' >= x, or appended if there is none. The table is popped, and the points are set as the template's response curve data. Returns true.
    pub fn import_time_of_day_curve(&self, idx: i32, t: &mut ControllerTemplateRecord) -> bool {
        let lua = self.lua();
        let mut pts: Vec<GridPoint<f32>> = Vec::new();
        if LuaHelp::get_field(&*lua, "time_of_day", idx) {
            let mut r = LuaTableRef::new(lua.clone(), -1);
            sclua_table_ref_begin(&mut r);
            while !r.at_end {
                let x = lua.to_number(-2).to_f32_lossy();
                let y = lua.to_number(-1).to_f32_lossy();
                match pts.iter().position(|p| p.x >= x) {
                    Some(i) => pts.insert(i, GridPoint { x, y }),
                    None => pts.push(GridPoint { x, y }),
                }
                sclua_table_ref_next(&mut r);
            }
            lua.pop(1);
        } else {
            // 0x3f80000000000000 = (0.0f, 1.0f), then x = 24.0f with the same y.
            pts.push(GridPoint { x: 0.0, y: 1.0 });
            pts.push(GridPoint { x: 24.0, y: 1.0 });
        }
        t.time_curve.set_response_curve_data(&pts);
        true
    }

    /// Imports the calendar restriction. With no `calendar` field, the template's field at 0x60 is -1.
    /// Otherwise it is set to 0, and each listed unsigned value v sets bit `1 << v` (the shift count is taken mod 32). The table is popped. Returns true.
    pub fn import_calendar_field(&self, idx: i32, t: &mut ControllerTemplateRecord) -> bool {
        let lua = self.lua();
        if !LuaHelp::get_field(&*lua, "calendar", idx) {
            t.day_mask = 0xffff_ffff;
            return true;
        }
        t.day_mask = 0;
        let mut v: Vec<u32> = Vec::new();
        LuaHelp::read_table_as_array_u32(&*lua, &mut v, -1);
        for d in &v {
            t.day_mask |= 1u32 << (d & 31);
        }
        lua.pop(1);
        true
    }

    /// Imports the behavior list at idx into the template's behavior vector, which is cleared first. With no `behavior` field, returns with the vector empty.
    /// Each entry is read into a behavior template with defaults: state (0); anims as strings; sfx as a list of hex strings; radius (`FLT_MAX` if missing); priority (0 if missing); percentage (1.0 if missing); timeout; the bools final, `ignore_paths`, `ignore_roads`, `ignore_terrain`, `ignore_attractors`, `avoid_lots` and `avoid_roads`; the range `kph_multiply` starting from (1, 1); range kph; acceleration; `path_offset` (0 then the field).
    /// A `random_walk` sub-table sets: range delay; turn (default (0, 0); a number sets it, a table gives its first two values); ranges strength, `idle_delay` and `idle_time`; deceleration; range kph; acceleration.
    /// Each entry is appended. Then the list is sorted: a sorts before b when its radius is smaller, or when its priority is larger (unsigned). The table is popped. Returns true.
    pub fn import_behavior_table(&self, idx: i32, behaviors: &mut Vec<tBehaviorTemplate>) -> bool {
        behaviors.clear();
        let lua = self.lua();
        let l = &*lua;
        if !LuaHelp::get_field(l, "behavior", idx) {
            return true;
        }
        let mut list = LuaTableRef::new(lua.clone(), -1);
        sclua_table_ref_begin(&mut list);
        while !list.at_end {
            let e = LuaTableRef::new(lua.clone(), -1).index;
            let mut b = tBehaviorTemplate::new();
            let mut state = 0u32;
            LuaHelp::read_table_field_u32(l, "state", &mut state, e);
            behavior_set_state(&mut b, state);
            if LuaHelp::get_field(l, "anims", e) {
                LuaHelp::read_table_as_array_string(l, &mut b.names, -1);
                lua.pop(1);
            }
            if LuaHelp::get_field(l, "sfx", e) {
                let mut names: Vec<String> = Vec::new();
                LuaHelp::read_table_as_list_string(l, &mut names, -1);
                for s in &names {
                    // The original holds this as a list of u32; the av_iface type keeps its bytes.
                    b.buffer.extend_from_slice(&strtoul16(s).to_le_bytes());
                }
                lua.pop(1);
            }
            let mut radius = behavior_radius(&b);
            if !LuaHelp::read_table_field_f32(l, "radius", &mut radius, e) {
                radius = f32::from_bits(0x7f7f_ffff);
            }
            behavior_set_radius(&mut b, radius);
            let mut prio = b.value_fc.cast_unsigned();
            LuaHelp::read_table_field_u32(l, "priority", &mut prio, e);
            b.value_fc = prio.cast_signed();
            let mut pct = 0f32;
            if !LuaHelp::read_table_field_f32(l, "percentage", &mut pct, e) {
                pct = 1.0;
            }
            b.float_8 = pct;
            LuaHelp::read_table_field_f32(l, "timeout", &mut b.timeout_secs, e);
            let flag = |name: &str, e: i32| {
                let mut v = false;
                LuaHelp::read_table_field_bool(l, name, &mut v, e);
                v
            };
            b.byte_44 = u8::from(flag("final", e));
            let mut f5c = b.dword_5c.to_le_bytes();
            f5c[0] = u8::from(flag("ignore_paths", e));
            f5c[1] = u8::from(flag("ignore_roads", e));
            f5c[2] = u8::from(flag("ignore_terrain", e));
            f5c[3] = u8::from(flag("ignore_attractors", e));
            b.dword_5c = u32::from_le_bytes(f5c);
            let mut f60 = b.word_60.to_le_bytes();
            f60[0] = u8::from(flag("avoid_lots", e));
            f60[1] = u8::from(flag("avoid_roads", e));
            b.word_60 = u16::from_le_bytes(f60);
            let mut kph_mul = [1.0f32, 1.0];
            LuaHelp::read_table_range_f32(l, "kph_multiply", &mut kph_mul, e);
            (b.float_48, b.float_4c) = (kph_mul[0], kph_mul[1]);
            let mut kph = [b.value_50, b.value_54];
            LuaHelp::read_table_range_i32(l, "kph", &mut kph, e);
            (b.value_50, b.value_54) = (kph[0], kph[1]);
            LuaHelp::read_table_field_f32(l, "acceleration", &mut b.float_58, e);
            let mut path_offset = 0f32;
            LuaHelp::read_table_field_f32(l, "path_offset", &mut path_offset, e);
            b.value_64 = path_offset.to_bits().cast_signed();
            if LuaHelp::get_field(l, "random_walk", e) {
                let r = LuaTableRef::new(lua.clone(), -1).index;
                let mut delay = [b.float_68, b.float_6c];
                LuaHelp::read_table_range_f32(l, "delay", &mut delay, r);
                (b.float_68, b.float_6c) = (delay[0], delay[1]);
                if LuaHelp::get_field(l, "turn", r) {
                    (b.float_70, b.float_74) = (0.0, 0.0);
                    if lua.is_table(-1) {
                        let mut v: Vec<f32> = Vec::new();
                        LuaHelp::read_table_as_array_f32(l, &mut v, -1);
                        if !v.is_empty() {
                            b.float_70 = v[0];
                        }
                        if v.len() >= 2 {
                            b.float_74 = v[1];
                        }
                    } else if lua.is_number(-1) {
                        b.float_70 = lua.to_number(-1).to_f32_lossy();
                    }
                    lua.pop(1);
                }
                let mut strength = [b.float_78, b.float_7c];
                LuaHelp::read_table_range_f32(l, "strength", &mut strength, r);
                (b.float_78, b.float_7c) = (strength[0], strength[1]);
                let mut idle_delay = range_from_u64(b.qword_80);
                LuaHelp::read_table_range_f32(l, "idle_delay", &mut idle_delay, r);
                b.qword_80 = range_to_u64(idle_delay);
                let mut idle_time = [b.float_88, b.float_8c];
                LuaHelp::read_table_range_f32(l, "idle_time", &mut idle_time, r);
                (b.float_88, b.float_8c) = (idle_time[0], idle_time[1]);
                LuaHelp::read_table_field_f32(l, "deceleration", &mut b.float_90, r);
                let mut kph = [b.value_50, b.value_54];
                LuaHelp::read_table_range_i32(l, "kph", &mut kph, r);
                (b.value_50, b.value_54) = (kph[0], kph[1]);
                LuaHelp::read_table_field_f32(l, "acceleration", &mut b.float_58, r);
                lua.pop(1);
            }
            behaviors.push(b);
            sclua_table_ref_next(&mut list);
        }
        lua.pop(1);
        framework::libcxx::sort_nontrivial(behaviors, |a, b| {
            behavior_radius(a) < behavior_radius(b) || (a.value_fc.cast_unsigned()) > (b.value_fc.cast_unsigned())
        });
        true
    }

    /// Imports the effect trigger lists. Clears the first list, then reads `effect_trigger` as strings, parsing each as hex into it. Then does the same for `deactivate_trigger` into the second list. Pops the table. Returns true.
    pub fn import_effect_trigger_list(&self, idx: i32, t: &mut ControllerTemplateRecord) -> bool {
        let lua = self.lua();
        for (name, list) in [("effect_trigger", &mut t.triggers_on), ("deactivate_trigger", &mut t.triggers_off)] {
            list.clear();
            if LuaHelp::get_field(&*lua, name, idx) {
                let mut v: Vec<String> = Vec::new();
                LuaHelp::read_table_as_array_string(&*lua, &mut v, -1);
                for s in &v {
                    list.push(strtoul16(s));
                }
                lua.pop(1);
            }
        }
        true
    }

    /// Sets lifetime to 0, then reads the float `lifetime`. Sets delay to 0, then reads `delay`. Returns true.
    pub fn import_controller_lifetime(&self, idx: i32, t: &mut ControllerTemplateRecord) -> bool {
        let lua = self.lua();
        t.lifetime = 0.0;
        LuaHelp::read_table_field_f32(&*lua, "lifetime", &mut t.lifetime, idx);
        t.anim_length = 0.0;
        LuaHelp::read_table_field_f32(&*lua, "delay", &mut t.anim_length, idx);
        true
    }

    /// Sets the lot flags to 2, then sets or clears each bit from its boolean field: `use_lot_facing` 0x10, `use_lot_center` 0x20, `ignore_lot` 0x40, transient 0x8, `ground_only` 0x1000, `destroy_automata` 0x100, `follow_roads` 0x80, `follow_rail` 0x800, `persist_offscreen` 0x200. Returns true.
    pub fn import_lot_flags(&self, idx: i32, t: &mut ControllerTemplateRecord) -> bool {
        const FLAGS: [(&str, u32); 9] = [
            ("use_lot_facing", 0x10),
            ("use_lot_center", 0x20),
            ("ignore_lot", 0x40),
            ("transient", 0x8),
            ("ground_only", 0x1000),
            ("destroy_automata", 0x100),
            ("follow_roads", 0x80),
            ("follow_rail", 0x800),
            ("persist_offscreen", 0x200),
        ];
        let lua = self.lua();
        t.flags = 2;
        for (name, bit) in FLAGS {
            let mut b = false;
            LuaHelp::read_table_field_bool(&*lua, name, &mut b, idx);
            t.flags = if b { t.flags | bit } else { t.flags & !bit };
        }
        true
    }

    /// Imports the sfx list. With no `sfx` field, the existing list is kept.
    /// Otherwise reads the strings, empties the list and appends each parsed as hex. The table is popped. Returns true.
    pub fn import_sfx_list(&self, idx: i32, t: &mut ControllerTemplateRecord) -> bool {
        let lua = self.lua();
        if !LuaHelp::get_field(&*lua, "sfx", idx) {
            return true;
        }
        let mut v: Vec<String> = Vec::new();
        LuaHelp::read_table_as_array_string(&*lua, &mut v, -1);
        t.sfx.clear();
        for s in &v {
            t.sfx.push(strtoul16(s));
        }
        lua.pop(1);
        true
    }

    /// Clears the ignore-state list, then reads `ignore_states` as unsigned values into it and pops the table. Returns true.
    pub fn import_ignore_state_list(&self, idx: i32, t: &mut ControllerTemplateRecord) -> bool {
        let lua = self.lua();
        t.excluded_states.clear();
        if !LuaHelp::get_field(&*lua, "ignore_states", idx) {
            return true;
        }
        LuaHelp::read_table_as_array_u32(&*lua, &mut t.excluded_states, -1);
        lua.pop(1);
        true
    }
}

/// Interface ID that `query_interface` answers.
pub const IID_QI_MESSAGE_TARGET2: u32 = 0x452294aa;
pub const IID_QI_MESSAGE_TARGET: u32 = 0xe98b2f57;
pub const IID_QI_SERIALIZABLE: u32 = 0xe4fda3d4;
pub const IID_QI_SCRIPT_SYSTEM: u32 = 0x8a1b6647;
/// Variant type tag for a string variant.
pub const VARIANT_TYPE_STRING: u32 = 0x800e;

impl AutomataScriptSystem {
    /// Reads a hex value from a variant. A string variant is parsed as hex and truncated to int. Any other type gives its unsigned 32-bit value when its low byte is nonzero, otherwise 0.
    /// The result starts at 0.
    pub fn get_hex_from_variant(v: &dyn VariantInterface) -> u32 {
        if v.get_type() != VARIANT_TYPE_STRING {
            let mut val: u32 = 0;
            let ok = v.get_val_uint32(&mut val).trunc::<u8>();
            return if ok != 0 { val } else { 0 };
        }
        let mut s = EngineString::from_str("");
        v.get_val_string(&mut s);
        strtoul16(s.to_char())
    }

    /// Looks up the drive command for key. Returns 13 when the key is absent.
    pub fn get_drive_command(&self, key: u32) -> Automaton_ePlayerDriveCommand {
        match self.drive_commands.borrow().get(&key) {
            Some(c) => *c,
            None => Automaton_ePlayerDriveCommand::NONE,
        }
    }

    /// Returns the subobject offset for an interface ID, adding a reference, or None for other IIDs: 0x452294aa -> 0x8, 1 and 0xe4fda3d4 -> 0x18, 0xe98b2f57 -> 0x10, 0x8a1b6647 -> 0x0.
    /// Same convention as the automata manager's `query_interface`.
    pub fn query_interface(&self, iid: u32) -> Option<usize> {
        let off = match iid {
            IID_QI_MESSAGE_TARGET2 => 0x8,
            1 | IID_QI_SERIALIZABLE => 0x18,
            IID_QI_MESSAGE_TARGET => 0x10,
            IID_QI_SCRIPT_SYSTEM => 0x0,
            _ => return None,
        };
        self.add_ref();
        Some(off)
    }

    /// Increments the reference count and returns the new count.
    pub fn add_ref(&self) -> i32 {
        let n = self.ref_count().wrapping_add(1);
        self.put_ref_count(n);
        n
    }

    /// Returns the automata group map.
    pub fn get_automata_group_map(&self) -> std::cell::Ref<'_, UnorderedMap<String, Rc<OccupantGroupTemplate>>> {
        self.automata_groups.borrow()
    }

    /// Returns the occupant group name map.
    pub fn get_occupant_group_name_map(&self) -> std::cell::Ref<'_, UnorderedMap<String, Rc<OccupantGroupTemplate>>> {
        self.occupant_groups_by_name.borrow()
    }

    /// Returns the occupant group ID map.
    pub fn get_occupant_group_id_map(&self) -> std::cell::Ref<'_, UnorderedMap<u32, Rc<OccupantGroupTemplate>>> {
        self.occupant_groups_by_id.borrow()
    }

    /// Returns the special-filter occupant groups.
    pub fn get_special_filter_occupant_groups(&self) -> std::cell::Ref<'_, Vec<Rc<OccupantGroupTemplate>>> {
        self.special_filter_groups.borrow()
    }

    /// Returns the controller template map.
    pub fn get_controller_template_map(&self) -> std::cell::Ref<'_, UnorderedMap<String, Rc<tControllerTemplate>>> {
        self.controller_templates.borrow()
    }

    /// Returns the track building groups.
    pub fn get_track_building_groups(&self) -> std::cell::Ref<'_, Vec<u32>> {
        self.track_building_groups.borrow()
    }

    /// Returns the class ID (CLSID).
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_AUTOMATA_SCRIPT_SYSTEM
    }
}

// ---------------------------------------------------------------------------------------------
// R9-O0-17: ExecuteScripts, the group importers, sCreateAutomaton, CreateControllerTemplate, Release.
// ---------------------------------------------------------------------------------------------

/// Package group ID for the automata scripts in `SimCity_1.dat`. The group holds 78 automata scripts. A mistyped value finds no package, which makes every import pop past the Lua stack base.
pub const AUTOMATA_SCRIPT_PACKAGE_GROUP: u32 = 0x4a5e8f3f;
/// Flags passed before the parameters when creating an automaton.
pub const CREATE_AUTOMATON_FLAGS: u32 = 0x0200_0002;

/// Returns the attractor or generator controller template for the given type, or None for any other type. Templates come from the controller template map.
fn create_template_instance(name: &EngineString, ty: u32) -> Option<Rc<tControllerTemplate>> {
    let t = crate::automata_controller::AutomataController::create_template_instance(name, ty)?;
    Some(Rc::new(t) as Rc<tControllerTemplate>)
}

/// The drive parameters of the group template, as the av_iface keeps it: the little-endian bytes
/// of the record in `fe0`, empty for null.
pub fn group_drive_params(g: &OccupantGroupTemplate) -> Option<AutomataDriveParams> {
    let b = g.buffer_e0.borrow();
    if b.is_empty() {
        return None;
    }
    let mut p = AutomataDriveParams::default();
    for (i, f) in p.f.iter_mut().enumerate() {
        *f = f32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap());
    }
    Some(p)
}

fn set_group_drive_params(g: &OccupantGroupTemplate, p: &AutomataDriveParams) {
    *g.buffer_e0.borrow_mut() = p.f.iter().flat_map(|f| f.to_le_bytes()).collect();
}

/// The player drive parameters of the group template, as the av_iface keeps it: the little-endian
/// bytes in `fe8`, empty for null.
pub fn group_player_drive_params(g: &OccupantGroupTemplate) -> Option<AutomataPlayerDriveParams> {
    let b = g.buffer_e8.borrow();
    if b.is_empty() {
        return None;
    }
    let w = |i: usize| <[u8; 4]>::try_from(&b[4 * i..4 * i + 4]).unwrap();
    let mut p = AutomataPlayerDriveParams {
        min_zoom: i32::from_le_bytes(w(0)),
        starting_zoom: i32::from_le_bytes(w(1)),
        ..Default::default()
    };
    for (i, f) in p.f.iter_mut().enumerate() {
        *f = f32::from_le_bytes(w(2 + i));
    }
    Some(p)
}

fn set_group_player_drive_params(g: &OccupantGroupTemplate, p: &AutomataPlayerDriveParams) {
    let mut b: Vec<u8> = Vec::with_capacity(148);
    b.extend_from_slice(&p.min_zoom.to_le_bytes());
    b.extend_from_slice(&p.starting_zoom.to_le_bytes());
    b.extend(p.f.iter().flat_map(|f| f.to_le_bytes()));
    *g.buffer_e8.borrow_mut() = b;
}

/// The csi image: the low dword of the av_iface's `ff0`.
pub fn group_csi_image(g: &OccupantGroupTemplate) -> u32 {
    g.value_f0.get().trunc::<u32>()
}

/// The source building: the high dword of the av_iface's `ff0`.
pub fn group_source_building(g: &OccupantGroupTemplate) -> u32 {
    (g.value_f0.get() >> 32) as u32
}

impl AutomataScriptSystem {
    /// Decrements the count and returns it when it is 2 or more. Below 2, runs the final release without decrementing and returns 0.
    pub fn release(&self) -> i32 {
        let n = self.ref_count();
        if (n.cast_unsigned()) < 2 {
            self.final_release();
            return 0;
        }
        self.put_ref_count(n - 1);
        n - 1
    }

    /// Runs the automata scripts. A timer measures the run: it starts before initialization and stops at the end, and the elapsed time is discarded. Start and Stop are kept because they advance the deterministic clock.
    /// Initializes scripts, then loads the package scripts. A nonzero error code only builds a message that is discarded.
    /// Then runs, in order: import attractor templates, generator templates, automata groups and occupant groups; link controller templates and occupant groups; import the drive command key map; import track building groups.
    /// Finally clears the flag at 0x30, closes the Lua state and releases it. Returns true.
    pub fn execute_scripts(&self) -> bool {
        let timer = av_win::controls::value_support::Timer::new(4);
        timer.set_units(4);
        timer.start();
        self.init_scripts();
        let err = LuaHelp::load_package_scripts(&*self.lua(), AUTOMATA_SCRIPT_PACKAGE_GROUP, 0);
        if err == 0 {
            self.import_attractor_templates();
            self.import_generator_templates();
            self.import_automata_groups();
            self.import_occupant_groups();
            self.link_controller_templates();
            self.link_occupant_groups();
            self.import_drive_command_key_map();
            self.import_track_building_groups();
        }
        self.put_flag_30(false);
        let lua = self.lua.borrow().clone();
        if let Some(lua) = lua {
            lua.close();
            *self.lua.borrow_mut() = None;
        }
        timer.stop();
        let _ = timer.get_elapsed_time();
        true
    }

    /// Imports the `automata_group` table: each entry is imported with `import_automata_group_entry`, then the table is popped. Returns true.
    pub fn import_automata_groups(&self) -> bool {
        let lua = self.lua();
        let mut t = sclua_table_ref_named(lua.clone(), "automata_group");
        sclua_table_ref_begin(&mut t);
        while !t.at_end {
            self.import_automata_group_entry(&lua);
            sclua_table_ref_next(&mut t);
        }
        lua.pop(1);
        true
    }

    /// Loop body for each group in the automata group table. The entry's string key names the group (a null key is a fault), and the group is created with `ImportSingleOccupantGroup` for that key and table index.
    /// The group is inserted into the name-keyed group map, keeping names unique. The map's load-factor check and rehash sizing run on insert.
    /// The trailers table is read as a list into the group, then the stack is popped. The kph fields are cleared, and the kph table is read as an array: the first value goes to one field and the second to another, then pop.
    /// The previous drive-params record is freed. The first of 'airplane', 'helicopter' or '`WatercraftDriveParams`' present in the table gets a new drive-params record filled by the matching importer, then pop.
    /// The previous player-drive record is freed, and 'playerdrive' is imported the same way into a new player-drive record.
    /// `csi_image` and `source_building` are read as base-16 integers into two fields. `key_effects` is imported into the group with `ImportKeyEffectsTable`, then pop.
    /// Fields the import does not set start zeroed rather than uninitialised.
    fn import_automata_group_entry(&self, lua: &Rc<dyn LuaInterface>) {
        let key = lua.to_string(-2).expect("ToString(-2) null: the original crashes in strlen");
        let name = EngineString::from_str(&key);
        let r = LuaTableRef::new(lua.clone(), -1);
        let idx = r.index;
        let Some(g) = self.import_single_occupant_group(&name, idx.trunc::<i16>()) else { return };
        self.automata_groups.borrow_mut().insert(key, g.clone());
        if LuaHelp::get_field(&**lua, "trailers", idx) {
            let mut l: Vec<String> = Vec::new();
            LuaHelp::read_table_as_list_string(&**lua, &mut l, -1);
            *g.rz_strings.borrow_mut() = l.iter().map(|s| EngineString::from_str(s)).collect();
            lua.pop(1);
        }
        g.speed_min.set(0.0);
        g.speed_max.set(0.0);
        if LuaHelp::get_field(&**lua, "kph", idx) {
            let mut v: Vec<f32> = Vec::new();
            LuaHelp::read_table_as_array_f32(&**lua, &mut v, -1);
            if let Some(&a) = v.first() {
                g.speed_min.set(a);
            }
            if v.len() > 1 {
                g.speed_max.set(v[1]);
            }
            lua.pop(1);
        }
        g.buffer_e0.borrow_mut().clear();
        type DriveImport = fn(&AutomataScriptSystem, i32, &mut AutomataDriveParams) -> bool;
        let drive: [(&str, DriveImport); 3] = [
            ("airplane", Self::import_airplane_params),
            ("helicopter", Self::import_helicopter_params),
            ("WatercraftDriveParams", Self::import_watercraft_params),
        ];
        for (field, import) in drive {
            if LuaHelp::get_field(&**lua, field, idx) {
                let mut p = AutomataDriveParams::default();
                let t = LuaTableRef::new(lua.clone(), -1);
                import(self, t.index, &mut p);
                set_group_drive_params(&g, &p);
                lua.pop(1);
                break;
            }
        }
        g.buffer_e8.borrow_mut().clear();
        if LuaHelp::get_field(&**lua, "playerdrive", idx) {
            let mut p = AutomataPlayerDriveParams::default();
            let t = LuaTableRef::new(lua.clone(), -1);
            self.import_player_drive_params(t.index, &mut p);
            set_group_player_drive_params(&g, &p);
            lua.pop(1);
        }
        let mut s = String::new();
        LuaHelp::read_table_field_string(&**lua, "csi_image", &mut s, idx);
        let csi = strtoul16(&s);
        let mut s2 = String::new();
        LuaHelp::read_table_field_string(&**lua, "source_building", &mut s2, idx);
        let src = strtoul16(&s2);
        g.value_f0.set(u64::from(csi) | u64::from(src) << 32);
        if LuaHelp::get_field(&**lua, "key_effects", idx) {
            let t = LuaTableRef::new(lua.clone(), -1);
            self.import_key_effects_table(t.index, &g);
            lua.pop(1);
        }
    }

    /// Reads the `occupant_group` table and imports each entry as an occupant group keyed by its string name; a null key is a fault. Pops the table and returns true.
    pub fn import_occupant_groups(&self) -> bool {
        let lua = self.lua();
        let mut t = sclua_table_ref_named(lua.clone(), "occupant_group");
        sclua_table_ref_begin(&mut t);
        while !t.at_end {
            self.import_occupant_group_entry(&lua);
            sclua_table_ref_next(&mut t);
        }
        lua.pop(1);
        true
    }

    /// Loop body: imports one occupant group entry, keyed by its name and table index.
    fn import_occupant_group_entry(&self, lua: &Rc<dyn LuaInterface>) {
        let key = lua.to_string(-2).expect("ToString(-2) null: the original crashes in strlen");
        let r = LuaTableRef::new(lua.clone(), -1);
        self.import_single_occupant_group(&EngineString::from_str(&key), r.index.trunc::<i16>());
    }

    /// Creates an automaton from script arguments. With an entry context, the group is the first argument as a hex value, and the position is three floats from arguments 1 to 3 (defaulting to zero).
    /// Flags default to 0x02000002. When there are at least 5 arguments, the fifth argument as a uint32, OR'd with 2, replaces them.
    /// When there are at least 8 arguments, the key is three hex values from arguments 5 to 7; otherwise it is zeros. An argument at index 8, if present, is read as a byte but never used, and the final argument of the creation call is always 0.
    /// Calls `StaticCreateAutomaton` with the group, position, flags, key, a null argument and 0. A new automaton is registered in the game data registry, and output slot 1 receives a variant holding the automaton or null. Returns true.
    pub fn s_create_automaton(
        entry_data: *mut c_void,
        input: &dyn CommandParameterSetInterface,
        out: &dyn CommandParameterSetInterface,
        gdr: &dyn GameDataRegistryInterface,
    ) -> bool {
        let ctx = gdr.get_entry_context(gdr.get_entry_id_value(entry_data));
        let mut a: Option<Rc<dyn AutomatonInterface>> = None;
        if !ctx.is_null() {
            let n = input.get_parameter_count();
            let mut pos = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
            let mut flags = CREATE_AUTOMATON_FLAGS;
            let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
            let mut unused: u8 = 0;
            let group = Self::get_hex_from_variant(&*param(input, 0));
            param(input, 1).get_val_float32(&mut pos.x);
            param(input, 2).get_val_float32(&mut pos.y);
            param(input, 3).get_val_float32(&mut pos.z);
            if n >= 5 {
                param(input, 4).get_val_uint32(&mut flags);
                flags |= 2;
                if n >= 8 {
                    key.type_id = Self::get_hex_from_variant(&*param(input, 5));
                    key.group_id = Self::get_hex_from_variant(&*param(input, 6));
                    key.instance_id = Self::get_hex_from_variant(&*param(input, 7));
                    if n != 8 {
                        param(input, 8).get_val_uint8(&mut unused);
                    }
                }
            }
            a = crate::automata::AutomataManager::static_create_automaton(group, &pos, flags, &key, None, 0);
        }
        if let Some(a) = &a {
            a.register_in_game_data_registry();
        }
        out.set_parameter(1, &*variant_unknown(a.map(|a| a as Rc<dyn Object>)));
        true
    }
}

#[cfg(test)]
mod tests_small_functions;

#[cfg(test)]
mod tests_gdr_registry_calls;

#[cfg(test)]
mod tests_import_readers;

#[cfg(test)]
mod tests_init_scripts;
#[cfg(test)]
mod tests_lua_error_unwind;

#[cfg(test)]
mod tests_strtoul16 {
    /// Behaviour: a hex string past 32 bits keeps its low 32 bits.
    /// Why: the original's `long` has 64 bits and the value is stored in an `int`. Red before the
    /// fix on Windows, whose `strtoul` stops at 0xFFFFFFFF.
    #[test]
    fn hex_past_32_bits_keeps_the_low_bits() {
        assert_eq!(super::strtoul16("100000001"), 1);
        assert_eq!(super::strtoul16("0x1A2B\0FF"), 0x1A2B);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<ScriptSystemState>();
    };

    #[test]
    fn new_system_starts_idle() {
        let s = AutomataScriptSystem::new();
        assert_eq!(*s.st.borrow(), ScriptSystemState::default());
        assert!(!s.initialized() && !s.flag_30());
        assert_eq!(s.ref_count(), 0);
    }

    #[test]
    fn add_ref_counts_without_borrow_panics() {
        let s = AutomataScriptSystem::new();
        assert_eq!(s.add_ref(), 1);
        assert_eq!(s.add_ref(), 2);
        s.put_initialized(true);
        assert_eq!(s.release(), 1);
        assert!(s.initialized());
    }
}
