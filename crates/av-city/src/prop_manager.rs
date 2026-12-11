//! Filter that keeps props by usage: usage 0 keeps every prop. Otherwise it keeps props with the given usage, and usage 3 (building props) also requires the prop to belong to the given building.
//! The COM boilerplate (the interface lookup, `Write`, `Read`, `GetCLSID`) comes from the shared occupant-filter macro, which delegates to the base `OccupantFilter`.

use av_api::prelude::RoleLookup;
use av_iface::msg::{self, MessageId, Subscriptions};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::occupant_filter::OccupantFilter;
use av_iface::*;

/// Occupant type id for props.
pub const OCCUPANT_TYPE_PROP: u32 = 0xa823_821e;
/// Interface id of the prop occupant interface, checked when querying a prop.
pub const IID_PROP_OCCUPANT_CLASS: u32 = 0xe979_3a65;
/// Property id of a building's prop list, a list of occupants requested with interface id 1.
pub const PROPERTY_BUILDING_PROPS: u32 = 0xa832_2b7f;
/// Usage value marking props that belong to a building.
pub const PROP_USAGE_BUILDING: u8 = 3;

/// PropOccupantFilter (sizeof 0x20).
pub struct PropOccupantFilter {
    pub base: OccupantFilter,
    /// The prop usage kept; 0 keeps every prop.
    pub usage: Cell<u32>,
    /// The building whose props are kept when the usage is 3; None keeps them all.
    pub building: RefCell<Option<Rc<dyn OccupantInterface>>>,
}

impl PropOccupantFilter {
    /// Creates a filter with the given usage, restricted to `building` when one is given.
    pub fn new(usage: u32, building: Option<Rc<dyn OccupantInterface>>) -> Rc<Self> {
        Rc::new(Self { base: OccupantFilter::new(), usage: Cell::new(usage), building: RefCell::new(building) })
    }
}

// Dropping the filter releases only its own state; the building is not released by it.

::av_lib::occupant_filter_com!(PropOccupantFilter, base);

/// Reads the building's prop list from its property holder. Returns `None` when the property is missing.
fn building_props(holder: &dyn PropertyHolderInterface) -> Option<Vec<Rc<dyn OccupantInterface>>> {
    building_prop_list(holder).map(|l| l.borrow().clone())
}

impl OccupantFilterInterface for PropOccupantFilter {
    /// Only props are considered. Usage 0 keeps all of them. Otherwise the prop must be a prop occupant whose usage equals the filter's usage. For usage 3 with a building, the prop must also appear in that building's prop list, compared by pointer.
    /// The occupant is not checked for null.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occupant.expect("null cISC4Occupant* (the original crashes)");
        if occ.get_type() != OCCUPANT_TYPE_PROP {
            return false;
        }
        let usage = self.usage.get();
        if usage == 0 {
            return true;
        }
        let Some(prop) = occ.as_prop_occupant() else {
            return false;
        };
        let u = prop.get_prop_usage().trunc::<u8>();
        if usage != u32::from(u) {
            return false;
        }
        if u != PROP_USAGE_BUILDING {
            return true;
        }
        let Some(building) = self.building.borrow().clone() else {
            return true;
        };
        let Some(holder) = building.as_property_holder() else {
            return false;
        };
        let Some(props) = building_props(&*holder) else {
            return false;
        };
        props.iter().any(|p| std::ptr::addr_eq(Rc::as_ptr(p), Rc::as_ptr(occ)))
    }
    /// Accepts every occupant type.
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        true
    }
    /// Accepts every property holder.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

/// Nothing to initialise: the shared constants are `const`s in their crates, and the manager's static maps start empty.
pub fn prop_manager_static_init() {}

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::libcxx::UnorderedMap;
use framework::message2::{
    Message2, MessageRef, MessageServer2Interface, MessageTarget2Interface, StandardMessage, TargetRef,
};

/// Class id of the prop manager component.
pub const CLSID_PROP_MANAGER: u32 = 0xa990_bd10;
/// Second message-target interface id; querying it returns the manager's second interface.
pub const IID_PROP_MANAGER_MESSAGE_TARGET: u32 = 0x4522_94aa;
/// Exemplar type of props: exemplar property 0x10 equals 30. Used when adding static prop exemplar data.
pub const EXEMPLAR_TYPE_PROP: u32 = 30;
/// cISCResExemplar IID passed to spRM->GetResource (`-1524539147`).
pub const IID_ISC_RES_EXEMPLAR_PM: u32 = 0xa521_60f5;
/// The exemplar resource type `LoadAllStandardPropExemplarData` lists (`1697917002`).
pub const TYPE_EXEMPLAR: u32 = 0x6534_284a;
/// Property ids read when loading prop properties.
pub const PROPERTY_OCCUPANT_SIZE: u32 = 0x2781_2810;
pub const PROPERTY_PROP_FAMILY: u32 = 0x2781_2870;
pub const PROPERTY_PROP_CLASS: u32 = 0xa977_a86b;
pub const PROPERTY_EXEMPLAR_NAME: u32 = 0x20;
pub const PROPERTY_EXEMPLAR_TYPE: u32 = 0x10;
/// Default occupant class of a prop (0x2977aa47), and the two special ones `CreateProp` knows.
pub const PROP_CLASS_DEFAULT: u32 = 0x2977_aa47;
pub const PROP_CLASS_TERRAIN_DECAL: u32 = 0x2977_aa48;
pub const PROP_CLASS_VISUAL_EFFECT: u32 = 0x2977_aa49;
/// Message the manager listens for during init.
pub const MSG_A6B79602: u32 = <msg::ViewChanged as MessageId>::ID;
pub const MSG_VIEW_FILTER_CHANGED: u32 = <msg::ViewFilterChanged as MessageId>::ID;
pub const MSG_26D31EC1: u32 = <msg::CityPostInit as MessageId>::ID;
/// The "`TextDecal`" cheat command id (spCommandServer slot 0x30) and its message.
pub const MSG_TEXT_DECAL: u32 = <msg::TextDecal as MessageId>::ID;
/// `PostPropExemplarDataUpdatedMessage`'s message type (`-1989157776`).
pub const MSG_PROP_EXEMPLAR_DATA_UPDATED: u32 = <msg::PropExemplarDataUpdated as MessageId>::ID;
/// Occupant type of buildings, used as the filter in the city-cell occupant lookup.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
/// Class ids read when deserialising: the occupant and lot managers.
pub const CLSID_OCCUPANT_MANAGER_READ: u32 = 0xc6bb_8334;
pub const CLSID_LOT_MANAGER_READ: u32 = 0x6819_05bd;
/// Occupant flags: 1 in the occupant manager, 2 placed in the 3D view.
const OCC_FLAG_IN_CITY: u32 = 1;
const OCC_FLAG_PLACED: u32 = 2;

pub type PropProfile = PropOccupant_PropProfile;

/// Static members are shared, with one copy for the whole process.
#[derive(Default)]
pub struct PropManagerStatics {
    /// mbStaticInitialized
    pub static_initialized: bool,
    /// mPropExemplarKeyMap: prop type (the key's instance) -> exemplar key.
    pub exemplar_keys: UnorderedMap<u32, PersistResourceKey>,
    /// mPropProfileMap
    pub profiles: UnorderedMap<u32, PropProfile>,
    /// mPropFamilyMap: family id -> prop types, in insertion order.
    pub families: UnorderedMap<u32, Vec<u32>>,
    /// Map from prop id to name. Only the name lookup reads it, and nothing in this module fills it.
    pub names: UnorderedMap<u32, EngineString>,
}

/// Access to PropManager's statics.
pub fn with_statics<R>(f: impl FnOnce(&mut PropManagerStatics) -> R) -> R {
    THREAD_STATE.with(|tls| f(&mut tls.statics.borrow_mut()))
}

/// Reads a u32 property value from the holder.
fn property_value_u32(holder: &dyn PropertyHolderInterface, id: u32, out: &mut u32) -> bool {
    match holder.get_property(id) {
        Some(p) => p.get_property_value().get_val_uint32(out) & 0xff != 0,
        None => false,
    }
}

/// `cSCPropertyHelp::GetPropertyValue(holder`, id, unsigned char&).
fn property_value_u8(holder: &dyn PropertyHolderInterface, id: u32) -> Option<u8> {
    let p = holder.get_property(id)?;
    let mut v = 0u8;
    (p.get_property_value().get_val_uint8(&mut v) & 0xff != 0).then_some(v)
}

/// The interface lookup (0xe9793a65) of an occupant: its PropOccupantInterface.
fn as_prop_occupant(occ: &dyn OccupantInterface) -> Option<Rc<dyn PropOccupantInterface>> {
    occ.as_prop_occupant()
}

/// The building's prop list, which the holder keeps. Shared, because the original edits the
/// list inside the property in place.
///
/// Unlike the original game, the list holds reference-counted pointers instead of raw
/// pointers without a reference.
pub type BuildingPropList = Rc<RefCell<Vec<Rc<dyn OccupantInterface>>>>;

/// Holder object for a building's prop list. It stores the list and starts with a count of 1.
pub struct BuildingPropObject {
    pub list: BuildingPropList,
}

framework::concrete_slot!(BuildingPropObject);

impl BuildingPropObject {
    pub fn new(list: BuildingPropList) -> Rc<Self> {
        let rc = { Rc::new(Self { list }) };
        BuildingPropObject::publish_concrete(&rc);
        rc
    }
}

/// Exists only in Avenue: the interface lookup that hands out the concrete object
/// (`Rc<BuildingPropObject>`), in place of a cast of the property's object to the list type.
/// It does not exist in the original binary.
pub const IID_PORT_BUILDING_PROP_OBJECT: u32 = 0xffff_0b01;

impl framework::object::InterfaceId for BuildingPropObject {
    const IID: u32 = IID_PORT_BUILDING_PROP_OBJECT;
}
framework::role_slot!(BuildingPropObject);

impl Object for BuildingPropObject {
    // Only the generic interface id 1 is answered, followed by the concrete face.
    // Reference counting needs no custom release action; `Rc` handles it.
    framework::interfaces! { BuildingPropObject {
        dyn Object,
        struct BuildingPropObject,
    } }
}

/// GetProperty(0xa8322b7f, 1, &obj) (slot 0x40): the building's prop vector (the Release of the
/// object at the end of the callers is the Rc's drop). The object is the Object (IID 1) the
/// original casts to its UnknownAutoObject, here the port-only concrete face.
fn building_prop_list(holder: &dyn PropertyHolderInterface) -> Option<BuildingPropList> {
    let obj = holder.get_property_ref(PROPERTY_BUILDING_PROPS, 1)?;
    BuildingPropObject::concrete(&obj).map(|o| o.list.clone())
}

/// Creates a building prop-list object holding `list`, returned as the generic handle that property storage keeps.
fn new_building_prop_object(list: BuildingPropList) -> Rc<dyn Object> {
    BuildingPropObject::new(list)
}

/// COM()->CreateInstance(class, 0xe9793a65, &prop) (slot 0x18): the framework's COM
/// `GetClassObject` plus the object's PropOccupantInterface face (the extra reference
/// is the Rc's drop). None without a framework or when `CreateInstance` fails.
fn gzcom_create_prop(class_id: u32) -> Option<Rc<dyn PropOccupantInterface>> {
    let fw = ctx().try_fw()?;
    let o = fw.com_ref().get_class_object_rc(class_id, IID_PROP_OCCUPANT_CLASS)?;
    framework::object::role::<dyn PropOccupantInterface, _>(&o)
}

/// Creates a prop occupant of the given class. It tries the component factory first. If that fails, it falls back by class id to a terrain-decal, visual-effect, or plain prop occupant.
pub fn new_prop_occupant(class_id: u32) -> Rc<dyn PropOccupantInterface> {
    if let Some(p) = gzcom_create_prop(class_id) {
        return p;
    }
    match class_id {
        // Terrain-decal class: creates a terrain decal prop object.
        PROP_CLASS_TERRAIN_DECAL => ::av_lib::prop_occupant::TerrainDecalObject::new(),
        // Visual-effect class: creates a visual-effect prop object.
        PROP_CLASS_VISUAL_EFFECT => ::av_lib::prop_occupant::VisualEffectObject::new(),
        // Any other class: creates a plain prop occupant.
        _ => ::av_lib::prop_occupant::PropOccupantObject::new(),
    }
}

/// Default bounding box for props with no size: the unit cube from (0,0,0) to (1,1,1).
pub const DEFAULT_PROP_BBOX_MIN: [f32; 3] = [0.0, 0.0, 0.0];
pub const DEFAULT_PROP_BBOX_MAX: [f32; 3] = [1.0, 1.0, 1.0];

/// Sets a prop's bounding box from the origin to its size property when present, otherwise to the default box. Used by both loading and generic creation.
fn set_prop_bbox_from_size(prop: &dyn PropOccupantInterface) {
    let occ = prop.as_occupant().expect("AsOccupant null (the original crashes)");
    let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
    match holder.get_property(PROPERTY_OCCUPANT_SIZE) {
        None => prop.set_bounding_box(&DEFAULT_PROP_BBOX_MIN, &DEFAULT_PROP_BBOX_MAX),
        Some(p) => {
            let v = p.get_property_value();
            // A short array reads as 0 for the missing floats.
            let floats = v.float32_values();
            let max: [f32; 3] = std::array::from_fn(|k| floats.get(k).copied().unwrap_or_default());
            prop.set_bounding_box(&[0.0; 3], &max);
        }
    }
}

/// Parameters of the `TextDecal` command: 0 is the text; 1 and 2 are the x and z floats. With at least 4 parameters, 3 is the height. With at least 8, 4 to 6 are the colour and 7 is the alpha. Missing values default to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextDecalParams {
    pub x: f32,
    pub z: f32,
    pub height: f32,
    pub color: [f32; 3],
    pub alpha: f32,
}

/// Returns `None` when fewer than 3 parameters are given, and creates nothing.
pub fn text_decal_params(
    params: &dyn CommandParameterSetInterface,
    text: &mut EngineString,
) -> Option<TextDecalParams> {
    let n = params.get_parameter_count().cast_signed();
    if n < 3 {
        return None;
    }
    let p = |i: u32| params.index(i).expect("operator[] null (the original crashes)");
    p(0).get_val_string(text);
    let x = p(1).get_val_float32_2();
    let z = p(2).get_val_float32_2();
    let (height, color, alpha);
    if n >= 4 {
        let h = p(3).get_val_float32_2();
        if n >= 8 {
            height = h;
            let r = p(4).get_val_float32_2();
            let g = p(5).get_val_float32_2();
            let b = p(6).get_val_float32_2();
            color = [r, g, b];
            alpha = p(7).get_val_float32_2();
        } else {
            height = h;
            color = [1.0, 1.0, 1.0];
            alpha = 1.0;
        }
    } else {
        height = 1.0;
        color = [1.0, 1.0, 1.0];
        alpha = 1.0;
    }
    Some(TextDecalParams { x, z, height, color, alpha })
}

/// Creates a new text-decal occupant as a shared handle with its interface.
fn new_text_decal_occupant() -> Rc<dyn TextDecalOccupantInterface> {
    ::av_lib::text_decal_occupant::TextDecalOccupantObject::new()
}

/// PropManager (sizeof 0x48).
pub struct PropManager {
    pub initialized: Cell<bool>,
    pub ref_count: framework::refcount::RefCount,
    /// The occupant manager, held with an added reference.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// The resource manager, held with an added reference.
    pub rm: RefCell<Option<Rc<dyn ::av_res::exemplar_cache::PersistResourceManagerSlots>>>,
    /// The prop filter of the queries; its usage changes per query.
    pub filter: RefCell<Option<Rc<PropOccupantFilter>>>,
    /// The lot manager, held with an added reference.
    pub lot_manager: RefCell<Option<Rc<dyn LotManager>>>,
    /// The current view filter information's object, held with an added reference.
    pub view_filter: RefCell<Option<Rc<ViewFilterInformation>>>,
    /// Self handle: Init/Shutdown are interface methods called through `&dyn` that hand the manager to the
    /// message server (`me_target`), so no `Rc` reaches them (docs/ARCHITECTURE.md "COM in the port").
    me: Weak<Self>,
}

impl PropManager {
    /// The message types the prop manager listens to, in subscription order.
    const SUBSCRIPTIONS: Subscriptions =
        msg::subscriptions![msg::ViewChanged, msg::ViewFilterChanged, msg::CityPostInit, msg::TextDecal];

    /// Creates a prop manager with all fields zeroed or empty.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            initialized: Cell::new(false),
            ref_count: framework::refcount::RefCount::new(0),
            occupant_manager: RefCell::new(None),
            rm: RefCell::new(None),
            filter: RefCell::new(None),
            lot_manager: RefCell::new(None),
            view_filter: RefCell::new(None),
            me: me.clone(),
        })
    }

    fn me_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|m| m as TargetRef)
    }

    fn om(&self) -> Option<Rc<dyn OccupantManagerInterface>> {
        self.occupant_manager.borrow().clone()
    }

    /// `f30->f14 = usage`, then the filter as an OccupantFilterInterface.
    fn filter_with_usage(&self, usage: u32) -> Option<Rc<dyn OccupantFilterInterface>> {
        let f = self.filter.borrow().clone()?;
        f.usage.set(usage);
        Some(f as Rc<dyn OccupantFilterInterface>)
    }

    // Destruction needs no work beyond dropping the `Rc`.

    /// Shuts down the prop manager's static state.
    pub fn static_shutdown(_ctx: *mut std::ffi::c_void) -> bool {
        if !with_statics(|s| s.static_initialized) {
            return true;
        }
        with_statics(|s| s.static_initialized = false);
        if let Some(app) = ctx().try_sc4() {
            app.unregister_shutdown_callback_function(Some(Self::static_shutdown), std::ptr::null_mut());
        }
        with_statics(|s| s.exemplar_keys.clear());
        true
    }

    /// Initialises the prop manager's static state and returns whether it succeeded.
    pub fn static_init(&self) -> bool {
        if with_statics(|s| s.static_initialized) {
            return true;
        }
        with_statics(|s| s.static_initialized = true);
        if let Some(app) = ctx().try_sc4() {
            app.register_shutdown_callback_function(Some(Self::static_shutdown), std::ptr::null_mut());
        }
        self.load_all_standard_prop_exemplar_data();
        true
    }

    /// Loads all standard prop exemplars. It enumerates the available resources of the prop exemplar type and adds each one, then sends the updated message, even when the resource manager is unavailable.
    pub fn load_all_standard_prop_exemplar_data(&self) {
        if let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots()
            && let Some(keys) = rm.get_available_resource_list_for_type(TYPE_EXEMPLAR)
        {
            for k in &keys {
                Self::add_prop_exemplar_data_static(k, self);
            }
        }
        self.post_prop_exemplar_data_updated_message();
    }

    /// Loads the exemplar; type 30 (property 0x10) goes to `AddPropExemplarData`.
    pub fn add_prop_exemplar_data_static(key: &PersistResourceKey, this: &PropManager) {
        let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else { return };
        let Some(ex) = rm.get_resource(key, IID_ISC_RES_EXEMPLAR_PM).and_then(|b| b.role::<dyn ResExemplarInterface>())
        else {
            return;
        };
        let mut t = 0u32;
        let ok = ex.as_isc_property_holder().is_some_and(|h| property_value_u32(&*h, PROPERTY_EXEMPLAR_TYPE, &mut t));
        if ok && t == EXEMPLAR_TYPE_PROP {
            this.add_prop_exemplar_data(key, Some(&ex));
        }
    }

    /// Without an exemplar, loads it from the resource manager (returns 0 when that fails). Records the key under its instance and loads the profile with `already_known = true`. Always returns 0.
    pub fn add_prop_exemplar_data(&self, key: &PersistResourceKey, ex: Option<&Rc<dyn ResExemplarInterface>>) -> bool {
        let ex = if let Some(e) = ex {
            e.clone()
        } else {
            let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original crashes)");
            match rm.get_resource(key, IID_ISC_RES_EXEMPLAR_PM).and_then(|b| b.role::<dyn ResExemplarInterface>()) {
                Some(e) => e,
                None => return false,
            }
        };
        let holder = ex.as_isc_property_holder();
        let prop_type = key.instance_id;
        with_statics(|s| {
            *s.exemplar_keys.get_or_insert_with(prop_type, || PersistResourceKey {
                type_id: 0,
                group_id: 0,
                instance_id: 0,
            }) = *key;
        });
        if let Some(h) = holder {
            Self::load_prop_properties_holder(&*h, prop_type, true);
        }
        false
    }

    /// Sets the profile: occupant size from property 0x27812810 (the float array's raw words; zero when the property is absent), class 0xa977a86b (default 0x2977aa47), 0x49a1e05a, 0xe9a316eb (u8), and 0x8aa864d5.
    /// The exemplar name (property 0x20) is read and discarded.
    /// Unless `already_known`, the old profile and the type's entries in every family are removed first.
    /// Then the type is added to each family listed under property 0x27812870, creating a family if it is absent.
    /// Only the first 3 occupant-size values are kept; extra values are ignored and missing ones stay zero.
    pub fn load_prop_properties_holder(holder: &dyn PropertyHolderInterface, prop_type: u32, already_known: bool) {
        let mut profile = PropProfile::default();
        if let Some(p) = holder.get_property(PROPERTY_OCCUPANT_SIZE) {
            let v = p.get_property_value();
            // The floats are kept as their raw bit patterns; only the first 3 are used.
            for (slot, f) in profile.values.iter_mut().zip(v.float32_values().into_iter().take(3)) {
                *slot = f.to_bits();
            }
        }
        profile.class_id = PROP_CLASS_DEFAULT;
        property_value_u32(holder, PROPERTY_PROP_CLASS, &mut profile.class_id);
        profile.prop_1235345498 = 0;
        property_value_u32(holder, 0x49a1_e05a, &mut profile.prop_1235345498);
        profile.prop_m375187733 = property_value_u8(holder, 0xe9a3_16eb).unwrap_or(0);
        profile.prop_m1968675627 = 0;
        property_value_u32(holder, 0x8aa8_64d5, &mut profile.prop_m1968675627);
        let mut name = EngineString::default();
        if let Some(p) = holder.get_property(PROPERTY_EXEMPLAR_NAME) {
            p.get_property_value().get_val_string(&mut name);
        }
        drop(name);
        with_statics(|s| {
            if !already_known {
                s.profiles.remove(&prop_type);
                for (_, types) in s.families.iter_mut() {
                    if let Some(i) = types.iter().position(|&t| t == prop_type) {
                        types.remove(i);
                    }
                }
            }
            *s.profiles.get_or_insert_with(prop_type, PropProfile::default) = profile;
        });
        if let Some(p) = holder.get_property(PROPERTY_PROP_FAMILY) {
            let v = p.get_property_value();
            for family in v.uint32_values() {
                with_statics(|s| {
                    let types = s.families.get_or_insert_with(family, Vec::new);
                    if !types.contains(&prop_type) {
                        types.push(prop_type);
                    }
                });
            }
        }
    }

    /// Sends the prop exemplar data updated message, with this manager as both void payloads and the size of the exemplar key map as data3, sent through the message server with 0.
    pub fn post_prop_exemplar_data_updated_message(&self) {
        let Some(ms2) = ms2() else { return };
        let m = StandardMessage::new();
        m.set_type(MSG_PROP_EXEMPLAR_DATA_UPDATED);
        let this = std::ptr::from_ref::<Self>(self) as u64;
        m.set_data(1, this);
        m.set_data(2, this);
        m.set_data(3, with_statics(|s| s.exemplar_keys.len()) as u64);
        ms2.message_send(&(m as MessageRef));
    }

    /// The type's exemplar (type 0 means the prop's own type) is assigned to the prop's exemplar user. The bounding box comes from the occupant size, or a default box. Always true.
    /// The holder is asked for the exemplar-property-holder interface first. If the type has a key in the exemplar key map, the resource is fetched by that key and set as the default exemplar. Without a key, an exemplar holder or the resource, nothing else happens.
    pub fn load_prop_properties(&self, prop: &dyn PropOccupantInterface, prop_type: u32) -> bool {
        let occ = prop.as_occupant().expect("AsOccupant null (the original crashes)");
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        let ex_holder = holder.as_exemplar_property_holder();
        let prop_type = if prop_type == 0 { prop.get_prop_type() } else { prop_type };
        let key = with_statics(|s| s.exemplar_keys.get(&prop_type).copied());
        if let (Some(key), Some(exh)) = (key, ex_holder.as_ref()) {
            let rm = self.rm.borrow().clone().expect("+0x28 null (the original crashes)");
            let ex = rm.get_resource(&key, IID_ISC_RES_EXEMPLAR_PM).and_then(|b| b.role::<dyn ResExemplarInterface>());
            if let Some(ex) = ex {
                exh.set_default_exemplar(Some(&ex));
                set_prop_bbox_from_size(prop);
            }
        }
        true
    }

    /// Keeps a reference to the new filter object and releases the previous one.
    pub fn do_post_view_filter_change(&self, new: &Option<Rc<ViewFilterInformation>>) {
        let same = match (&*self.view_filter.borrow(), new) {
            (None, None) => true,
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            _ => false,
        };
        if same {
            return;
        }
        *self.view_filter.borrow_mut() = new.clone();
    }

    /// Handles the `TextDecal` command. With 3 or more parameters, creates a text decal occupant, adds it to the city via `AddCityProp`, and keeps an extra reference so it is never released.
    /// Then sets its position to (x, terrain altitude at x and z, z), and sets its text, text colour, alpha and text height.
    /// Position is set through the occupant interface, which reaches the same override.
    pub fn text_decal(&self, params: &dyn CommandParameterSetInterface) {
        let mut text = EngineString::default();
        let Some(p) = text_decal_params(params, &mut text) else { return };
        let decal = new_text_decal_occupant();
        let occ = decal.as_occupant();
        PropManagerInterface::add_city_prop_occupant(self, occ.as_ref());
        let terrain = ctx().terrain();
        let alt = terrain.get_altitude(p.x, p.z);
        decal.as_occupant().expect("AsOccupant null (the original crashes)").set_position(&[p.x, alt, p.z]);
        decal.set_text(&mut text);
        decal.set_text_color(Vector3 { x: p.color[0], y: p.color[1], z: p.color[2] });
        decal.set_alpha(p.alpha);
        decal.set_text_height(p.height);
        // The original never releases its AddRef; the Rc drops here (the city keeps its own).
    }

    /// Sets the usage of a prop occupant.
    pub fn set_prop_usage(occ: &dyn OccupantInterface, usage: u32) {
        if let Some(p) = as_prop_occupant(occ) {
            p.set_prop_usage(usage.trunc::<u8>());
        }
    }

    /// Removes the occupant from the 3D view (flag 2 on the placeable object), then from the occupant manager (flag 1), then shuts it down.
    pub fn remove_occupant(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        if occ.is_flag_set(OCC_FLAG_PLACED) {
            let po = occ.get_placeable_object();
            if let Some(po) = &po {
                po.remove_all();
            }
            occ.clear_flag(OCC_FLAG_PLACED);
        }
        if let Some(om) = self.om()
            && occ.is_flag_set(OCC_FLAG_IN_CITY)
        {
            om.remove_occupant(Some(occ), false, 0);
        }
        occ.shutdown()
    }

    /// The list is left intact for the caller to clear. Each occupant is removed and released.
    pub fn remove_and_release_occupants(&self, list: &mut Vec<Rc<dyn OccupantInterface>>) {
        for occ in list.iter() {
            self.remove_occupant(occ);
        }
        list.clear();
    }

    /// Adds a prop with the given usage via `AddCityProp`. Returns the prop's occupant on success.
    pub fn add_prop_with_usage(
        &self,
        prop_type: u32,
        pos: &[f32; 3],
        orientation: i32,
        usage: u32,
    ) -> Option<Rc<dyn OccupantInterface>> {
        let mut prop = None;
        if !self.create_prop(prop_type, &mut prop) {
            return None;
        }
        let prop = prop?;
        let occ = prop.as_occupant()?;
        occ.set_position(pos);
        prop.set_orientation(orientation);
        if prop.as_occupant()?.init() {
            let om = self.om().expect("+0x20 null (the original crashes)");
            if om.insert_occupant(Some(&occ), 0) {
                prop.set_prop_usage(usage.trunc::<u8>());
                return prop.as_occupant();
            }
        }
        None
    }

    /// The node removal both `RemoveBuildingProps` share: out of the manager (flag 1), Shutdown.
    fn take_out(&self, occ: &Rc<dyn OccupantInterface>) {
        if let Some(om) = self.om()
            && occ.is_flag_set(OCC_FLAG_IN_CITY)
        {
            om.remove_occupant(Some(occ), false, 0);
        }
        occ.shutdown();
    }
}

fn view3d() -> Option<Rc<dyn View3DWinInterface>> {
    ctx().try_view3d()
}

/// `SL::spMS2` as a MessageServer2Interface.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

impl Object for PropManager {
    // Reference counting: when the count falls below 2, the manager is shut down and freed through the Rc's drop.
    framework::interfaces! { PropManager [ref_count => PropManagerInterface::shutdown] {
        dyn Serializable,
        dyn PropManagerInterface,
        dyn Object,
        dyn MessageTarget2Interface,
    } }
}

impl MessageTarget2Interface for PropManager {
    /// The view-changed message is only read. The view filter change carries the new filter info. `TextDecal` is the text decal command. Always true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::ViewChanged(_) => {
            }
            msg::ViewFilterChanged(m) => {
                let p = m.new_info_ptr as *const Option<Rc<ViewFilterInformation>>;
                if !p.is_null() {
                    // SAFETY: the sender passes the address of its Option (see view3_d_win.rs), which stays alive for the duration of the message send.
                    let new = unsafe { (*p).clone() };
                    self.do_post_view_filter_change(&new);
                }
            }
            msg::TextDecal(_) => {
                // The command dispatcher's message carries its parameters in void1 and answers this through its command interface.
                if let Some(c) = av_iface::sl::command_message_face(msg) {
                    self.text_decal(&*c.command_parameters());
                    return true;
                }
                // the set travels in the message's Object slot
                let params: Rc<dyn CommandParameterSetInterface> = framework::message2::take_unknown::<
                    dyn CommandParameterSetInterface,
                >(&**msg)
                .expect("GetVoid1 of TextDecal without its cIGZCommandParameterSet (the original does not test)");
                self.text_decal(&*params);
            }
            _ => {}
        });
        true
    }
}

impl Serializable for PropManager {
    /// Writes version 1, then the occupant and lot managers.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(1);
        let om = self.om();
        ::av_lib::load_save::write_serializable_rc(s, om.as_ref());
        let lm = self.lot_manager.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(s, lm.as_ref());
        !s.get_error()
    }
    fn read(&self, s: &dyn IStream) -> bool {
        let mut version: u16 = 0;
        s.get_uint16(&mut version);
        if version != 1 {
            return false;
        }
        let om: Option<Rc<dyn OccupantManagerInterface>> =
            ::av_lib::load_save::read_serializable::<dyn OccupantManagerInterface>(s, false).ok().flatten();
        *self.occupant_manager.borrow_mut() = om;
        let lm: Option<Rc<dyn LotManager>> =
            ::av_lib::load_save::read_serializable::<dyn LotManager>(s, false).ok().flatten();
        *self.lot_manager.borrow_mut() = lm;
        !s.get_error()
    }
    framework::gzclsid! {
        return CLSID_PROP_MANAGER
    }
}

impl PropManagerInterface for PropManager {
    /// Also reached through the `PropManagerInterface` interface.
    fn write(&self, ostream: &dyn OStream) -> bool {
        Serializable::write(self, ostream)
    }
    fn read(&self, istream: &dyn IStream) -> bool {
        Serializable::read(self, istream)
    }
    fn get_gzclsid(&self) -> i32 {
        CLSID_PROP_MANAGER.cast_signed()
    }
    /// Through the `PropManagerInterface` interface this has the same body as the message-target `do_message`.
    /// A legacy message that is also a message2 is passed through unchanged, using its void1 object. Any other carrier is copied into a standard message (type and data 1..3).
    /// Known difference: the legacy message has no Object, so a `TextDecal` sent this way reaches the handler without its parameter set, and panics here.
    fn do_message(&self, message: Option<&Rc<dyn framework::Message2>>) -> bool {
        let m = message.expect("null message (the original crashes)");
        let msg: MessageRef = if let Some(r) = framework::concrete_slot::role_of::<dyn Message2, _>(m) {
            r
        } else {
            let s = StandardMessage::with_type(m.get_type());
            s.set_data(1, m.get_data1());
            s.set_data(2, m.get_data2());
            s.set_data(3, m.get_data3());
            s
        };
        MessageTarget2Interface::do_message(self, &msg)
    }
    fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        self.initialized.set(true);
        self.static_init();
        // Registers the `TextDecal` command with the command server, before the message notifications are set up.
        ctx().command_server().register_command(CMD_TEXT_DECAL, "TextDecal", None);
        if let (Some(ms2), Some(t)) = (ms2(), self.me_target()) {
            Self::SUBSCRIPTIONS.add(&*ms2, &t);
        }
        if self.occupant_manager.borrow().is_none() {
            *self.occupant_manager.borrow_mut() = ctx().try_occupant_manager();
        }
        if self.rm.borrow().is_none() {
            *self.rm.borrow_mut() = ::av_res::exemplar_cache::sp_rm_slots();
        }
        if self.filter.borrow().is_none() {
            *self.filter.borrow_mut() = Some(PropOccupantFilter::new(0, None));
        }
        if self.lot_manager.borrow().is_none() {
            *self.lot_manager.borrow_mut() = ctx().try_lot_manager();
        }
        if self.view_filter.borrow().is_some() {
            return true;
        }
        let info = view3d().and_then(|v| v.get_current_view_filter_info());
        if info.is_some() {
            *self.view_filter.borrow_mut() = info;
        }
        true
    }
    /// Releases five held references in turn, then the notifications and the `TextDecal` command.
    fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.initialized.set(false);
        self.view_filter.borrow_mut().take();
        self.lot_manager.borrow_mut().take();
        self.filter.borrow_mut().take();
        self.rm.borrow_mut().take();
        self.occupant_manager.borrow_mut().take();
        if let (Some(ms2), Some(t)) = (ms2(), self.me_target()) {
            Self::SUBSCRIPTIONS.remove(&*ms2, &t);
        }
        // Unregisters the `TextDecal` command after the notifications are removed.
        ctx().command_server().unregister_command(CMD_TEXT_DECAL);
        true
    }
    /// Clears `out`, then fills it with the keys of the exemplar key map in list order.
    fn get_all_prop_types(&self, out: &mut Vec<u32>) {
        out.clear();
        with_statics(|s| out.extend(s.exemplar_keys.keys().copied()));
    }
    fn get_all_prop_family_types(&self, out: &mut Vec<u32>) {
        out.clear();
        with_statics(|s| out.extend(s.families.keys().copied()));
    }
    fn get_prop_key_from_type(&self, t: u32, out: &mut PersistResourceKey) -> bool {
        match with_statics(|s| s.exemplar_keys.get(&t).copied()) {
            Some(k) => {
                *out = k;
                true
            }
            None => false,
        }
    }
    fn is_prop_type_valid(&self, t: u32) -> bool {
        with_statics(|s| s.exemplar_keys.contains(&t))
    }
    /// Fills `out` with the family's types and returns their count. A prop type stands for itself: `out` becomes {type} and the return value is 0.
    fn get_prop_types_by_family(&self, out: &mut Vec<u32>, family: u32) -> i32 {
        with_statics(|s| {
            if let Some(types) = s.families.get(&family) {
                out.clear();
                out.extend_from_slice(types);
                return types.len().trunc::<i32>();
            }
            if !s.exemplar_keys.contains(&family) {
                return 0;
            }
            out.clear();
            out.push(family);
            0
        })
    }
    fn is_prop_in_family(&self, prop_type: u32, family: u32) -> bool {
        if prop_type == family {
            return true;
        }
        with_statics(|s| s.families.get(&family).is_some_and(|v| v.contains(&prop_type)))
    }
    fn is_prop_family_type_valid(&self, t: u32) -> bool {
        with_statics(|s| s.families.contains(&t) || s.exemplar_keys.contains(&t))
    }
    /// Returns the type's name from the name map. An unknown type gets an empty name inserted into the map.
    fn get_prop_name(&self, t: u32) -> EngineString {
        with_statics(|s| EngineString::from_str(s.names.get_or_insert_with(t, EngineString::default).as_str()))
    }
    /// Returns the type's profile from the profile map.
    fn get_prop_profile(&self, t: u32) -> PropProfile {
        with_statics(|s| *s.profiles.get_or_insert_with(t, PropProfile::default))
    }
    fn get_prop_profile_ptr(&self, t: u32) -> Option<PropProfile> {
        with_statics(|s| s.profiles.get(&t).copied())
    }
    /// Class 0 selects the default class. Sets the prop's type, loads its properties, and holds a temporary extra reference while doing so.
    fn create_prop(&self, t: u32, out: &mut Option<Rc<dyn PropOccupantInterface>>) -> bool {
        if !self.is_prop_type_valid(t) {
            return false;
        }
        let class = self.get_prop_profile(t).class_id;
        let class = if class != 0 { class } else { PROP_CLASS_DEFAULT };
        let prop = new_prop_occupant(class);
        *out = Some(prop.clone());
        prop.set_prop_type(t);
        self.load_prop_properties(&*prop, t);
        true
    }
    /// Looks up the exemplar for the key in the resource manager (none: returns false) and reads its class (0xa977a86b, default 0x2977aa47).
    /// Creates the prop through the class factory, or a fallback constructor.
    /// Sets the exemplar as its default through the property-holder interface, then loads the bounding box as in `load_prop_properties_holder`.
    /// No type is set. Returns true.
    fn create_generic_prop(
        &self,
        key: &mut PersistResourceKey,
        out: &mut Option<Rc<dyn PropOccupantInterface>>,
    ) -> bool {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original crashes)");
        let Some(ex) = rm.get_resource(key, IID_ISC_RES_EXEMPLAR_PM).and_then(|b| b.role::<dyn ResExemplarInterface>())
        else {
            return false;
        };
        let mut class = PROP_CLASS_DEFAULT;
        if let Some(h) = ex.as_isc_property_holder() {
            property_value_u32(&*h, PROPERTY_PROP_CLASS, &mut class);
        }
        let prop = new_prop_occupant(class);
        *out = Some(prop.clone());
        let occ = prop.as_occupant().expect("AsOccupant null (the original crashes)");
        let holder = occ.as_property_holder().expect("AsPropertyHolder null (the original crashes)");
        let exh = holder
            .as_exemplar_property_holder()
            .expect("the prop is not a cSCExemplarPropertyHolder (the original calls its slot blindly)");
        exh.set_default_exemplar(Some(&ex));
        set_prop_bbox_from_size(&*prop);
        true
    }
    /// Adds every prop with usage 1 in the given cell rectangle to the list.
    fn get_city_props(&self, list: &mut Vec<Rc<dyn OccupantInterface>>, r: &GridRect<i32>) -> bool {
        let Some(om) = self.om() else { return false };
        let f = self.filter_with_usage(1);
        om.get_occupants_by_standard_city_cells_filter(
            list,
            Some(&[r.x1, r.y1]),
            Some(&[r.x2, r.y2]),
            f.as_ref(),
            u32::MAX,
        )
    }
    /// Uses a rectangle whose y range runs from -`f32::MAX` to `f32::MAX`. Always returns false.
    fn get_city_props_rect_f32(&self, list: &mut Vec<Rc<dyn OccupantInterface>>, r: &GridRect<f32>) -> bool {
        let Some(om) = self.om() else { return false };
        let lo = [r.x1, f32::from_bits(0xff7f_ffff), r.y1];
        let hi = [r.x2, f32::from_bits(0x7f7f_ffff), r.y2];
        let f = self.filter_with_usage(1);
        om.get_occupants_by_b_box_filter(list, Some(&lo), Some(&hi), f.as_ref(), u32::MAX);
        false
    }
    fn add_city_prop(&self, t: u32, pos: &[f32; 3], orientation: i32) -> bool {
        let mut prop = None;
        if !self.create_prop(t, &mut prop) {
            return false;
        }
        let Some(prop) = prop else { return false };
        let occ = prop.as_occupant().expect("AsOccupant null (the original crashes)");
        occ.set_position(pos);
        prop.set_orientation(orientation);
        if !prop.as_occupant().is_some_and(|o| o.init()) {
            return false;
        }
        let om = self.om().expect("+0x20 null (the original crashes)");
        if !om.insert_occupant(Some(&occ), 0) {
            return false;
        }
        prop.set_prop_usage(1);
        true
    }
    fn add_city_prop_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(om) = self.om() else { return false };
        let occ = occ.expect("null occupant (the original crashes)");
        if occ.is_flag_set(OCC_FLAG_IN_CITY) {
            return true;
        }
        if !occ.init() {
            return false;
        }
        if !om.insert_occupant(Some(occ), 0) {
            return false;
        }
        Self::set_prop_usage(&**occ, 1);
        true
    }
    /// Removes city props inside the rectangle by going through the virtual `GetCityProps` method, then returns true.
    fn remove_city_props(&self, r: &GridRect<i32>) -> bool {
        let mut list = Vec::new();
        if self.get_city_props(&mut list, r) {
            self.remove_and_release_occupants(&mut list);
        }
        true
    }
    /// Removes nothing: `GetCityProps` returns false for this float-rectangle variant, so no props are removed.
    fn remove_city_props_rect_f32(&self, r: &GridRect<f32>) -> bool {
        let mut list = Vec::new();
        if self.get_city_props_rect_f32(&mut list, r) {
            self.remove_and_release_occupants(&mut list);
        }
        true
    }
    /// Collects the lot's cells with usage 2, then keeps only the occupants whose position lies within the lot's corners (z <= maxZ, x >= minX, z >= minZ, x <= maxX, checked in that order). NaN positions are excluded.
    fn get_lot_props(&self, list: &mut Vec<Rc<dyn OccupantInterface>>, lot: Option<&Rc<dyn LotInterface>>) -> bool {
        let (Some(lot), Some(om)) = (lot, self.om()) else { return false };
        let mut r = GridRect::<i32>::default();
        lot.get_bounding_rect(&mut r);
        let f = self.filter_with_usage(2);
        let start = list.len();
        if !om.get_occupants_by_standard_city_cells_filter(
            list,
            Some(&[r.x1, r.y1]),
            Some(&[r.x2, r.y2]),
            f.as_ref(),
            u32::MAX,
        ) {
            return false;
        }
        let city = ctx().city();
        let (mut min_x, mut min_z, mut max_x, mut max_z) = (0f32, 0f32, 0f32, 0f32);
        city.cell_corner_to_position(r.x1, r.y1, &mut min_x, &mut min_z);
        city.cell_corner_to_position(r.x2 + 1, r.y2 + 1, &mut max_x, &mut max_z);
        // The original walks the whole list (also nodes the caller had before).
        let _ = start;
        list.retain(|occ| {
            let mut p = [0f32; 3];
            occ.get_position(&mut p);
            max_z >= p[2] && p[0] >= min_x && p[2] >= min_z && max_x >= p[0]
        });
        true
    }
    /// Looks up the lot covering the cell, then delegates to the virtual `GetLotProps`.
    fn get_lot_props_cell(&self, list: &mut Vec<Rc<dyn OccupantInterface>>, x: i32, z: i32) -> bool {
        let Some(lm) = self.lot_manager.borrow().clone() else { return false };
        let Some(lot) = lm.get_lot(x, z, false) else { return false };
        self.get_lot_props(list, Some(&lot))
    }
    /// Adds a lot prop by delegating to `AddPropWithUsage` with usage 2. Returns true when the occupant is non-null.
    fn add_lot_prop(&self, t: u32, pos: &[f32; 3], orientation: i32) -> bool {
        self.add_prop_with_usage(t, pos, orientation, 2).is_some()
    }
    /// Adds a lot prop with usage 2 via `AddPropWithUsage` and returns the occupant for callers that need it.
    fn add_lot_prop_rc(&self, t: u32, pos: &[f32; 3], orientation: i32) -> Option<Rc<dyn OccupantInterface>> {
        self.add_prop_with_usage(t, pos, orientation, 2)
    }
    /// The lot argument is not used. If the occupant is already in the city (flag 1), returns true. Otherwise it initialises the occupant, inserts it into the city, and sets usage 2.
    fn add_lot_prop_occupant(
        &self,
        _lot: Option<&Rc<dyn LotInterface>>,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(om) = self.om() else { return false };
        let occ = occ.expect("null occupant (the original crashes)");
        if occ.is_flag_set(OCC_FLAG_IN_CITY) {
            return true;
        }
        if !occ.init() {
            return false;
        }
        if !om.insert_occupant(Some(occ), 0) {
            return false;
        }
        Self::set_prop_usage(&**occ, 2);
        true
    }
    /// Removes the lot's props via the virtual `GetLotProps` and returns true.
    fn remove_lot_props(&self, lot: Option<&Rc<dyn LotInterface>>) -> bool {
        let mut list = Vec::new();
        if self.get_lot_props(&mut list, lot) {
            self.remove_and_release_occupants(&mut list);
        }
        true
    }
    /// Removes the lot props at the given cell and returns true.
    fn remove_lot_props_cell(&self, x: i32, z: i32) -> bool {
        let mut list = Vec::new();
        if self.get_lot_props_cell(&mut list, x, z) {
            self.remove_and_release_occupants(&mut list);
        }
        true
    }
    /// Removes the given prop and returns true.
    fn remove_prop_a(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.remove_occupant(occ.expect("null occupant (the original crashes)"));
        true
    }
    /// Collects the cell's props with usage 4, keeping only those whose position falls within the cell. Always returns false, even when props are collected.
    fn get_street_props(&self, list: &mut Vec<Rc<dyn OccupantInterface>>, x: i32, z: i32) -> bool {
        let Some(om) = self.om() else { return false };
        let f = self.filter_with_usage(4);
        if !om.get_occupants_by_standard_city_cells_filter(list, Some(&[x, z]), Some(&[x, z]), f.as_ref(), u32::MAX) {
            return false;
        }
        let city = ctx().city();
        list.retain(|occ| {
            let mut p = [0f32; 3];
            occ.get_position(&mut p);
            let (mut cx, mut cz) = (0i32, 0i32);
            city.position_to_cell(p[0], p[2], &mut cx, &mut cz);
            cx == x && cz == z
        });
        false
    }
    fn get_street_props_rect(&self, list: &mut Vec<Rc<dyn OccupantInterface>>, r: &GridRect<i32>) -> bool {
        let Some(om) = self.om() else { return false };
        let f = self.filter_with_usage(4);
        om.get_occupants_by_standard_city_cells_filter(
            list,
            Some(&[r.x1, r.y1]),
            Some(&[r.x2, r.y2]),
            f.as_ref(),
            u32::MAX,
        )
    }
    /// Adds a street prop with usage 4.
    fn add_street_prop(&self, t: u32, pos: &[f32; 3], orientation: i32) -> Option<Rc<dyn OccupantInterface>> {
        self.add_prop_with_usage(t, pos, orientation, 4)
    }
    /// The result of `GetStreetProps` is ignored, since it always returns false.
    fn remove_street_props_from_tile(&self, x: i32, z: i32) {
        let mut list = Vec::new();
        self.get_street_props(&mut list, x, z);
        self.remove_and_release_occupants(&mut list);
    }
    /// Appends the building's prop vector to the end of the list, adding a reference to each prop as it is appended.
    fn get_building_props(
        &self,
        list: &mut Vec<Rc<dyn OccupantInterface>>,
        building: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let building = building.expect("null building (the original crashes)");
        let Some(h) = building.as_property_holder() else { return false };
        let Some(v) = building_prop_list(&*h) else { return false };
        list.extend(v.borrow().iter().cloned());
        true
    }
    /// Finds the first building in the cell, then delegates to the virtual `GetBuildingProps`.
    fn get_building_props_cell(&self, list: &mut Vec<Rc<dyn OccupantInterface>>, x: i32, z: i32) -> bool {
        let Some(om) = self.om() else { return false };
        let mut b = None;
        if !om.get_first_occupant_by_standard_city_cell(&mut b, x, z, OCCUPANT_TYPE_BUILDING) {
            return false;
        }
        self.get_building_props(list, b.as_ref())
    }
    /// The prop is added to the city if it is not already there (usage 3), then to the building's vector once, creating the vector property if the building has none. The usage is set to 3 on every path.
    fn add_building_prop(
        &self,
        building: Option<&Rc<dyn OccupantInterface>>,
        prop: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let Some(om) = self.om() else { return false };
        let prop = prop.expect("null prop (the original crashes)");
        if !prop.is_flag_set(OCC_FLAG_IN_CITY) {
            if !prop.init() {
                return false;
            }
            if !om.insert_occupant(Some(prop), 0) {
                return false;
            }
            Self::set_prop_usage(&**prop, 3);
        }
        let building = building.expect("null building (the original crashes)");
        let Some(h) = building.as_property_holder() else { return true };
        match building_prop_list(&*h) {
            None => {
                let v: BuildingPropList = Rc::new(RefCell::new(vec![prop.clone()]));
                let obj = new_building_prop_object(v);
                h.add_property_unknown(PROPERTY_BUILDING_PROPS, Some(&obj), false);
            }
            Some(v) => {
                let has = v.borrow().iter().any(|o| Rc::ptr_eq(o, prop));
                if !has {
                    v.borrow_mut().push(prop.clone());
                }
            }
        }
        Self::set_prop_usage(&**prop, 3);
        true
    }
    /// Removes every prop of the building's vector from the city and shuts it down, then empties the vector and removes the property.
    fn remove_building_props(&self, building: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let building = building.expect("null building (the original crashes)");
        let Some(h) = building.as_property_holder() else { return false };
        let Some(v) = building_prop_list(&*h) else { return false };
        let props: Vec<_> = v.borrow().clone();
        for p in &props {
            self.take_out(p);
        }
        v.borrow_mut().clear();
        drop(v);
        h.remove_property(PROPERTY_BUILDING_PROPS, false);
        true
    }
    fn remove_building_props_cell(&self, x: i32, z: i32) -> bool {
        let Some(om) = self.om() else { return false };
        let mut b = None;
        if !om.get_first_occupant_by_standard_city_cell(&mut b, x, z, OCCUPANT_TYPE_BUILDING) {
            return false;
        }
        self.remove_building_props(b.as_ref())
    }
    /// Removes the first matching prop from the city, shuts it down, and drops it from the building's vector. If the vector is then empty, the property is removed, including when the prop was not found.
    fn remove_building_prop(
        &self,
        building: Option<&Rc<dyn OccupantInterface>>,
        prop: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let building = building.expect("null building (the original crashes)");
        let Some(h) = building.as_property_holder() else { return false };
        let Some(v) = building_prop_list(&*h) else { return false };
        let pos = v.borrow().iter().position(|o| prop.is_some_and(|p| Rc::ptr_eq(o, p)));
        let mut found = false;
        if let Some(i) = pos {
            let p = prop.expect("checked");
            self.take_out(p);
            v.borrow_mut().remove(i);
            found = true;
        }
        let empty = v.borrow().is_empty();
        drop(v);
        if empty {
            h.remove_property(PROPERTY_BUILDING_PROPS, false);
        }
        found
    }
}

/// The command id for `TextDecal`, registered during initialisation.
const CMD_TEXT_DECAL: u32 = 0x0bea_f1a2;

#[cfg(test)]
mod tests_text_decal_command;

/// Fallback for `CreateProp` of the visual-effect occupant type and for `DoMessage`, routed through the prop-manager interface as the legacy message carrier.
#[cfg(test)]
mod tests_create_prop_and_legacy_messages;
