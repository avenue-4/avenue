//! Named-entry tree that the UI and Lua bind to.
//! Registered as a system service at priority -1000000. It answers the registry interface and the service interface, and the service face is this struct's own subobject.
//! Holds the root node entry, a map from node objects to entries, a map from value and call keys to entries, and the lists of notification and message targets.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use framework::collections::HashMap;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::c_void;
use std::fmt::Write as _;
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::cast::*;
use framework::message2::{self, Message2 as _};

pub const SERVICE_ID: u32 = 0xebe0e860;
pub const SERVICE_PRIORITY: i32 = -1_000_000;

/// The interface ID of the system service.
/// The interface lookup delegates to the system service.
const IID_IGZ_SYSTEM_SERVICE: u32 = 0x287fb697;

/// Message type sent to targets when they are first told about existing entries.
pub const MSG_GAME_DATA_REGISTRY_ENTRY: u32 = <msg::GameDataRegistryEntry as MessageId>::ID;

/// Name given to the root node entry.
pub const ROOT_NAME: &str = "__root__";

/// What an entry keeps at its start.
enum EntryHead {
    /// Node entry: the `std::list<cEntry*>*` of children (list order).
    Children(Vec<u64>),
    /// Value entry: the exchange callback.
    Exchange(GameDataRegistry_ValueExchangeFn),
    /// Call entry: the call callback.
    Call(GameDataRegistry_ValueCallFn),
}

pub struct Entry {
    head: EntryHead,
    /// The object that a node entry was added with. The constructor takes a reference to it.
    node: Option<Rc<dyn Object>>,
    /// As a map key: the node's address, or the client's pointer
    /// (the entry's own address when the client passed 0).
    key: usize,
    name: EngineString,
    parent: u64,
    context: *mut c_void,
    flags: i32,
    is_node: bool,
}

impl Entry {
    /// Creates a node entry with an empty child list and the given flags. It holds a new reference (an Rc clone) to the node object.
    fn new_node(node: &Rc<dyn Object>, name: &str, parent: u64, flags: i32) -> Entry {
        Entry {
            head: EntryHead::Children(Vec::new()),
            node: Some(node.clone()),
            key: addr_of_unknown(node),
            name: EngineString::from_str(name),
            parent,
            context: std::ptr::null_mut(),
            flags,
            is_node: true,
        }
    }

    /// Creates a value entry with the given key, callback, parent and flags. The read-only bit (bit 0) is cleared from the flags.
    fn new_value(key: *mut c_void, name: &str, cb: GameDataRegistry_ValueExchangeFn, parent: u64, flags: i32) -> Entry {
        Entry {
            head: EntryHead::Exchange(cb),
            node: None,
            key: key as usize,
            name: EngineString::from_str(name),
            parent,
            context: std::ptr::null_mut(),
            flags: flags & !1,
            is_node: false,
        }
    }

    /// Creates a call entry with the given key, callback, parent and flags. Bit 0 is set in the flags.
    fn new_call(key: *mut c_void, name: &str, cb: GameDataRegistry_ValueCallFn, parent: u64, flags: i32) -> Entry {
        Entry {
            head: EntryHead::Call(cb),
            node: None,
            key: key as usize,
            name: EngineString::from_str(name),
            parent,
            context: std::ptr::null_mut(),
            flags: flags | 1,
            is_node: false,
        }
    }

    /// Reads or writes a value entry by calling its callback with its key. A null callback cannot occur, since a Rust fn pointer is never null.
    /// Node and call entries return false instead of invoking whatever the callback slot holds.
    fn do_value_exchange(
        key: usize,
        head: Option<GameDataRegistry_ValueExchangeFn>,
        v: &dyn VariantInterface,
        set: bool,
        reg: &dyn GameDataRegistryInterface,
    ) -> bool {
        match head {
            Some(cb) => cb(key as *mut c_void, v, set, reg),
            None => false,
        }
    }
}

/// The map key of a Object* (its address; the data pointer of the Rc).
fn addr_of_unknown(u: &Rc<dyn Object>) -> usize {
    Rc::as_ptr(u).cast::<()>() as usize
}

/// Unknown: the object the ctor creates to key the root node entry.
struct RootUnknown;

impl Object for RootUnknown {
    // Answers only the base unknown interface. Reference counting is handled by Rc, so there is no last-release action and no reader.
    framework::interfaces! { RootUnknown {
        dyn Object,
    } }
}

/// The members of GameDataRegistry after the SystemService base.
struct State {
    root: u64,
    /// Owner of every cEntry, by handle (the original's `new`/`delete`).
    entries: HashMap<u64, Box<Entry>>,
    /// A map from object to entry.
    node_map: BTreeMap<usize, u64>,
    /// A map from pointer to entry.
    value_map: BTreeMap<usize, u64>,
    targets: Vec<Rc<dyn GameDataRegistryNotificationTarget>>,
    message_targets: Vec<Rc<dyn MessageTarget2Interface>>,
}

impl State {
    /// `new cEntry(...)`: boxes the entry and returns its handle.
    fn alloc(&mut self, e: Entry) -> u64 {
        let b = Box::new(e);
        let h = &raw const *b as u64;
        self.entries.insert(h, b);
        h
    }

    fn children_mut(&mut self, h: u64) -> Option<&mut Vec<u64>> {
        match &mut self.entries.get_mut(&h)?.head {
            EntryHead::Children(c) => Some(c),
            _ => None,
        }
    }

    fn children(&self, h: u64) -> Option<Vec<u64>> {
        let e = self.entries.get(&h)?;
        match &e.head {
            EntryHead::Children(c) if e.is_node => Some(c.clone()),
            _ => None,
        }
    }

    /// Destroys an entry. A node releases its object, then its children are destroyed front to back, recursively. The name is freed with the entry.
    /// Released objects are pushed to `released`, so the caller can drop them after giving up its borrow.
    fn destroy_entry(&mut self, h: u64, released: &mut Vec<Rc<dyn Object>>) {
        let Some(mut e) = self.entries.remove(&h) else { return };
        if e.is_node {
            if let Some(o) = e.node.take() {
                released.push(o);
            }
            if let EntryHead::Children(ch) = std::mem::replace(&mut e.head, EntryHead::Children(Vec::new())) {
                for c in ch {
                    self.destroy_entry(c, released);
                }
            }
        }
    }
}

fn same_rc<T: ?Sized>(a: &Rc<T>, b: &Rc<T>) -> bool {
    Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>()
}

pub struct GameDataRegistry {
    /// Self handle: the interface methods (`&self` through `&dyn GameDataRegistryInterface`) hand the registry
    /// to the targets and the framework (`me_iface`), so no `Rc` reaches them (docs/ARCHITECTURE.md).
    me: Weak<GameDataRegistry>,
    pub service_id: Cell<u32>,
    pub service_running: Cell<bool>,
    state: RefCell<State>,
}

impl GameDataRegistry {
    /// Creates the registry with empty maps and lists, and the root node entry "__root__" with no parent and flags 0, keyed by a fresh base unknown object.
    pub fn new() -> Rc<GameDataRegistry> {
        let root_obj: Rc<dyn Object> = Rc::new(RootUnknown);
        let mut st = State {
            root: 0,
            entries: HashMap::default(),
            node_map: BTreeMap::new(),
            value_map: BTreeMap::new(),
            targets: Vec::new(),
            message_targets: Vec::new(),
        };
        let root = st.alloc(Entry::new_node(&root_obj, ROOT_NAME, 0, 0));
        st.root = root;
        st.node_map.insert(addr_of_unknown(&root_obj), root);
        Rc::new_cyclic(|me| GameDataRegistry {
            me: me.clone(),
            service_id: Cell::new(SERVICE_ID),
            service_running: Cell::new(false),
            state: RefCell::new(st),
        })
    }

    fn me_iface(&self) -> Option<Rc<dyn GameDataRegistryInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn GameDataRegistryInterface>)
    }

    fn known(&self, h: u64) -> bool {
        h != 0 && self.state.borrow().entries.contains_key(&h)
    }

    /// The `for (t : targets) t->OnGameDataRegistryNotification(this, ty, entry)` loop of
    /// AddChildEntry/RemoveEntry. The original walks the live list saving `next` before each call; the
    /// port walks a snapshot so a target may call back into the registry.
    fn notify(&self, ty: GameDataRegistry_eNotficationType, entry: u64) {
        let targets = self.state.borrow().targets.clone();
        let me = self.me_iface();
        for t in targets {
            t.on_game_data_registry_notification(me.as_ref(), ty, entry);
        }
    }

    /// The tail shared by the three `AddChildEntry`: map insert, `push_back` on the parent's child list, notify 3.
    fn link_new_entry(&self, h: u64, key: usize, node_map: bool, parent: u64) {
        {
            let mut st = self.state.borrow_mut();
            if node_map {
                st.node_map.insert(key, h);
            } else {
                st.value_map.insert(key, h);
            }
            if let Some(c) = st.children_mut(parent) {
                c.push(h);
            }
        }
        self.notify(GameDataRegistry_eNotficationType::TYPE_3, h);
    }

    /// Returns the map key for a value or call entry. When the key is null, the entry's own handle is used as its key and stored in the entry.
    fn fix_null_key(&self, h: u64, key: *mut c_void) -> usize {
        if !key.is_null() {
            return key as usize;
        }
        if let Some(e) = self.state.borrow_mut().entries.get_mut(&h) {
            e.key = h.wrap::<usize>();
        }
        h.wrap::<usize>()
    }

    /// Despite its name, this is a post-order walk: children are visited first, in list order and recursively, then the entry itself.
    /// Stops and returns false as soon as the visitor returns false. Returns true for a null handle.
    pub fn visit_breadth_first_reverse(&self, h: u64, visit: &mut dyn FnMut(u64) -> bool) -> bool {
        if !self.known(h) {
            return true;
        }
        let children = self.state.borrow().children(h);
        if let Some(ch) = children {
            for c in ch {
                if !self.visit_breadth_first_reverse(c, visit) {
                    return false;
                }
            }
        }
        visit(h)
    }

    /// Pre-order walk using an explicit stack. Children are pushed in reverse so they come out in list order.
    /// The visitor runs on the entry before its children are read. Returns true for a null handle.
    pub fn visit_depth_first(&self, h: u64, visit: &mut dyn FnMut(u64) -> bool) -> bool {
        if h == 0 {
            return true;
        }
        let mut stack = vec![h];
        while let Some(e) = stack.pop() {
            if !visit(e) {
                return false;
            }
            let children = self.state.borrow().children(e);
            if let Some(ch) = children {
                stack.extend(ch.iter().rev());
            }
        }
        true
    }

    /// Removes an entry and its whole subtree. The root cannot be removed.
    /// The subtree is collected post-order. For each entry, targets are notified of the removal (type 2), then the entry is erased from its map.
    /// Finally the entry is unlinked from its parent's child list and destroyed with its subtree. An unknown handle returns false.
    pub fn remove_entry(&self, h: u64) -> bool {
        if h == self.state.borrow().root {
            return false;
        }
        if !self.known(h) {
            return false;
        }
        let mut list: Vec<u64> = Vec::new();
        self.visit_breadth_first_reverse(h, &mut |e| remove_sub_tree_visit(e, &mut list));
        for &e in &list {
            self.notify(GameDataRegistry_eNotficationType::TYPE_2, e);
            let mut st = self.state.borrow_mut();
            let Some((is_node, key)) = st.entries.get(&e).map(|x| (x.is_node, x.key)) else { continue };
            if is_node {
                st.node_map.remove(&key);
            } else {
                st.value_map.remove(&key);
            }
        }
        let mut released = Vec::new();
        {
            let mut st = self.state.borrow_mut();
            let parent = st.entries.get(&h).map_or(0, |x| x.parent);
            let pos = st.children_mut(parent).and_then(|c| c.iter().position(|&x| x == h));
            if let Some(i) = pos {
                st.destroy_entry(h, &mut released);
                if let Some(c) = st.children_mut(parent) {
                    c.remove(i);
                }
            }
        }
        drop(released);
        true
    }

    /// Tells a newly added target about one existing entry by calling its notification callback with the registry, code 3 and the entry. Returns true.
    fn initial_target_notify(&self, entry: u64, target: &dyn GameDataRegistryNotificationTarget) -> bool {
        let me = self.me_iface();
        target.on_game_data_registry_notification(me.as_ref(), GameDataRegistry_eNotficationType::TYPE_3, entry);
        true
    }

    /// Sends a message to a new target describing one existing entry. The payload carries the registry as the void value, 3 as data2, and the entry as data3. The message is delivered and then released. Returns true.
    /// Delivery goes through the target's message-target-2 interface, since the plain message interface cannot be called through a shared pointer. Targets without that interface are skipped.
    fn initial_message_target_notify(&self, entry: u64, target: &dyn MessageTarget2Interface) -> bool {
        let msg = message2::StandardMessage::new();
        msg.set_type(MSG_GAME_DATA_REGISTRY_ENTRY);
        msg.set_data(1, std::ptr::from_ref::<GameDataRegistry>(self) as u64);
        msg.set_data(2, 3);
        msg.set_data(3, entry);
        let msg: message2::MessageRef = msg;
        if let Some(t) = target.as_message2_target() {
            t.do_message(&msg);
        }
        true
    }

    /// Builds the debug line for one entry: 'n' for a node or 'v' for a value, one '-' per ancestor, the entry handle in brackets, and the name. A value entry also gets its current value appended.
    /// This build discards the line, so nothing is printed. Returns true.
    pub fn dump_sub_tree_visit(&self, entry: u64) -> bool {
        let mut line = String::new();
        line.push(if self.is_node_entry(entry) { 'n' } else { 'v' });
        let mut p = entry;
        loop {
            p = self.get_parent_node_entry(p);
            if p == 0 {
                break;
            }
            line.push('-');
        }
        let _ = write!(line, " [{entry:#x}]  ");
        if let Some(n) = self.get_entry_name(entry) {
            line.push_str(n.as_str());
        }
        if !self.is_node_entry(entry) {
            // Reads the value into a temporary variant. If that succeeds, its string form is appended to the debug line.
            let v = ::av_lib::property::VariantCom::new().into_rc();
            if GameDataRegistryInterface::do_value_exchange(self, entry, &*v, false) {
                let mut s = EngineString::new();
                v.get_val_string(&mut s);
                line.push_str(" : ");
                line.push_str(s.as_str());
            }
        }
        line.push('\n');
        drop(line);
        true
    }
}

/// Appends the entry to the output list. Used as the visitor when collecting a subtree for removal. Returns true.
pub fn remove_sub_tree_visit(entry: u64, out: &mut Vec<u64>) -> bool {
    out.push(entry);
    true
}

impl Drop for GameDataRegistry {
    /// Destroys the registry. The whole tree is dropped from the root, then the message-target list, the notification-target list and both maps are cleared.
    fn drop(&mut self) {
        let st = self.state.get_mut();
        let mut released = Vec::new();
        let root = st.root;
        st.destroy_entry(root, &mut released);
        st.root = 0;
        st.message_targets.clear();
        st.targets.clear();
        st.value_map.clear();
        st.node_map.clear();
        st.entries.clear();
        drop(released);
    }
}

impl Object for GameDataRegistry {
    // Answers the registry's own interface with this object. The service interface is answered by the service subobject, and the base unknown interface is answered as well.
    // Reference counting goes to the service subobject with no last-release action, so the Rc count is the reference count.
    framework::interfaces! { GameDataRegistry {
        dyn GameDataRegistryInterface,
        struct GameDataRegistry,
        dyn Object,
    } }
}

/// The service interface is answered with the service subobject, which is this struct itself ([`av_base::Service`] is that subobject).
impl framework::object::InterfaceId for GameDataRegistry {
    const IID: u32 = IID_IGZ_SYSTEM_SERVICE;
}
framework::role_slot!(GameDataRegistry);

impl GameDataRegistryInterface for GameDataRegistry {
    /// Adds a node entry for the given object under the parent handle, with the given context. If the node is already registered, its existing handle is returned instead.
    /// The new entry is keyed by the node object, appended to the parent's children, and every target is notified (type 3). The parent is not checked.
    /// A null node, or a parent that is not a node entry, returns 0.
    fn add_child_entry(
        &self,
        node_object: Option<&Rc<dyn Object>>,
        node_name: &str,
        parent_handle: u64,
        priority: i32,
        context_ptr: *mut c_void,
    ) -> u64 {
        let existing = self.get_entry_id(node_object);
        if existing != 0 {
            return existing;
        }
        let Some(node) = node_object else { return 0 };
        if self.state.borrow().children(parent_handle).is_none() {
            return 0;
        }
        let mut e = Entry::new_node(node, node_name, parent_handle, priority);
        e.context = context_ptr;
        let key = e.key;
        let h = self.state.borrow_mut().alloc(e);
        self.link_new_entry(h, key, true, parent_handle);
        h
    }

    /// Adds a value entry under the parent, keyed by the given key, with the read-only bit cleared from the flags. Returns 0 if the key is already present or the parent is not a node entry.
    /// A null key makes the entry its own key. The entry is mapped, appended to the parent's children, and every target is notified (type 3).
    fn add_child_entry_value(
        &self,
        a0: *mut c_void,
        name: &str,
        exchange_fn: GameDataRegistry_ValueExchangeFn,
        parent: u64,
        flags: i32,
        context: *mut c_void,
    ) -> u64 {
        if self.state.borrow().value_map.contains_key(&(a0 as usize)) {
            return 0;
        }
        if !self.is_node_entry(parent) {
            return 0;
        }
        let mut e = Entry::new_value(a0, name, exchange_fn, parent, flags & !1);
        e.context = context;
        let h = self.state.borrow_mut().alloc(e);
        let key = self.fix_null_key(h, a0);
        self.link_new_entry(h, key, false, parent);
        h
    }

    /// Same as the value overload, but adds a call entry with bit 0 set in the flags.
    fn add_child_entry_call(
        &self,
        a0: *mut c_void,
        name: &str,
        call_fn: GameDataRegistry_ValueCallFn,
        parent: u64,
        flags: i32,
        context: *mut c_void,
    ) -> u64 {
        if self.state.borrow().value_map.contains_key(&(a0 as usize)) {
            return 0;
        }
        if !self.is_node_entry(parent) {
            return 0;
        }
        let mut e = Entry::new_call(a0, name, call_fn, parent, flags | 1);
        e.context = context;
        let h = self.state.borrow_mut().alloc(e);
        let key = self.fix_null_key(h, a0);
        self.link_new_entry(h, key, false, parent);
        h
    }

    /// Finds the entry for the given node object and removes it. Returns the result of the removal.
    fn remove_child_entry(&self, node: Option<&Rc<dyn Object>>) -> bool {
        let h = self.get_entry_id(node);
        if h == 0 {
            return false;
        }
        self.remove_entry(h)
    }

    /// Removes the value or call entry registered under the given key.
    fn remove_child_entry_value(&self, key: *mut c_void) -> bool {
        let h = self.state.borrow().value_map.get(&(key as usize)).copied();
        match h {
            Some(h) => self.remove_entry(h),
            None => false,
        }
    }

    /// Finds the handle of a node object, looked up by the object's identity. Returns 0 if it is not a node.
    fn get_entry_id(&self, node: Option<&Rc<dyn Object>>) -> u64 {
        let Some(u) = node else { return 0 };
        self.state.borrow().node_map.get(&addr_of_unknown(u)).copied().unwrap_or(0)
    }

    /// Returns the handle registered for the key, or 0 if there is none.
    fn get_entry_id_value(&self, key: *mut c_void) -> u64 {
        self.state.borrow().value_map.get(&(key as usize)).copied().unwrap_or(0)
    }

    /// Returns the node object of a node entry, or None if the entry is not a node.
    fn get_node(&self, entry: u64) -> Option<Rc<dyn Object>> {
        let st = self.state.borrow();
        let e = st.entries.get(&entry)?;
        if !e.is_node {
            return None;
        }
        e.node.clone()
    }

    /// Returns the key of a value or call entry, or null otherwise.
    fn get_value(&self, entry: u64) -> *mut c_void {
        let st = self.state.borrow();
        match st.entries.get(&entry) {
            Some(e) if !e.is_node => e.key as *mut c_void,
            _ => std::ptr::null_mut(),
        }
    }

    /// Returns true if the handle is a live entry in either the node map or the value and call map.
    fn is_valid_entry(&self, entry: u64) -> bool {
        let st = self.state.borrow();
        st.node_map.values().any(|&h| h == entry) || st.value_map.values().any(|&h| h == entry)
    }

    /// True for a non-null handle whose entry is a node.
    fn is_node_entry(&self, entry: u64) -> bool {
        self.state.borrow().entries.get(&entry).is_some_and(|e| e.is_node)
    }

    /// Returns the entry's name, or None for a null handle.
    fn get_entry_name(&self, entry: u64) -> Option<EngineString> {
        self.state.borrow().entries.get(&entry).map(|e| EngineString::from_str(e.name.as_str()))
    }

    /// Reads or writes the entry's value. Returns false for a null handle, or when setting a read-only entry (flag 2). Otherwise the entry does the exchange.
    fn do_value_exchange(&self, entry: u64, variant: &dyn VariantInterface, write: bool) -> bool {
        let (key, head, flags) = {
            let st = self.state.borrow();
            let Some(e) = st.entries.get(&entry) else { return false };
            let head = match e.head {
                EntryHead::Exchange(cb) => Some(cb),
                _ => None,
            };
            (e.key, head, e.flags)
        };
        if write && (flags & 2) != 0 {
            return false;
        }
        Entry::do_value_exchange(key, head, variant, write, self)
    }

    /// Calls the entry's call callback with its key and the in and out parameter sets. Returns false for a null handle or when there is no callback.
    /// On a value or node entry this returns false instead of calling whatever the callback slot holds.
    fn do_value_call(
        &self,
        entry: u64,
        in_params: Option<&Rc<dyn CommandParameterSetInterface>>,
        out_params: Option<&Rc<dyn CommandParameterSetInterface>>,
    ) -> bool {
        let (key, cb) = {
            let st = self.state.borrow();
            let Some(e) = st.entries.get(&entry) else { return false };
            match e.head {
                EntryHead::Call(cb) => (e.key, cb),
                _ => return false,
            }
        };
        cb(key as *mut c_void, in_params, out_params, self)
    }

    /// Sets the entry's context pointer. Returns false for a null handle.
    fn set_entry_context(&self, entry: u64, context: *mut c_void) -> bool {
        match self.state.borrow_mut().entries.get_mut(&entry) {
            Some(e) => {
                e.context = context;
                true
            }
            None => false,
        }
    }

    /// Returns the entry's context pointer, or null for a null handle.
    fn get_entry_context(&self, entry: u64) -> *mut c_void {
        self.state.borrow().entries.get(&entry).map_or(std::ptr::null_mut(), |e| e.context)
    }

    /// True if every bit in the given mask is set in the entry's flags.
    fn check_entry_flags(&self, entry: u64, mask: i32) -> bool {
        self.state.borrow().entries.get(&entry).is_some_and(|e| (e.flags & mask) == mask)
    }

    /// Returns the parent of the given entry, or 0 if the entry is null.
    fn get_parent_node_entry(&self, entry: u64) -> u64 {
        self.state.borrow().entries.get(&entry).map_or(0, |e| e.parent)
    }

    /// Returns the root node entry.
    fn get_root_node_entry(&self) -> u64 {
        self.state.borrow().root
    }

    /// Breadth-first walk from the entry using a queue: each dequeued entry is visited, then its children are queued in list order.
    /// Stops and returns false as soon as the visitor returns false; otherwise returns true, including for a null entry.
    fn visit_breadth_first(&self, entry: u64, visitor: GameDataRegistry_VisitorFn, context: *mut c_void) -> bool {
        if entry == 0 {
            return true;
        }
        let mut q = VecDeque::from([entry]);
        while let Some(e) = q.pop_front() {
            if !visitor(e, context) {
                return false;
            }
            let children = self.state.borrow().children(e);
            if let Some(ch) = children {
                q.extend(ch);
            }
        }
        true
    }

    /// Visits the children of a node entry in list order.
    /// Returns false if the visitor returns false, otherwise true.
    fn visit_immediate_children(
        &self,
        node_entry: u64,
        visitor_fn: GameDataRegistry_VisitorFn,
        out_state: *mut c_void,
    ) -> bool {
        let children = self.state.borrow().children(node_entry);
        if let Some(ch) = children {
            for c in ch {
                if !visitor_fn(c, out_state) {
                    return false;
                }
            }
        }
        true
    }

    /// Returns false if the target is already registered.
    /// Otherwise adds it to the list and replays every entry to it depth-first as an initial notification, then returns true.
    /// A null target is rejected and returns false, since the replay would fail on it.
    fn add_notification_target(&self, target: Option<&Rc<dyn GameDataRegistryNotificationTarget>>) -> bool {
        let Some(t) = target else { return false };
        {
            let mut st = self.state.borrow_mut();
            if st.targets.iter().any(|x| same_rc(x, t)) {
                return false;
            }
            st.targets.push(t.clone());
        }
        let root = self.state.borrow().root;
        self.visit_depth_first(root, &mut |e| self.initial_target_notify(e, &**t));
        true
    }

    /// Same as the other overload, but stores the target in the message-target list and replays with the initial message notification.
    /// Null targets are rejected the same way.
    fn add_notification_target_message(&self, message_target: Option<&Rc<dyn MessageTarget2Interface>>) -> bool {
        let Some(t) = message_target else { return false };
        {
            let mut st = self.state.borrow_mut();
            if st.message_targets.iter().any(|x| same_rc(x, t)) {
                return false;
            }
            st.message_targets.push(t.clone());
        }
        let root = self.state.borrow().root;
        self.visit_depth_first(root, &mut |e| self.initial_message_target_notify(e, &**t));
        true
    }

    /// Removes the first matching registration; returns false if the target was not registered.
    fn remove_notification_target(&self, target: Option<&Rc<dyn GameDataRegistryNotificationTarget>>) -> bool {
        let Some(t) = target else { return false };
        let removed = {
            let mut st = self.state.borrow_mut();
            let pos = st.targets.iter().position(|x| same_rc(x, t));
            pos.map(|i| st.targets.remove(i))
        };
        removed.is_some()
    }

    /// Same as above, for the message-target list.
    fn remove_notification_target_message(&self, message_target: Option<&Rc<dyn MessageTarget2Interface>>) -> bool {
        let Some(t) = message_target else { return false };
        let removed = {
            let mut st = self.state.borrow_mut();
            let pos = st.message_targets.iter().position(|x| same_rc(x, t));
            pos.map(|i| st.message_targets.remove(i))
        };
        removed.is_some()
    }

    /// Debug helper: dumps the subtree under the entry depth-first.
    /// Does nothing for a null entry.
    fn debug_dump_recursive(&self, entry: u64) {
        if entry == 0 {
            return;
        }
        self.visit_depth_first(entry, &mut |e| self.dump_sub_tree_visit(e));
    }
}

impl av_base::Service for GameDataRegistry {
    fn service_id(&self) -> u32 {
        self.service_id.get()
    }
    fn set_service_id(&self, id: u32) {
        self.service_id.set(id);
    }
    fn service_priority(&self) -> i32 {
        SERVICE_PRIORITY
    }
    fn service_tick_priority(&self) -> i32 {
        SERVICE_PRIORITY
    }
    fn is_service_running(&self) -> bool {
        self.service_running.get()
    }
    fn set_service_running(&self, running: bool) {
        self.service_running.set(running);
    }
    /// Registers this registry with the framework's tick list, then returns true.
    fn init(&self) -> bool {
        if let (Some(fw), Some(me)) = (ctx().try_fw(), self.me.upgrade()) {
            fw.add_to_tick(me as av_base::ServiceRef);
        }
        true
    }
    /// Shuts the registry down:
    /// - unregisters from the tick list;
    /// - notifies every notification target with a shutdown event (type 1, data 0), saving each next link before the call so the walk stays safe;
    /// - empties the node map and the value map;
    /// - recursively deletes every child of the root entry, releasing its node, and unlinks them, leaving the root itself in place;
    /// - clears the notification-target and message-target lists.
    ///   Returns true.
    fn shutdown(&self) -> bool {
        if let (Some(fw), Some(me)) = (ctx().try_fw(), self.me.upgrade()) {
            fw.remove_from_tick(&(me as av_base::ServiceRef));
        }
        self.notify(GameDataRegistry_eNotficationType::TYPE_1, 0);
        let mut released = Vec::new();
        let (targets, message_targets) = {
            let mut st = self.state.borrow_mut();
            st.node_map.clear();
            st.value_map.clear();
            let root = st.root;
            let children = st.children_mut(root).map(std::mem::take).unwrap_or_default();
            for c in children {
                st.destroy_entry(c, &mut released);
            }
            (std::mem::take(&mut st.targets), std::mem::take(&mut st.message_targets))
        };
        // Releases happen with no borrow held.
        drop(released);
        drop(targets);
        drop(message_targets);
        true
    }
    /// Tick handler; does nothing and returns true.
    fn on_tick(&self, n: u32) -> bool {
        let _ = n;
        true
    }
    /// Uses the default idle handler from the base service, which returns true.
    fn on_idle(&self, n: u32) -> bool {
        let _ = n;
        true
    }
}

#[cfg(test)]
mod tests_behaviour;
