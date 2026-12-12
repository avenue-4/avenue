//! Objects are held in `Rc`, so allocation and freeing are handled by `Rc` and its `Drop` instead of explicit new and delete. The COM reference counters are kept, but they free nothing.
//! The variant subobject is an `Rc<dyn VariantInterface>` held by the property. The reference count is shared between the two subobjects.

use std::cell::{Cell, Ref, RefCell, RefMut};
use std::ffi::{c_char, c_void};
use std::rc::Rc;

use av_iface::*;
use framework::cast::*;

/// The interface ID `0xe52184ab` identifies cISCResProperty, and interface answers it with `this`.
pub const IID_RES_PROPERTY: u32 = 0xe52184ab;

/// Creates a default variant, exposed as a [`VariantCom`] COM object.
fn new_rz_variant() -> Rc<dyn VariantInterface> {
    VariantCom::new().into_rc()
}

/// `new UnknownList()` of `GetPropertyList`: [`UnknownListCom::new`].
fn new_rz_unknown_list() -> Rc<dyn UnknownListInterface> {
    UnknownListCom::new()
}

/// UnknownList as the UnknownListInterface COM object: a list of reference-counted objects (`list`)
/// and a reference count (`ref_count`).
/// It lives here because framework is below av_iface, which owns the trait; the
/// `UnknownList<T>` of `framework::interface` is a plain container without the COM slots.
/// Each element is held with an added reference, and a null pointer can be stored
/// (`Push_Front/Push_Back(nullptr)` push it). The original frees itself when its count reaches 0;
/// here the Rc's Drop does, and [`Drop`] releases the elements as the original's clear does.
pub struct UnknownListCom {
    /// Elements, front first.
    list: RefCell<std::collections::VecDeque<Option<Rc<dyn Object>>>>,
    /// The reference count.
    ref_count: Cell<u32>,
}

impl UnknownListCom {
    /// Creates an empty list with a count of 0.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { list: RefCell::new(std::collections::VecDeque::default()), ref_count: Cell::new(0) })
    }

    /// AutoRefCount<Object> copy: `AddRef` when not null.
    fn hold(e: Option<&Rc<dyn Object>>) -> Option<Rc<dyn Object>> {
        if let Some(e) = e {
            framework::refcount::add_ref(&**e); // Takes an additional COM reference on the element.
        }
        e.cloned()
    }

    /// ~AutoRefCount<Object>: Release when not null.
    fn unhold(e: Option<Rc<dyn Object>>) {
        if let Some(e) = e {
            framework::refcount::release(&*e); // Release of AutoRefCount<T>::operator= (the member it replaces)
        }
    }

    /// The element itself when it answers interface `iid` (every element answers the base
    /// unknown interface), else `None`. A null element panics: the list never holds one.
    // Callers hold the slot as an `Option` and pass it by reference.
    #[allow(clippy::ref_option)]
    fn element_qi(e: &Option<Rc<dyn Object>>, iid: u32) -> Option<Rc<dyn Object>> {
        let e = e.as_ref().expect("cRZUnknownList: InterfaceLookup on a null element (the original crashes)");
        (iid == framework::object::IID_OBJECT || std::rc::Rc::clone(e).by_id(iid).is_some()).then(|| e.clone())
    }

    /// The element at `i`, cloned out of the borrow (None past the end).
    // The outer `None` is "past the end"; the inner one is a null element.
    #[allow(clippy::option_option)]
    fn at(&self, i: usize) -> Option<Option<Rc<dyn Object>>> {
        self.list.borrow().get(i).cloned()
    }
}

impl Drop for UnknownListCom {
    /// Dropping the list clears it, releasing each element.
    fn drop(&mut self) {
        for e in std::mem::take(&mut *self.list.borrow_mut()) {
            Self::unhold(e);
        }
    }
}

impl Object for UnknownListCom {
    // Answers the Object (1) and UnknownListInterface (302) interface IDs with `this`. Handing out the `Rc` clone serves as the AddRef.
    framework::interfaces! { UnknownListCom {
        dyn Object,
        dyn UnknownListInterface,
    } }
}

impl UnknownListInterface for UnknownListCom {
    /// Returns the number of elements in the list.
    fn size(&self) -> u32 {
        self.list.borrow().len().trunc::<u32>()
    }
    /// Returns `None` when `index` is past the end of the list. Otherwise queries the element at `index` for the given interface ID and returns the result.
    fn get_element(&self, index: u32, iid: u32) -> Option<Rc<dyn Object>> {
        let e = self.at(index as usize)?;
        Self::element_qi(&e, iid)
    }
    /// Calls the enumerator's per-element method on each element from front to back, passing the context and the extra value. Returns true.
    fn enum_elements(
        &self,
        enumerator: &dyn UnknownEnumerator,
        unknown_element: Option<&Rc<dyn Object>>,
        extra_value: u32,
    ) -> bool {
        let mut i = 0;
        while let Some(e) = self.at(i) {
            enumerator.enumerate(e.as_ref(), unknown_element, extra_value);
            i += 1;
        }
        true
    }
    /// Pushes the element onto the front of the list, taking a reference when it is non-null. A null element is pushed as well. Returns true.
    fn push_front(&self, element: Option<&Rc<dyn Object>>) -> bool {
        let e = Self::hold(element);
        self.list.borrow_mut().push_front(e);
        true
    }
    /// Copies the other list's elements that answer the interface query, in order, into a temporary list. Then places them at the front of this list in the same order. Returns true.
    fn push_front_2(&self, unknown_list: &dyn UnknownListInterface) -> bool {
        let n = unknown_list.size();
        let mut tmp = Vec::new();
        for i in 0..n {
            if let Some(out) = unknown_list.get_element(i, framework::object::IID_OBJECT) {
                tmp.push(Self::hold(Some(&out)));
            }
        }
        let mut l = self.list.borrow_mut();
        for e in tmp.into_iter().rev() {
            l.push_front(e);
        }
        true
    }
    fn push_back(&self, element: Option<&Rc<dyn Object>>) -> bool {
        let e = Self::hold(element);
        self.list.borrow_mut().push_back(e);
        true
    }
    /// Appends each element of the other list that answers the interface query to the back of this list, in order. Returns true.
    fn push_back_2(&self, unknown_list: &dyn UnknownListInterface) -> bool {
        let n = unknown_list.size();
        for i in 0..n {
            if let Some(out) = unknown_list.get_element(i, framework::object::IID_OBJECT) {
                let e = Self::hold(Some(&out));
                self.list.borrow_mut().push_back(e);
            }
        }
        true
    }
    /// Returns `None` if the list is empty. Otherwise queries the front element for the given interface ID and returns the result.
    fn peek_front(&self, iid: u32) -> Option<Rc<dyn Object>> {
        Self::element_qi(&self.at(0)?, iid)
    }
    /// Same as `peek_front`, but on the back element.
    fn peek_back(&self, iid: u32) -> Option<Rc<dyn Object>> {
        let last = self.list.borrow().back().cloned()?;
        Self::element_qi(&last, iid)
    }
    /// Returns `None` if the list is empty or the front element does not answer the interface query. In both cases the list is left unchanged. Otherwise removes the front element, releasing it, and returns it.
    fn pop_front(&self, iid: u32) -> Option<Rc<dyn Object>> {
        let found = Self::element_qi(&self.at(0)?, iid)?;
        let e = self.list.borrow_mut().pop_front().unwrap();
        Self::unhold(e);
        Some(found)
    }
    /// Same as `pop_front`, but on the back element.
    fn pop_back(&self, iid: u32) -> Option<Rc<dyn Object>> {
        let last = self.list.borrow().back().cloned()?;
        let found = Self::element_qi(&last, iid)?;
        let e = self.list.borrow_mut().pop_back().unwrap();
        Self::unhold(e);
        Some(found)
    }
    /// Removes all elements, releasing each one. Returns true.
    fn clear(&self) -> bool {
        let old = std::mem::take(&mut *self.list.borrow_mut());
        for e in old {
            Self::unhold(e);
        }
        true
    }
    /// Clears this list, then fills it from the other list by calling its front-push operation through the interface.
    fn copy_from(&self, unknown_list: &dyn UnknownListInterface) -> bool {
        self.clear();
        self.push_front_2(unknown_list)
    }
    /// Creates a new list with a reference count of 1 and returns it, filled by pushing this list's elements to its front.
    fn create_clone(&self) -> Rc<dyn UnknownListInterface> {
        let c = Self::new();
        c.ref_count.set(1);
        c.push_front_2(self);
        c
    }
    /// Same as `enum_elements`, for use on a shared (const) list.
    fn const_enum_elements(
        &self,
        enumerator: &dyn UnknownEnumerator,
        element: Option<&Rc<dyn Object>>,
        extra_value: u32,
    ) -> bool {
        self.enum_elements(enumerator, element, extra_value)
    }
}

// ---------------------------------------------------------------------------------------------
// cSCProperty
// ---------------------------------------------------------------------------------------------

/// The property is a COM object holding a variant (`VariantInterface`) and a property ID.
/// Allocated with `Rc::new` and freed by the `Rc`'s `Drop`. Dropping the property drops its variant.
pub struct Property {
    /// The variant subobject, handed out by both `GetPropertyValue`.
    variant: Rc<dyn VariantInterface>,
    /// The property ID.
    property_id: Cell<u32>,
    /// The property's own `Rc` once it is one ([`Property::into_rc`]): what the interface lookup hands out.
    me: crate::occupant_filter::ComSelf<Self>,
}

impl Property {
    /// Creates a property with the given ID and a default variant.
    pub fn new(id: u32) -> Self {
        Self::with_variant(id, new_rz_variant())
    }

    /// The same constructor with the VariantValue already built (the port's seam until
    /// `framework::variant::VariantValue` implements VariantInterface). The count starts at 0.
    pub fn with_variant(id: u32, variant: Rc<dyn VariantInterface>) -> Self {
        Self { variant, property_id: Cell::new(id), me: crate::occupant_filter::ComSelf::default() }
    }

    /// The property inside the `Rc` that its interface answers with (`me`).
    pub fn into_rc(self) -> Rc<Self> {
        let rc = Rc::new(self);
        rc.me.set(&rc);
        framework::concrete_slot::publish_role(&(rc.clone() as Rc<dyn PropertyInterface>));
        rc
    }
}

// The `_ =>` arm of the COM macro returns, so the macro's `None` tail is unreachable.
#[allow(unreachable_code)]
impl Object for Property {
    // Interface ID 1 (Object) and cISCProperty give `this`. Any other ID is passed to the variant's own interface lookup, so the variant's interfaces are answered as the last case.
    framework::interfaces! { Property {
        dyn Object,
        dyn PropertyInterface,
        _ => |o| std::rc::Rc::clone(&o.variant) as framework::DynObj,
    } }
}

impl PropertyInterface for Property {
    /// Returns the property ID.
    fn get_property_id(&self) -> u32 {
        self.property_id.get()
    }
    /// Sets the property ID.
    fn set_property_id(&self, property_id: u32) {
        self.property_id.set(property_id);
    }
    /// Returns the property's variant.
    fn get_property_value(&self) -> Rc<dyn VariantInterface> {
        self.variant.clone()
    }
    /// Returns the property's variant, the same as the const accessor.
    fn get_property_value_mut(&self) -> Rc<dyn VariantInterface> {
        self.variant.clone()
    }
    /// Copies the given variant's value into the property's variant. The copy's result is ignored, and this always returns true.
    fn set_property_value(&self, variant: &dyn VariantInterface) -> bool {
        self.variant.copy_from(variant);
        true
    }
    /// Writes the property ID as a u32, then the variant value. Returns true only if the stream has no error.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint32(self.property_id.get());
        crate::load_save_help_extra::write_variant(ostream, &*self.variant);
        !ostream.get_error()
    }
    /// Reads the property ID as a u32, then the variant value. Returns true only if the stream has no error.
    fn read(&self, istream: &dyn IStream) -> bool {
        let mut id = self.property_id.get();
        istream.get_uint32(&mut id);
        self.property_id.set(id);
        crate::load_save_help::read_variant(istream, &*self.variant);
        !istream.get_error()
    }
}

// ---------------------------------------------------------------------------------------------
// cSCResProperty
// ---------------------------------------------------------------------------------------------

/// The resource property is a COM object that is both a property (with its own variant and ID) and a persistent resource.
/// Allocated with `Rc::new` and freed by the `Rc`'s `Drop`.
/// Dropping it drops the resource key and the variant. Nothing else is observable.
pub struct ResProperty {
    /// The `SCProperty` base.
    pub property: Property,
    /// The key of the persistent resource. Its get and set operations copy it.
    resource_key: Cell<PersistResourceKey>,
    /// The persist resource, and its reference count.
    resource: framework::class_registry::PersistResource,
    /// The property's own `Rc` once it is one ([`ResProperty::into_rc`]): what the interface lookup hands out.
    me: crate::occupant_filter::ComSelf<Self>,
}

impl Default for ResProperty {
    fn default() -> Self {
        Self::new()
    }
}

impl ResProperty {
    /// Creates a resource property with ID 0, a default persistent resource, and its variant's unknown value cleared.
    pub fn new() -> Self {
        Self::with_variant(new_rz_variant())
    }

    /// The property inside the `Rc` that its interface answers with (`me`).
    pub fn into_rc(self) -> Rc<Self> {
        let rc = Rc::new(self);
        rc.me.set(&rc);
        rc
    }

    /// Accepts the value only if the variant's type is 0x8010 and it wraps a non-null unknown object that answers the PersistResourceInterface interface (0x456b8f1d). In that case the resource is stored through the resource's setter, and the setter's result is returned. The reference taken on the resource is released afterwards. Otherwise returns false.
    /// The wrapped object is obtained through `GetValUnknown()` rather than a raw pointer, since a `dyn VariantInterface` cannot be dereferenced directly. A null result returns false.
    pub fn set_property_value_variant(&self, variant: &dyn VariantInterface) -> bool {
        if variant.get_type() != 0x8010 {
            return false;
        }
        if variant.ref_igz_unknown().is_null() {
            return false;
        }
        let Some(unk) = variant.get_val_unknown_2() else { return false };
        let Some(res) = framework::concrete_slot::role_of::<dyn PersistResourceInterface, _>(&unk) else {
            return false;
        };
        let ok = ResPropertyInterface::set_property_value(self, Some(&res));
        drop(res);
        ok
    }

    /// The constructor with the VariantValue already built (see [`Property::with_variant`]).
    pub fn with_variant(variant: Rc<dyn VariantInterface>) -> Self {
        let property = Property::with_variant(0, variant);
        property.variant.set_val_unknown(None);
        Self {
            property,
            resource_key: Cell::new(PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }),
            resource: framework::class_registry::PersistResource::new(),
            me: crate::occupant_filter::ComSelf::default(),
        }
    }
}

// The `_ =>` arm of the COM macro returns, so the macro's `None` tail is unreachable.
#[allow(unreachable_code)]
impl Object for ResProperty {
    // The cISCResProperty ID answers with `this`. cISCProperty answers with a view of the property part of this object ([`ResPropertyAsProperty`]), created per query.
    // Other IDs are tried first against the property base, then against the persistent resource. Object (1) and PersistResourceInterface (0x456b8f1d) are answered, and the reference is taken through this object's AddRef.
    framework::interfaces! { ResProperty {
        dyn ResPropertyInterface,
        dyn PropertyInterface => |o| Some(crate::sc_res_exemplar_factory::ResPropertyAsProperty::new(o.me.upgrade()?) as Rc<dyn PropertyInterface>),
        dyn Object,
        dyn PersistResourceInterface,
        _ => |o| std::rc::Rc::clone(&o.property.variant) as framework::DynObj,
    } }

    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference through the embedded persistent resource.
            framework::refcount::Op::AddRef => self.resource.add_ref(),
            // Releases a reference through the embedded persistent resource.
            framework::refcount::Op::Release => self.resource.release(),
            // Reports the reference count of the wrapped persistent resource.
            framework::refcount::Op::Get => self.resource.ref_count(),
        }
    }
}

impl ResPropertyInterface for ResProperty {
    /// Returns this property's ID.
    fn get_property_id(&self) -> u32 {
        self.property.property_id.get()
    }
    /// Sets this property's ID.
    fn set_property_id(&self, property_id: u32) {
        self.property.property_id.set(property_id);
    }
    /// Returns the property's value. If the value holds no unknown reference yet, it looks up the resource under this property's key (as an Object) through the resource manager. If found, it stores that reference in the value and drops the temporary handle.
    fn get_property_value(&self) -> Rc<dyn VariantInterface> {
        let v = &self.property.variant;
        if !v.ref_igz_unknown().is_null() {
            return v.clone();
        }
        let key = self.get_property_key();
        if let Some(res) = sl::get_resource::<dyn PersistResourceInterface>(&key) {
            framework::concrete_slot::publish_role(&res);
            let unk: Rc<dyn Object> = res.clone();
            v.set_val_unknown(Some(&unk));
            drop(res);
        }
        v.clone()
    }
    /// Returns the key of the wrapped persistent resource.
    fn get_property_key(&self) -> PersistResourceKey {
        self.resource_key.get()
    }
    /// Sets the value to the given persistent resource. Returns false for `None`. Otherwise it stores a reference to the resource in the value, copies the resource's key into this property's key, and returns true.
    fn set_property_value(&self, persist_resource: Option<&Rc<dyn PersistResourceInterface>>) -> bool {
        let Some(res) = persist_resource else { return false };
        framework::concrete_slot::publish_role(res);
        let unk: Rc<dyn Object> = res.clone();
        self.property.variant.ref_igz_unknown_3(Some(&unk));
        let key = res.get_key();
        self.set_property_key(&key);
        true
    }
    /// Sets the key of the wrapped persistent resource; always returns true.
    fn set_property_key(&self, key: &PersistResourceKey) -> bool {
        self.resource_key.set(*key);
        true
    }
}

/// The persistent-resource face of this property: key accessors and the reference count of the wrapped resource. Queries for this interface are answered with this face.
impl PersistResourceInterface for ResProperty {
    /// Returns this resource's key.
    fn get_key(&self) -> PersistResourceKey {
        self.resource_key.get()
    }
    /// Sets this resource's key; always returns true.
    fn set_key(&self, key: &PersistResourceKey) -> bool {
        self.resource_key.set(*key);
        true
    }
    /// Returns the type ID.
    fn get_type(&self) -> u32 {
        self.resource_key.get().type_id
    }
    /// Returns the group ID.
    fn get_group(&self) -> u32 {
        self.resource_key.get().group_id
    }
    /// Returns the instance ID.
    fn get_instance(&self) -> u32 {
        self.resource_key.get().instance_id
    }
    /// Sets the type ID; always returns true.
    fn set_type(&self, type_id: u32) -> bool {
        self.resource_key.set(PersistResourceKey { type_id, ..self.resource_key.get() });
        true
    }
    /// Sets the group ID; always returns true.
    fn set_group(&self, group_id: u32) -> bool {
        self.resource_key.set(PersistResourceKey { group_id, ..self.resource_key.get() });
        true
    }
    /// Sets the instance ID; always returns true.
    fn set_instance(&self, instance_id: u32) -> bool {
        self.resource_key.set(PersistResourceKey { instance_id, ..self.resource_key.get() });
        true
    }
    /// Returns the reference count of this resource.
    fn get_ref_count(&self) -> u32 {
        self.resource.ref_count()
    }
}

// ---------------------------------------------------------------------------------------------
// cSCPropertyHolder
// ---------------------------------------------------------------------------------------------

/// An entry in a property holder: the property's ID and a pointer to the property.
#[derive(Clone)]
pub struct PropertyData {
    pub id: u32,
    pub property: Rc<dyn PropertyInterface>,
}

/// Holds the properties, kept sorted by ID so lookups can binary-search them.
/// Dropping the holder only frees the vector.
pub struct PropertyHolder {
    /// Entries sorted by ID.
    properties: RefCell<Vec<PropertyData>>,
    /// The holder's own `Rc` once it is one ([`PropertyHolder::into_rc`]): what the interface lookup hands out.
    me: crate::occupant_filter::ComSelf<Self>,
}

impl Default for PropertyHolder {
    fn default() -> Self {
        Self::new()
    }
}

impl PropertyHolder {
    /// Creates an empty holder with a zero count and no properties.
    pub fn new() -> Self {
        Self { properties: RefCell::new(Vec::new()), me: crate::occupant_filter::ComSelf::default() }
    }

    /// The holder inside the `Rc` that its interface answers with (`me`).
    pub fn into_rc(self) -> Rc<Self> {
        let rc = Rc::new(self);
        rc.me.set(&rc);
        rc
    }

    /// Creates a holder with a copy of the other holder's properties. The count starts at zero, and each property is cloned so the copy keeps them alive.
    pub fn copy_from(other: &PropertyHolder) -> Self {
        Self {
            properties: RefCell::new(other.properties.borrow().clone()),
            me: crate::occupant_filter::ComSelf::default(),
        }
    }

    /// The entries, for reading.
    pub fn properties(&self) -> Ref<'_, Vec<PropertyData>> {
        self.properties.borrow()
    }

    /// The entries, for writing: the caller keeps them sorted by ID, as `AddProperty` does.
    pub fn properties_mut(&self) -> RefMut<'_, Vec<PropertyData>> {
        self.properties.borrow_mut()
    }

    /// The property pointers in order. The original walks [begin, end) captured before the first
    /// callback; a callback that grows the vector would read freed memory there.
    fn snapshot(&self) -> Vec<Rc<dyn PropertyInterface>> {
        self.properties.borrow().iter().map(|d| d.property.clone()).collect()
    }
}

impl Object for PropertyHolder {
    // Answers queries for interface ID 1 and the property-holder interface with this object; any other ID returns false.
    framework::interfaces! { PropertyHolder {
        dyn Object,
        dyn PropertyHolderInterface,
    } }
}

impl PropertyHolderInterface for PropertyHolder {
    /// Returns whether a property with this ID exists, using a binary search by ID.
    fn has_property(&self, id: u32) -> bool {
        let props = self.properties.borrow();
        let i = props.partition_point(|d| d.id < id);
        match props.get(i) {
            Some(d) => d.id == id,
            None => false,
        }
    }

    /// Returns a new list holding every property. Properties are pushed to the front in vector order, so the list ends up reversed.
    fn get_property_list(&self) -> Option<Rc<dyn UnknownListInterface>> {
        let list = new_rz_unknown_list();
        framework::refcount::add_ref(&*list); // Takes a reference to the newly created list.
        for p in self.snapshot() {
            let u: Rc<dyn Object> = p;
            list.push_front(Some(&u));
        }
        Some(list)
    }

    /// Returns the property with this ID, found by binary search, or `None`. No extra reference is taken.
    fn get_property(&self, id: u32) -> Option<Rc<dyn PropertyInterface>> {
        let props = self.properties.borrow();
        let i = props.partition_point(|d| d.id < id);
        match props.get(i) {
            Some(d) if d.id == id => Some(d.property.clone()),
            _ => None,
        }
    }
    fn get_property_u32(&self, id: u32, out_property_u32: &mut u32) -> bool {
        holder_get_property_u32(self, id, out_property_u32)
    }
    fn get_property_string(&self, id: u32, out_string: &mut EngineString) -> bool {
        holder_get_property_string(self, id, out_string)
    }
    fn get_property_ref(&self, id: u32, iid: u32) -> Option<std::rc::Rc<dyn framework::Object>> {
        holder_get_property_ref(self, id, iid)
    }
    fn get_property_data(&self, id: u32, buffer: *mut c_void, size: &mut u32) -> bool {
        holder_get_property_data(self, id, buffer, size)
    }
    /// Adds or replaces the property with the given ID. A binary search finds any existing entry, whose pointer is replaced: a reference is taken to the new property and the old one is released, and nothing changes if it is the same property. Otherwise a new entry is inserted at its sorted position. Passing `None` is not handled, since reading its ID fails.
    fn add_property(&self, property: Option<&Rc<dyn PropertyInterface>>, _a1: bool) {
        let p = property.expect("cSCPropertyHolder::AddProperty(null): the original calls GetPropertyID on it");
        let id = p.get_property_id();
        let mut props = self.properties.borrow_mut();
        let i = props.partition_point(|d| d.id < id);
        if i < props.len() && props[i].id == id {
            if !Rc::ptr_eq(&props[i].property, p) {
                framework::refcount::add_ref(&**p); // Takes a reference to the new property.
                let old = std::mem::replace(&mut props[i].property, p.clone());
                framework::refcount::release(&*old); // Releases the replaced property.
            }
        } else {
            framework::refcount::add_ref(&**p); // Takes a reference to the property being inserted.
            props.insert(i, PropertyData { id, property: p.clone() });
        }
    }
    fn add_property_variant(&self, id: u32, variant: Option<&Rc<dyn VariantInterface>>, notify: bool) {
        holder_add_property_variant(self, id, variant, notify);
    }
    /// Adds or replaces a property holding a u32 value; see [`PropertyHolder::add_property_value`].
    fn add_property_u32(&self, id: u32, new_value: u32, _a2: bool) {
        self.add_property_value(id, |v| {
            v.set_val_uint32(new_value);
        });
    }
    /// Adds or replaces a property holding a string value; see [`PropertyHolder::add_property_value`].
    fn add_property_string(&self, id: u32, string: &EngineString, _a2: bool) {
        self.add_property_value(id, |v| v.set_val_string(string));
    }
    /// Adds or replaces a property holding a generic unknown reference; see [`PropertyHolder::add_property_value`].
    fn add_property_unknown(&self, id: u32, object: Option<&Rc<dyn Object>>, _a2: bool) {
        self.add_property_value(id, |v| {
            v.set_val_unknown(object);
        });
    }
    /// Adds or replaces a property holding a raw pointer value with an accompanying u32; see [`PropertyHolder::add_property_value`].
    fn add_property_data(&self, id: u32, data_ptr: *mut c_void, data_size: u32, _a3: bool) {
        self.add_property_value(id, |v| v.set_val_void(data_ptr, data_size));
    }
    fn copy_add_property(&self, property: Option<&Rc<dyn PropertyInterface>>, notify: bool) {
        holder_copy_add_property(self, property, notify);
    }
    /// Removes the property with this ID, returning false if none exists. Otherwise later entries shift down to close the gap, taking references to the moved ones, and the removed property is released, netting one release overall. Returns true. The bool argument is ignored.
    fn remove_property(&self, id: u32, _a1: bool) -> bool {
        let removed = {
            let mut props = self.properties.borrow_mut();
            let i = props.partition_point(|d| d.id < id);
            if i == props.len() || props[i].id != id {
                return false;
            }
            props.remove(i)
        };
        framework::refcount::release(&*removed.property); // Releases the removed property.
        true
    }
    /// Releases every property from last to first and empties the vector while keeping its capacity. The bool argument is ignored.
    fn remove_all_properties(&self, _a0: bool) {
        let old: Vec<PropertyData> = self.properties.borrow_mut().drain(..).collect();
        for d in old.iter().rev() {
            framework::refcount::release(&*d.property); // Releases each property.
        }
    }

    /// Calls the callback with each property, in vector order.
    fn enum_properties(&self, enum_fn: PropertyHolder_EnumFn, client_data: *mut c_void) {
        for p in self.snapshot() {
            enum_fn(&p, client_data);
        }
    }

    /// Calls the callback only for properties the filter accepts.
    fn enum_properties_filtered(
        &self,
        enum_filter_fn: PropertyHolder_EnumFilterFn,
        enum_fn: PropertyHolder_EnumFn,
        client_data: *mut c_void,
    ) {
        for p in self.snapshot() {
            if enum_filter_fn(&p, client_data) {
                enum_fn(&p, client_data);
            }
        }
    }

    /// Trims the vector's spare capacity down to its length by swapping in a copy of itself. References are taken to each property for the copy and released for the old vector, so the counts are unchanged.
    fn compact_properties(&self) {
        let mut props = self.properties.borrow_mut();
        if props.len() == props.capacity() {
            return;
        }
        props.shrink_to_fit();
    }
}

impl PropertyHolder {
    /// Shared body of the add-property entry points with a flag: it looks up the ID by binary search. An existing entry gets the value set on its variant, shared with whoever holds it. Otherwise a new property is created (count incremented), the value is set on its variant, and it is inserted into the sorted vector. The insert takes its own reference and the local one is released, leaving a net count of 1.
    /// It calls no virtual method and works on the vector directly.
    pub fn add_property_value(&self, id: u32, set: impl FnOnce(&dyn VariantInterface)) {
        let existing = {
            let props = self.properties.borrow();
            let i = props.partition_point(|d| d.id < id);
            props.get(i).filter(|d| d.id == id).map(|d| d.property.clone())
        };
        if let Some(p) = existing {
            set(&*p.get_property_value_mut());
            return;
        }
        let p: Rc<dyn PropertyInterface> = Property::new(id).into_rc();
        framework::refcount::add_ref(&*p);
        set(&*p.get_property_value_mut());
        let mut props = self.properties.borrow_mut();
        let i = props.partition_point(|d| d.id < id);
        props.insert(i, PropertyData { id, property: p });
    }
}

/// Looks up a u32 property by ID through the holder's overridable lookup, so subclasses can supply their own. Returns false if the property is absent. Otherwise reads the value as a u32 and returns whether that succeeded.
pub fn holder_get_property_u32(this: &dyn PropertyHolderInterface, id: u32, out: &mut u32) -> bool {
    match this.get_property(id) {
        Some(p) => p.get_property_value_mut().get_val_uint32(out) != 0,
        None => false,
    }
}

/// Looks up a property by ID through the holder's overridable lookup. Returns false if absent. Otherwise reads the value as a string, and returns that read's success flag.
pub fn holder_get_property_string(this: &dyn PropertyHolderInterface, id: u32, out: &mut EngineString) -> bool {
    match this.get_property(id) {
        Some(p) => variant_get_val_string(&*p.get_property_value_mut(), out),
        None => false,
    }
}

/// Looks up a property by ID through the holder's overridable lookup. Returns None if absent. Otherwise reads the value as an object reference: a type-16 value holding an object asks it for the requested interface. Returns the object on success, None on failure. The returned Rc holds the reference the query added.
pub fn holder_get_property_ref(this: &dyn PropertyHolderInterface, id: u32, iid: u32) -> Option<Rc<dyn Object>> {
    let p = this.get_property(id)?;
    let v = p.get_property_value_mut();
    let mut u = None;
    if !v.get_val_unknown(iid, &mut u) {
        return None;
    }
    u
}

/// Looks up a property by ID through the holder's overridable lookup. Returns false if absent. Otherwise reads the value as raw data into the buffer and returns that read's result.
pub fn holder_get_property_data(
    this: &dyn PropertyHolderInterface,
    id: u32,
    buffer: *mut c_void,
    size: &mut u32,
) -> bool {
    match this.get_property(id) {
        Some(p) => p.get_property_value_mut().get_val_void(buffer, size),
        None => false,
    }
}

/// A null variant does nothing. Otherwise creates a new property with this ID (count incremented), copies the variant's value into it, passes it to the holder's overridable `AddProperty` with the flag, then releases the local reference.
pub fn holder_add_property_variant(
    this: &dyn PropertyHolderInterface,
    id: u32,
    v: Option<&Rc<dyn VariantInterface>>,
    b: bool,
) {
    let Some(v) = v else {
        return;
    };
    let p: Rc<dyn PropertyInterface> = Property::new(id).into_rc();
    framework::refcount::add_ref(&*p);
    p.get_property_value_mut().copy_from(&**v);
    this.add_property(Some(&p), b);
    framework::refcount::release(&*p);
}

/// Creates a property with the source's ID and a copy of the source's value, adds it through the holder's overridable `AddProperty` with the flag, then releases the local reference. Passing a null source crashes.
pub fn holder_copy_add_property(this: &dyn PropertyHolderInterface, src: Option<&Rc<dyn PropertyInterface>>, b: bool) {
    let src = src.expect("cSCPropertyHolder::CopyAddProperty(null): the original calls GetPropertyID on it");
    let p: Rc<dyn PropertyInterface> = Property::new(src.get_property_id()).into_rc();
    framework::refcount::add_ref(&*p);
    p.get_property_value_mut().copy_from(&*src.get_property_value_mut());
    this.add_property(Some(&p), b);
    framework::refcount::release(&*p);
}

/// The variant's string getter drops the flag that the underlying get-string call reports. [`VariantInterface::get_val_string_flag`] returns it. This crate's variant, [`VariantCom`], reports the real flag. Other implementations report it by type: type 0x800e (the `RZChar` array) copies the string directly and reports true; any other type is converted to a string and reports false.
fn variant_get_val_string(v: &dyn VariantInterface, out: &mut EngineString) -> bool {
    v.get_val_string_flag(out)
}

impl PropertyHolder {
    /// Writes the holder to a stream: version 2 as a u16, the property count as a u32, then for each property its ID and its serialized value. Returns whether the stream has no error. This is a method on the concrete classes, not a holder trait method.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        let props = self.properties.borrow().clone();
        s.set_uint32(props.len().trunc::<u32>());
        for d in &props {
            s.set_uint32(d.id);
            d.property.write(s);
        }
        !s.get_error()
    }

    /// Reads the holder from a stream. The version u16 must be 2, otherwise returns false. Reads the count, then empties the vector, releasing from the back. For each property it reads and discards a u32 (the ID is written ahead of the value and read separately), then creates a property with count 1 whose ID and value are read from the stream. If there is no stream error, a property whose type is not 0 is added through the add-property method with flag false. A type-16 (object) value holding a non-null pointer is not added; this rule is kept for compatibility. Each property is then released. The first stream error ends the read with false, whatever count is left. Returns whether the stream has no error.
    pub fn read(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok() && !s.get_error()
    }

    /// The typed form of [`Self::read`]: the cause of a failed load. The holder is emptied once the count is read, as
    /// the original does, so a rejected count or a cut record leaves it with whatever was added before the failure.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), crate::load_save_help::LoadError> {
        use crate::load_save_help::{LoadError, MAX_VECTOR_COUNT, read_u32_checked};
        let mut version = 0u16;
        if !s.get_uint16(&mut version) {
            return Err(LoadError::StreamError);
        }
        if version != 2 {
            return Err(LoadError::UnsupportedVersion { expected: 2, got: u32::from(version) });
        }
        let mut count = read_u32_checked(s)?;
        let old = std::mem::take(&mut *self.properties.borrow_mut());
        for d in old.iter().rev() {
            framework::refcount::release(&*d.property);
        }
        if count > MAX_VECTOR_COUNT {
            return Err(LoadError::CountExceedsLimit { count, max: MAX_VECTOR_COUNT });
        }
        while count != 0 {
            count -= 1;
            // The ID is written ahead of the value and read again with it, so this first copy is dropped.
            let _dropped = read_u32_checked(s)?;
            let p: Rc<dyn PropertyInterface> = Property::new(0).into_rc();
            framework::refcount::add_ref(&*p);
            let id = read_u32_checked(s);
            if let Ok(id) = id {
                p.set_property_id(id);
                crate::load_save_help::read_variant(s, &*p.get_property_value_mut());
                if !s.get_error() {
                    let v = p.get_property_value_mut();
                    if v.get_type() != 0 && (v.get_type() != 16 || v.ref_igz_unknown().is_null()) {
                        self.add_property(Some(&p), false);
                    }
                }
            }
            framework::refcount::release(&*p);
            id?;
            // A cut record cannot supply the rest of the count.
            if s.get_error() {
                return Err(LoadError::StreamError);
            }
        }
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

// ---------------------------------------------------------------------------------------------
// cSCExemplarPropertyHolder (sheet R1-O3-02)
// ---------------------------------------------------------------------------------------------

/// Interface ID of the persist-DB serial record interface, queried on the record opened when writing an exemplar holder.
pub const IID_PERSIST_DB_SERIAL_RECORD: u32 = 0xc56b8f08;

/// Property ID: when the default exemplar reports a non-zero u32 for this property, the exemplar itself is written to the segment.
pub const PROPERTY_ID_SAVE_DEFAULT_EXEMPLAR: u32 = 0x6a871b82;

/// Stand-in for the persist resource manager's get-resource call
/// (`GetResource(key, iid, &out, 0, 0)`), as the exemplar holder's read makes it: the exemplar
/// for the key, already with an added reference as `GetResource` hands it out.
/// Unlike the original game, the resource manager lives in `avenue::sl`, above this crate.
pub type SpRmGetExemplar = Rc<dyn Fn(&PersistResourceKey, u32) -> Option<Rc<dyn ResExemplarInterface>>>;

thread_local! {
    static RM_GET_EXEMPLAR: RefCell<Option<SpRmGetExemplar>> = const { RefCell::new(None) };
}

/// Sets the [`SpRmGetExemplar`] stand-in (avenue sets it with its own `SL::spRM`).
pub fn set_sp_rm_get_exemplar(f: Option<SpRmGetExemplar>) {
    RM_GET_EXEMPLAR.with(|c| *c.borrow_mut() = f);
}

fn rm_get_resource(key: &PersistResourceKey, iid: u32) -> Option<Rc<dyn ResExemplarInterface>> {
    let f = RM_GET_EXEMPLAR.with(|c| c.borrow().clone());
    match f {
        Some(f) => f(key, iid),
        // SL::spRM through the av_iface hook (av_res installs it), by cISCResExemplar's IID.
        None => sl::get_resource::<dyn ResExemplarInterface>(key),
    }
}

/// Creates a new `SCResExemplarFactory`, sets it to not write mode, serial-writes the resource
/// and record, then releases it, as the exemplar holder's write does. The resource is the default
/// exemplar (the port's `SCResExemplar`) and the record is the serial record that the interface
/// lookup handed out.
fn write_exemplar_record(exemplar: &Rc<dyn ResExemplarInterface>, record: &dyn PersistDBSerialRecord) {
    let mut factory = crate::sc_res_exemplar_factory::ResExemplarFactory::new();
    factory.set_write_mode(false);
    // The static_cast of the original's SerialWrite: the exemplar as its concrete class (the
    // port's struct face of cSCResExemplar; another class has nothing to write).
    if let Some(resource) = crate::sc_res_exemplar::ResExemplar::concrete(exemplar) {
        factory.serial_write(&resource, record);
    }
}

/// The exemplar property holder: the `SCPropertyHolder` base (its count and its entries), the
/// exemplar holder interface, and the default exemplar, a pointer to the `ISCResExemplar`.
pub struct ExemplarPropertyHolder {
    /// The `SCPropertyHolder` base; its count is this object's count.
    base: PropertyHolder,
    /// The exemplar, holding one reference.
    default_exemplar: RefCell<Option<Rc<dyn ResExemplarInterface>>>,
    /// The holder's own Rc (set by [`ExemplarPropertyHolder::new_rc`] or [`ExemplarPropertyHolder::into_rc`]),
    /// so the interface lookup can hand out the faces; empty for a holder built by value (then it answers nothing).
    me: crate::occupant_filter::ComSelf<Self>,
    /// The occupant this holder is an embedded part of (None for a free-standing holder). Interface queries the holder does not answer itself are forwarded to the occupant, which answers them with its own query behaviour. This covers the serializable interface, which serialization code asks of a funded holder, and the occupant interface. Weak reference: the occupant owns the holder.
    owner: RefCell<Option<std::rc::Weak<dyn av_iface::OccupantInterface>>>,
}

impl Default for ExemplarPropertyHolder {
    fn default() -> Self {
        Self::new()
    }
}

impl ExemplarPropertyHolder {
    /// Creates an empty exemplar holder: count 0, no properties, no default exemplar.
    pub fn new() -> Self {
        Self {
            base: PropertyHolder::new(),
            default_exemplar: RefCell::new(None),
            me: crate::occupant_filter::ComSelf::default(),
            owner: RefCell::new(None),
        }
    }

    /// The holder inside the `Rc` that its interface answers with (`me`).
    pub fn into_rc(self) -> Rc<Self> {
        let rc = Rc::new(self);
        rc.me.set(&rc);
        rc
    }

    /// [`ExemplarPropertyHolder::new`] inside an Rc that knows itself, so interface answers
    /// cISCExemplarPropertyHolder/cISCPropertyHolder.
    pub fn new_rc() -> Rc<Self> {
        Self::new().into_rc()
    }

    /// Links this holder to the occupant that embeds it (see the `owner` field), so interface queries not answered here are forwarded to the occupant.
    pub fn set_owner(&self, owner: &Rc<dyn av_iface::OccupantInterface>) {
        *self.owner.borrow_mut() = Some(Rc::downgrade(owner));
    }

    /// The cSCPropertyHolder base.
    pub fn base(&self) -> &PropertyHolder {
        &self.base
    }

    /// A clone of the reference-counted pointer; the original reads the raw pointer, without adding
    /// a reference.
    fn default_exemplar(&self) -> Option<Rc<dyn ResExemplarInterface>> {
        self.default_exemplar.borrow().clone()
    }

    /// The `lower_bound` of the exemplar loops: true when the vector has an entry with this ID.
    fn own_has(&self, id: u32) -> bool {
        self.base.has_property(id)
    }
}

/// Gets the exemplar's view as a property holder.
fn exemplar_holder(ex: &dyn ResExemplarInterface) -> Rc<dyn PropertyHolderInterface> {
    ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder: null crashes the original")
}

/// Pops the front of the list as a property (`pop_front`): the property, or None when the pop
/// fails. The pointer the original gets is already the property pointer.
fn pop_property(list: &dyn UnknownListInterface) -> Option<Rc<dyn PropertyInterface>> {
    let u = list.pop_front(IID_ISC_PROPERTY)?;
    Some(property_of(&u).expect("Pop_Front(cISCProperty) gave a non-cISCProperty"))
}

/// The cISCProperty face of a list element (what `Pop_Front(cISCProperty, ..)` hands out in the
/// original): its interface answer (`SCProperty` and [`ResPropertyAsProperty`] give themselves).
///
/// [`ResPropertyAsProperty`]: crate::sc_res_exemplar_factory::ResPropertyAsProperty
pub fn property_of(u: &Rc<dyn Object>) -> Option<Rc<dyn PropertyInterface>> {
    framework::concrete_slot::role_of::<dyn PropertyInterface, _>(u)
}

impl ExemplarPropertyHolder {
    /// Writes the holder: version 2 as a u16, then the base holder's contents. If there is a default exemplar and its save-default property is a non-zero u32, the exemplar itself is also written into a segment record under its key: it opens the record, serially writes the exemplar, and closes the record, releasing references as it goes. Then writes the group, type and instance of the key (all zeros without a default exemplar). Returns whether the stream has no error.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        if !self.base.write(s) {
            return false;
        }
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };

        let ex = self.default_exemplar.borrow().clone();
        let group = match ex {
            None => 0,
            Some(ex) => {
                ex.get_key(&mut key);
                let holder = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder");
                let mut save = 0u32;
                if holder.get_property_u32(PROPERTY_ID_SAVE_DEFAULT_EXEMPLAR, &mut save) && save != 0 {
                    // The interface lookup (PersistResourceInterface) on the exemplar; the Release the original
                    // makes after the segment part is the drop of the `Rc`.
                    if let Some(resource) = framework::concrete_slot::role_of::<dyn PersistResourceInterface, _>(&ex) {
                        Self::write_default_exemplar(s, &key, &ex);
                        drop(resource);
                    }
                }
                key.group_id
            }
        };
        s.set_uint32(group);
        s.set_uint32(key.type_id);
        s.set_uint32(key.instance_id);
        !s.get_error()
    }

    /// Writes the default exemplar into a segment record under its key: opens the record, serially writes the exemplar, then closes the record.
    fn write_default_exemplar(s: &dyn OStream, key: &PersistResourceKey, exemplar: &Rc<dyn ResExemplarInterface>) {
        let Some(os) = s.as_db_segment_o_stream() else {
            return;
        };
        // The original releases this reference at once (a borrowed pointer); the typed query takes none.
        let Some(seg) = os.get_segment() else { return };
        let Some(db) = seg.as_igz_persist_db_segment() else { return };
        let Some(rec) = db.open_record(key, 2) else {
            return;
        };
        // The original dereferences the record without a null check.
        let serial = Rc::clone(&rec).as_serial_record();
        if let Some(serial) = &serial {
            write_exemplar_record(exemplar, &**serial);
        }
        db.close_record(Some(&rec));
        // The Release of the record's the interface lookup reference: the drop of `serial`.
        drop(serial);
    }

    /// Reads the holder. The version u16 must be 2 and the base holder read must succeed, otherwise returns false. Then reads the group, type and instance into the key. If all three are zero, the default exemplar is released and cleared. Otherwise looks up the exemplar resource by key in the resource manager. If found, it becomes the default exemplar: the new one gains a reference and the old one is released, unless they are the same. The reference returned by the lookup is then released. Returns whether the stream has no error.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version != 2 {
            return false;
        }
        if !self.base.read(s) {
            return false;
        }
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        s.get_uint32(&mut key.group_id);
        s.get_uint32(&mut key.type_id);
        s.get_uint32(&mut key.instance_id);
        if (key.instance_id | key.group_id | key.type_id) == 0 {
            let old = self.default_exemplar.borrow_mut().take();
            if let Some(old) = old {
                framework::refcount::release(&*old);
            }
        } else if let Some(found) = rm_get_resource(&key, IID_ISC_RES_EXEMPLAR) {
            let same = match &*self.default_exemplar.borrow() {
                Some(cur) => std::ptr::addr_eq(Rc::as_ptr(cur), Rc::as_ptr(&found)),
                None => false,
            };
            if !same {
                framework::refcount::add_ref(&*found);
                let old = self.default_exemplar.replace(Some(found.clone()));
                if let Some(old) = old {
                    framework::refcount::release(&*old);
                }
            }
            framework::refcount::release(&*found);
        }
        !s.get_error()
    }
}

impl Drop for ExemplarPropertyHolder {
    /// Drop: releases the default exemplar, then frees the holder's storage. The properties in the list are not released here.
    fn drop(&mut self) {
        if let Some(ex) = self.default_exemplar.get_mut().take() {
            framework::refcount::release(&*ex);
        }
    }
}

// The `_ =>` arm of the COM macro returns, so the macro's `None` tail is unreachable.
#[allow(unreachable_code)]
impl Object for ExemplarPropertyHolder {
    // Answers the exemplar-holder interface and the base property-holder interface, both by this object, and the base unknown interface (ID 1). Any other interface is not answered. One Rust object answers for both subobjects.
    framework::interfaces! { ExemplarPropertyHolder {
        dyn ExemplarPropertyHolderInterface,
        dyn Object,
        dyn PropertyHolderInterface,
        // Interfaces this holder does not answer are passed to the owning occupant, if there is one.
        _ => |o| o.owner.borrow().as_ref().and_then(std::rc::Weak::upgrade).map(|ow| ow as framework::DynObj),
    } }

    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference and returns the new count.
            framework::refcount::Op::AddRef => framework::refcount::add_ref(&self.base),
            // Releases a reference. A count of 2 or more is decremented and returned. At the last reference the object is destroyed and 0 is returned; the Rc frees the memory.
            framework::refcount::Op::Release => framework::refcount::release(&self.base),
            framework::refcount::Op::Get => framework::refcount::get(&self.base),
        }
    }
}

impl PropertyHolderInterface for ExemplarPropertyHolder {
    fn as_exemplar_property_holder(&self) -> Option<Rc<dyn ExemplarPropertyHolderInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn ExemplarPropertyHolderInterface>)
    }
    fn as_occupant(&self) -> Option<Rc<dyn av_iface::OccupantInterface>> {
        self.owner.borrow().as_ref().and_then(std::rc::Weak::upgrade)
    }
    /// Checks whether the holder has a property. It first checks the base holder. If not found, it asks the default exemplar's property holder, if there is one. Otherwise returns false.
    fn has_property(&self, id: u32) -> bool {
        if self.base.has_property(id) {
            return true;
        }
        match self.default_exemplar() {
            None => false,
            Some(ex) => exemplar_holder(&*ex).has_property(id),
        }
    }

    /// Builds the property list. It first fills a new list from the base holder (false ends it here). If there is a default exemplar whose holder lists properties, each exemplar property whose ID this holder does not already have is appended to the list. Each entry taken from the exemplar's list is released, then the exemplar's list itself is released.
    fn get_property_list(&self) -> Option<Rc<dyn UnknownListInterface>> {
        let own = self.base.get_property_list()?;
        if let Some(ex) = self.default_exemplar()
            && let Some(ex_list) = exemplar_holder(&*ex).get_property_list()
        {
            while let Some(p) = pop_property(&*ex_list) {
                if !self.own_has(p.get_property_id()) {
                    let u: Rc<dyn Object> = p.clone();
                    own.push_back(Some(&u));
                }
                framework::refcount::release(&*p);
            }
            framework::refcount::release(&*ex_list);
        }
        Some(own)
    }

    /// Looks up a property by ID on this holder's base lookup. If nothing is found here and a default exemplar is set, it defers to that exemplar's holder `GetProperty`; otherwise it returns None.
    fn get_property(&self, id: u32) -> Option<Rc<dyn PropertyInterface>> {
        if let Some(p) = self.base.get_property(id) {
            return Some(p);
        }
        let ex = self.default_exemplar()?;
        exemplar_holder(&*ex).get_property(id)
    }
    // Slots 6..18 and 21: cSCPropertyHolder's, inherited.
    fn get_property_u32(&self, id: u32, out_property_u32: &mut u32) -> bool {
        holder_get_property_u32(self, id, out_property_u32)
    }
    fn get_property_string(&self, id: u32, out_string: &mut EngineString) -> bool {
        holder_get_property_string(self, id, out_string)
    }
    fn get_property_ref(&self, id: u32, iid: u32) -> Option<std::rc::Rc<dyn framework::Object>> {
        self.base.get_property_ref(id, iid)
    }
    fn get_property_data(&self, id: u32, buffer: *mut c_void, size: &mut u32) -> bool {
        holder_get_property_data(self, id, buffer, size)
    }
    fn add_property(&self, property: Option<&Rc<dyn PropertyInterface>>, notify: bool) {
        self.base.add_property(property, notify);
    }
    fn add_property_variant(&self, id: u32, variant: Option<&Rc<dyn VariantInterface>>, notify: bool) {
        holder_add_property_variant(self, id, variant, notify);
    }
    framework::delegate! { to self.base;
        fn add_property_u32(&self, id: u32, value: u32, notify: bool);
        fn add_property_string(&self, id: u32, string: &EngineString, notify: bool);
        fn add_property_unknown(&self, id: u32, object: Option<&Rc<dyn Object>>, notify: bool);
        fn add_property_data(&self, id: u32, buffer: *mut c_void, size: u32, notify: bool);
    }
    fn copy_add_property(&self, property: Option<&Rc<dyn PropertyInterface>>, notify: bool) {
        holder_copy_add_property(self, property, notify);
    }
    framework::delegate! { to self.base;
        fn remove_property(&self, id: u32, notify: bool) -> bool;
        fn remove_all_properties(&self, notify: bool);
    }
    /// Calls the callback for each property in the vector, in order. If a default exemplar is set and its holder reports property lists (`GetPropertyList` true), it pops properties from the exemplar's list and calls the callback for each one whose ID is not already in the vector, found by binary search. Each popped property is released, and the list is released at the end.
    fn enum_properties(&self, enum_fn: PropertyHolder_EnumFn, client_data: *mut c_void) {
        for p in self.base.snapshot() {
            enum_fn(&p, client_data);
        }
        let Some(ex) = self.default_exemplar() else { return };
        let Some(list) = exemplar_holder(&*ex).get_property_list() else { return };
        while let Some(p) = pop_property(&*list) {
            if !self.own_has(p.get_property_id()) {
                enum_fn(&p, client_data);
            }
            framework::refcount::release(&*p); // Releases the popped property.
        }
        framework::refcount::release(&*list); // Releases the property list once enumeration finishes.
    }

    /// Same walk as the unfiltered enumeration, but the callback runs only where the filter returns true. The filter is consulted only for the exemplar's properties whose ID is not in the vector.
    fn enum_properties_filtered(
        &self,
        enum_filter_fn: PropertyHolder_EnumFilterFn,
        enum_fn: PropertyHolder_EnumFn,
        client_data: *mut c_void,
    ) {
        for p in self.base.snapshot() {
            if enum_filter_fn(&p, client_data) {
                enum_fn(&p, client_data);
            }
        }
        let Some(ex) = self.default_exemplar() else { return };
        let Some(list) = exemplar_holder(&*ex).get_property_list() else { return };
        while let Some(p) = pop_property(&*list) {
            if !self.own_has(p.get_property_id()) && enum_filter_fn(&p, client_data) {
                enum_fn(&p, client_data);
            }
            framework::refcount::release(&*p); // Releases the popped property.
        }
        framework::refcount::release(&*list); // Releases the property list once enumeration finishes.
    }
    fn compact_properties(&self) {
        self.base.compact_properties();
    }
}

impl ExemplarPropertyHolderInterface for ExemplarPropertyHolder {
    /// Replaces the default exemplar. Setting the same pointer again does nothing. Otherwise it takes a reference on the new exemplar, stores it, and releases the old one. Reference counting matches the holder's reads and destructor, and the `Rc` holds the object.
    fn set_default_exemplar(&self, new_exemplar: Option<&Rc<dyn ResExemplarInterface>>) {
        let same = match (&*self.default_exemplar.borrow(), new_exemplar) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if let Some(n) = new_exemplar {
            framework::refcount::add_ref(&**n); // Takes a reference on the new exemplar.
        }
        let old = self.default_exemplar.replace(new_exemplar.cloned());
        if let Some(old) = old {
            framework::refcount::release(&*old); // Releases the previously stored exemplar.
        }
    }
    /// Returns a clone of the default exemplar handle. No extra reference is taken, since the returned `Rc` is the caller's borrow.
    fn get_default_exemplar(&self) -> Option<Rc<dyn ResExemplarInterface>> {
        self.default_exemplar.borrow().clone()
    }
}

// ---------------------------------------------------------------------------------------------
// cSCPropertyHelp
// ---------------------------------------------------------------------------------------------

/// cSCPropertyHelp: static helpers over any cISCPropertyHolder.
pub struct PropertyHelp;

impl PropertyHelp {
    /// The common start of the `SetPropertyValue` overloads: it gets the property with
    /// `get_property`.
    /// When it is missing, a new `SCProperty` with this ID is created (inlined: allocation, an empty
    /// variant, and the ID) and added with `AddProperty(p, false)`. Then the mutable
    /// `GetPropertyValue`, whose setter each overload tail-jumps to.
    fn value_for(holder: &dyn PropertyHolderInterface, id: u32) -> Rc<dyn VariantInterface> {
        let p = if let Some(p) = holder.get_property(id) {
            p
        } else {
            let p: Rc<dyn PropertyInterface> = Property::new(id).into_rc();
            holder.add_property(Some(&p), false);
            p
        };
        p.get_property_value_mut()
    }

    /// Sets a bool property value through the holder's bool setter.
    pub fn set_property_value_bool(holder: &dyn PropertyHolderInterface, id: u32, value: bool) -> u32 {
        Self::value_for(holder, id).set_val_bool(value)
    }

    /// Sets a u8 property value through the holder's u8 setter.
    pub fn set_property_value_uint8(holder: &dyn PropertyHolderInterface, id: u32, value: u8) -> u32 {
        Self::value_for(holder, id).set_val_uint8(value)
    }

    /// Sets an i32 property value through the holder's signed 32-bit setter.
    pub fn set_property_value_sint32(holder: &dyn PropertyHolderInterface, id: u32, value: i32) -> u32 {
        Self::value_for(holder, id).set_val_sint32(value)
    }

    /// Sets a u32 property value through the holder's unsigned 32-bit setter.
    pub fn set_property_value_uint32(holder: &dyn PropertyHolderInterface, id: u32, value: u32) -> u32 {
        Self::value_for(holder, id).set_val_uint32(value)
    }

    /// Sets an i64 property value through the holder's signed 64-bit setter.
    pub fn set_property_value_sint64(holder: &dyn PropertyHolderInterface, id: u32, value: i64) -> u32 {
        Self::value_for(holder, id).set_val_sint64(value)
    }

    /// Sets an f32 property value through the holder's float setter.
    pub fn set_property_value_float32(holder: &dyn PropertyHolderInterface, id: u32, value: f32) {
        Self::value_for(holder, id).set_val_float32(value);
    }

    /// Sets a string property value through the holder's string setter.
    pub fn set_property_value_string(holder: &dyn PropertyHolderInterface, id: u32, value: &EngineString) {
        Self::value_for(holder, id).set_val_string(value);
    }

    /// Stores a byte slice as the property's array value. The element count is the byte length, passed as a 32-bit count.
    pub fn set_property_value_uint8_array(holder: &dyn PropertyHolderInterface, id: u32, value: &[u8]) {
        Self::value_for(holder, id).set_uint8_values(value);
    }

    /// Stores a u32 slice as the property's array value. The element count is the number of elements, i.e. the byte length divided by 4.
    pub fn set_property_value_uint32_array(holder: &dyn PropertyHolderInterface, id: u32, value: &[u32]) {
        Self::value_for(holder, id).set_uint32_values(value);
    }

    /// Stores an f32 slice as the property's array value. The element count is the number of elements, i.e. the byte length divided by 4.
    pub fn set_property_value_float32_array(holder: &dyn PropertyHolderInterface, id: u32, value: &[f32]) {
        Self::value_for(holder, id).set_float32_values(value);
    }

    /// Stores an i64 slice as the property's array value. The element count is the number of elements, i.e. the byte length divided by 8.
    pub fn set_property_value_sint64_array(holder: &dyn PropertyHolderInterface, id: u32, value: &[i64]) {
        Self::value_for(holder, id).set_sint64_values(value);
    }

    /// Shared start of the value getters: looks up the property and returns false if it is missing. Otherwise it fetches the value handle and each typed getter then reads from it.
    fn value_of(holder: &dyn PropertyHolderInterface, id: u32) -> Option<Rc<dyn VariantInterface>> {
        Some(holder.get_property(id)?.get_property_value_mut())
    }

    /// Reads a bool property. Returns false if the property is missing. Returns the low byte of the getter's result.
    pub fn get_property_value_bool(holder: &dyn PropertyHolderInterface, id: u32, out: &mut bool) -> bool {
        Self::value_of(holder, id).is_some_and(|v| v.get_val_bool(out) & 0xff != 0)
    }

    /// Reads a u8 property value. Returns the low byte of the getter's result as a bool, which is what callers test.
    pub fn get_property_value_uint8(holder: &dyn PropertyHolderInterface, id: u32, out: &mut u8) -> bool {
        Self::value_of(holder, id).is_some_and(|v| v.get_val_uint8(out) & 0xff != 0)
    }

    /// Reads an i32 property value.
    pub fn get_property_value_sint32(holder: &dyn PropertyHolderInterface, id: u32, out: &mut i32) -> bool {
        Self::value_of(holder, id).is_some_and(|v| v.get_val_sint32(out) & 0xff != 0)
    }

    /// Reads a u32 property value.
    pub fn get_property_value_uint32(holder: &dyn PropertyHolderInterface, id: u32, out: &mut u32) -> bool {
        Self::value_of(holder, id).is_some_and(|v| v.get_val_uint32(out) & 0xff != 0)
    }

    /// Reads an i64 property value.
    pub fn get_property_value_sint64(holder: &dyn PropertyHolderInterface, id: u32, out: &mut i64) -> bool {
        Self::value_of(holder, id).is_some_and(|v| v.get_val_sint64(out) & 0xff != 0)
    }

    /// Reads a resource key. The value's first three words fill the type, group and instance. The element count is not checked, so this returns true whenever the property exists.
    pub fn get_property_value_key(holder: &dyn PropertyHolderInterface, id: u32, out: &mut PersistResourceKey) -> bool {
        let Some(v) = Self::value_of(holder, id) else { return false };
        let w = v.uint32_values();
        // A short array reads as 0.
        let word = |i: usize| w.get(i).copied().unwrap_or_default();
        out.type_id = word(0);
        out.group_id = word(1);
        out.instance_id = word(2);
        true
    }

    /// Reads an f32 property value.
    pub fn get_property_value_float32(holder: &dyn PropertyHolderInterface, id: u32, out: &mut f32) -> bool {
        Self::value_of(holder, id).is_some_and(|v| v.get_val_float32(out) & 0xff != 0)
    }

    /// Reads a string property value and returns the getter's own flag. The flag is true for character-array values (and string-typed ones) and false after the value was converted to a string. The string is filled either way. The flag comes from `get_val_string_flag`, because the plain string getter discards it. [`VariantCom`] reports the real flag.
    pub fn get_property_value_string(holder: &dyn PropertyHolderInterface, id: u32, out: &mut EngineString) -> bool {
        let Some(v) = Self::value_of(holder, id) else { return false };
        v.get_val_string_flag(out)
    }

    /// Reads a numeric property (types 2 through 11, except 8) and stores it as a percentage, divided by 100 (multiplied by 0.01). Other types return false. If the underlying read fails, its result is returned and `out` is left untouched.
    pub fn get_property_value_percentage(holder: &dyn PropertyHolderInterface, id: u32, out: &mut Percentage) -> bool {
        let Some(v) = Self::value_of(holder, id) else { return false };
        let (r, x): (u32, f32) = match v.get_type() {
            2 => {
                let mut t = 0u8;
                let r = v.get_val_uint8(&mut t);
                (r, i32::from(t).to_f32_lossy())
            }
            3 => {
                let mut t = 0i8;
                let r = v.get_val_sint8(&mut t);
                (r, i32::from(t).to_f32_lossy())
            }
            4 => {
                let mut t = 0u16;
                let r = v.get_val_uint16(&mut t);
                (r, i32::from(t).to_f32_lossy())
            }
            5 => {
                let mut t = 0i16;
                let r = v.get_val_sint16(&mut t);
                (r, i32::from(t).to_f32_lossy())
            }
            6 => {
                let mut t = 0u32;
                let r = v.get_val_uint32(&mut t);
                (r, i64::from(t).to_f32_lossy())
            }
            7 => {
                let mut t = 0i32;
                let r = v.get_val_sint32(&mut t);
                (r, t.to_f32_lossy())
            }
            9 => {
                let mut t = 0i64;
                let r = v.get_val_sint64(&mut t);
                (r, t.to_f32_lossy())
            }
            10 => {
                let mut t = 0f32;
                let r = v.get_val_float32(&mut t);
                (r, t)
            }
            11 => {
                let mut t = 0f64;
                let r = v.get_val_float64(&mut t);
                (r, t.to_f32_lossy())
            }
            _ => return false,
        };
        if r.trailing_zeros() >= 8 {
            return false;
        }
        out.0 = x * 0.01f32;
        true
    }

    /// Reads a byte array: `out` becomes a copy of the value's `get_count()` elements. Returns true.
    pub fn get_property_value_uint8_array(holder: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u8>) -> bool {
        let Some(v) = Self::value_of(holder, id) else { return false };
        *out = v.uint8_values();
        true
    }

    /// Reads a u32 array: `out` becomes a copy of the value's `get_count()` elements. Returns true.
    pub fn get_property_value_uint32_array(holder: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
        let Some(v) = Self::value_of(holder, id) else { return false };
        *out = v.uint32_values();
        true
    }

    /// Reads an f32 array: `out` becomes a copy of the value's `get_count()` elements. Returns true.
    pub fn get_property_value_float32_array(holder: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<f32>) -> bool {
        let Some(v) = Self::value_of(holder, id) else { return false };
        *out = v.float32_values();
        true
    }
}

/// Interface ID that the variant answers to in addition to ID 1.
pub const IID_VARIANT: u32 = 0x60fd4d2b;

/// Interface ID of the string interface, queried when converting a variant to a string.
pub const IID_STRING: u32 = 0x089b_7dc8;

/// The plain-data (`Send + Sync`) part of [`VariantCom`]: type tag, array element count and the array buffer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct VariantData {
    /// The type tag (u16).
    vtype: u16,
    /// Element count of the arrays.
    count: u32,
    /// The element buffer for the array types, in u64 words so typed pointers stay aligned.
    arr: Vec<u64>,
}

/// Layout of the variant: the 8-byte value (the array buffer pointer or the boxed object handle),
/// a u16 count, a u16 type, and a u32 element count.
/// Array types (type with the 0x8000 bit set) keep their elements in `arr`, a buffer of u64 words so typed pointers stay aligned. The type-16 object is held as an `Rc` in `unk`. Scalar bytes stay in `scalar`. Text conversions are delegated to the framework's variant
/// module.
pub struct VariantCom {
    /// Scalar bits (zero-extended: destroy and the constructor zero the 8 bytes).
    scalar: Cell<u64>,
    /// The object for type 16, held with an added reference (an Rc clone).
    unk: RefCell<Option<Rc<dyn Object>>>,
    /// The plain-data part: type tag, element count and the array buffer.
    data: RefCell<VariantData>,
    /// The variant's own `Rc` once it is one ([`VariantCom::into_rc`]): what the interface lookup hands out.
    me: crate::occupant_filter::ComSelf<Self>,
}

impl Default for VariantCom {
    fn default() -> Self {
        Self::new()
    }
}

/// Copies `src` into the front of the word buffer in native byte order (the in-memory layout of the words).
fn copy_bytes_into_words(dst: &mut [u64], src: &[u8]) {
    for (w, chunk) in dst.iter_mut().zip(src.chunks(8)) {
        let mut b = w.to_ne_bytes();
        b[..chunk.len()].copy_from_slice(chunk);
        *w = u64::from_ne_bytes(b);
    }
}

/// A fixed-size array element that is decoded from native-endian bytes.
trait NeBytes: Sized {
    /// Size of the element in bytes.
    const SIZE: usize;
    /// Decodes one element from exactly `SIZE` bytes.
    fn from_ne(b: &[u8]) -> Self;
}

macro_rules! impl_ne_bytes {
    ($($t:ty),*) => {$(
        impl NeBytes for $t {
            const SIZE: usize = size_of::<$t>();
            fn from_ne(b: &[u8]) -> Self {
                Self::from_ne_bytes(b.try_into().expect("chunk of the element size"))
            }
        }
    )*};
}
impl_ne_bytes!(u8, i8, u16, i16, u32, i32, u64, i64, f32, f64, usize);

/// Element size of the array type `t & 0x7fff` (RefX(const X*, unsigned) multiplies by it).
fn rzv_elem_size(t: u16) -> usize {
    match t & 0x7fff {
        0 | 1 | 2 | 3 | 12 | 14 => 1,
        4 | 5 | 13 => 2,
        6 | 7 | 10 => 4,
        _ => 8,
    }
}

/// The scalar bits a framework variant leaves in the `ConvertTypes` temporary.
fn rzv_enum_bits(v: &framework::variant::VariantValue) -> u64 {
    use framework::variant::VariantValue as V;
    match *v {
        V::Bool(b) => u64::from(b),
        V::Uint8(x) | V::Char(x) | V::RZChar(x) => u64::from(x),
        V::Sint8(x) => u64::from(x.cast_unsigned()),
        V::Uint16(x) | V::WideChar(x) => u64::from(x),
        V::Sint16(x) => u64::from(x.cast_unsigned()),
        V::Uint32(x) => u64::from(x),
        V::Sint32(x) => u64::from(x.cast_unsigned()),
        V::Uint64(x) => x,
        V::Sint64(x) => x.cast_unsigned(),
        V::Float32(x) => u64::from(x.to_bits()),
        V::Float64(x) => x.to_bits(),
        V::VoidPtr(x) | V::UintPtr(x) => x as u64,
        _ => 0,
    }
}

impl VariantCom {
    /// Creates an empty variant: the vtable pointer is set and the 16 bytes of value, count and type fields are zeroed.
    pub fn new() -> Self {
        Self {
            scalar: Cell::new(0),
            unk: RefCell::new(None),
            data: RefCell::new(VariantData::default()),
            me: crate::occupant_filter::ComSelf::default(),
        }
    }

    /// The variant inside the `Rc` that its interface answers with (`me`).
    pub fn into_rc(self) -> Rc<Self> {
        let rc = Rc::new(self);
        rc.me.set(&rc);
        rc
    }

    /// Creates a bool variant with type 1 and count 0. The value byte is stored in the scalar bits and the reference
    /// count is 0.
    pub fn from_bool(v: bool) -> Self {
        let s = Self::new();
        s.scalar.set(u64::from(v));
        s.data.borrow_mut().vtype = 1;
        s
    }

    /// Creates a uint8 variant with type 2 and count 0. The byte value is stored in the scalar bits and the reference
    /// count is 0.
    pub fn from_uint8(v: u8) -> Self {
        let s = Self::new();
        s.scalar.set(u64::from(v));
        s.data.borrow_mut().vtype = 2;
        s
    }

    /// Creates a uint32 variant with type 6 and count 0. The value is stored in the scalar bits and the reference
    /// count is 0.
    pub fn from_uint32(v: u32) -> Self {
        let s = Self::new();
        s.scalar.set(u64::from(v));
        s.data.borrow_mut().vtype = 6;
        s
    }

    /// Creates a sint32 variant with type 7 and count 0. The value is stored in the scalar bits and the reference
    /// count is 0.
    pub fn from_sint32(v: i32) -> Self {
        let s = Self::new();
        s.scalar.set(u64::from(v.cast_unsigned()));
        s.data.borrow_mut().vtype = 7;
        s
    }

    /// Creates a float32 variant with type 10 and count 0. The value is stored in the scalar bits and the reference
    /// count is 0.
    pub fn from_float32(v: f32) -> Self {
        let s = Self::new();
        s.scalar.set(u64::from(v.to_bits()));
        s.data.borrow_mut().vtype = 10;
        s
    }

    /// Creates a type-16 variant that holds an interface object. The value and the slot after it are
    /// cleared first. A non-null object gets an added reference before being stored. No release of the
    /// previous value happens, since it was just cleared.
    pub fn from_unknown(v: Option<Rc<dyn Object>>) -> Self {
        let s = Self::new();
        s.data.borrow_mut().vtype = 16;
        if let Some(u) = v {
            framework::refcount::add_ref(&*u); // Takes an extra reference to the object.
            *s.unk.borrow_mut() = Some(u);
        }
        s
    }

    /// Releases the variant's contents: array buffers are freed and a type-16 object is released. Then the value, the type and the count are zeroed.
    pub fn destroy(&self) {
        self.data.borrow_mut().arr = Vec::new();
        *self.unk.borrow_mut() = None;
        self.scalar.set(0);
        self.data.borrow_mut().vtype = 0;
        self.data.borrow_mut().count = 0;
    }

    /// Shared type switch for each typed setter. If the current type is 0, the new type is stored directly. Otherwise the current contents are destroyed first.
    fn set_type(&self, t: u16) {
        let cur = self.data.borrow().vtype;
        if cur != t {
            if cur != 0 {
                self.destroy();
            }
            self.data.borrow_mut().vtype = t;
        }
    }

    /// Writes the low `width` bytes of the scalar bits (the store width of each `SetValX`).
    fn store(&self, bits: u64, width: u32) {
        let mask = if width == 8 { u64::MAX } else { (1u64 << (width * 8)) - 1 };
        self.scalar.set((self.scalar.get() & !mask) | (bits & mask));
    }

    /// Shared array setter for the typed ref setters and the void setter. If the type and count already match and both a source and a buffer exist, the data is copied in place. Otherwise the old contents are destroyed, a buffer of count times element size is allocated, the source is copied in when non-null, and the count and type are set.
    fn set_array(&self, t: u16, src: *const u8, n: u32) {
        let bytes = n as usize * rzv_elem_size(t);
        let source: &[u8] = if src.is_null() {
            &[]
        } else {
            // SAFETY: the caller's contract is that a non-null `src` points at `bytes` readable bytes that stay alive and
            // unaliased by this variant's own buffer for the duration of the call.
            unsafe { std::slice::from_raw_parts(src, bytes) }
        };
        let in_place = {
            let d = self.data.borrow();
            d.vtype == t && d.count == n && !src.is_null()
        };
        if in_place {
            copy_bytes_into_words(&mut self.data.borrow_mut().arr, source);
            return;
        }
        self.destroy();
        let mut buf = vec![0u64; bytes.div_ceil(8)];
        copy_bytes_into_words(&mut buf, source);
        *self.data.borrow_mut() = VariantData { vtype: t, count: n, arr: buf };
    }

    /// The raw value: the array pointer, the object or the scalar bits.
    fn raw_f8(&self) -> *mut c_void {
        let t = self.data.borrow().vtype;
        if t & 0x8000 != 0 {
            self.data.borrow_mut().arr.as_mut_ptr().cast::<c_void>()
        } else if t == 16 {
            match self.unk.borrow().as_ref() {
                Some(u) => Rc::as_ptr(u).cast::<()>() as *mut c_void,
                None => std::ptr::null_mut(),
            }
        } else {
            self.scalar.get().wrap::<usize>() as *mut c_void
        }
    }

    /// The first `count` array elements decoded from the native-endian bytes of the word buffer.
    fn arr_vec<T: NeBytes>(&self) -> Vec<T> {
        let d = self.data.borrow();
        let bytes: Vec<u8> = d.arr.iter().flat_map(|w| w.to_ne_bytes()).collect();
        bytes.chunks_exact(T::SIZE).take(d.count as usize).map(T::from_ne).collect()
    }

    /// This variant as `framework::variant::VariantValue`, the source of `ConvertTypes`.
    fn to_enum(&self) -> framework::variant::VariantValue {
        use framework::variant::VariantValue as V;
        let b = self.scalar.get();
        match self.data.borrow().vtype {
            0 => V::None,
            1 => V::Bool(b.trunc::<u8>() != 0),
            2 => V::Uint8(b.trunc::<u8>()),
            3 => V::Sint8(b.trunc::<i8>()),
            4 => V::Uint16(b.trunc::<u16>()),
            5 => V::Sint16(b.trunc::<i16>()),
            6 => V::Uint32(b.trunc::<u32>()),
            7 => V::Sint32(b.trunc::<i32>()),
            8 => V::Uint64(b),
            9 => V::Sint64(b.cast_signed()),
            10 => V::Float32(f32::from_bits(b.trunc::<u32>())),
            11 => V::Float64(f64::from_bits(b)),
            12 => V::Char(b.trunc::<u8>()),
            13 => V::WideChar(b.trunc::<u16>()),
            14 => V::RZChar(b.trunc::<u8>()),
            15 => V::VoidPtr(b.wrap::<usize>()),
            17 => V::UintPtr(b.wrap::<usize>()),
            0x8001 => V::ArrayBool(self.arr_vec::<u8>().into_iter().map(|x| x != 0).collect()),
            0x8002 => V::ArrayUint8(self.arr_vec()),
            0x8003 => V::ArraySint8(self.arr_vec()),
            0x8004 => V::ArrayUint16(self.arr_vec()),
            0x8005 => V::ArraySint16(self.arr_vec()),
            0x8006 => V::ArrayUint32(self.arr_vec()),
            0x8007 => V::ArraySint32(self.arr_vec()),
            0x8008 => V::ArrayUint64(self.arr_vec()),
            0x8009 => V::ArraySint64(self.arr_vec()),
            0x800a => V::ArrayFloat32(self.arr_vec()),
            0x800b => V::ArrayFloat64(self.arr_vec()),
            0x800c => V::ArrayChar(self.arr_vec()),
            0x800d => V::ArrayWideChar(self.arr_vec()),
            0x800e => V::String(String::from_utf8_lossy(&self.arr_vec::<u8>()).into_owned()),
            0x800f => V::ArrayVoidPtr(self.arr_vec()),
            // Types outside 1..=14 go through the string conversion helpers. Type 16 yields its object's text as a one-element string array, read with the string flag false.
            16 => V::ArrayString(vec![self.unknown_text()]),
            // Types 0x8000 and 0x8011 are handled like the default case: the value is an empty string, using the same text path as UintPtr.
            0x8000 | 0x8011 => V::UintPtr(0),
            // Type 0x8010 (an array whose first element is an object pointer) is not produced by any setter in this port. Its raw words could not be queried, so this case is unreachable.
            t => unreachable!("cRZVariant type {t:#x}: no RZVariantCom setter makes it (ConvertTypes)"),
        }
    }

    /// Text for an object-typed value. If the object answers a string-interface query, its text is used. Otherwise the text is a `0x%016x` formatted pointer, showing the low 32 bits (0 when null).
    fn unknown_text(&self) -> String {
        let u = self.unk.borrow().clone();
        let Some(u) = u else { return format!("0x{:016x}", 0u32) };
        if let Some(s) = framework::concrete_slot::role_of::<dyn framework::string::StringInterface, _>(&u) {
            return s.to_char();
        }
        format!("0x{:016x}", (Rc::as_ptr(&u).cast::<()>() as usize).trunc::<u32>())
    }

    /// Fallback for each typed getter. Builds a temporary of type `t`, converts this variant into it, and returns its payload word on success.
    fn convert_bits(&self, t: u16) -> Option<u64> {
        let target = match t {
            1 => framework::variant::VariantTypeId::Bool,
            2 => framework::variant::VariantTypeId::Uint8,
            3 => framework::variant::VariantTypeId::Sint8,
            4 => framework::variant::VariantTypeId::Uint16,
            5 => framework::variant::VariantTypeId::Sint16,
            6 => framework::variant::VariantTypeId::Uint32,
            7 => framework::variant::VariantTypeId::Sint32,
            8 => framework::variant::VariantTypeId::Uint64,
            9 => framework::variant::VariantTypeId::Sint64,
            10 => framework::variant::VariantTypeId::Float32,
            11 => framework::variant::VariantTypeId::Float64,
            12 => framework::variant::VariantTypeId::Char,
            13 => framework::variant::VariantTypeId::RZUnicodeChar,
            14 => framework::variant::VariantTypeId::RZChar,
            15 => framework::variant::VariantTypeId::VoidPtr,
            _ => framework::variant::VariantTypeId::UintPtr,
        };
        self.to_enum().convert_types(target).map(|v| rzv_enum_bits(&v))
    }

    /// Copies a char array into the string as-is and returns true. Any other type is converted to a string and returns false.
    fn get_val_string_flag(&self, out: &mut EngineString) -> bool {
        let (ok, s) = self.to_enum().get_val_string();
        *out = EngineString::from_str(&s);
        ok
    }

    /// Assigns from another variant by its type. Scalars are read and stored through the matching setter, object-typed values are stored as references, and arrays are copied using their element pointer and count. Array-of-object (0x8010) and unknown types are destroyed.
    /// Structural difference: the object-typed value is read through the value getter, which yields the same pointer as the const reference accessor. This is needed because a raw pointer cannot become an Rc.
    pub fn assign(&self, src: &dyn VariantInterface) {
        let t = src.get_type().trunc::<u16>();
        let n = src.get_count();
        match t {
            1 => {
                self.set_type(1);
                self.store(u64::from(src.as_bool_2()), 1);
            }
            2 => {
                self.set_type(2);
                self.store(u64::from(src.as_uint8_2()), 1);
            }
            3 => {
                self.set_type(3);
                self.store(u64::from(src.as_sint8_2().cast_unsigned()), 1);
            }
            4 => {
                self.set_type(4);
                self.store(u64::from(src.as_uint16_2()), 2);
            }
            5 => {
                self.set_type(5);
                self.store(u64::from(src.as_sint16_2().cast_unsigned()), 2);
            }
            6 => {
                self.set_type(6);
                self.store(u64::from(src.as_uint32_2()), 4);
            }
            7 => {
                self.set_type(7);
                self.store(u64::from(src.as_sint32_2().cast_unsigned()), 4);
            }
            8 => {
                self.set_type(8);
                self.store(src.as_uint64_2(), 8);
            }
            9 => {
                self.set_type(9);
                self.store(src.as_sint64_2().cast_unsigned(), 8);
            }
            10 => {
                self.set_type(10);
                self.store(u64::from(src.as_float32_2().to_bits()), 4);
            }
            11 => {
                self.set_type(11);
                self.store(src.as_float64_2().to_bits(), 8);
            }
            12 => {
                self.set_type(12);
                self.store(u64::from(src.as_char_2().cast_unsigned()), 1);
            }
            13 => {
                self.set_type(13);
                self.store(u64::from(src.as_rz_unicode_char_2()), 2);
            }
            14 => {
                self.set_type(14);
                self.store(u64::from(src.as_rz_char_2().cast_unsigned()), 1);
            }
            15 => {
                self.set_type(15);
                self.store(src.as_void_ptr_2() as usize as u64, 8);
            }
            16 => {
                self.set_val_unknown(src.get_val_unknown_2().as_ref());
            }
            17 => {
                self.set_type(17);
                self.store(src.as_uint_ptr_2() as u64, 8);
            }
            0x8000 => self.set_array(t, src.ref_void() as *const u8, n),
            0x8001 => self.set_array(t, src.ref_bool() as *const u8, n),
            0x8002 => self.set_array(t, src.ref_uint8().cast_const(), n),
            0x8003 => self.set_array(t, src.ref_sint8() as *const u8, n),
            0x8004 => self.set_array(t, src.ref_uint16() as *const u8, n),
            0x8005 => self.set_array(t, src.ref_sint16() as *const u8, n),
            0x8006 => self.set_array(t, src.ref_uint32() as *const u8, n),
            0x8007 => self.set_array(t, src.ref_sint32() as *const u8, n),
            0x8008 => self.set_array(t, src.ref_uint64() as *const u8, n),
            0x8009 => self.set_array(t, src.ref_sint64() as *const u8, n),
            0x800a => self.set_array(t, src.ref_float32() as *const u8, n),
            0x800b => self.set_array(t, src.ref_float64() as *const u8, n),
            0x800c => self.set_array(t, src.ref_char() as *const u8, n),
            0x800d => self.set_array(t, src.ref_rz_unicode_char() as *const u8, n),
            0x800e => self.set_array(t, src.ref_rz_char() as *const u8, n),
            0x800f => self.set_array(t, src.ref_void_ptr() as *const u8, n),
            0x8011 => self.set_array(t, src.ref_uint_ptr() as *const u8, n),
            _ => self.destroy(),
        }
    }
}

impl Object for VariantCom {
    // Querying interface ID 1 or 0x60fd4d2b returns this variant.
    framework::interfaces! { VariantCom {
        dyn Object,
        dyn VariantInterface,
    } }
}

/// The methods for one scalar type: GetValX(X&) (type match or `ConvertTypes`), `GetValX()` (`X v =
/// 0` and the virtual GetValX(v)), `SetValX` (the type switch and a store of the type's width),
/// `AsX()` (pointer to the scalar bits), `AsX()` const (scalar bits read as X), `RefX()` const (the
/// raw scalar bits) and RefX(const X*, unsigned) (the array setter). `SetValX` returns nothing in
/// the original (the trait's u32 is 0).
macro_rules! rzv_scalar {
    // The pointer-taking methods use `$pt`: the C `char*` of the char variants is `c_char`, which
    // is `u8` on aarch64 Linux, while the scalar value type stays the signed byte `$t`.
    (@impl $t:ty, $pt:ty, $id:expr, $w:expr, $to:expr, $from:expr,
     $get:ident, $get2:ident, $set:ident,
     $as_:ident, $as2:ident, $rf:ident, $rf2:ident) => {
        #[doc = "`cRZVariant::GetVal`"]
        fn $get(&self, a0: &mut $t) -> u32 {
            if self.data.borrow().vtype == $id {
                *a0 = ($from)(self.scalar.get());
                return 1;
            }
            match self.convert_bits($id) {
                Some(b) => {
                    *a0 = ($from)(b);
                    1
                }
                None => 0,
            }
        }
        #[doc = "`cRZVariant::GetVal() const`"]
        fn $get2(&self) -> $t {
            let mut v: $t = ($from)(0);
            self.$get(&mut v);
            v
        }
        #[doc = "`cRZVariant::SetVal`"]
        fn $set(&self, a0: $t) -> u32 {
            self.set_type($id);
            self.store(($to)(a0), $w);
            0
        }
        #[doc = "`cRZVariant::As`: pointer to +0x8"]
        fn $as_(&self) -> *mut $pt {
            self.scalar.as_ptr().cast::<$pt>()
        }
        #[doc = "`cRZVariant::As` const: +0x8"]
        fn $as2(&self) -> $t {
            ($from)(self.scalar.get())
        }
        #[doc = "`cRZVariant::Ref` const: the raw +0x8"]
        fn $rf(&self) -> *mut $pt {
            self.raw_f8().cast::<$pt>()
        }
        #[doc = "`cRZVariant::Ref(const`*, unsigned)"]
        fn $rf2(&self, a0: *const $pt, a1: u32) {
            self.set_array(0x8000 | $id, a0.cast::<u8>(), a1)
        }
    };
    ($t:ty, $($rest:tt)*) => {
        rzv_scalar!(@impl $t, $t, $($rest)*);
    };
    ($t:ty => $pt:ty, $($rest:tt)*) => {
        rzv_scalar!(@impl $t, $pt, $($rest)*);
    };
}

impl VariantInterface for VariantCom {
    /// Returns the type tag stored in `vtype`.
    fn get_type(&self) -> u32 {
        u32::from(self.data.borrow().vtype)
    }
    /// Returns the element count stored in `count`.
    fn get_count(&self) -> u32 {
        self.data.borrow().count
    }
    /// Destroys the contents and returns true.
    fn erase(&self) -> bool {
        self.destroy();
        true
    }
    /// Copies the source by assignment and returns true.
    fn copy_from(&self, source: &dyn VariantInterface) -> bool {
        self.assign(source);
        true
    }
    /// Allocates a new 24-byte variant, copies this one into it by assignment, takes a reference to it, and returns it.
    fn create_copy(&self, out_copy: &mut Option<Rc<dyn VariantInterface>>) -> bool {
        let v = VariantCom::new().into_rc();
        v.assign(self);
        framework::refcount::add_ref(&*v); // Takes a reference to the created copy.
        *out_copy = Some(v);
        true
    }
    /// Always reports that any type can be read: returns true.
    fn can_get_val(&self, _a0: u32) -> bool {
        true
    }

    fn get_val_bool(&self, out_bool: &mut bool) -> u32 {
        if self.data.borrow().vtype == 1 {
            *out_bool = self.scalar.get().trunc::<u8>() != 0;
            return 1;
        }
        match self.convert_bits(1) {
            Some(b) => {
                *out_bool = b.trunc::<u8>() != 0;
                1
            }
            None => 0,
        }
    }
    fn get_val_bool_2(&self) -> bool {
        let mut v = false;
        self.get_val_bool(&mut v);
        v
    }
    fn set_val_bool(&self, val: bool) -> u32 {
        self.set_type(1);
        self.store(u64::from(val), 1);
        0
    }
    fn as_bool(&self) -> *mut bool {
        self.scalar.as_ptr().cast::<bool>()
    }
    fn as_bool_2(&self) -> bool {
        self.scalar.get().trunc::<u8>() != 0
    }
    /// Returns the raw value, the first 8-byte slot.
    fn ref_bool(&self) -> *mut bool {
        self.raw_f8().cast::<bool>()
    }
    fn ref_bool_2(&self, values: *const bool, count: u32) {
        self.set_array(0x8001, values.cast::<u8>(), count);
    }

    rzv_scalar!(
        u8,
        2,
        1,
        |v: u8| u64::from(v),
        |b: u64| b.trunc::<u8>(),
        get_val_uint8,
        get_val_uint8_2,
        set_val_uint8,
        as_uint8,
        as_uint8_2,
        ref_uint8,
        ref_uint8_2
    );
    rzv_scalar!(
        i8,
        3,
        1,
        |v: i8| u64::from(v.cast_unsigned()),
        |b: u64| b.trunc::<i8>(),
        get_val_sint8,
        get_val_sint8_2,
        set_val_sint8,
        as_sint8,
        as_sint8_2,
        ref_sint8,
        ref_sint8_2
    );
    rzv_scalar!(
        u16,
        4,
        2,
        |v: u16| u64::from(v),
        |b: u64| b.trunc::<u16>(),
        get_val_uint16,
        get_val_uint16_2,
        set_val_uint16,
        as_uint16,
        as_uint16_2,
        ref_uint16,
        ref_uint16_2
    );
    rzv_scalar!(
        i16,
        5,
        2,
        |v: i16| u64::from(v.cast_unsigned()),
        |b: u64| b.trunc::<i16>(),
        get_val_sint16,
        get_val_sint16_2,
        set_val_sint16,
        as_sint16,
        as_sint16_2,
        ref_sint16,
        ref_sint16_2
    );
    rzv_scalar!(
        u32,
        6,
        4,
        |v: u32| u64::from(v),
        |b: u64| b.trunc::<u32>(),
        get_val_uint32,
        get_val_uint32_2,
        set_val_uint32,
        as_uint32,
        as_uint32_2,
        ref_uint32,
        ref_uint32_2
    );
    rzv_scalar!(
        i32,
        7,
        4,
        |v: i32| u64::from(v.cast_unsigned()),
        |b: u64| b.trunc::<i32>(),
        get_val_sint32,
        get_val_sint32_2,
        set_val_sint32,
        as_sint32,
        as_sint32_2,
        ref_sint32,
        ref_sint32_2
    );
    rzv_scalar!(
        u64,
        8,
        8,
        |v: u64| v,
        |b: u64| b,
        get_val_uint64,
        get_val_uint64_2,
        set_val_uint64,
        as_uint64,
        as_uint64_2,
        ref_uint64,
        ref_uint64_2
    );
    rzv_scalar!(
        i64,
        9,
        8,
        |v: i64| v.cast_unsigned(),
        |b: u64| b.cast_signed(),
        get_val_sint64,
        get_val_sint64_2,
        set_val_sint64,
        as_sint64,
        as_sint64_2,
        ref_sint64,
        ref_sint64_2
    );
    rzv_scalar!(
        usize,
        17,
        8,
        |v: usize| v as u64,
        |b: u64| b.wrap::<usize>(),
        get_val_uint_ptr,
        get_val_uint_ptr_2,
        set_val_uint_ptr,
        as_uint_ptr,
        as_uint_ptr_2,
        ref_uint_ptr,
        ref_uint_ptr_2
    );
    rzv_scalar!(
        i8 => c_char,
        12,
        1,
        |v: i8| u64::from(v.cast_unsigned()),
        |b: u64| b.trunc::<i8>(),
        get_val_char,
        get_val_char_2,
        set_val_char,
        as_char,
        as_char_2,
        ref_char,
        ref_char_2
    );
    rzv_scalar!(
        u16,
        13,
        2,
        |v: u16| u64::from(v),
        |b: u64| b.trunc::<u16>(),
        get_val_rz_unicode_char,
        get_val_rz_unicode_char_2,
        set_val_rz_unicode_char,
        as_rz_unicode_char,
        as_rz_unicode_char_2,
        ref_rz_unicode_char,
        ref_rz_unicode_char_2
    );
    rzv_scalar!(
        i8 => c_char,
        14,
        1,
        |v: i8| u64::from(v.cast_unsigned()),
        |b: u64| b.trunc::<i8>(),
        get_val_rz_char,
        get_val_rz_char_2,
        set_val_rz_char,
        as_rz_char,
        as_rz_char_2,
        ref_rz_char,
        ref_rz_char_2
    );

    fn get_val_float32(&self, out_float: &mut f32) -> u32 {
        // Unlike the original game's 64-bit Mac build, which read the array pointer as the value of a
        // one-element Float32 array (0x800a), this reads element 0, as the 32-bit build did.
        // The original's 64-bit crash is fixed (B0433).
        if self.data.borrow().vtype == 0x800a && self.data.borrow().count == 1 {
            *out_float = f32::from_bits((self.data.borrow().arr[0] & 0xffff_ffff).trunc::<u32>());
            return 1;
        }
        let b = if self.data.borrow().vtype == 10 { Some(self.scalar.get()) } else { self.convert_bits(10) };
        match b {
            Some(b) => {
                *out_float = f32::from_bits(b.trunc::<u32>());
                1
            }
            None => 0,
        }
    }
    fn get_val_float32_2(&self) -> f32 {
        let mut v = 0.0;
        self.get_val_float32(&mut v);
        v
    }
    fn set_val_float32(&self, val: f32) {
        self.set_type(10);
        self.store(u64::from(val.to_bits()), 4);
    }
    fn get_val_float64(&self, out_float: &mut f64) -> u32 {
        let b = if self.data.borrow().vtype == 11 { Some(self.scalar.get()) } else { self.convert_bits(11) };
        match b {
            Some(b) => {
                *out_float = f64::from_bits(b);
                1
            }
            None => 0,
        }
    }
    fn get_val_float64_2(&self) -> f64 {
        let mut v = 0.0;
        self.get_val_float64(&mut v);
        v
    }
    fn set_val_float64(&self, val: f64) {
        self.set_type(11);
        self.store(val.to_bits(), 8);
    }
    fn as_float32(&self) -> *mut f32 {
        self.scalar.as_ptr().cast::<f32>()
    }
    fn as_float32_2(&self) -> f32 {
        f32::from_bits(self.scalar.get().trunc::<u32>())
    }
    fn as_float64(&self) -> *mut f64 {
        self.scalar.as_ptr().cast::<f64>()
    }
    fn as_float64_2(&self) -> f64 {
        f64::from_bits(self.scalar.get())
    }
    /// Returns the raw slot at offset 0x8 of the variant.
    fn ref_float32(&self) -> *mut f32 {
        self.raw_f8().cast::<f32>()
    }
    fn ref_float32_2(&self, values: *const f32, count: u32) {
        self.set_array(0x800a, values.cast::<u8>(), count);
    }
    /// Returns the raw slot at offset 0x8 of the variant.
    fn ref_float64(&self) -> *mut f64 {
        self.raw_f8().cast::<f64>()
    }
    fn ref_float64_2(&self, values: *const f64, count: u32) {
        self.set_array(0x800b, values.cast::<u8>(), count);
    }
    fn array_buffer_bytes(&self) -> Option<usize> {
        Some(self.data.borrow().arr.len() * size_of::<u64>())
    }

    fn get_val_void_ptr(&self, out_ptr: &mut *mut c_void) -> bool {
        let b = if self.data.borrow().vtype == 15 { Some(self.scalar.get()) } else { self.convert_bits(15) };
        match b {
            Some(b) => {
                *out_ptr = b.wrap::<usize>() as *mut c_void;
                true
            }
            None => false,
        }
    }
    fn get_val_void_ptr_2(&self) -> *mut c_void {
        let mut v = std::ptr::null_mut();
        self.get_val_void_ptr(&mut v);
        v
    }
    fn set_val_void_ptr(&self, data_ptr: *mut c_void) -> u32 {
        self.set_type(15);
        self.store(data_ptr as usize as u64, 8);
        0
    }
    fn as_void_ptr(&self) -> *mut c_void {
        self.scalar.as_ptr().cast::<c_void>()
    }
    fn as_void_ptr_2(&self) -> *mut c_void {
        self.scalar.get().wrap::<usize>() as *mut c_void
    }
    /// Returns the raw slot at offset 0x8 of the variant.
    fn ref_void_ptr(&self) -> *mut c_void {
        self.raw_f8()
    }
    fn ref_void_ptr_2(&self, out_ptr: *mut *const c_void, count: u32) {
        self.set_array(0x800f, out_ptr.cast::<u8>(), count);
    }

    /// Produces a new string holding the value, taking a reference to it. On failure the string is released, left as None, and false is returned.
    fn create_val_string(&self, out_string: &mut Option<EngineString>) -> bool {
        let mut s = EngineString::new();
        if self.get_val_string_flag(&mut s) {
            *out_string = Some(s);
            true
        } else {
            *out_string = None;
            false
        }
    }
    /// Reads the value into the given string; the success flag from the underlying read is discarded.
    fn get_val_string(&self, out_string: &mut EngineString) {
        self.get_val_string_flag(out_string);
    }
    /// Reads the value into the string and returns whether the read succeeded; the trait wrapper drops this flag.
    fn get_val_string_flag(&self, out_string: &mut EngineString) -> bool {
        VariantCom::get_val_string_flag(self, out_string)
    }
    /// Sets the value from the string's character data and length.
    fn set_val_string(&self, string: &EngineString) {
        let s = string.as_str();
        self.ref_rz_char_2(s.as_ptr().cast::<c_char>(), s.len().trunc::<u32>());
    }
    /// Only applies to the void-array type (0x8000); the requested size is clamped to the stored count before copying.
    fn get_val_void(&self, out_buf: *mut c_void, out_size: &mut u32) -> bool {
        if self.data.borrow().vtype != 0x8000 {
            return false;
        }
        if *out_size > self.data.borrow().count {
            *out_size = self.data.borrow().count;
        }
        let bytes: Vec<u8> = self.data.borrow().arr.iter().flat_map(|w| w.to_ne_bytes()).collect();
        // SAFETY: the caller passes a writable buffer of at least `*out_size` bytes (clamped to the count above); the
        // temporary byte copy is a distinct allocation, so the ranges do not overlap.
        let out = unsafe { std::slice::from_raw_parts_mut(out_buf.cast::<u8>(), *out_size as usize) };
        out.copy_from_slice(&bytes[..out.len()]);
        true
    }
    /// Array setter for the void-array type (0x8000).
    fn set_val_void(&self, value: *const c_void, count: u32) {
        self.set_array(0x8000, value.cast::<u8>(), count);
    }
    /// Returns the raw slot at offset 0x8 of the variant.
    fn ref_void(&self) -> *mut c_void {
        self.raw_f8()
    }
    fn ref_void_2(&self, out_buf: *mut c_void, count: u32) {
        self.set_array(0x8000, out_buf.cast::<u8>(), count);
    }

    /// Only succeeds when the variant holds an object (type 16): queries that object for the given interface id, returning false otherwise.
    fn get_val_unknown(&self, _a0: u32, out_unknown: &mut Option<Rc<dyn Object>>) -> bool {
        if self.data.borrow().vtype != 16 {
            return false;
        }
        let Some(u) = self.unk.borrow().clone() else { return false };
        *out_unknown = Some(u);
        true
    }
    /// Returns the stored object when the variant's type is 16, otherwise None.
    fn get_val_unknown_2(&self) -> Option<Rc<dyn Object>> {
        if self.data.borrow().vtype != 16 {
            return None;
        }
        self.unk.borrow().clone()
    }
    /// Sets the type to 16 and stores the new object, taking a reference to it and releasing the old one unless they are the same.
    fn set_val_unknown(&self, object: Option<&Rc<dyn Object>>) -> u32 {
        self.set_type(16);
        let same = match (self.unk.borrow().as_ref(), object) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            if let Some(n) = object {
                framework::refcount::add_ref(&**n); // Takes a reference on the new object.
            }
            if let Some(o) = self.unk.borrow().as_ref() {
                framework::refcount::release(&**o); // Releases the previous object.
            }
            *self.unk.borrow_mut() = object.cloned();
        }
        0
    }
    /// Returns the raw slot at offset 0x8 of the variant.
    fn ref_igz_unknown(&self) -> *mut c_void {
        self.raw_f8()
    }
    /// Same as `get_val_unknown`.
    fn ref_igz_unknown_2(&self, iid: u32, out_unknown: &mut Option<Rc<dyn Object>>) -> bool {
        self.get_val_unknown(iid, out_unknown)
    }
    /// Same as `set_val_unknown`.
    fn ref_igz_unknown_3(&self, unknown_obj: Option<&Rc<dyn Object>>) -> u32 {
        self.set_val_unknown(unknown_obj)
    }
}

#[cfg(test)]
mod tests_holder;

#[cfg(test)]
mod tests_plain_state;

#[cfg(test)]
mod tests_cut_holder;

#[cfg(test)]
mod tests_unknown_list;

#[cfg(test)]
mod tests_float32_single_rep;

#[cfg(test)]
mod variant_lower_bound_tests;
