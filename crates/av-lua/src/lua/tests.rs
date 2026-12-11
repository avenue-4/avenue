use super::*;

/// Covers the cases where `getn` is missing, not a table, not a function, or raises an error, plus how `GetN` converts results to `(int)`: fractions are truncated, negatives are kept, and NaN, huge and non-numeric values are handled.
#[test]
fn get_n_of_every_kind_of_getn() {
    // Per case: the `do_string` status, `GetN(-1)`, `GetN(1)` and the stack top. `getn` results are
    // cut by `(int)double` (cvttsd2si: 1e10, -3e9 and NaN give 0x80000000), a numeric string is
    // converted, and no `getn`, a non-function `getn`, an error in it or a non-table give 0.
    let cases: [(&str, i32); 12] = [
        ("x={1,2,3}", 0),
        ("x=5", 0),
        ("getn=7 x={}", 0),
        ("function getn(t) return 3.9 end x={}", 3),
        ("function getn(t) return -2.5 end", -2),
        ("function getn(t) return 1e10 end", i32::MIN),
        ("function getn(t) return -3e9 end", i32::MIN),
        ("function getn(t) return 0/0 end", i32::MIN),
        ("function getn(t) return 'abc' end", 0),
        ("function getn(t) return '12.7' end", 12),
        ("function getn(t) error('boom') end", 0),
        ("function getn(t) return table.getn and 1 or 2 end", 0),
    ];
    let sc = Lua::new();
    assert!(sc.open_lua5(0));
    for (c, n) in cases {
        assert_eq!(LuaInterface::do_string(&*sc, c), 0, "{c}");
        LuaInterface::get_global(&*sc, "x");
        assert_eq!(sc.GetN(-1), n, "{c}: GetN(-1)");
        assert_eq!(sc.GetN(1), n, "{c}: GetN(1)");
        assert_eq!(LuaInterface::get_top(&*sc), 1, "{c}: top");
        LuaInterface::set_top(&*sc, 0);
    }
}

#[test]
fn cvttsd2si_matches_x86() {
    // cvttsd2si: out of range and NaN give the "integer indefinite" 0x80000000.
    assert_eq!(cvttsd2si(3.9), 3);
    assert_eq!(cvttsd2si(-2.5), -2);
    assert_eq!(cvttsd2si(1e10), i32::MIN);
    assert_eq!(cvttsd2si(f64::NAN), i32::MIN);
    assert_eq!(cvttsd2si(-2147483648.9), i32::MIN);
}

struct Dummy;
impl Object for Dummy {}

/// Registry tree: (entry, parent, name, `is_node`). Values are `entry + 1` as `void*`.
struct Reg {
    e: RefCell<Vec<(u64, u64, &'static str, bool)>>,
    node: Rc<dyn Object>,
}
impl Object for Reg {}
impl Reg {
    fn find(&self, id: u64) -> Option<(u64, u64, &'static str, bool)> {
        self.e.borrow().iter().find(|x| x.0 == id).copied()
    }
}
impl GameDataRegistryInterface for Reg {
    fn add_child_entry(&self, _: Option<&Rc<dyn Object>>, _: &str, _: u64, _: i32, _: *mut c_void) -> u64 {
        unreachable!()
    }
    fn add_child_entry_value(
        &self,
        _: *mut c_void,
        _: &str,
        _: GameDataRegistry_ValueExchangeFn,
        _: u64,
        _: i32,
        _: *mut c_void,
    ) -> u64 {
        unreachable!()
    }
    fn add_child_entry_call(
        &self,
        _: *mut c_void,
        _: &str,
        _: GameDataRegistry_ValueCallFn,
        _: u64,
        _: i32,
        _: *mut c_void,
    ) -> u64 {
        unreachable!()
    }
    fn remove_child_entry(&self, _: Option<&Rc<dyn Object>>) -> bool {
        unreachable!()
    }
    fn remove_child_entry_value(&self, _: *mut c_void) -> bool {
        unreachable!()
    }
    fn get_entry_id(&self, _: Option<&Rc<dyn Object>>) -> u64 {
        unreachable!()
    }
    fn get_entry_id_value(&self, _: *mut c_void) -> u64 {
        unreachable!()
    }
    fn get_node(&self, entry: u64) -> Option<Rc<dyn Object>> {
        self.find(entry).filter(|x| x.3).map(|_| self.node.clone())
    }
    fn get_value(&self, entry: u64) -> *mut c_void {
        (entry + 1) as *mut c_void
    }
    fn is_valid_entry(&self, entry: u64) -> bool {
        self.find(entry).is_some()
    }
    fn is_node_entry(&self, entry: u64) -> bool {
        self.find(entry).is_some_and(|x| x.3)
    }
    fn get_entry_name(&self, entry: u64) -> Option<EngineString> {
        self.find(entry).map(|x| EngineString::from_str(x.2))
    }
    fn do_value_exchange(&self, _: u64, _: &dyn VariantInterface, _: bool) -> bool {
        unreachable!()
    }
    fn do_value_call(
        &self,
        _: u64,
        _: Option<&Rc<dyn CommandParameterSetInterface>>,
        _: Option<&Rc<dyn CommandParameterSetInterface>>,
    ) -> bool {
        unreachable!()
    }
    fn set_entry_context(&self, _: u64, _: *mut c_void) -> bool {
        unreachable!()
    }
    fn get_entry_context(&self, _: u64) -> *mut c_void {
        unreachable!()
    }
    fn check_entry_flags(&self, _: u64, _: i32) -> bool {
        false
    }
    fn get_parent_node_entry(&self, entry: u64) -> u64 {
        self.find(entry).map_or(0, |x| x.1)
    }
    fn get_root_node_entry(&self) -> u64 {
        0x100
    }
    fn visit_breadth_first(&self, root: u64, f: GameDataRegistry_VisitorFn, ctx: *mut c_void) -> bool {
        let mut q = vec![root];
        while !q.is_empty() {
            let id = q.remove(0);
            f(id, ctx);
            q.extend(self.e.borrow().iter().filter(|x| x.1 == id && x.0 != id).map(|x| x.0));
        }
        true
    }
    fn visit_immediate_children(&self, _: u64, _: GameDataRegistry_VisitorFn, _: *mut c_void) -> bool {
        unreachable!()
    }
    fn add_notification_target(&self, _: Option<&Rc<dyn GameDataRegistryNotificationTarget>>) -> bool {
        unreachable!()
    }
    fn add_notification_target_message(&self, _: Option<&Rc<dyn MessageTarget2Interface>>) -> bool {
        unreachable!()
    }
    fn remove_notification_target(&self, _: Option<&Rc<dyn GameDataRegistryNotificationTarget>>) -> bool {
        unreachable!()
    }
    fn remove_notification_target_message(&self, _: Option<&Rc<dyn MessageTarget2Interface>>) -> bool {
        unreachable!()
    }
    fn debug_dump_recursive(&self, _: u64) {
        unreachable!()
    }
}

fn lua_str(sc: &Lua, code: &str) -> String {
    assert_eq!(LuaInterface::do_string(sc, &format!("r = tostring({code})")), 0);
    LuaInterface::get_global(sc, "r");
    let s = LuaInterface::to_string(sc, -1).unwrap();
    LuaInterface::set_top(sc, 0);
    s
}

/// Checks the Lua tree that `OnGameDataRegistryNotification` builds or removes for each registry notification, using a fake registry and the `ToDataRegistryEntryID`, `ToDataRegistryNode` and `ToDataRegistryValue` helpers, and the unregister visitor.
#[test]
fn registry_notifications_build_the_game_tree() {
    let reg: Rc<dyn GameDataRegistryInterface> = Rc::new(Reg {
        e: RefCell::new(vec![
            (0x100, 0, "", true),
            (0x200, 0x100, "city", true),
            (0x300, 0x200, "pop", false),
            (0x400, 0x200, "", true),
            (0x500, 0x400, "deep", true),
        ]),
        node: Rc::new(Dummy),
    });
    let sc = Lua::new();
    assert!(sc.open_lua5(0));
    for e in [0x100, 0x200, 0x300, 0x400, 0x500, 0x999] {
        sc.OnGameDataRegistryNotification(Some(&reg), 3, e);
        assert_eq!(LuaInterface::get_top(&*sc), 0, "SetTop(v5) at the end (SCLua.cpp:424)");
    }
    assert_eq!(lua_str(&sc, "type(sc4game)"), "table");
    assert_eq!(lua_str(&sc, "type(sc4game.city)"), "table");
    // value entry -> C closure with 3 upvalues (CheckEntryFlags(e, 1) false -> GDRExchangeExtention)
    assert_eq!(lua_str(&sc, "type(sc4game.city.pop)"), "function");
    // keys of city: _e, pop and the unnamed node keyed by its handle
    assert_eq!(lua_str(&sc, "(function() local n=0 for k,v in pairs(sc4game.city) do n=n+1 end return n end)()"), "3");

    // ToDataRegistryEntryID / Node / Value on sc4game.city (index -1 and absolute)
    LuaInterface::get_global(&*sc, "sc4game");
    LuaInterface::push_string(&*sc, "city");
    LuaInterface::raw_get(&*sc, -2);
    // Known bug kept: a negative index resolves to `top + idx`, one slot below the intended one, so -1 reads `sc4game` (no `_e`) instead of `city`.
    assert_eq!(sc.ToDataRegistryEntryID(Some(&reg), -1), 0);
    assert_eq!(sc.ToDataRegistryEntryID(Some(&reg), 2), 0x200);
    assert_eq!(LuaInterface::get_top(&*sc), 2);
    assert!(sc.ToDataRegistryNode(Some(&reg), 2).is_some());
    // null registry: EntryID first (no `_e` on sc4game, so no call), then `a2 == 0` -> 0
    assert!(sc.ToDataRegistryNode(None, 1).is_none());
    assert_eq!(sc.ToDataRegistryValue(Some(&reg), 2) as u64, 0x201);
    // sc4game itself: _e is not set on the root table -> 0
    assert_eq!(sc.ToDataRegistryEntryID(Some(&reg), 1), 0);
    // not a table -> 0 without touching the registry
    LuaInterface::push_number(&*sc, 1.0);
    assert_eq!(sc.ToDataRegistryEntryID(None, -1), 0);
    LuaInterface::set_top(&*sc, 0);

    // removal of a node: key cleared in the parent, registry[e] = nil for it and its node children
    sc.OnGameDataRegistryNotification(Some(&reg), 2, 0x200);
    assert_eq!(lua_str(&sc, "type(sc4game.city)"), "nil");
    for (e, nil) in [(0x100u64, false), (0x200, true), (0x400, true), (0x500, true)] {
        LuaInterface::set_top(&*sc, 0);
        sc.main_thread().push_light_user_data(e as *mut c_void);
        LuaInterface::raw_get(&*sc, LUA_REGISTRYINDEX);
        assert_eq!(LuaInterface::is_nil(&*sc, -1), nil, "registry[{e:#x}]");
        LuaInterface::set_top(&*sc, 0);
    }
    // type 1 (and type 2 on the root): global sc4game = nil and the whole tree unregistered
    sc.OnGameDataRegistryNotification(Some(&reg), 2, 0x100);
    assert_eq!(lua_str(&sc, "type(sc4game)"), "nil");
    sc.main_thread().push_light_user_data(0x100 as *mut c_void);
    LuaInterface::raw_get(&*sc, LUA_REGISTRYINDEX);
    assert!(LuaInterface::is_nil(&*sc, -1));
    LuaInterface::set_top(&*sc, 0);
}

/// A script resource is Windows-1252 text, not UTF-8: the buffer runs byte for byte. A script
/// with a byte above 0x7f in a string (a curly apostrophe in an advice title) runs to its last
/// statement and the string keeps that single byte (decimal escape 146).
#[test]
fn do_buffer_runs_a_script_with_non_utf8_bytes_whole() {
    let script: &[u8] = b"title = 'Mayor\x92s office'\nsame = (title == 'Mayor\\146s office') and 1 or 0";
    let sc = Lua::new();
    assert!(sc.open_lua5(0));
    assert_eq!(LuaInterface::do_buffer(&*sc, script, "script"), 0);
    LuaInterface::get_global(&*sc, "same");
    assert_eq!(LuaInterface::to_number(&*sc, -1), 1.0);
}

/// Opening a state with 126 (as the app and the automata scripts do) removes the file/OS escape hatches and refuses
/// precompiled chunks, while the base libraries stay. Why: `Open(126)` registers `io` and `os`, so any plugin `.dat` script
/// could read files or run shell commands.
#[test]
fn open_126_applies_the_plugin_sandbox() {
    if std::env::var_os("AVENUE_LUA_IO").is_some() {
        return;
    }
    let sc = Lua::new();
    assert!(sc.open_sandboxed(126));
    for g in ["io", "os", "debug", "loadfile", "dofile", "require"] {
        assert_eq!(lua_str(&sc, &format!("type({g})")), "nil", "{g} must be removed");
    }
    assert_eq!(lua_str(&sc, "type(string.format)"), "function");
    assert_eq!(sc.main_thread().do_buffer(b"\x1bLua", "bin"), 3);
    assert_eq!(lua_str(&sc, "loadstring('\\27Lua')"), "nil");
}
