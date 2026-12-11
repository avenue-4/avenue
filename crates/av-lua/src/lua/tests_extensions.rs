//! Calls the extension closures the registry bridge hangs under `sc4game` from Lua: `GDRCallExtention` for call
//! entries and `GDRExchangeExtention` for value entries. Covers every argument kind a script can pass (number,
//! boolean, string, nil, a registry table, a plain table, anything else), every result kind pushed back (number,
//! boolean, string, an object that is or is not a registry node), the skipped result id, an entry that is no longer
//! valid, and the Windows-1252 text of the game's scripts crossing the bridge both ways.
use std::cell::Cell;

use super::*;
use av_lib::command::CommandParameterSet;
use av_lib::property::VariantCom;

struct Node;
impl Object for Node {}

/// The test registry's entries: (entry, parent, name, is_node, is_call).
const ROOT: u64 = 0x100;
const X: u64 = 0x200;
const CHILD: u64 = 0x260;
const ECHO: u64 = 0x210;
const KINDS: u64 = 0x220;
const LEVEL: u64 = 0x230;
const GONE_CALL: u64 = 0x240;
const OBJECTS: u64 = 0x250;
const GONE_VALUE: u64 = 0x270;
const ENTRIES: [(u64, u64, &str, bool, bool); 9] = [
    (ROOT, 0, "", true, false),
    (X, ROOT, "x", true, false),
    (CHILD, X, "child", true, false),
    (ECHO, X, "echo", false, true),
    (KINDS, X, "kinds", false, true),
    (LEVEL, X, "level", false, false),
    (GONE_CALL, X, "gone", false, true),
    (OBJECTS, X, "objects", false, true),
    (GONE_VALUE, X, "gonevalue", false, false),
];

/// A game-data registry with call and value entries:
/// - `echo` returns its arguments under the same ids, plus one under the skipped id;
/// - `kinds` records the type and text of each argument, and which node a table argument named;
/// - `objects` returns the node of `x`, no object, and an object that is not in the registry;
/// - `level` keeps the last value set and hands it back;
/// - `gone` and `gonevalue` stop being valid once registered.
struct Registry {
    nodes: Vec<(u64, Rc<dyn Object>)>,
    stranger: Rc<dyn Object>,
    seen: RefCell<Vec<(u32, String, Option<u64>)>>,
    level: Rc<dyn VariantInterface>,
    retired: Cell<bool>,
}

impl Registry {
    fn new() -> Rc<Registry> {
        let nodes = ENTRIES.iter().filter(|e| e.3).map(|e| (e.0, Rc::new(Node) as Rc<dyn Object>)).collect();
        Rc::new(Registry {
            nodes,
            stranger: Rc::new(Node),
            seen: RefCell::new(Vec::new()),
            level: VariantCom::new().into_rc(),
            retired: Cell::new(false),
        })
    }

    fn entry(&self, id: u64) -> Option<(u64, u64, &'static str, bool, bool)> {
        if self.retired.get() && (id == GONE_CALL || id == GONE_VALUE) {
            return None;
        }
        ENTRIES.iter().find(|e| e.0 == id).copied()
    }

    fn node_entry(&self, node: &Rc<dyn Object>) -> u64 {
        self.nodes.iter().find(|(_, n)| Rc::ptr_eq(n, node)).map_or(0, |(e, _)| *e)
    }
}

impl Object for Registry {}

impl GameDataRegistryInterface for Registry {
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
    fn get_entry_id(&self, node: Option<&Rc<dyn Object>>) -> u64 {
        node.map_or(0, |n| self.node_entry(n))
    }
    fn get_entry_id_value(&self, _: *mut c_void) -> u64 {
        unreachable!()
    }
    fn get_node(&self, entry: u64) -> Option<Rc<dyn Object>> {
        self.nodes.iter().find(|(e, _)| *e == entry).map(|(_, n)| n.clone())
    }
    fn get_value(&self, entry: u64) -> *mut c_void {
        (entry + 1) as *mut c_void
    }
    fn is_valid_entry(&self, entry: u64) -> bool {
        self.entry(entry).is_some()
    }
    fn is_node_entry(&self, entry: u64) -> bool {
        self.entry(entry).is_some_and(|e| e.3)
    }
    fn get_entry_name(&self, entry: u64) -> Option<EngineString> {
        self.entry(entry).map(|e| EngineString::from_str(e.2))
    }
    fn do_value_exchange(&self, entry: u64, value: &dyn VariantInterface, set: bool) -> bool {
        assert_eq!(entry, LEVEL, "only `level` is a value entry that stays valid");
        if set { self.level.copy_from(value) } else { value.copy_from(&*self.level) }
    }
    fn do_value_call(
        &self,
        entry: u64,
        input: Option<&Rc<dyn CommandParameterSetInterface>>,
        output: Option<&Rc<dyn CommandParameterSetInterface>>,
    ) -> bool {
        let (input, output) = (input.expect("the first parameter set"), output.expect("the second parameter set"));
        let ids = || {
            let mut ids = Vec::new();
            let mut id = input.get_first_parameter_id();
            while id != u32::MAX {
                ids.push(id);
                id = input.get_next_parameter_id(id);
            }
            ids
        };
        match entry {
            ECHO => {
                for id in ids() {
                    let value = input.get_parameter(id).expect("a parameter");
                    output.set_parameter(id, &*value);
                }
                let hidden = VariantCom::new().into_rc();
                hidden.set_val_string(&EngineString::from_str("hidden"));
                output.set_parameter(GDR_SKIPPED_PARAMETER_ID, &*hidden);
            }
            KINDS => {
                for id in ids() {
                    let value = input.get_parameter(id).expect("a parameter");
                    let mut text = EngineString::new();
                    match value.get_type() {
                        11 => text = EngineString::from_str(&value.get_val_float64_2().to_string()),
                        16 => {}
                        _ => value.get_val_string(&mut text),
                    }
                    let node = (value.get_type() == 16).then(|| self.get_entry_id(value.get_val_unknown_2().as_ref()));
                    self.seen.borrow_mut().push((value.get_type(), text.as_str().to_owned(), node));
                }
            }
            OBJECTS => {
                let objects = [self.get_node(X), None, Some(self.stranger.clone())];
                for (id, object) in (0u32..).zip(objects) {
                    let value = VariantCom::new().into_rc();
                    value.set_val_unknown(object.as_ref());
                    output.set_parameter(id, &*value);
                }
            }
            other => panic!("no call entry {other:#x}"),
        }
        true
    }
    fn set_entry_context(&self, _: u64, _: *mut c_void) -> bool {
        unreachable!()
    }
    fn get_entry_context(&self, _: u64) -> *mut c_void {
        unreachable!()
    }
    fn check_entry_flags(&self, entry: u64, flags: i32) -> bool {
        flags == 1 && ENTRIES.iter().any(|e| e.0 == entry && e.4)
    }
    fn get_parent_node_entry(&self, entry: u64) -> u64 {
        ENTRIES.iter().find(|e| e.0 == entry).map_or(0, |e| e.1)
    }
    fn get_root_node_entry(&self) -> u64 {
        ROOT
    }
    fn visit_breadth_first(&self, _: u64, _: GameDataRegistry_VisitorFn, _: *mut c_void) -> bool {
        true
    }
    fn visit_immediate_children(&self, _: u64, _: GameDataRegistry_VisitorFn, _: *mut c_void) -> bool {
        unreachable!()
    }
    fn add_notification_target(&self, _: Option<&Rc<dyn GameDataRegistryNotificationTarget>>) -> bool {
        true
    }
    fn add_notification_target_message(&self, _: Option<&Rc<dyn MessageTarget2Interface>>) -> bool {
        unreachable!()
    }
    fn remove_notification_target(&self, _: Option<&Rc<dyn GameDataRegistryNotificationTarget>>) -> bool {
        true
    }
    fn remove_notification_target_message(&self, _: Option<&Rc<dyn MessageTarget2Interface>>) -> bool {
        unreachable!()
    }
    fn debug_dump_recursive(&self, _: u64) {
        unreachable!()
    }
}

struct Env(Rc<Registry>);
impl LuaEnv for Env {
    fn game_data_registry(&self) -> Option<Rc<dyn GameDataRegistryInterface>> {
        Some(self.0.clone())
    }
    fn new_command_parameter_set(&self) -> Rc<dyn CommandParameterSetInterface> {
        CommandParameterSet::new()
    }
    fn new_variant(&self) -> Rc<dyn VariantInterface> {
        VariantCom::new().into_rc()
    }
}

/// A state opened as the app opens it (126: the standard libraries), whose `sc4game` holds every entry of the test
/// registry.
fn open() -> (Rc<Lua>, Rc<Registry>) {
    let registry = Registry::new();
    let sc = Lua::new();
    sc.set_env(Rc::new(Env(registry.clone())));
    assert!(sc.Open(126));
    let reg: Rc<dyn GameDataRegistryInterface> = registry.clone();
    for entry in ENTRIES {
        sc.OnGameDataRegistryNotification(Some(&reg), 3, entry.0);
    }
    (sc, registry)
}

/// Runs `code` and reads the global `r` as text (`tostring`).
fn run(sc: &Lua, code: &str) -> String {
    assert_eq!(LuaInterface::do_string(sc, code), 0, "{code}");
    assert_eq!(LuaInterface::do_string(sc, "r = tostring(r)"), 0);
    LuaInterface::get_global(sc, "r");
    let text = LuaInterface::to_string(sc, -1).unwrap_or_default();
    LuaInterface::set_top(sc, 0);
    text
}

/// How many results the expression gives (Lua 5.0 has no `select`: a vararg function counts them in `arg.n`).
fn count_of(sc: &Lua, call: &str) -> String {
    run(sc, &format!("r = (function(...) return arg.n end)({call})"))
}

/// Behaviour: a call entry gets every argument as the game's variant of its Lua type (number as float64, boolean,
/// string, nil as an empty object, a registry table as its node, a plain table as an empty object, anything else as
/// 0.0) and returns its results by id, leaving out the skipped id. Why: `GDRCallExtention` and `arg_to_variant`
/// translate both ways, and a script reads the results positionally.
#[test]
fn a_call_entry_gets_each_argument_kind_and_returns_its_results_in_order() {
    let (sc, registry) = open();
    assert_eq!(run(&sc, "r = type(sc4game.x.echo)"), "function");
    assert_eq!(count_of(&sc, "sc4game.x.echo(1.5, true, 'abc', nil)"), "4", "the skipped id is not returned");
    assert_eq!(run(&sc, "a, b, c, d = sc4game.x.echo(1.5, true, 'abc', nil) r = a"), "1.5");
    assert_eq!(run(&sc, "r = b"), "true");
    assert_eq!(run(&sc, "r = c"), "abc");
    assert_eq!(run(&sc, "r = type(d)"), "nil", "nil goes as no object and comes back as nil");

    run(&sc, "sc4game.x.kinds(2, false, 'txt', nil, sc4game.x.child, {}, print)");
    let seen = registry.seen.take();
    let kinds: Vec<(u32, &str, Option<u64>)> = seen.iter().map(|(t, s, n)| (*t, s.as_str(), *n)).collect();
    assert_eq!(
        kinds,
        [
            (11, "2", None),
            (1, "0", None),
            (0x800e, "txt", None),
            (16, "", Some(0)),
            (16, "", Some(CHILD)),
            (16, "", Some(0)),
            (11, "0", None),
        ],
        "float64, bool, string, no object, the child's node, no object, 0.0"
    );
}

/// Behaviour: an object result is the Lua table of its registry node; no object, or one the registry does not know,
/// is nil. Why: `push_variant`'s type 16 looks the node up in the Lua registry by its entry id.
#[test]
fn an_object_result_is_its_nodes_table_or_nil() {
    let (sc, _registry) = open();
    assert_eq!(run(&sc, "a, b, c = sc4game.x.objects() r = (a == sc4game.x)"), "true");
    assert_eq!(run(&sc, "r = type(b)"), "nil");
    assert_eq!(run(&sc, "r = type(c)"), "nil");
}

/// Behaviour: a value entry with an argument sets the value, and without one gives the value back as one result.
/// Why: `GDRExchangeExtention` always returns one result.
#[test]
fn a_value_entry_sets_with_an_argument_and_reads_without_one() {
    let (sc, _registry) = open();
    assert_eq!(count_of(&sc, "sc4game.x.level(42)"), "1");
    assert_eq!(run(&sc, "r = sc4game.x.level()"), "42");
    run(&sc, "sc4game.x.level('high')");
    assert_eq!(run(&sc, "r = sc4game.x.level()"), "high");
    run(&sc, "sc4game.x.level(true)");
    assert_eq!(run(&sc, "r = sc4game.x.level()"), "true");
}

/// Behaviour: once an entry is no longer valid its call gives no result and its value function one (whatever is on
/// top of its stack), without reaching the registry. Why: both extensions check `IsValidEntry` first.
#[test]
fn an_entry_that_is_no_longer_valid_reaches_nothing() {
    let (sc, registry) = open();
    registry.retired.set(true);
    assert_eq!(count_of(&sc, "sc4game.x.gone(1, 2)"), "0");
    assert_eq!(count_of(&sc, "sc4game.x.gonevalue(7)"), "1");
    assert_eq!(run(&sc, "r = sc4game.x.gonevalue(7)"), "7");
}

/// Behaviour: a script string with a Windows-1252 byte (146, the curly apostrophe) reaches the game as that
/// character and comes back to the script as the same single byte. Why: the game's scripts are Windows-1252 text;
/// read as UTF-8 the byte became U+FFFD, and the string came back three bytes long and different.
#[test]
fn windows_1252_text_crosses_the_bridge_both_ways() {
    let (sc, registry) = open();
    run(&sc, "sc4game.x.kinds('Mayor\\146s office \\233t\\233')");
    assert_eq!(registry.seen.take()[0].1, "Mayor\u{2019}s office \u{e9}t\u{e9}");
    assert_eq!(run(&sc, "e = sc4game.x.echo('A\\146B') r = (e == 'A\\146B')"), "true");
    assert_eq!(run(&sc, "r = string.len(e)"), "3");
    run(&sc, "sc4game.x.level('caf\\233')");
    assert_eq!(run(&sc, "r = (sc4game.x.level() == 'caf\\233')"), "true");
}

/// Behaviour: each of the 256 bytes reads as one character and writes back as the same byte; a character outside
/// the code page writes as `?`. Why: a string a script passes through the game must come back unchanged.
#[test]
fn every_windows_1252_byte_reads_as_one_character_and_back() {
    let all: Vec<u8> = (0..=255).collect();
    let text = decode_windows_1252(&all);
    assert_eq!(text.chars().count(), 256);
    assert_eq!(encode_windows_1252(&text), all);
    assert_eq!(decode_windows_1252(b"\x80\x92\xe9"), "\u{20ac}\u{2019}\u{e9}");
    assert_eq!(encode_windows_1252("\u{65e5}\u{80}"), b"??");
}
