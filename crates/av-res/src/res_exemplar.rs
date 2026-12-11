//! Cohort resource: its own properties merged over the parent cohort's, sorted by ID, and cached in a map.
//! Entries are `Rc` handles, so cloning and dropping them replaces manual reference counting; a cached entry may hold null.
//! The persist-resource count is kept but frees nothing; the `Rc` does that.
//! The persistent-resource and property-holder parts are the same Rust object.

use av_iface::msg::{self, MessageId};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use ::av_lib::exemplar_reader::ExemplarReader;
use ::av_lib::sc_res_exemplar::CachedProperty;
use ::av_lib::sc_res_exemplar_factory::ResPropertyAsProperty;
// Parses exemplar entries; shared with the exemplar factory's serial read.
use ::av_lib::interpret_entry::{interpret_entry_key, interpret_entry_u32, interpret_entry_variant};
use ::av_lib::property::{Property, PropertyHolder, ResProperty, VariantCom};
use ::av_lib::write_entry::{write_entry_key, write_entry_uint, write_entry_variant};
use av_iface::*;
use av_win::controls::grid::script::{convert_to_uint_ptr_a, parse_delimited_text};
use framework::cast::*;
use framework::ini::IniFile;
use framework::libcxx::UnorderedSet;

/// Message sent by `set_parent`, `add_property`, `remove_property` and `remove_all_properties`, carrying the key and this cohort.
pub const MSG_COHORT_PROPERTIES_CHANGED: u32 = <msg::CohortChanged as MessageId>::ID;
/// Resource type that `create_instance` accepts for cohort resources.
pub const COHORT_RESOURCE_TYPE: u32 = 0x0534_2861;
/// Class ID of the cohort factory.
pub const CLSID_SC_RES_EXEMPLAR_COHORT_FACTORY: u32 = 0x0534_29c8;
/// Allocation size of the cohort factory object.
pub const SIZEOF_SC_RES_EXEMPLAR_COHORT_FACTORY: usize = 0x50;
/// `new` in `CreateInstance` (`_Znwm(112)`).
pub const SIZEOF_SC_RES_EXEMPLAR_COHORT: usize = 0x70;
/// The ini section `GetPropertyReadableName` enumerates (the inline EngineString of length 10).
pub const SETTINGS_SECTION: &str = "Properties";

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

/// `AutoRefCount<cISCProperty>::operator=` (and its inline form): assign only when the
/// pointer differs.
fn assign(slot: &mut Option<Rc<dyn PropertyInterface>>, p: Option<Rc<dyn PropertyInterface>>) {
    let same = match (slot.as_ref(), p.as_ref()) {
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        (None, None) => true,
        _ => false,
    };
    if !same {
        *slot = p;
    }
}

/// Creates the empty COM list used by `get_property_list`; the list type lives in the property module.
fn new_rz_unknown_list() -> Rc<dyn UnknownListInterface> {
    ::av_lib::property::UnknownListCom::new()
}

/// cSCResExemplarCohort (sizeof 0x70).
pub struct ResExemplarCohort {
    /// The Rc of this object (the interface lookup, `AsISCPropertyHolder`, `SendMessageA`'s `this`).
    me: Weak<ResExemplarCohort>,
    /// Reference count of the persistent resource.
    resource_ref_count: Cell<u32>,
    /// The persistent resource key.
    pub key: Cell<PersistResourceKey>,
    /// The cohort's own properties.
    pub holder: PropertyHolder,
    /// The parent cohort, if any.
    pub parent: RefCell<Option<Rc<dyn ResExemplarCohortInterface>>>,
    /// The cached map (own over the parent's), sorted by ID.
    pub cached: RefCell<Vec<CachedProperty>>,
}

framework::concrete_slot!(ResExemplarCohort);

impl ResExemplarCohort {
    /// Creates an empty cohort: zero persist count and key, empty property holder, no parent and an empty cached map.
    pub fn new() -> Rc<Self> {
        {
            let rc = Rc::new_cyclic(|w| Self {
                me: w.clone(),
                resource_ref_count: Cell::new(0),
                key: Cell::new(PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }),
                holder: PropertyHolder::new(),
                parent: RefCell::new(None),
                cached: RefCell::new(Vec::new()),
            });
            ResExemplarCohort::publish_concrete(&rc);
            rc
        }
    }

    /// Sends the cohort-changed message with a copy of this cohort's key and `this`.
    fn send_changed(&self) {
        let key = self.key.get();
        let me: Option<Rc<dyn Serializable>> = self.me.upgrade().map(|r| r as Rc<dyn Serializable>);
        #[cfg(test)]
        if let Some(h) = SEND_HOOK.with(std::cell::Cell::get) {
            h(MSG_COHORT_PROPERTIES_CHANGED, key, me.is_some());
            return;
        }
        ::av_lib::send_message_a::send_message_a(MSG_COHORT_PROPERTIES_CHANGED, &key, me.as_ref());
    }

    /// The parent's property `id` when it has one: the parent's property holder is asked via
    /// `as_isc_property_holder`, then `has_property`; `None` when it does not, `Some(get_property)`
    /// when it does (`as_isc_property_holder` is called again before `get_property`, as in the
    /// original).
    // `None` means the parent has no such property; `Some(None)` that it has it but reads no value.
    #[allow(clippy::option_option)]
    fn parent_property(parent: &dyn ResExemplarCohortInterface, id: u32) -> Option<Option<Rc<dyn PropertyInterface>>> {
        let h = parent.as_isc_property_holder()?;
        if !h.has_property(id) {
            return None;
        }
        let h = parent.as_isc_property_holder()?;
        Some(h.get_property(id))
    }

    /// Fills `target`, or the cached map when `None`, with the merged properties.
    /// The target is cleared first, without reserving. If there is a parent, its properties are taken from the front of its list and each is inserted at its sorted position, replacing an entry with an equal ID; the list is released only if it was obtained successfully.
    /// Then the own properties are inserted the same way.
    /// A null entry taken from the parent's list is not checked for null before use.
    pub fn generate_cached_map(&self, target: Option<&mut Vec<CachedProperty>>) {
        let mut own_cached;
        let v: &mut Vec<CachedProperty> = if let Some(t) = target {
            t
        } else {
            own_cached = self.cached.borrow_mut();
            &mut own_cached
        };
        while v.pop().is_some() {}
        let parent = self.parent.borrow().clone();
        if let Some(parent) = parent
            && let Some(list) = parent.as_isc_property_holder().and_then(|h| h.get_property_list())
        {
            while list.size() != 0 {
                let u = list.pop_front(IID_ISC_PROPERTY);
                let p = u.as_ref().and_then(|u| ::av_lib::property::property_of(u));
                let id = p.as_ref().expect("Pop_Front gave null: the original crashes").get_property_id();
                let i = lower_bound(v, id);
                if i < v.len() && v[i].id == id {
                    assign(&mut v[i].property, p);
                } else {
                    v.insert(i, CachedProperty { id, property: p });
                }
            }
            framework::refcount::release(&*list); // Releases the property list obtained from the parent.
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

    /// Compacts the own properties; if the cached map has spare capacity it is rebuilt by copy-and-swap to fit, then the parent is compacted.
    pub fn compact(&self) {
        // Compacts the own property storage.
        PropertyHolderInterface::compact_properties(&self.holder);
        {
            let mut c = self.cached.borrow_mut();
            if c.len() != c.capacity() {
                c.shrink_to_fit();
            }
        }
        let parent = self.parent.borrow().clone();
        if let Some(p) = parent {
            p.compact_properties();
        }
    }
}

impl Drop for ResExemplarCohort {
    /// Releases the parent cohort, then the remaining fields are dropped.
    fn drop(&mut self) {
        if let Some(p) = self.parent.get_mut().take() {
            framework::refcount::release(&*p); // Releases the parent reference held by this cohort.
        }
    }
}

/// Exists only in Avenue as the interface ID for the concrete cohort type, not a published
/// interface.
pub const IID_PORT_SC_RES_EXEMPLAR_COHORT: u32 = 0xffff_0d13;
impl framework::object::InterfaceId for ResExemplarCohort {
    const IID: u32 = IID_PORT_SC_RES_EXEMPLAR_COHORT;
}
framework::role_slot!(ResExemplarCohort);

impl Object for ResExemplarCohort {
    // Answers queries for the persist-resource, cohort and property-holder interfaces, adding a reference to each; any other interface, including the base unknown and serializable interfaces, is refused.
    framework::interfaces! { ResExemplarCohort {
        dyn PersistResourceInterface,
        dyn ResExemplarCohortInterface,
        dyn PropertyHolderInterface,
        // the port's concrete face: cSCResExemplarCohortFactory::SerialRead casts the resource
        struct ResExemplarCohort,
    } }
}

/// The persistent resource methods: the base resource's own methods (the key and the reference
/// count), except `set_key`, which is the cohort's own. The field accesses are written inline.
impl PersistResourceInterface for ResExemplarCohort {
    fn get_key(&self) -> PersistResourceKey {
        self.key.get()
    }
    /// Sets the persist key by forwarding to the cohort's own key setter.
    fn set_key(&self, key: &PersistResourceKey) -> bool {
        ResExemplarCohortInterface::set_key(self, key)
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

impl Serializable for ResExemplarCohort {
    /// Writing is not supported; always returns false.
    fn write(&self, _a0: &dyn OStream) -> bool {
        false
    }
    /// Reading is not supported; always returns false.
    fn read(&self, _a0: &dyn IStream) -> bool {
        false
    }
    framework::gzclsid! {
        /// Returns no class ID (0).
        return 0
    }
}

impl PropertyHolderInterface for ResExemplarCohort {
    /// True when the cached map contains an entry with this ID.
    fn has_property(&self, id: u32) -> bool {
        let v = self.cached.borrow();
        let i = lower_bound(&v, id);
        i != v.len() && v[i].id == id
    }

    /// Builds a new list of the cached entries and returns it; entries are pushed to the front, so the list ends in reverse order.
    fn get_property_list(&self) -> Option<Rc<dyn UnknownListInterface>> {
        let list = new_rz_unknown_list();
        framework::refcount::add_ref(&*list); // Adds a reference to the returned list.
        let props: Vec<Option<Rc<dyn PropertyInterface>>> =
            self.cached.borrow().iter().map(|d| d.property.clone()).collect();
        for p in props {
            let u: Option<Rc<dyn Object>> = p.map(|p| p as Rc<dyn Object>);
            list.push_front(u.as_ref());
        }
        Some(list)
    }

    /// Returns the cached property with this ID, or None if absent.
    fn get_property(&self, id: u32) -> Option<Rc<dyn PropertyInterface>> {
        let v = self.cached.borrow();
        let i = lower_bound(&v, id);
        if i == v.len() || v[i].id != id {
            return None;
        }
        v[i].property.clone()
    }

    // Slots 6, 7, 9, 11..16: cSCPropertyHolder's, inherited. The ones that call the virtual
    // GetProperty(id) / AddProperty(p) of `this` get `self`; the others work on the holder's vector.
    fn get_property_u32(&self, id: u32, value: &mut u32) -> bool {
        ::av_lib::property::holder_get_property_u32(self, id, value)
    }
    fn get_property_string(&self, id: u32, value: &mut EngineString) -> bool {
        ::av_lib::property::holder_get_property_string(self, id, value)
    }
    /// Interface lookup inherited from the property holder; its by-ID lookup resolves against this cohort's cached map.
    fn get_property_ref(&self, id: u32, iid: u32) -> Option<std::rc::Rc<dyn framework::Object>> {
        ::av_lib::property::holder_get_property_ref(self, id, iid)
    }
    fn get_property_data(&self, id: u32, buffer: *mut c_void, size: &mut u32) -> bool {
        ::av_lib::property::holder_get_property_data(self, id, buffer, size)
    }

    /// Null does nothing. Otherwise the property is added to the own properties (notifying if asked), then placed in the cached map at its sorted position; an entry with the same ID is replaced unless it is the same pointer.
    /// With notify, the changed message is sent.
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

    fn add_property_variant(&self, id: u32, value: Option<&Rc<dyn VariantInterface>>, notify: bool) {
        ::av_lib::property::holder_add_property_variant(self, id, value, notify);
    }
    framework::delegate! { to self.holder;
        fn add_property_u32(&self, id: u32, value: u32, notify: bool);
        fn add_property_string(&self, id: u32, value: &EngineString, notify: bool);
        fn add_property_unknown(&self, id: u32, value: Option<&Rc<dyn Object>>, notify: bool);
        fn add_property_data(&self, id: u32, data: *mut c_void, size: u32, notify: bool);
    }
    fn copy_add_property(&self, property: Option<&Rc<dyn PropertyInterface>>, notify: bool) {
        ::av_lib::property::holder_copy_add_property(self, property, notify);
    }

    /// Returns false if the own properties did not have this ID.
    /// Otherwise, if the cached map has the ID, an entry the parent also has takes the parent's version; otherwise the entry is erased.
    /// Returns true; with notify, sends the changed message.
    fn remove_property(&self, id: u32, notify: bool) -> bool {
        if !self.holder.remove_property(id, notify) {
            return false;
        }
        let i = {
            let v = self.cached.borrow();
            let i = lower_bound(&v, id);
            (i != v.len() && v[i].id == id).then_some(i)
        };
        if let Some(i) = i {
            let parent = self.parent.borrow().clone();
            match parent.as_ref().and_then(|c| Self::parent_property(&**c, id)) {
                Some(p) => assign(&mut self.cached.borrow_mut()[i].property, p),
                None => {
                    self.cached.borrow_mut().remove(i);
                }
            }
        }
        if notify {
            self.send_changed();
        }
        true
    }

    /// Notes whether the own properties were empty, removes all own properties (notifying if asked), then walks the cached map.
    /// Entries the parent also has take the parent's version; all others are erased.
    /// The changed message is sent only if there were own properties and notify is set.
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
            let parent = self.parent.borrow().clone();
            match parent.as_ref().and_then(|c| Self::parent_property(&**c, id)) {
                Some(p) => {
                    assign(&mut self.cached.borrow_mut()[i].property, p);
                    i += 1;
                }
                None => {
                    self.cached.borrow_mut().remove(i);
                }
            }
        }
        if was_empty || !notify {
            return;
        }
        self.send_changed();
    }

    framework::delegate! { to self.holder;
        /// Enumerates the own properties; the holder's enumeration is not overridden.
        fn enum_properties(&self, callback: PropertyHolder_EnumFn, data: *mut c_void);
        /// Enumerates the own properties with a filter; the holder's filtered enumeration is not
        /// overridden.
        fn enum_properties_filtered(&self, filter: PropertyHolder_EnumFilterFn, callback: PropertyHolder_EnumFn, data: *mut c_void);
    }
    /// Forwards to `compact`.
    fn compact_properties(&self) {
        self.compact();
    }
}

impl ResExemplarCohortInterface for ResExemplarCohort {
    /// Writing is not supported; always returns false.
    fn write(&self, _a0: &dyn OStream) -> bool {
        false
    }

    /// Reading is not supported; always returns false.
    fn read(&self, _a0: &dyn IStream) -> bool {
        false
    }

    /// Returns no class ID (0).
    fn get_gzclsid(&self) -> i32 {
        0
    }

    /// Returns the parent cohort, without adding a reference.
    fn get_parent(&self) -> Option<Rc<dyn ResExemplarCohortInterface>> {
        self.parent.borrow().clone()
    }

    /// Does nothing if the parent is already this one. Otherwise, adds a reference to the new parent, releases the old one, stores the new parent, rebuilds the cached map, and if notify is set sends the changed message.
    fn set_parent(&self, parent: Option<&Rc<dyn ResExemplarCohortInterface>>, notify: bool) {
        {
            let cur = self.parent.borrow();
            let same = match (cur.as_ref(), parent) {
                (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
                (None, None) => true,
                _ => false,
            };
            if same {
                return;
            }
        }
        if let Some(n) = parent {
            framework::refcount::add_ref(&**n); // Adds a reference to the new parent.
        }
        let old = self.parent.borrow().clone();
        if let Some(o) = old {
            framework::refcount::release(&*o); // Releases the old parent reference.
        }
        *self.parent.borrow_mut() = parent.cloned();
        self.generate_cached_map(None);
        if !notify {
            return;
        }
        self.send_changed();
    }

    /// Returns the property-holder view of this cohort, without adding a reference.
    fn as_isc_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn PropertyHolderInterface>)
    }

    /// Const view of this cohort's property-holder part.
    fn as_isc_property_holder_const(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn PropertyHolderInterface>)
    }

    /// True only if the own properties, not the cached map, contain this ID.
    fn is_property_local(&self, id: u32) -> bool {
        self.holder.has_property(id)
    }

    /// Copies the key from the embedded persist resource into `key`; always returns true.
    fn get_key(&self, key: &mut PersistResourceKey) -> bool {
        *key = self.key.get();
        true
    }

    /// Stores `key` in the embedded persist resource; always returns true.
    fn set_key(&self, key: &PersistResourceKey) -> bool {
        self.key.set(*key);
        true
    }

    /// Compacts the property list; see [`ResExemplarCohort::compact`].
    fn compact_properties(&self) {
        self.compact();
    }
}

// Not implemented yet. It should first call the embedded persist resource's debug-tag routine, which this port does not provide.

// ---------------------------------------------------------------------------------------------
// cSCResExemplarCohortFactory
// ---------------------------------------------------------------------------------------------

thread_local! {
    /// Path to the settings INI file used to name properties; starts empty.
    static SETTINGS_INI_FILE_PATH: RefCell<EngineString> = RefCell::new(EngineString::new());
    /// Map from property ID to its settings value; starts empty.
    static SETTINGS_MAP: RefCell<BTreeMap<u32, EngineString>> = const { RefCell::new(BTreeMap::new()) };
}

/// Sets `msSettingsIniFilePath` (the original's static is assigned by its owner, outside this sheet).
pub fn set_settings_ini_file_path(path: &EngineString) {
    SETTINGS_INI_FILE_PATH.with(|p| p.borrow_mut().copy_from(path));
}

/// cSCResExemplarCohortFactory (sizeof 0x50). Not repr(C): offsets are comments.
pub struct ResExemplarCohortFactory {
    /// Write mode: when nonzero, writes the text cohort; when zero, the binary one
    /// (`serial_write`).
    pub write_mode: bool,
    /// Set once the settings ini has been enumerated into the settings map
    /// (`get_property_readable_name`).
    pub names_loaded: bool,
    /// Property IDs that `serial_read` skips; only looked up, never iterated.
    pub skipped_property_ids: UnorderedSet<u32>,
}

impl Default for ResExemplarCohortFactory {
    fn default() -> Self {
        Self::new()
    }
}

impl ResExemplarCohortFactory {
    /// Creates the factory in text write mode, with property names not yet loaded. The set of seen IDs starts empty with a max load factor of 1.0.
    pub fn new() -> Self {
        Self { write_mode: true, names_loaded: false, skipped_property_ids: UnorderedSet::new() }
    }

    /// Sets the write mode: `true` for text, `false` for binary.
    pub fn set_write_mode(&mut self, text: bool) {
        self.write_mode = text;
    }

    /// Enumeration callback for the settings INI's Properties section. The key is parsed as a numeric ID (low 32 bits), and zero is ignored. Otherwise `(id, value)` is inserted into the settings map only if the ID is not already present, so the first value wins. The context is unused.
    pub fn property_name_enumeration_function(key: &EngineString, value: &EngineString, _context: *mut c_void) {
        let id = convert_to_uint_ptr_a(key.as_str().as_bytes()).trunc::<u32>();
        if id == 0 {
            return;
        }
        SETTINGS_MAP.with(|m| {
            m.borrow_mut().entry(id).or_insert_with(|| {
                let mut s = EngineString::new();
                s.copy_from(value);
                s
            });
        });
    }

    /// Returns the readable name for a property ID. On the first call with a non-empty settings path, the INI file is loaded and its Properties section fills the settings map; an empty path leaves it unloaded.
    /// Looks up the exact ID; a miss returns false. The value is split on commas into at most 6 tokens. If there are at least 5, the fifth token (index 4) becomes `name` and the result is true. Otherwise it returns false and leaves `name` unchanged.
    /// Unlike the exemplar factory, the framework's INI reader keeps each section as a sorted map, so a repeated key keeps its last value and file order is not preserved. Since the map is keyed by numeric ID with the first insert kept, this only differs when two different key strings give the same ID or a key repeats.
    pub fn get_property_readable_name(&mut self, id: u32, name: &mut EngineString) -> bool {
        if !self.names_loaded {
            let path = SETTINGS_INI_FILE_PATH.with(|p| p.borrow().as_str().to_owned());
            if !path.is_empty() {
                // A file that does not open enumerates nothing (IniFile reads it in its ctor).
                let ini = IniFile::from_file(&path).unwrap_or_else(|_| IniFile::new());
                if let Some(entries) = ini.section_entries(SETTINGS_SECTION) {
                    for (k, v) in entries {
                        Self::property_name_enumeration_function(
                            &EngineString::from_str(k),
                            &EngineString::from_str(v),
                            std::ptr::from_mut::<Self>(self).cast::<c_void>(),
                        );
                    }
                }
                self.names_loaded = true;
            }
        }
        let value = SETTINGS_MAP.with(|m| m.borrow().get(&id).map(|v| v.as_str().as_bytes().to_vec()));
        let Some(value) = value else { return false };
        let tokens = parse_delimited_text(&value, b',', 6);
        if tokens.len() < 5 {
            return false;
        }
        name.copy_from(&EngineString::from_str(&String::from_utf8_lossy(&tokens[4])));
        true
    }

    /// Creates a cohort when the type is 0x5342861 and queries it for the requested interface. If the query fails, the cohort is dropped. Any other type, or a failed query, returns `None`. The reference added by the query is handed to the caller.
    pub fn create_instance(&self, type_id: u32, iid: u32) -> Option<Rc<ResExemplarCohort>> {
        if type_id == COHORT_RESOURCE_TYPE {
            let co = ResExemplarCohort::new();
            // the original's interface lookup adds a reference on a hit
            if framework::refcount::lookup(&co, iid) {
                // The reference added by the interface query is handed to the caller.
                return Some(co);
            }
        }
        None
    }

    /// Reads a cohort from a persist record. The record's type must be 0x5342861, and its header selects the format:
    /// - `CQZB` (binary): reads the parent key. A nonzero key is looked up in the resource manager as a cohort, and that cohort replaces the one being read. The parent is then set (or cleared), and the existing properties are released back to front without sending messages. The property count is read and the vector reserved. For each property, the ID and kind are read: kind 0 is a variant wrapped in a new `SCProperty`; kind 1 is a resource key resolved through the resource manager (a missing resource fails the read) wrapped in a new resource property; any other kind fails. Each property is added as a primary property. Properties whose ID is in the ignored set are skipped.
    /// - `CQZT` (text): reads the parent cohort name, which is set only if found (a miss fails). Existing properties are cleared as above. Then the count is read, and each of that many entries (ID and variant) becomes a new `SCProperty`. Unlike the exemplar's reader, an ID in the ignored set is skipped and reading continues.
    /// - Anything else fails.
    ///   On success, the cached map is regenerated and the properties are compacted.
    pub fn serial_read(&self, resource: &ResExemplarCohort, record: &dyn PersistDBSerialRecord) -> bool {
        if PersistResourceInterface::get_type(resource) != COHORT_RESOURCE_TYPE {
            return false;
        }
        let mut header = [0u8; 8];
        let mut key = ZERO_KEY;
        record.get_field_uint8(&mut header, 8);
        let magic = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);

        let ok = if magic == COHORT_MAGIC_BINARY {
            let mut found = record.get_field_res_key(&mut key);
            let mut parent: Option<Rc<dyn ResExemplarCohortInterface>> = None;
            if !key_is_zero(&key) {
                parent = av_iface::sl::get_resource::<dyn ResExemplarCohortInterface>(&key);
                found = parent.is_some();
            }
            ResExemplarCohortInterface::set_parent(resource, parent.as_ref(), false);
            // The GetResource reference (Release, slot 2): the Rc's drop.
            drop(parent);
            clear_own_properties(resource);
            if !found {
                return false;
            }
            let mut count = 0u32;
            let mut ok_ = record.get_field_uint32(&mut count);
            if ok_ {
                // A binary property is at least an ID, a kind byte and a variant type.
                if !count_fits(count, 9, || record.get_size().saturating_sub(record.get_position())) {
                    return false;
                }
                reserve(resource, count);
            }
            if count != 0 {
                // l208: the ID slot, reused across the iterations.
                let mut id = 0u32;
                while ok_ {
                    let mut kind = 0u8;
                    ok_ = if record.get_field_uint32(&mut id) { record.get_field_uint8_ref(&mut kind) } else { false };
                    let read_ok = ok_;
                    match kind {
                        1 if read_ok && {
                            ok_ = record.get_field_res_key(&mut key);
                            ok_
                        } =>
                        {
                            ok_ = true;
                            if !self.skipped_property_ids.contains(&id) {
                                let rp = ResProperty::new().into_rc();
                                framework::refcount::add_ref(&*rp);
                                ResPropertyInterface::set_property_id(&*rp, id);
                                rp.set_property_key(&key);
                                let res = av_iface::sl::get_resource::<dyn PersistResourceInterface>(&key);
                                ok_ = res.is_some();
                                if let Some(res) = res.as_ref() {
                                    ResPropertyInterface::set_property_value(&*rp, Some(res));
                                    let p: Rc<dyn PropertyInterface> = ResPropertyAsProperty::new(rp.clone());
                                    PropertyHolderInterface::add_property(resource, Some(&p), false);
                                }
                                drop(res);
                                framework::refcount::release(&*rp);
                            }
                        }
                        0 => {
                            let mut v: Option<Rc<dyn VariantInterface>> = None;
                            if read_ok {
                                ok_ = record.get_field_variant(&mut v);
                            }
                            if ok_ && !self.skipped_property_ids.contains(&id) {
                                let p = Property::new(0).into_rc();
                                framework::refcount::add_ref(&*p);
                                p.set_property_id(id);
                                let var = v.as_ref().expect("GetFieldVariant returned true without a variant");
                                p.set_property_value(&**var);
                                let pd: Rc<dyn PropertyInterface> = p.clone();
                                PropertyHolderInterface::add_property(resource, Some(&pd), false);
                                framework::refcount::release(&*p);
                            }
                            // The variant's Release: the drop of `v`.
                        }
                        _ => ok_ = false,
                    }
                    count -= 1;
                    if count == 0 {
                        break;
                    }
                }
            }
            ok_
        } else if magic == COHORT_MAGIC_TEXT {
            record.get_field_uint8(&mut header[..2], 2);
            let mut reader = ExemplarReader::new(record);
            let mut ok_ = interpret_entry_key(&mut reader, &EngineString::from_str(ENTRY_PARENT_COHORT), &mut key);
            if ok_ {
                if !key_is_zero(&key) {
                    let parent = av_iface::sl::get_resource::<dyn ResExemplarCohortInterface>(&key);
                    ok_ = parent.is_some();
                    if let Some(c) = parent {
                        ResExemplarCohortInterface::set_parent(resource, Some(&c), false);
                    }
                }
                if ok_ {
                    clear_own_properties(resource);
                    let mut count = 0u32;
                    ok_ = interpret_entry_u32(&mut reader, &EngineString::from_str(ENTRY_PROP_COUNT), &mut count);
                    if ok_ {
                        // Every text property takes at least its own line.
                        let text = reader.end.saturating_sub(reader.cur).trunc::<u32>();
                        if !count_fits(count, 1, || text) {
                            return false;
                        }
                        reserve(resource, count);
                        let var: Rc<dyn VariantInterface> = VariantCom::new().into_rc();
                        framework::refcount::add_ref(&*var);
                        let mut i = 0u32;
                        while i < count {
                            let mut id = 0u32;
                            ok_ = interpret_entry_variant(&mut reader, &mut id, &*var);
                            if !ok_ {
                                break;
                            }
                            if !self.skipped_property_ids.contains(&id) {
                                let p = Property::new(0).into_rc();
                                framework::refcount::add_ref(&*p);
                                p.set_property_id(id);
                                p.set_property_value(&*var);
                                let pd: Rc<dyn PropertyInterface> = p.clone();
                                PropertyHolderInterface::add_property(resource, Some(&pd), false);
                                framework::refcount::release(&*p);
                            }
                            i += 1;
                        }
                        framework::refcount::release(&*var);
                    }
                }
            }
            ok_
        } else {
            return false;
        };
        if !ok {
            return false;
        }
        resource.generate_cached_map(None);
        resource.compact();
        true
    }

    /// Writes a cohort to a persist record. The resource type must be 0x5342861. The parent key is zero when there is no parent.
    /// - Binary (write mode false): writes the `CQZB1###` header. If that succeeds, writes the parent key and the own property count. Then for each property it writes the ID, and a resource property writes kind 1 and its key, while any other property writes kind 0 and its variant value. The first failure stops writing and is the result.
    /// - Text: writes the `CQZT1###` header line. If the header succeeded, writes a `ParentCohort` entry. `PropCount` is written even when the header failed, unlike the exemplar's writer. If the header succeeded, each property is written as an entry (ID, readable name or "unknown", value). The result is the header's result.
    ///   Structurally, each entry is first built in a serialization record, and its bytes are then written to the record in one field write.
    pub fn serial_write(&mut self, resource: &ResExemplarCohort, record: &dyn PersistDBSerialRecord) -> bool {
        if PersistResourceInterface::get_type(resource) != COHORT_RESOURCE_TYPE {
            return false;
        }
        let mut key = ZERO_KEY;
        let props: Vec<Rc<dyn PropertyInterface>> =
            resource.holder.properties().iter().map(|d| d.property.clone()).collect();
        if !self.write_mode {
            let mut ok = record.set_field_uint8_array(&COHORT_HEADER_BINARY);
            if ok {
                if let Some(c) = ResExemplarCohortInterface::get_parent(resource) {
                    c.get_key(&mut key);
                }
                ok = record.set_field_res_key(&key);
            }
            let count = props.len().trunc::<u32>();
            if ok {
                ok = record.set_field_uint32(count);
            }
            if count == 0 || !ok {
                return ok;
            }
            for p in &props {
                let mut step = record.set_field_uint32(p.get_property_id());
                match framework::object::role::<dyn ResPropertyInterface, _>(p) {
                    None => {
                        if step {
                            step = record.set_field_uint8(0);
                        }
                        ok = step && record.set_field_variant(&*p.get_property_value_mut());
                    }
                    Some(rp) => {
                        if step {
                            step = record.set_field_uint8(1);
                        }
                        ok = step && record.set_field_res_key(&rp.get_property_key());
                        // Release of the interface lookup: the drop of `rp`.
                    }
                }
                if !ok {
                    break;
                }
            }
            return ok;
        }
        let header = record.set_field_uint8_array(&COHORT_HEADER_TEXT);
        if header {
            if let Some(c) = ResExemplarCohortInterface::get_parent(resource) {
                c.get_key(&mut key);
            }
            forward(record, |r| write_entry_key(r, &EngineString::from_str(ENTRY_PARENT_COHORT), &key));
        }
        let count = props.len().trunc::<u32>();
        forward(record, |r| write_entry_uint(r, &EngineString::from_str(ENTRY_PROP_COUNT), count));
        if header {
            for p in &props {
                let mut name = EngineString::new();
                if !self.get_property_readable_name(p.get_property_id(), &mut name) {
                    // l152: length byte 14 (7 chars), 0x6e6b6e75 "unkn", 0x776f "ow", 0x6e "n".
                    name = EngineString::from_str("unknown");
                }
                let id = p.get_property_id();
                let value = p.get_property_value_mut();
                forward(record, |r| write_entry_variant(r, id, &name, &*value));
            }
        }
        header
    }
}

/// The 12 zero bytes of the stack keys.
const ZERO_KEY: PersistResourceKey = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
/// `SerialRead`'s `cmpl $0x425a5143` ("CQZB").
const COHORT_MAGIC_BINARY: u32 = 0x425a_5143;
/// `SerialRead`'s `cmpl $0x545a5143` ("CQZT").
const COHORT_MAGIC_TEXT: u32 = 0x545a_5143;
/// Binary header tag written at the start of a cohort record.
pub const COHORT_HEADER_BINARY: [u8; 8] = *b"CQZB1###";
/// Text header line, including CRLF, written at the start of a cohort record.
pub const COHORT_HEADER_TEXT: [u8; 10] = *b"CQZT1###\r\n";
/// The stack EngineString: 24 = 12 chars, "Pare" "ntCo" "hort".
const ENTRY_PARENT_COHORT: &str = "ParentCohort";
/// 18 = 9 chars, "Prop" "Coun" "t".
const ENTRY_PROP_COUNT: &str = "PropCount";

/// `(f8 | (f0 | f4)) != 0` of `SerialRead`, negated.
fn key_is_zero(k: &PersistResourceKey) -> bool {
    (k.type_id | k.group_id | k.instance_id) == 0
}

/// Property counts up to this are reserved without asking the record for its size.
const UNCHECKED_PROP_COUNT: u32 = 4096;

/// Whether `count` properties of at least `min_size` bytes each fit in the `remaining()` bytes of the record. A count the record cannot hold is rejected before it sizes an allocation.
fn count_fits(count: u32, min_size: u32, remaining: impl FnOnce() -> u32) -> bool {
    count <= UNCHECKED_PROP_COUNT || u64::from(count) * u64::from(min_size) <= u64::from(remaining())
}

/// Reserves capacity for `n` entries in the cohort's own property vector.
fn reserve(resource: &ResExemplarCohort, n: u32) {
    let mut v = resource.holder.properties_mut();
    let len = v.len();
    if (n as usize) > len {
        v.reserve(n as usize - len);
    }
}

/// Empties the own property vector by releasing each entry from the back. Unlike the original, this
/// does not call `remove_all_properties` and sends no message.
fn clear_own_properties(resource: &ResExemplarCohort) {
    let mut v = resource.holder.properties_mut();
    while v.pop().is_some() {}
}

/// A `write_entry` of av_lib (`persist::SerialRecord`) handed to the real record as the raw bytes
/// it built: `set_field_uint8(buf, len)`, result ignored as in the original.
fn forward(record: &dyn PersistDBSerialRecord, f: impl FnOnce(&mut persist::SerialRecord)) {
    let mut w = persist::SerialRecord::new_writer();
    f(&mut w);
    let bytes = w.into_data();
    record.set_field_uint8_array(&bytes);
}

/// Nothing extra to do: the set and base state are dropped with the fields.
impl Drop for ResExemplarCohortFactory {
    fn drop(&mut self) {}
}

/// The recording function of [`SEND_HOOK`].
#[cfg(test)]
type SendHookFn = fn(u32, PersistResourceKey, bool);

// Test-only replacement for sending messages. It records (message, key, whether data is this) instead of sending, since real sending needs the COM runtime.
#[cfg(test)]
thread_local! {
    pub(crate) static SEND_HOOK: Cell<Option<SendHookFn>> = const { Cell::new(None) };
}

#[cfg(test)]
mod tests_prop_count {
    use super::*;

    #[test]
    fn binary_prop_count_ffffffff_is_rejected() {
        assert!(!count_fits(u32::MAX, 9, || 1000));
        assert!(!count_fits(UNCHECKED_PROP_COUNT + 1, 9, || 1000));
        assert!(count_fits(5000, 9, || 45_000));
    }

    #[test]
    fn text_prop_count_ffffffff_is_rejected() {
        assert!(!count_fits(u32::MAX, 1, || 1000));
        // Small counts are taken as they are: the entry reader reports the missing ones.
        assert!(count_fits(3, 1, || unreachable!()));
    }
}
