//! The exemplar's own properties, its cohort, and a cached map: the own properties merged over the cohort's, sorted by ID (`GenerateCachedMap`).
//! Property entries are `Rc`s, so the reference counting is handled by cloning and dropping them. A cached entry can hold `None`. The persist-resource count is kept but frees nothing, since the `Rc` does.

use av_iface::msg::{self, MessageId};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use av_iface::*;

use crate::property::PropertyHolder;
use crate::send_message_a::send_message_a;

/// Message sent by `AddProperty`, `RemoveProperty` and `RemoveAllProperties`, carrying the key and `this`.
pub const MSG_EXEMPLAR_PROPERTIES_CHANGED: u32 = <msg::ExemplarChanged as MessageId>::ID;

/// An entry of the cached map (`cached`): the ID and a property reference that may be null
/// (a cohort's `GetProperty` can return null).
#[derive(Clone)]
pub struct CachedProperty {
    pub id: u32,
    pub property: Option<Rc<dyn PropertyInterface>>,
}

/// `std::lower_bound` by ID on a vector of `PropertyData` (the inline loop of `HasProperty`,
/// `GetProperty`, AddProperty...: `len >> 1`, compare the element's ID `>= id`).
fn lower_bound(v: &[CachedProperty], id: u32) -> usize {
    let mut first = 0usize;
    let mut len = v.len();
    while len != 0 {
        let half = len / 2;
        if v[first + half].id >= id {
            len = half;
        } else {
            first += half + 1;
            len = len - 1 - half;
        }
    }
    first
}

/// `AutoRefCount<cISCProperty>::operator=` of an entry: assign only when the pointer differs.
fn assign(slot: &mut Option<Rc<dyn PropertyInterface>>, p: Option<Rc<dyn PropertyInterface>>) {
    let same = match (slot.as_ref(), p.as_ref()) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    };
    if !same {
        *slot = p;
    }
}

/// The interface lookup (`IID_ISC_PROPERTY`) of an element popped from a `UnknownListInterface`.
fn as_property(u: &Rc<dyn Object>) -> Option<Rc<dyn PropertyInterface>> {
    crate::property::property_of(u)
}

/// Creates the list returned by `GetPropertyList`, the [`UnknownList`] from av_iface.
fn new_rz_unknown_list() -> Rc<dyn UnknownListInterface> {
    UnknownList::new()
}

/// cSCResExemplar (sizeof 0x70).
pub struct ResExemplar {
    /// The Rc of this object, for `SendMessageA`'s `this` (Serializable).
    me: Weak<ResExemplar>,
    /// Reference count of the persist resource.
    resource_ref_count: Cell<u32>,
    /// Identifies the persist resource.
    pub key: Cell<PersistResourceKey>,
    /// The exemplar's own properties.
    pub holder: PropertyHolder,
    /// An optional exemplar cohort.
    pub cohort: RefCell<Option<Rc<dyn ResExemplarCohortInterface>>>,
    /// Own properties over cohort properties, sorted by ID.
    pub cached: RefCell<Vec<CachedProperty>>,
}

framework::concrete_slot!(ResExemplar);

impl ResExemplar {
    /// Creates an exemplar with a zero persist-resource count and key, an empty property holder, no cohort and an empty cached map.
    pub fn new() -> Rc<Self> {
        {
            let rc = Rc::new_cyclic(|w| Self {
                me: w.clone(),
                resource_ref_count: Cell::new(0),
                key: Cell::new(PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }),
                holder: PropertyHolder::new(),
                cohort: RefCell::new(None),
                cached: RefCell::new(Vec::new()),
            });
            ResExemplar::publish_concrete(&rc);
            framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn persist::iface::PersistResourceInterface>));
            rc
        }
    }

    /// Sends a change message carrying the key and this exemplar, after `GetKey`
    /// returns a copy of `key`.
    fn send_changed(&self) {
        let key = self.key.get();
        let me: Option<Rc<dyn Serializable>> = self.me.upgrade().map(|r| r as Rc<dyn Serializable>);
        #[cfg(test)]
        if let Some(h) = SEND_HOOK.with(std::cell::Cell::get) {
            h(MSG_EXEMPLAR_PROPERTIES_CHANGED, key, me.is_some());
            return;
        }
        send_message_a(MSG_EXEMPLAR_PROPERTIES_CHANGED, &key, me.as_ref());
    }

    /// The cohort's property `id` when it has one: the property holder view
    /// (`as_isc_property_holder`)
    /// is asked whether it has the property; `None` when it does not, `Some` of the property lookup
    /// when it does.
    // `None`: the cohort has no such property; `Some(None)`: it has it but holds no value.
    #[allow(clippy::option_option)]
    fn cohort_property(
        cohort: &Rc<dyn ResExemplarCohortInterface>,
        id: u32,
    ) -> Option<Option<Rc<dyn PropertyInterface>>> {
        let h = cohort.as_isc_property_holder()?;
        if !h.has_property(id) {
            return None;
        }
        let h = cohort.as_isc_property_holder()?;
        Some(h.get_property(id))
    }

    /// Fills `target`, or the cached map when `None`. The target is cleared (releasing entries from the back) and reserved for the own property count.
    /// If there is a cohort, its properties are popped from the front of its list until it is empty, and each is placed at its `lower_bound` by ID, replacing an entry with an equal ID. Then the own properties are added in order the same way. A null entry popped from the cohort's list is not checked and is used directly.
    pub fn generate_cached_map(&self, target: Option<&mut Vec<CachedProperty>>) {
        let mut own_cached;
        let v: &mut Vec<CachedProperty> = if let Some(t) = target {
            t
        } else {
            own_cached = self.cached.borrow_mut();
            &mut own_cached
        };
        while v.pop().is_some() {}
        let own_len = self.holder.properties().len();
        v.reserve(own_len);
        let cohort = self.cohort.borrow().clone();
        if let Some(cohort) = cohort
            && let Some(list) = cohort.as_isc_property_holder().and_then(|h| h.get_property_list())
        {
            while list.size() != 0 {
                let u = list.pop_front(IID_ISC_PROPERTY);
                let p = u.as_ref().and_then(as_property);
                let id = p.as_ref().expect("Pop_Front gave null: the original crashes").get_property_id();
                let i = lower_bound(v, id);
                if i < v.len() && v[i].id == id {
                    assign(&mut v[i].property, p);
                } else {
                    v.insert(i, CachedProperty { id, property: p });
                }
            }
            framework::refcount::release(&*list); // Releases the list when done.
        }
        let own: Vec<CachedProperty> = self
            .holder
            .properties()
            .iter()
            .map(|d| CachedProperty { id: d.id, property: Some(d.property.clone()) })
            .collect();
        for d in own {
            let i = lower_bound(v, d.id);
            if i < v.len() && v[i].id == d.id {
                assign(&mut v[i].property, d.property);
            } else {
                v.insert(i, d);
            }
        }
    }

    /// Erases entry `i` of the cached map, shifting later entries down and releasing the last slot.
    fn erase_cached(&self, i: usize) {
        self.cached.borrow_mut().remove(i);
    }
}

impl Drop for ResExemplar {
    /// Releases the cohort and clears it, then drops the cached map, the property holder and the resource.
    fn drop(&mut self) {
        if let Some(c) = self.cohort.get_mut().take() {
            framework::refcount::release(&*c); // Releases the cohort.
        }
    }
}

impl Object for ResExemplar {
    // Answers queries for the property-holder, exemplar and persist-resource interfaces, each with a new reference. Any other interface, including Object, is refused.
    // The three faces are the same Rust object, so each hands out its own `Rc`.
    framework::interfaces! { ResExemplar {
        dyn ResExemplarInterface,
        dyn persist::iface::PersistResourceInterface,
        dyn PropertyHolderInterface,
        // the port's concrete face (sc_res_exemplar_factory::IID_CSC_RES_EXEMPLAR_CLASS)
        struct ResExemplar,
    } }
}

/// The persist resource subobject: the base's accessors over `key`.
impl persist::iface::PersistResourceInterface for ResExemplar {
    fn get_key(&self) -> PersistResourceKey {
        self.key.get()
    }
    /// Sets the resource key and returns true.
    fn set_key(&self, new_key: &PersistResourceKey) -> bool {
        self.key.set(*new_key);
        true
    }
    fn get_type(&self) -> u32 {
        self.key.get().type_id
    }
    fn get_group(&self) -> u32 {
        self.key.get().group_id
    }
    fn get_instance(&self) -> u32 {
        self.key.get().instance_id
    }
    fn set_type(&self, type_id: u32) -> bool {
        let mut k = self.key.get();
        k.type_id = type_id;
        self.key.set(k);
        true
    }
    fn set_group(&self, group: u32) -> bool {
        let mut k = self.key.get();
        k.group_id = group;
        self.key.set(k);
        true
    }
    fn set_instance(&self, instance: u32) -> bool {
        let mut k = self.key.get();
        k.instance_id = instance;
        self.key.set(k);
        true
    }
    fn get_ref_count(&self) -> u32 {
        self.resource_ref_count.get()
    }
}

impl Serializable for ResExemplar {
    // `write`, `read` and `get_gzclsid` just return 0.
    fn write(&self, _a0: &dyn OStream) -> bool {
        false
    }
    fn read(&self, _a0: &dyn IStream) -> bool {
        false
    }
    framework::gzclsid! {
        return 0
    }
}

impl PropertyHolderInterface for ResExemplar {
    /// Looks up the ID with `lower_bound` in the cached map and returns true when the element found has that ID.
    fn has_property(&self, property_id: u32) -> bool {
        let v = self.cached.borrow();
        let i = lower_bound(&v, property_id);
        i != v.len() && v[i].id == property_id
    }

    /// Builds a new list holding each cached entry, pushed to the front in order so the list ends up reversed.
    fn get_property_list(&self) -> Option<Rc<dyn UnknownListInterface>> {
        let list = new_rz_unknown_list();
        framework::refcount::add_ref(&*list); // Takes an extra reference on the new list.
        let props: Vec<Option<Rc<dyn PropertyInterface>>> =
            self.cached.borrow().iter().map(|d| d.property.clone()).collect();
        for p in props {
            let u: Option<Rc<dyn Object>> = p.map(|p| p as Rc<dyn Object>);
            list.push_front(u.as_ref());
        }
        Some(list)
    }

    /// Looks up the ID with `lower_bound` in the cached map and returns the property with that ID, or `None`, without taking an extra reference.
    fn get_property(&self, property_id: u32) -> Option<Rc<dyn PropertyInterface>> {
        let v = self.cached.borrow();
        let i = lower_bound(&v, property_id);
        if i == v.len() || v[i].id != property_id {
            return None;
        }
        v[i].property.clone()
    }

    // Slots 6, 7, 9, 11..16: cSCPropertyHolder's, inherited. The ones that call the virtual
    // GetProperty(id) / AddProperty(p) of `this` get `self`; the others work on the holder's vector.
    fn get_property_u32(&self, property_id: u32, out: &mut u32) -> bool {
        crate::property::holder_get_property_u32(self, property_id, out)
    }
    fn get_property_string(&self, property_id: u32, out_string: &mut EngineString) -> bool {
        crate::property::holder_get_property_string(self, property_id, out_string)
    }
    /// Inherited from the property holder. Its lookup by ID is this exemplar's, so it searches the cached map.
    fn get_property_ref(&self, id: u32, iid: u32) -> Option<std::rc::Rc<dyn framework::Object>> {
        crate::property::holder_get_property_ref(self, id, iid)
    }
    fn get_property_data(&self, property_id: u32, buffer: *mut c_void, size: &mut u32) -> bool {
        crate::property::holder_get_property_data(self, property_id, buffer, size)
    }

    /// A `None` property does nothing. Otherwise the property is added to the own properties (honouring `notify`), then its position in the cached map is found with `lower_bound`.
    /// An equal ID gets the new property (when it is a different pointer); otherwise it is inserted there. When `notify` is set, the change message is sent with the key and this.
    fn add_property(&self, property: Option<&Rc<dyn PropertyInterface>>, notify: bool) {
        let Some(p) = property else {
            return;
        };
        self.holder.add_property(Some(p), notify);
        let id = p.get_property_id();
        {
            let mut v = self.cached.borrow_mut();
            let i = lower_bound(&v, id);
            if i != v.len() && v[i].id == id {
                assign(&mut v[i].property, Some(p.clone()));
            } else {
                v.insert(i, CachedProperty { id, property: Some(p.clone()) });
            }
        }
        if notify {
            self.send_changed();
        }
    }

    fn add_property_variant(&self, property_id: u32, variant: Option<&Rc<dyn VariantInterface>>, notify: bool) {
        crate::property::holder_add_property_variant(self, property_id, variant, notify);
    }
    framework::delegate! { to self.holder;
        fn add_property_u32(&self, id: u32, value: u32, is_flag: bool);
        fn add_property_string(&self, id: u32, string: &EngineString, is_flag: bool);
        fn add_property_unknown(&self, id: u32, unknown_obj: Option<&Rc<dyn Object>>, is_flag: bool);
        fn add_property_data(&self, id: u32, data_ptr: *mut c_void, data_size: u32, is_flag: bool);
    }
    fn copy_add_property(&self, property: Option<&Rc<dyn PropertyInterface>>, notify: bool) {
        crate::property::holder_copy_add_property(self, property, notify);
    }

    /// Returns false if removing from the own properties fails.
    /// Otherwise, if the cached map has the ID, the entry takes the cohort's property when the cohort has one, and is erased when there is no cohort or the cohort lacks it. Returns true; with `notify`, the change message is sent.
    fn remove_property(&self, property_id: u32, notify: bool) -> bool {
        if !self.holder.remove_property(property_id, notify) {
            return false;
        }
        let i = {
            let v = self.cached.borrow();
            let i = lower_bound(&v, property_id);
            (i != v.len() && v[i].id == property_id).then_some(i)
        };
        if let Some(i) = i {
            let cohort = self.cohort.borrow().clone();
            match cohort.as_ref().and_then(|c| Self::cohort_property(c, property_id)) {
                Some(p) => assign(&mut self.cached.borrow_mut()[i].property, p),
                None => self.erase_cached(i),
            }
        }
        if notify {
            self.send_changed();
        }
        true
    }

    /// Notes whether the own properties were empty, then removes all own properties (honouring `notify`).
    /// Then walks the cached map: an entry the cohort has takes the cohort's property and the walk moves on. Any other entry (all of them without a cohort) is erased in place. The change message is sent only when there were own properties and `notify` is set.
    fn remove_all_properties(&self, notify: bool) {
        let was_empty = self.holder.properties().is_empty();
        self.holder.remove_all_properties(notify);
        let mut i = 0usize;
        loop {
            let id = {
                let v = self.cached.borrow();
                if i == v.len() {
                    break;
                }
                v[i].id
            };
            let cohort = self.cohort.borrow().clone();
            match cohort.as_ref().and_then(|c| Self::cohort_property(c, id)) {
                Some(p) => {
                    assign(&mut self.cached.borrow_mut()[i].property, p);
                    i += 1;
                }
                None => self.erase_cached(i),
            }
        }
        if was_empty || !notify {
            return;
        }
        self.send_changed();
    }

    /// Inherited. Walks only the holder's own properties, not the cached map.
    fn enum_properties(&self, enum_fn: PropertyHolder_EnumFn, client_data: *mut c_void) {
        PropertyHolderInterface::enum_properties(&self.holder, enum_fn, client_data);
    }
    /// Inherited. Like the unfiltered version, walks only the holder's own properties.
    fn enum_properties_filtered(
        &self,
        filter_fn: PropertyHolder_EnumFilterFn,
        enum_fn: PropertyHolder_EnumFn,
        client_data: *mut c_void,
    ) {
        PropertyHolderInterface::enum_properties_filtered(&self.holder, filter_fn, enum_fn, client_data);
    }
    /// Forwards to the exemplar's compaction routine.
    fn compact_properties(&self) {
        self.compact();
    }
}

impl ResExemplar {
    /// Compacts the own properties first. When the cached map's end is not at its capacity, it is rebuilt by copy-and-swap to shrink to fit. Then the cohort's properties are compacted.
    pub fn compact(&self) {
        PropertyHolderInterface::compact_properties(&self.holder);
        {
            let mut c = self.cached.borrow_mut();
            if c.len() != c.capacity() {
                c.shrink_to_fit();
            }
        }
        let cohort = self.cohort.borrow().clone();
        if let Some(c) = cohort {
            c.compact_properties();
        }
    }
}

impl ResExemplarInterface for ResExemplar {
    /// Returns 0.
    fn write(&self, _a0: &dyn OStream) -> bool {
        false
    }

    /// Returns 0.
    fn read(&self, _a0: &dyn IStream) -> bool {
        false
    }

    /// Returns 0.
    fn get_gzclsid(&self) -> i32 {
        0
    }

    /// Returns this exemplar's property-holder face without taking an extra reference. The face is the same Rust object.
    fn as_isc_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn PropertyHolderInterface>)
    }

    /// Returns this exemplar's property-holder face.
    fn as_isc_property_holder_const(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn PropertyHolderInterface>)
    }

    /// Returns true only if the exemplar's own properties contain the ID. The cached map is not checked, since it also includes the cohort's properties.
    fn is_property_local(&self, property_id: u32) -> bool {
        self.holder.has_property(property_id)
    }

    /// Returns the cohort without taking an extra reference.
    fn get_cohort(&self) -> Option<Rc<dyn ResExemplarCohortInterface>> {
        self.cohort.borrow().clone()
    }

    /// Replaces the attached cohort. Does nothing if it is the same pointer. Otherwise takes a count on the new cohort, releases the old one, stores the new one, and regenerates the cached map with no key. When the flag is set, it also fetches this exemplar's key and sends message 0xc53d10aa carrying that key and this exemplar. The reference counts are adjusted by explicit calls, as in the destructor.
    fn set_cohort(&self, cohort: Option<&Rc<dyn ResExemplarCohortInterface>>, notify: bool) {
        {
            let cur = self.cohort.borrow();
            let same = match (cur.as_ref(), cohort) {
                (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
                (None, None) => true,
                _ => false,
            };
            if same {
                return;
            }
        }
        if let Some(n) = cohort {
            framework::refcount::add_ref(&**n); // Takes a reference on the cohort being stored.
        }
        let old = self.cohort.borrow().clone();
        if let Some(o) = old {
            framework::refcount::release(&*o); // Releases the reference on the previous cohort.
        }
        *self.cohort.borrow_mut() = cohort.cloned();
        self.generate_cached_map(None);
        if !notify {
            return;
        }
        self.send_changed();
    }

    /// Copies the key of the embedded persistent resource into the output. Always returns true.
    fn get_key(&self, out_key: &mut PersistResourceKey) -> bool {
        *out_key = self.key.get();
        true
    }

    /// Sets the key of the embedded persistent resource from the given key. Always returns true.
    fn set_key(&self, new_key: &PersistResourceKey) -> bool {
        self.key.set(*new_key);
        true
    }

    /// Compacts the properties. See [`ResExemplar::compact`].
    fn compact_properties(&self) {
        self.compact();
    }
}

// Pending: it will start by delegating to the embedded persistent resource's debug instance tag, which is not yet available in this crate.

// Test seam for SendMessage (needs the COM runtime, unreachable from av_lib): the test records `(message, key, data is this)` instead of sending.
#[cfg(test)]
type SendHook = fn(u32, PersistResourceKey, bool);

#[cfg(test)]
thread_local! {
    pub(crate) static SEND_HOOK: Cell<Option<SendHook>> = const { Cell::new(None) };
}
