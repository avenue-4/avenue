//! Registers the node and value through the game data registry's `AddNode` and `AddValue` calls on the automata script system.
//! Looks up the root node entry (`GetRootNodeEntry`) and gets the entry ID (`GetEntryID`). Bit 0 of the priority value is forced on with `orl $0x1`. The add calls use vtable slots 3 and 5.
use super::*;
use std::cell::Cell;

/// A registry with programmable root and entry ids that counts the lookups and remembers the last child it was asked to add.
#[derive(Default)]
struct Gdr {
    root: Cell<u64>,
    entry_id: Cell<u64>,
    roots_asked: Cell<u32>,
    ids_asked: Cell<u32>,
    /// Number of `AddChildEntry` (node) calls.
    nodes_added: Cell<u32>,
    /// Number of `AddChildEntryCall` calls.
    calls_added: Cell<u32>,
    /// (parent entry, priority) of the last add.
    last_add: Cell<(u64, i32)>,
}
impl Object for Gdr {}
impl FakeGameDataRegistryInterface for Gdr {
    fn get_root_node_entry(&self) -> u64 {
        self.roots_asked.set(self.roots_asked.get() + 1);
        self.root.get()
    }
    fn get_entry_id(&self, _owner: Option<&Rc<dyn Object>>) -> u64 {
        self.ids_asked.set(self.ids_asked.get() + 1);
        self.entry_id.get()
    }
    fn add_child_entry(
        &self,
        _owner: Option<&Rc<dyn Object>>,
        _name: &str,
        parent: u64,
        prio: i32,
        _data: *mut c_void,
    ) -> u64 {
        self.nodes_added.set(self.nodes_added.get() + 1);
        self.last_add.set((parent, prio));
        11
    }
    fn add_child_entry_call(
        &self,
        _data: *mut c_void,
        _name: &str,
        _f: GameDataRegistry_ValueCallFn,
        parent: u64,
        prio: i32,
        _ctx: *mut c_void,
    ) -> u64 {
        self.calls_added.set(self.calls_added.get() + 1);
        self.last_add.set((parent, prio));
        77
    }
}

/// An owner that is only ever passed along.
struct Owner;
impl Object for Owner {}

fn noop(
    _: *mut c_void,
    _: Option<&Rc<dyn CommandParameterSetInterface>>,
    _: Option<&Rc<dyn CommandParameterSetInterface>>,
    _: &dyn GameDataRegistryInterface,
) -> bool {
    true
}

#[test]
fn add_value_parent_and_priority() {
    let g = Gdr::default();
    // With no owner, the root entry is 0, so the call returns 0 and adds no child entry.
    assert_eq!(gdr_add_value(&g, std::ptr::null_mut(), "x", noop, None, 0, std::ptr::null_mut()), 0);
    assert_eq!(g.calls_added.get(), 0);
    // No owner, root 5: the call entry under the root, priority | 1.
    g.root.set(5);
    assert_eq!(gdr_add_value(&g, std::ptr::null_mut(), "x", noop, None, 0, std::ptr::null_mut()), 77);
    assert_eq!(g.last_add.get(), (5, 1));
    assert_eq!(g.ids_asked.get(), 0);
    // With an owner: GetEntryID of it is the parent (the root is still asked first).
    let owner: Rc<dyn Object> = Rc::new(Owner);
    g.entry_id.set(9);
    assert_eq!(gdr_add_value(&g, std::ptr::null_mut(), "x", noop, Some(&owner), 2, std::ptr::null_mut()), 77);
    assert_eq!(g.last_add.get(), (9, 3));
    assert_eq!(g.roots_asked.get(), 3);
}

#[test]
fn add_node_root_or_parent() {
    let g = Gdr::default();
    // A null owner returns 0 before any registry call is made.
    assert_eq!(gdr_add_node(&g, None, "automata", None, 0, std::ptr::null_mut()), 0);
    assert_eq!(g.roots_asked.get(), 0);
    let owner: Rc<dyn Object> = Rc::new(Owner);
    let parent: Rc<dyn Object> = Rc::new(Owner);
    g.root.set(4);
    assert_eq!(gdr_add_node(&g, Some(&owner), "automata", None, 0, std::ptr::null_mut()), 11);
    assert_eq!(g.last_add.get().0, 4);
    // A parent not registered (GetEntryID 0): 0, no AddChildEntry.
    g.entry_id.set(0);
    assert_eq!(gdr_add_node(&g, Some(&owner), "automata", Some(&parent), 0, std::ptr::null_mut()), 0);
    assert_eq!(g.nodes_added.get(), 1);
    g.entry_id.set(6);
    assert_eq!(gdr_add_node(&g, Some(&owner), "automata", Some(&parent), 0, std::ptr::null_mut()), 11);
    assert_eq!(g.last_add.get().0, 6);
}
