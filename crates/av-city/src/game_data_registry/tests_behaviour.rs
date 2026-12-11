//! Behaviour of the game data registry: the named-entry tree that the UI and the Lua layer bind to.
//! Covers node, value and call registration, lookups by object and by key, duplicate and missing
//! keys, flags and context pointers, removal of whole subtrees, the three tree walks, the
//! notification targets and the service lifecycle.

use super::*;
use av_testkit::{FakeValue, FakeVariant};
use std::cell::RefCell;

thread_local! {
    /// `(key, write)` of every value exchange callback invocation.
    static EXCHANGES: RefCell<Vec<(usize, bool)>> = const { RefCell::new(Vec::new()) };
    /// Key of every call callback invocation.
    static CALLS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    /// Every entry a visitor saw, in order.
    static VISITS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    /// Context pointers the visitor received.
    static VISIT_CONTEXTS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    /// The visitor answers false once it has seen this many entries.
    static VISIT_LIMIT: Cell<usize> = const { Cell::new(usize::MAX) };
}

/// A bare COM object to register as a node.
struct Node;
impl Object for Node {}

fn node() -> Rc<dyn Object> {
    Rc::new(Node)
}

/// A value callback: a read writes 7 into the variant, a write reads the variant (and succeeds).
fn exchange(key: *mut c_void, v: &dyn VariantInterface, write: bool, _reg: &dyn GameDataRegistryInterface) -> bool {
    EXCHANGES.with(|e| e.borrow_mut().push((key as usize, write)));
    if !write {
        v.set_val_uint32(7);
    }
    true
}

fn call(
    key: *mut c_void,
    _in: Option<&Rc<dyn CommandParameterSetInterface>>,
    _out: Option<&Rc<dyn CommandParameterSetInterface>>,
    _reg: &dyn GameDataRegistryInterface,
) -> bool {
    CALLS.with(|c| c.borrow_mut().push(key as usize));
    true
}

fn visit(h: u64, ctx: *mut c_void) -> bool {
    VISIT_CONTEXTS.with(|c| c.borrow_mut().push(ctx as usize));
    VISITS.with(|v| {
        v.borrow_mut().push(h);
        v.borrow().len() < VISIT_LIMIT.get()
    })
}

fn take_visits() -> Vec<u64> {
    VISITS.with(|v| std::mem::take(&mut *v.borrow_mut()))
}

fn key(n: usize) -> *mut c_void {
    n as *mut c_void
}

fn variant(v: u32) -> Rc<FakeVariant> {
    Rc::new(FakeVariant { value: RefCell::new(FakeValue::Uint32(v)) })
}

/// Records every notification it gets as `(type, entry)`.
#[derive(Default)]
struct Recorder {
    log: RefCell<Vec<(u32, u64)>>,
}
impl Object for Recorder {}
impl GameDataRegistryNotificationTarget for Recorder {
    fn on_game_data_registry_notification(
        &self,
        reg: Option<&Rc<dyn GameDataRegistryInterface>>,
        ty: GameDataRegistry_eNotficationType,
        value: u64,
    ) {
        assert!(reg.is_some(), "the registry always passes itself");
        self.log.borrow_mut().push((ty.0, value));
    }
}

fn recorder() -> (Rc<Recorder>, Rc<dyn GameDataRegistryNotificationTarget>) {
    let r = Rc::new(Recorder::default());
    let t: Rc<dyn GameDataRegistryNotificationTarget> = r.clone();
    (r, t)
}

/// A registry with root -> a -> (b, value v1, call c1) and root -> d.
struct Tree {
    reg: Rc<GameDataRegistry>,
    a: u64,
    b: u64,
    d: u64,
    v1: u64,
    c1: u64,
    na: Rc<dyn Object>,
    nb: Rc<dyn Object>,
}

fn tree() -> Tree {
    let reg = GameDataRegistry::new();
    let root = reg.get_root_node_entry();
    let (na, nb, nd) = (node(), node(), node());
    let a = reg.add_child_entry(Some(&na), "a", root, 0, std::ptr::null_mut());
    let b = reg.add_child_entry(Some(&nb), "b", a, 0, std::ptr::null_mut());
    let v1 = reg.add_child_entry_value(key(0x100), "v1", exchange, a, 0, std::ptr::null_mut());
    let c1 = reg.add_child_entry_call(key(0x200), "c1", call, a, 0, std::ptr::null_mut());
    let d = reg.add_child_entry(Some(&nd), "d", root, 0, std::ptr::null_mut());
    assert!([a, b, v1, c1, d].iter().all(|&h| h != 0));
    Tree { reg, a, b, d, v1, c1, na, nb }
}

fn name(reg: &GameDataRegistry, h: u64) -> Option<String> {
    reg.get_entry_name(h).map(|s| s.as_str().to_string())
}

/// Behaviour: a new registry holds only the root node entry "__root__", with no parent and no flags.
/// Why: the constructor creates the root keyed by a fresh base object so children can hang off it.
#[test]
fn new_registry_has_only_the_named_root() {
    let reg = GameDataRegistry::new();
    let root = reg.get_root_node_entry();
    assert_ne!(root, 0);
    assert_eq!(name(&reg, root).as_deref(), Some(ROOT_NAME));
    assert!(reg.is_node_entry(root));
    assert!(reg.is_valid_entry(root));
    assert_eq!(reg.get_parent_node_entry(root), 0);
    assert!(reg.get_node(root).is_some(), "the root keeps its key object");
    assert!(reg.check_entry_flags(root, 0));
    assert!(!reg.check_entry_flags(root, 1));
    assert!(reg.visit_immediate_children(root, visit, std::ptr::null_mut()));
    assert!(take_visits().is_empty());
}

/// Behaviour: adding a node returns a fresh handle whose name, parent, object, flags and context are those it was added with.
/// Why: the Lua bindings read every one of these back by handle.
#[test]
fn node_entry_keeps_name_parent_object_flags_and_context() {
    let reg = GameDataRegistry::new();
    let root = reg.get_root_node_entry();
    let n = node();
    let ctx_ptr = key(0xabc0);
    let h = reg.add_child_entry(Some(&n), "budget", root, 6, ctx_ptr);
    assert_ne!(h, 0);
    assert_eq!(name(&reg, h).as_deref(), Some("budget"));
    assert_eq!(reg.get_parent_node_entry(h), root);
    assert!(reg.is_node_entry(h) && reg.is_valid_entry(h));
    assert!(same_rc(&reg.get_node(h).unwrap(), &n));
    assert_eq!(reg.get_entry_id(Some(&n)), h);
    assert_eq!(reg.get_entry_context(h), ctx_ptr);
    assert!(reg.check_entry_flags(h, 6) && reg.check_entry_flags(h, 2) && !reg.check_entry_flags(h, 1));
    assert!(reg.get_value(h).is_null(), "a node has no value key");
}

/// Behaviour: registering the same object twice returns the first handle, whatever the new name or parent.
/// Why: the node map is keyed by object identity, so a node exists at most once in the tree.
#[test]
fn duplicate_node_returns_existing_handle() {
    let t = tree();
    let again = t.reg.add_child_entry(Some(&t.nb), "renamed", t.d, 0, std::ptr::null_mut());
    assert_eq!(again, t.b);
    assert_eq!(name(&t.reg, t.b).as_deref(), Some("b"), "the first registration is untouched");
    assert_eq!(t.reg.get_parent_node_entry(t.b), t.a);
    assert!(t.reg.visit_immediate_children(t.d, visit, std::ptr::null_mut()));
    assert!(take_visits().is_empty(), "nothing was appended under d");
}

/// Behaviour: a null object, a null parent, an unknown parent and a value-entry parent all refuse a node (0).
/// Why: only node entries own a child list; anything else has nowhere to link the child.
#[test]
fn node_with_missing_object_or_non_node_parent_is_refused() {
    let t = tree();
    let fresh = node();
    assert_eq!(t.reg.add_child_entry(None, "x", t.a, 0, std::ptr::null_mut()), 0);
    assert_eq!(t.reg.add_child_entry(Some(&fresh), "x", 0, 0, std::ptr::null_mut()), 0);
    assert_eq!(t.reg.add_child_entry(Some(&fresh), "x", 0xdead_beef, 0, std::ptr::null_mut()), 0);
    assert_eq!(t.reg.add_child_entry(Some(&fresh), "x", t.v1, 0, std::ptr::null_mut()), 0);
    assert_eq!(t.reg.add_child_entry(Some(&fresh), "x", t.c1, 0, std::ptr::null_mut()), 0);
    assert_eq!(t.reg.get_entry_id(Some(&fresh)), 0, "a refused node is not mapped");
    assert_eq!(t.reg.get_entry_id(None), 0);
}

/// Behaviour: a value entry clears flag bit 0 and a call entry sets it; both are found by key.
/// Why: bit 0 marks "callable", which the Lua side uses to decide between exchange and call.
#[test]
fn value_and_call_entries_differ_only_by_bit_zero() {
    let reg = GameDataRegistry::new();
    let root = reg.get_root_node_entry();
    let v = reg.add_child_entry_value(key(0x10), "v", exchange, root, 0b111, std::ptr::null_mut());
    let c = reg.add_child_entry_call(key(0x20), "c", call, root, 0b110, std::ptr::null_mut());
    assert!(!reg.check_entry_flags(v, 1) && reg.check_entry_flags(v, 0b110));
    assert!(reg.check_entry_flags(c, 0b111));
    assert_eq!(reg.get_entry_id_value(key(0x10)), v);
    assert_eq!(reg.get_entry_id_value(key(0x20)), c);
    assert_eq!(reg.get_value(v), key(0x10));
    assert_eq!(reg.get_value(c), key(0x20));
    assert!(!reg.is_node_entry(v) && !reg.is_node_entry(c));
    assert!(reg.get_node(v).is_none() && reg.get_node(c).is_none());
    assert!(reg.is_valid_entry(v) && reg.is_valid_entry(c));
}

/// Behaviour: a second value or call with a key already in use returns 0 and leaves the first entry in place.
/// Why: value and call entries share one key map, so a key identifies exactly one entry.
#[test]
fn duplicate_value_or_call_key_is_refused() {
    let t = tree();
    let root = t.reg.get_root_node_entry();
    assert_eq!(t.reg.add_child_entry_value(key(0x100), "dup", exchange, root, 0, std::ptr::null_mut()), 0);
    assert_eq!(t.reg.add_child_entry_call(key(0x100), "dup", call, root, 0, std::ptr::null_mut()), 0);
    assert_eq!(t.reg.add_child_entry_value(key(0x200), "dup", exchange, root, 0, std::ptr::null_mut()), 0);
    assert_eq!(t.reg.get_entry_id_value(key(0x100)), t.v1);
    assert_eq!(t.reg.get_entry_id_value(key(0x200)), t.c1);
}

/// Behaviour: a value or call whose parent is a value entry, unknown or 0 is refused.
/// Why: the parent must be a node entry; the check runs before any allocation.
#[test]
fn value_under_non_node_parent_is_refused() {
    let t = tree();
    assert_eq!(t.reg.add_child_entry_value(key(0x300), "x", exchange, t.v1, 0, std::ptr::null_mut()), 0);
    assert_eq!(t.reg.add_child_entry_call(key(0x301), "x", call, t.c1, 0, std::ptr::null_mut()), 0);
    assert_eq!(t.reg.add_child_entry_value(key(0x302), "x", exchange, 0, 0, std::ptr::null_mut()), 0);
    assert_eq!(t.reg.add_child_entry_call(key(0x303), "x", call, 12345, 0, std::ptr::null_mut()), 0);
    for k in 0x300..=0x303 {
        assert_eq!(t.reg.get_entry_id_value(key(k)), 0);
    }
}

/// Behaviour: a null key makes the entry its own key, so several null-key entries coexist and each reports its own handle as its value.
/// Why: clients without a natural key pass null; the original then keys the entry by its own address.
#[test]
fn null_key_entries_are_keyed_by_their_own_handle() {
    let reg = GameDataRegistry::new();
    let root = reg.get_root_node_entry();
    let v1 = reg.add_child_entry_value(std::ptr::null_mut(), "a", exchange, root, 0, std::ptr::null_mut());
    let v2 = reg.add_child_entry_value(std::ptr::null_mut(), "b", exchange, root, 0, std::ptr::null_mut());
    let c = reg.add_child_entry_call(std::ptr::null_mut(), "c", call, root, 0, std::ptr::null_mut());
    assert!(v1 != 0 && v2 != 0 && c != 0 && v1 != v2 && v2 != c);
    for h in [v1, v2, c] {
        assert_eq!(reg.get_value(h) as u64, h);
        assert_eq!(reg.get_entry_id_value(h as usize as *mut c_void), h);
    }
    assert_eq!(reg.get_entry_id_value(std::ptr::null_mut()), 0, "null itself is never a map key");
    assert!(reg.remove_child_entry_value(v2 as usize as *mut c_void));
    assert!(!reg.is_valid_entry(v2) && reg.is_valid_entry(v1));
}

/// Behaviour: a read exchange calls the value callback with the entry's key and write=false, and the callback's result comes back.
/// Why: Lua reads game values through this path.
#[test]
fn read_exchange_calls_the_value_callback_with_its_key() {
    let t = tree();
    EXCHANGES.with(|e| e.borrow_mut().clear());
    let v = variant(0);
    assert!(t.reg.do_value_exchange(t.v1, &*v, false));
    assert_eq!(*v.value.borrow(), FakeValue::Uint32(7));
    assert_eq!(EXCHANGES.with(|e| e.borrow().clone()), vec![(0x100, false)]);
}

/// Behaviour: a write to an entry with flag 2 is refused before the callback runs; a read of it still works.
/// Why: flag 2 marks a read-only value, which the Lua side may display but not change.
#[test]
fn read_only_flag_blocks_writes_but_not_reads() {
    let reg = GameDataRegistry::new();
    let root = reg.get_root_node_entry();
    let ro = reg.add_child_entry_value(key(0x40), "ro", exchange, root, 2, std::ptr::null_mut());
    EXCHANGES.with(|e| e.borrow_mut().clear());
    let v = variant(3);
    assert!(!reg.do_value_exchange(ro, &*v, true));
    assert!(EXCHANGES.with(|e| e.borrow().is_empty()));
    assert!(reg.do_value_exchange(ro, &*v, false));
    assert_eq!(EXCHANGES.with(|e| e.borrow().clone()), vec![(0x40, false)]);
}

/// Behaviour: exchanges on a node, a call entry, a removed entry or handle 0 return false without invoking any callback.
/// Why: only value entries carry an exchange callback; the port refuses instead of calling a foreign slot.
#[test]
fn exchange_on_non_value_entries_is_false() {
    let t = tree();
    EXCHANGES.with(|e| e.borrow_mut().clear());
    let v = variant(1);
    for h in [t.a, t.c1, 0, 0x1234] {
        assert!(!t.reg.do_value_exchange(h, &*v, false));
    }
    assert!(EXCHANGES.with(|e| e.borrow().is_empty()));
}

/// Behaviour: a value call runs the call callback with the key; on a value entry, a node or an unknown handle it is false.
/// Why: only call entries carry a call callback.
#[test]
fn value_call_only_runs_on_call_entries() {
    let t = tree();
    CALLS.with(|c| c.borrow_mut().clear());
    assert!(t.reg.do_value_call(t.c1, None, None));
    assert!(!t.reg.do_value_call(t.v1, None, None));
    assert!(!t.reg.do_value_call(t.a, None, None));
    assert!(!t.reg.do_value_call(0, None, None));
    assert_eq!(CALLS.with(|c| c.borrow().clone()), vec![0x200]);
}

/// Behaviour: the context pointer is replaced by `set_entry_context` and read back; an unknown entry refuses and reads null.
/// Why: Lua stores its per-entry userdata there.
#[test]
fn entry_context_round_trips_and_missing_entries_read_null() {
    let t = tree();
    assert!(t.reg.get_entry_context(t.v1).is_null());
    assert!(t.reg.set_entry_context(t.v1, key(0x77)));
    assert_eq!(t.reg.get_entry_context(t.v1), key(0x77));
    assert!(t.reg.set_entry_context(t.v1, std::ptr::null_mut()));
    assert!(t.reg.get_entry_context(t.v1).is_null());
    assert!(!t.reg.set_entry_context(0, key(1)));
    assert!(t.reg.get_entry_context(0).is_null());
    assert!(t.reg.get_entry_name(0).is_none());
    assert_eq!(t.reg.get_parent_node_entry(0), 0);
    assert!(!t.reg.check_entry_flags(0, 0));
}

/// Behaviour: the breadth-first walk visits level by level, children in insertion order; a null start visits nothing.
/// Why: the UI lists registry children in the order they were added.
#[test]
fn breadth_first_walk_is_level_order() {
    let t = tree();
    take_visits();
    let root = t.reg.get_root_node_entry();
    assert!(t.reg.visit_breadth_first(root, visit, key(0x99)));
    assert_eq!(take_visits(), vec![root, t.a, t.d, t.b, t.v1, t.c1]);
    assert!(VISIT_CONTEXTS.with(|c| c.borrow().iter().all(|&p| p == 0x99)), "the client pointer is passed through");
    assert!(t.reg.visit_breadth_first(0, visit, std::ptr::null_mut()));
    assert!(take_visits().is_empty());
}

/// Behaviour: the depth-first walk is pre-order and the "breadth first reverse" walk is post-order.
/// Why: removal relies on the post-order walk to tear children down before their parent.
#[test]
fn depth_first_is_pre_order_and_reverse_is_post_order() {
    let t = tree();
    let root = t.reg.get_root_node_entry();
    let mut pre = Vec::new();
    assert!(t.reg.visit_depth_first(root, &mut |h| {
        pre.push(h);
        true
    }));
    assert_eq!(pre, vec![root, t.a, t.b, t.v1, t.c1, t.d]);
    let mut post = Vec::new();
    assert!(t.reg.visit_breadth_first_reverse(root, &mut |h| {
        post.push(h);
        true
    }));
    assert_eq!(post, vec![t.b, t.v1, t.c1, t.a, t.d, root]);
    assert!(t.reg.visit_breadth_first_reverse(0, &mut |_| panic!("null start visits nothing")));
    assert!(t.reg.visit_depth_first(0, &mut |_| panic!("null start visits nothing")));
}

/// Behaviour: every walk stops at the first visitor that answers false and reports false.
/// Why: Lua searches stop as soon as they find their entry.
#[test]
fn walks_stop_at_the_first_false() {
    let t = tree();
    let root = t.reg.get_root_node_entry();
    VISIT_LIMIT.set(3);
    take_visits();
    assert!(!t.reg.visit_breadth_first(root, visit, std::ptr::null_mut()));
    assert_eq!(take_visits(), vec![root, t.a, t.d]);
    VISIT_LIMIT.set(2);
    assert!(!t.reg.visit_immediate_children(t.a, visit, std::ptr::null_mut()));
    assert_eq!(take_visits(), vec![t.b, t.v1]);
    VISIT_LIMIT.set(usize::MAX);
    let mut n = 0;
    assert!(!t.reg.visit_depth_first(root, &mut |_| {
        n += 1;
        n < 2
    }));
    assert_eq!(n, 2);
    let mut seen = Vec::new();
    assert!(!t.reg.visit_breadth_first_reverse(root, &mut |h| {
        seen.push(h);
        h != t.v1
    }));
    assert_eq!(seen, vec![t.b, t.v1]);
}

/// Behaviour: the immediate-children walk lists only direct children; on a leaf or unknown entry it visits nothing and returns true.
/// Why: value and call entries have no child list.
#[test]
fn immediate_children_of_leaf_or_unknown_is_empty() {
    let t = tree();
    take_visits();
    assert!(t.reg.visit_immediate_children(t.a, visit, std::ptr::null_mut()));
    assert_eq!(take_visits(), vec![t.b, t.v1, t.c1]);
    for h in [t.v1, t.c1, t.b, 0, 0x5555] {
        assert!(t.reg.visit_immediate_children(h, visit, std::ptr::null_mut()));
    }
    assert!(take_visits().is_empty());
}

/// Behaviour: removing a node removes its whole subtree from both maps and from the parent's child list; the siblings stay.
/// Why: a Lua table going away takes all of its fields with it.
#[test]
fn removing_a_node_removes_its_subtree() {
    let t = tree();
    let root = t.reg.get_root_node_entry();
    assert!(t.reg.remove_entry(t.a));
    for h in [t.a, t.b, t.v1, t.c1] {
        assert!(!t.reg.is_valid_entry(h));
        assert!(t.reg.get_entry_name(h).is_none());
    }
    assert_eq!(t.reg.get_entry_id(Some(&t.na)), 0);
    assert_eq!(t.reg.get_entry_id(Some(&t.nb)), 0);
    assert_eq!(t.reg.get_entry_id_value(key(0x100)), 0);
    assert_eq!(t.reg.get_entry_id_value(key(0x200)), 0);
    assert!(t.reg.is_valid_entry(t.d));
    take_visits();
    assert!(t.reg.visit_immediate_children(root, visit, std::ptr::null_mut()));
    assert_eq!(take_visits(), vec![t.d]);
    // The key is free again.
    let v = t.reg.add_child_entry_value(key(0x100), "v1", exchange, t.d, 0, std::ptr::null_mut());
    assert_ne!(v, 0);
}

/// Behaviour: removing a node releases the registry's reference to every node object in the subtree.
/// Why: the entry held a counted reference from the moment it was added.
#[test]
fn removal_releases_node_objects() {
    let t = tree();
    let (sa, sb) = (Rc::strong_count(&t.na), Rc::strong_count(&t.nb));
    assert!(t.reg.remove_child_entry(Some(&t.na)));
    assert_eq!(Rc::strong_count(&t.na), sa - 1);
    assert_eq!(Rc::strong_count(&t.nb), sb - 1);
}

/// Behaviour: the root, an unknown handle, handle 0 and an entry removed twice cannot be removed.
/// Why: the root anchors the tree, and a stale handle must not unlink anything.
#[test]
fn root_unknown_and_stale_handles_are_not_removable() {
    let t = tree();
    assert!(!t.reg.remove_entry(t.reg.get_root_node_entry()));
    assert!(!t.reg.remove_entry(0));
    assert!(!t.reg.remove_entry(0xfeed));
    assert!(t.reg.remove_entry(t.b));
    assert!(!t.reg.remove_entry(t.b));
    assert!(!t.reg.remove_child_entry(None));
    assert!(!t.reg.remove_child_entry(Some(&node())));
    assert!(!t.reg.remove_child_entry_value(key(0x999)));
    assert!(t.reg.remove_child_entry_value(key(0x200)));
    assert!(!t.reg.remove_child_entry_value(key(0x200)));
}

/// Behaviour: a new notification target is told about every existing entry (type 3) in depth-first order; later adds notify type 3 once.
/// Why: the Lua side builds its mirror of the tree from this replay, then keeps it in step.
#[test]
fn notification_target_gets_a_replay_then_live_adds() {
    let t = tree();
    let root = t.reg.get_root_node_entry();
    let (r, target) = recorder();
    assert!(t.reg.add_notification_target(Some(&target)));
    let replay: Vec<(u32, u64)> = [root, t.a, t.b, t.v1, t.c1, t.d].iter().map(|&h| (3, h)).collect();
    assert_eq!(*r.log.borrow(), replay);
    r.log.borrow_mut().clear();
    let v = t.reg.add_child_entry_value(key(0x500), "new", exchange, t.d, 0, std::ptr::null_mut());
    assert_eq!(*r.log.borrow(), vec![(3, v)]);
}

/// Behaviour: a removal notifies type 2 for each entry of the subtree, children first.
/// Why: listeners must drop children before the parent they hang from.
#[test]
fn removal_notifies_each_entry_post_order() {
    let t = tree();
    let (r, target) = recorder();
    assert!(t.reg.add_notification_target(Some(&target)));
    r.log.borrow_mut().clear();
    assert!(t.reg.remove_entry(t.a));
    assert_eq!(*r.log.borrow(), vec![(2, t.b), (2, t.v1), (2, t.c1), (2, t.a)]);
}

/// Behaviour: adding the same target twice or a null target is refused; removal works once; a removed target hears nothing more.
/// Why: the target list holds each listener at most once.
#[test]
fn notification_target_registration_is_unique() {
    let t = tree();
    let (r, target) = recorder();
    assert!(!t.reg.add_notification_target(None));
    assert!(t.reg.add_notification_target(Some(&target)));
    let replayed = r.log.borrow().len();
    assert!(!t.reg.add_notification_target(Some(&target)));
    assert_eq!(r.log.borrow().len(), replayed, "a refused add does not replay again");
    assert!(t.reg.remove_notification_target(Some(&target)));
    assert!(!t.reg.remove_notification_target(Some(&target)));
    assert!(!t.reg.remove_notification_target(None));
    t.reg.add_child_entry_value(key(0x600), "late", exchange, t.d, 0, std::ptr::null_mut());
    assert_eq!(r.log.borrow().len(), replayed);
}

/// Behaviour: a target may call back into the registry from its notification without a borrow panic.
/// Why: the Lua handler reads the entry's name and parent while it is being told about it.
#[test]
fn notification_target_may_reenter_the_registry() {
    struct Reader {
        names: RefCell<Vec<String>>,
    }
    impl Object for Reader {}
    impl GameDataRegistryNotificationTarget for Reader {
        fn on_game_data_registry_notification(
            &self,
            reg: Option<&Rc<dyn GameDataRegistryInterface>>,
            _ty: GameDataRegistry_eNotficationType,
            value: u64,
        ) {
            let reg = reg.expect("registry");
            reg.get_parent_node_entry(value);
            if let Some(n) = reg.get_entry_name(value) {
                self.names.borrow_mut().push(n.as_str().to_string());
            }
        }
    }
    let t = tree();
    let r = Rc::new(Reader { names: RefCell::default() });
    let target: Rc<dyn GameDataRegistryNotificationTarget> = r.clone();
    assert!(t.reg.add_notification_target(Some(&target)));
    t.reg.add_child_entry_call(key(0x700), "late", call, t.d, 0, std::ptr::null_mut());
    assert!(t.reg.remove_entry(t.d));
    let names = r.names.borrow().clone();
    assert_eq!(names, ["__root__", "a", "b", "v1", "c1", "d", "late", "late", "d"]);
}

/// Behaviour: a message target is replayed one `GameDataRegistryEntry` message per entry (data2 = 3, data3 = entry); duplicates and null are refused.
/// Why: script listeners that speak the message protocol learn the tree the same way as notification targets.
#[test]
fn message_target_gets_a_replay_of_entry_messages() {
    struct Bridge(framework::message2::TargetRef);
    impl Object for Bridge {}
    impl MessageTarget2Interface for Bridge {
        fn do_message(&mut self, _msg: &dyn framework::Message2) -> bool {
            true
        }
        fn as_message2_target(&self) -> Option<framework::message2::TargetRef> {
            Some(self.0.clone())
        }
    }
    let world = av_testkit::World::builder().build();
    let probe = world.probe("gdr");
    let entries = Rc::new(RefCell::new(Vec::new()));
    let sink = entries.clone();
    probe.on_message(move |m| sink.borrow_mut().push((m.get_data(2), m.get_data(3))));
    let t = tree();
    let root = t.reg.get_root_node_entry();
    let target: Rc<dyn MessageTarget2Interface> = Rc::new(Bridge(probe.target()));
    assert!(!t.reg.add_notification_target_message(None));
    assert!(t.reg.add_notification_target_message(Some(&target)));
    assert!(world.deliveries().iter().all(|&(tag, ty)| tag == "gdr" && ty == MSG_GAME_DATA_REGISTRY_ENTRY));
    let want: Vec<(u64, u64)> = [root, t.a, t.b, t.v1, t.c1, t.d].iter().map(|&h| (3, h)).collect();
    assert_eq!(*entries.borrow(), want);
    assert!(!t.reg.add_notification_target_message(Some(&target)));
    assert!(t.reg.remove_notification_target_message(Some(&target)));
    assert!(!t.reg.remove_notification_target_message(Some(&target)));
    assert!(!t.reg.remove_notification_target_message(None));
}

/// Behaviour: a message target without a message2 face is accepted but receives nothing.
/// Why: the port can only deliver through the message2 interface; other targets are skipped.
#[test]
fn message_target_without_message2_face_is_silent() {
    struct Mute;
    impl Object for Mute {}
    impl MessageTarget2Interface for Mute {
        fn do_message(&mut self, _msg: &dyn framework::Message2) -> bool {
            panic!("never delivered")
        }
    }
    let t = tree();
    let target: Rc<dyn MessageTarget2Interface> = Rc::new(Mute);
    assert!(t.reg.add_notification_target_message(Some(&target)));
}

/// Behaviour: service shutdown sends type 1 (entry 0) to every target, empties the tree down to the root and drops all targets.
/// Why: on game exit the Lua side must forget the tree before the registry is torn down.
#[test]
fn service_shutdown_clears_tree_and_targets() {
    let _world = av_testkit::World::builder().build();
    let t = tree();
    let root = t.reg.get_root_node_entry();
    let (r, target) = recorder();
    t.reg.add_notification_target(Some(&target));
    r.log.borrow_mut().clear();
    let before = Rc::strong_count(&t.na);
    assert!(av_base::Service::shutdown(&*t.reg));
    assert_eq!(*r.log.borrow(), vec![(1, 0)]);
    assert_eq!(Rc::strong_count(&t.na), before - 1, "node objects are released");
    assert_eq!(t.reg.get_root_node_entry(), root, "the root survives");
    assert!(t.reg.is_node_entry(root));
    for h in [t.a, t.b, t.v1, t.c1, t.d] {
        assert!(!t.reg.is_valid_entry(h));
    }
    take_visits();
    assert!(t.reg.visit_immediate_children(root, visit, std::ptr::null_mut()));
    assert!(take_visits().is_empty());
    // The target list is empty: a new entry notifies nobody, and the old target may register again.
    r.log.borrow_mut().clear();
    let n = node();
    assert_ne!(t.reg.add_child_entry(Some(&n), "again", root, 0, std::ptr::null_mut()), 0);
    assert!(r.log.borrow().is_empty());
    assert!(t.reg.add_notification_target(Some(&target)));
}

/// Behaviour: the service answers its fixed id and priorities, starts stopped, and init/tick/idle answer true with no framework.
/// Why: the framework orders services by these values; they are part of the boot contract.
#[test]
fn service_identity_and_lifecycle_defaults() {
    use av_base::Service;
    let _world = av_testkit::World::builder().build();
    let reg = GameDataRegistry::new();
    assert_eq!(reg.service_id(), SERVICE_ID);
    assert_eq!(reg.service_priority(), SERVICE_PRIORITY);
    assert_eq!(reg.service_tick_priority(), SERVICE_PRIORITY);
    assert!(!reg.is_service_running());
    reg.set_service_running(true);
    assert!(reg.is_service_running());
    reg.set_service_id(0x1234);
    assert_eq!(reg.service_id(), 0x1234);
    assert!(Service::init(&*reg));
    assert!(reg.on_tick(5) && reg.on_idle(5));
}

/// Behaviour: the debug dump reads each value entry once (through its exchange callback) and touches nothing else.
/// Why: the dump formats `name : value` lines for values only.
#[test]
fn debug_dump_reads_values_once_and_skips_null() {
    let t = tree();
    EXCHANGES.with(|e| e.borrow_mut().clear());
    t.reg.debug_dump_recursive(0);
    assert!(EXCHANGES.with(|e| e.borrow().is_empty()));
    t.reg.debug_dump_recursive(t.reg.get_root_node_entry());
    assert_eq!(EXCHANGES.with(|e| e.borrow().clone()), vec![(0x100, false)]);
    assert!(t.reg.dump_sub_tree_visit(t.c1));
    assert!(t.reg.dump_sub_tree_visit(t.a));
}

/// Behaviour: a thousand siblings keep insertion order and can be removed one by one, leaving an empty root.
/// Why: large Lua tables (e.g. every ordinance) live under one node.
#[test]
fn thousand_children_keep_order_and_remove_cleanly() {
    let reg = GameDataRegistry::new();
    let root = reg.get_root_node_entry();
    let handles: Vec<u64> = (1..=1000)
        .map(|i| reg.add_child_entry_value(key(i * 8), &format!("v{i}"), exchange, root, 0, std::ptr::null_mut()))
        .collect();
    assert!(handles.iter().all(|&h| h != 0));
    take_visits();
    assert!(reg.visit_immediate_children(root, visit, std::ptr::null_mut()));
    assert_eq!(take_visits(), handles);
    for (i, &h) in handles.iter().enumerate() {
        assert_eq!(name(&reg, h), Some(format!("v{}", i + 1)));
        assert!(reg.remove_child_entry_value(key((i + 1) * 8)));
    }
    assert!(reg.visit_immediate_children(root, visit, std::ptr::null_mut()));
    assert!(take_visits().is_empty());
}

/// Behaviour: dropping the registry releases every node object it still holds.
/// Why: the destructor deletes the whole tree from the root.
#[test]
fn dropping_the_registry_releases_node_objects() {
    let t = tree();
    let (na, nb) = (t.na.clone(), t.nb.clone());
    let (sa, sb) = (Rc::strong_count(&na), Rc::strong_count(&nb));
    drop(t);
    assert_eq!(Rc::strong_count(&na), sa - 2, "the tree's handle and the registry's entry are gone");
    assert_eq!(Rc::strong_count(&nb), sb - 2);
}

/// Behaviour: the registry answers its own interface through the object lookup.
/// Why: services fetch it by interface id from the framework.
#[test]
fn registry_answers_its_interface() {
    let reg = GameDataRegistry::new();
    let face = framework::object::role::<dyn GameDataRegistryInterface, _>(&reg).expect("registry face");
    assert_eq!(face.get_root_node_entry(), reg.get_root_node_entry());
}
