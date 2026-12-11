//! The base of every occupant. Its fields are: the property holder, the type, the occupant manager's bounding box bytes, two removal counters (one for flag 1, one for flag 2), a state byte (bit 0 initialized, bit 1 loaded by Read, bits 4..7 highlight), a flags byte, and an optional placeable object.
//! Virtual calls go through `this: &dyn OccupantInterface` (the most derived object): a subclass embeds [`Occupant`] and passes itself, so its overrides are the ones called.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use framework::cast::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::{Rc, Weak};

use av_iface::{
    ExemplarPropertyHolderInterface, GridRect, IStream, OStream, Object, OccupantInterface, PersistResourceKey,
    PlaceableObject3DInterface, PropertyHolderInterface, ResExemplarInterface, Serializable, sl,
};
use framework::DynObj;
use framework::message2::MessageRef;

use crate::property::{ExemplarPropertyHolder, PropertyHelp};

/// Interface ID of the `Serializable` interface.
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fd_a3d4;
/// Interface ID of the Object interface.
pub const IID_IGZ_UNKNOWN: u32 = 1;
/// Class ID of the occupant, as returned by `GetCLSID`.
pub const CLSID_OCCUPANT: u32 = 0xa9bc_9ab6;
/// The type the constructor stores by default.
pub const OCCUPANT_TYPE_DEFAULT: u32 = 0x7475_8925;
/// The property that holds the occupant groups.
pub const PROP_OCCUPANT_GROUPS: u32 = 0xaa1d_d396;
/// `GetResource`'s IID for the exemplar (cISCResExemplar, -1524539147).
pub const IID_ISC_RES_EXEMPLAR: u32 = 0xa521_60f5;

/// Messages posted by the occupant (Init -1712385728, Shutdown -1712385727, `SetVisibility`
/// -1712385723, `PostOccupantMessage`'s send case -1712385722, `SetHighlight` -420982508,
/// `AddOccupantGroup` -335603549).
pub const MSG_OCCUPANT_INIT: u32 = <msg::OccupantInit as MessageId>::ID;
pub const MSG_OCCUPANT_SHUTDOWN: u32 = <msg::OccupantShutdown as MessageId>::ID;
pub const MSG_OCCUPANT_VISIBILITY: u32 = <msg::OccupantChanged as MessageId>::ID;
pub const MSG_OCCUPANT_SEND_NOW: u32 = <msg::OccupantMoved as MessageId>::ID;
pub const MSG_OCCUPANT_HIGHLIGHT: u32 = <msg::OccupantHighlight as MessageId>::ID;
pub const MSG_OCCUPANT_GROUP_ADDED: u32 = <msg::OccupantGroupAdded as MessageId>::ID;

/// Caches the message server from the global context on first use and never clears it. The global is set once at startup, so the cached pointer matches the context's; a null one would crash.
fn message_server2() -> Rc<dyn framework::message2::MessageServer2Interface> {
    ctx().try_ms2().expect("cSC4Occupant::mspMessageServer2 null (the original crashes)")
}

/// Kept for the callers' tests: the cached server is the context's slot now, nothing to forget.
pub fn reset_message_server2() {}

/// The occupant's address, as SetVoid1(this) stores it (never dereferenced).
fn address_of(this: &dyn OccupantInterface) -> u64 {
    std::ptr::from_ref::<dyn OccupantInterface>(this).cast::<()>() as u64
}

/// Reads a property's u32 list into the vector, resized to the count; returns false when the property is absent. Same helper as `prop_u32s` in av_sim.
fn prop_u32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    let n = var.get_count() as usize;
    out.clear();
    out.extend_from_slice(&var.uint32_values());
    out.resize(n, 0);
    true
}

/// The values of property `id` read in place (`get_property`, `get_property_value`, and the count),
/// as `IsOccupantGroup` does.
fn group_values(h: &dyn PropertyHolderInterface, id: u32) -> Option<Vec<u32>> {
    let p = h.get_property(id)?;
    let var = p.get_property_value();
    Some(var.uint32_values())
}

/// Floor of `v`: round-to-even of `v - 0.5` using the 12582912.0 magic-number trick, then adds 1 when `(r + 1) as f32 == v`.
pub fn magic_floor(v: f32) -> i32 {
    let m = (-0.5f32 + v) + 12_582_912.0f32;
    let r = (m.to_bits().cast_signed()).wrapping_sub(0x4b40_0000);
    let r1 = (m.to_bits().cast_signed()).wrapping_sub(0x4b3f_ffff);
    if r1.to_f32_lossy() == v { r1 } else { r }
}

/// `SL::spRM->GetResource(key`, 0xa52160f5) (cISCResExemplar) and the exemplar's
/// `AsISCPropertyHolder` (slot 6). The exemplar comes back too: the callers Release it at the end,
/// as the original does.
fn sp_rm_exemplar_holder(
    key: &PersistResourceKey,
) -> Option<(Rc<dyn ResExemplarInterface>, Rc<dyn PropertyHolderInterface>)> {
    let ex = sl::get_resource::<dyn ResExemplarInterface>(key)?;
    let h = ex.as_isc_property_holder().expect("cISCResExemplar::AsISCPropertyHolder: null crashes the original");
    Some((ex, h))
}

/// Occupant.
pub struct Occupant {
    /// The reference count. The original updated it with an atomic add.
    ref_count: Cell<u32>,
    /// The exemplar property holder. It is handed out as the occupant's property holder.
    holder: Rc<ExemplarPropertyHolder>,
    occupant_type: Cell<u32>,
    /// The occupant manager bbox; byte 0 == 0xff means unset.
    om_bbox: Cell<[u8; 4]>,
    /// The low byte is the counter of removal flag 2 and the high byte is removal flag 1.
    removal: Cell<u16>,
    /// Bit 0 means initialized, bit 1 means loaded, and bits 4..7 hold the highlight.
    state: Cell<u8>,
    flags: Cell<u8>,
    /// Holds a reference to the placeable object.
    placeable_object: RefCell<Option<Rc<dyn PlaceableObject3DInterface>>>,
    /// The creation serial: occupants built later have larger ones (see
    /// [`OccupantInterface::creation_serial`]).
    creation_serial: u64,
}

impl Drop for Occupant {
    /// The placeable object is released first, then the property holder (fields drop in that order).
    /// Only the `Rc` is dropped here, not a COM-style release that would reach `final_release`, which drops models without removing them from the renderer. The placeable object's own Drop removes any model still inserted, so a model cannot outlive its occupant on screen. Normally the model maker removes models before this point.
    fn drop(&mut self) {
        drop(self.placeable_object.get_mut().take());
    }
}

impl Default for Occupant {
    fn default() -> Self {
        Self::new()
    }
}

impl Occupant {
    /// Creates the property holder, sets the type to 0x74758925, sets both removal counters and the state to 0, sets flags to 4 (visible), leaves no placeable object, and sets the first bounding box byte to 0xff.
    /// Also takes the next creation serial.
    pub fn new() -> Self {
        Occupant {
            ref_count: Cell::new(0),
            holder: ExemplarPropertyHolder::new_rc(),
            occupant_type: Cell::new(OCCUPANT_TYPE_DEFAULT),
            om_bbox: Cell::new([0xff, 0, 0, 0]),
            removal: Cell::new(0),
            state: Cell::new(0),
            flags: Cell::new(4),
            placeable_object: RefCell::new(None),
            creation_serial: framework::libcxx::next_creation_serial(),
        }
    }

    /// The occupant's creation serial (see [`OccupantInterface::creation_serial`]).
    pub fn creation_serial(&self) -> u64 {
        self.creation_serial
    }

    /// The subclass constructors store their type in this field.
    pub fn set_type(&self, t: u32) {
        self.occupant_type.set(t);
    }

    /// The state byte, stored in `state`.
    pub fn state_byte(&self) -> u8 {
        self.state.get()
    }

    /// Sets the state byte, stored in `state` (tests, subclass Read).
    pub fn set_state_byte(&self, v: u8) {
        self.state.set(v);
    }

    /// The removal counters, stored in `removal`.
    pub fn removal_word(&self) -> u16 {
        self.removal.get()
    }

    /// Sets the removal counters, stored in `removal` (tests).
    pub fn set_removal_word(&self, v: u16) {
        self.removal.set(v);
    }

    /// The property holder, stored in `holder`.
    pub fn holder(&self) -> &Rc<ExemplarPropertyHolder> {
        &self.holder
    }

    /// Increments the reference count and returns the new value.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Decrements the reference count; at zero calls `final_release` (the delete is the drop of the last Rc).
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get().wrapping_sub(1);
        self.ref_count.set(n);
        if n == 0 {
            self.final_release();
        }
        n
    }

    /// The count, stored in `ref_count`.
    pub fn ref_count(&self) -> u32 {
        self.ref_count.get()
    }

    /// Sets the count to 0, then performs deletion, which in this port is the drop of the last Rc.
    pub fn final_release(&self) {
        self.ref_count.set(0);
    }

    /// Answers the serializable, occupant and unknown interface IDs with the most derived object (`occ`, `ser`). Anything else is delegated to the property holder's query ([`Self::holder_face`]).
    /// Derived classes whose query is still hand-written in other crates; this crate's classes list the same faces in `com_class!`.
    pub fn query_face_with(
        &self,
        iid: u32,
        occ: Rc<dyn OccupantInterface>,
        ser: Rc<dyn Serializable>,
    ) -> Option<DynObj> {
        match iid {
            <dyn Serializable as framework::object::InterfaceId>::IID => {
                Some(framework::answer!(dyn Serializable, ser))
            }
            <dyn OccupantInterface as framework::object::InterfaceId>::IID => {
                Some(framework::answer!(dyn OccupantInterface, occ))
            }
            <dyn Object as framework::object::InterfaceId>::IID => Some(framework::answer!(dyn Object, occ)),
            _ => self.holder_face(iid),
        }
    }

    /// Holder query: the exemplar-property-holder and property-holder interface IDs return the holder; anything else returns None. Interface 1 is answered by the occupant first, so it never reaches here.
    /// The holder's `AddRef` lands on the occupant's count; in this port the Rc clone is the add-ref.
    pub fn holder_face(&self, iid: u32) -> Option<DynObj> {
        match iid {
            <dyn ExemplarPropertyHolderInterface as framework::object::InterfaceId>::IID => {
                Some(framework::answer!(dyn ExemplarPropertyHolderInterface, self.holder.clone()))
            }
            <dyn PropertyHolderInterface as framework::object::InterfaceId>::IID => {
                Some(framework::answer!(dyn PropertyHolderInterface, self.holder.clone()))
            }
            _ => None,
        }
    }

    /// The holder as cISCExemplarPropertyHolder (the `com_class!` arm of the derived classes).
    pub fn exemplar_holder_face(&self) -> Rc<dyn ExemplarPropertyHolderInterface> {
        self.holder.clone()
    }

    /// The holder as cISCPropertyHolder (the `com_class!` arm of the derived classes).
    pub fn property_holder_face(&self) -> Rc<dyn PropertyHolderInterface> {
        self.holder.clone()
    }

    /// Returns true if already initialized. Otherwise sets the initialized bit. An occupant not loaded by Read posts message 0x99ef1140; a loaded one has its highlight reset to 0 without posting. Returns true.
    /// Links the holder to this occupant ([`ExemplarPropertyHolder::set_owner`]) so the holder's query answers as the occupant's does. A department's funded holder is saved through it and reads back as the occupant.
    pub fn init(&self, this: &dyn OccupantInterface) -> bool {
        if let Some(me) = this.self_occupant() {
            self.holder.set_owner(&me);
        }
        if this.is_initialized() {
            return true;
        }
        let old = self.state.get();
        self.state.set(old | 1);
        if old & 2 == 0 {
            this.post_occupant_message(MSG_OCCUPANT_INIT, 0);
        } else {
            this.set_highlight(0, false);
        }
        true
    }

    /// If initialized, clears the initialized bit and posts message 0x99ef1141. Returns true.
    pub fn shutdown(&self, this: &dyn OccupantInterface) -> bool {
        if !this.is_initialized() {
            return true;
        }
        self.state.set(self.state.get() & 0xfe);
        this.post_occupant_message(MSG_OCCUPANT_SHUTDOWN, 0);
        true
    }

    /// Returns whether the initialized bit is set.
    pub fn is_initialized(&self) -> bool {
        self.state.get() & 1 != 0
    }

    /// Returns the highlight value (the upper nibble of the state byte).
    pub fn get_highlight(&self) -> i32 {
        i32::from(self.state.get() >> 4)
    }

    /// Returns the property holder.
    pub fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone() as Rc<dyn PropertyHolderInterface>)
    }

    /// Returns the occupant's type.
    pub fn get_type(&self) -> u32 {
        self.occupant_type.get()
    }

    /// Sets x and z to zero; y is left unchanged.
    pub fn get_position(&self, p: &mut [f32; 3]) {
        p[2] = 0.0;
        p[0] = 0.0;
    }

    /// Does nothing.
    pub fn set_position(&self, _p: &[f32; 3]) {}

    /// Sets min x, y and z and max x and z to zero; max y is left unchanged.
    pub fn get_bounding_box(&self, min: &mut [f32; 3], max: &mut [f32; 3]) {
        min[1] = 0.0;
        min[2] = 0.0;
        min[0] = 0.0;
        max[2] = 0.0;
        max[0] = 0.0;
    }

    /// Computes the bounding city cells: takes the bounding box, moves min x/z up by 0.01 and max x/z down by 0.01, scales by 0.0625, and floors each value with [`magic_floor`].
    pub fn get_bounding_city_cells(&self, this: &dyn OccupantInterface, r: &mut GridRect<i32>) {
        let mut lo = [0f32; 3];
        let mut hi = [0f32; 3];
        this.get_bounding_box(&mut lo, &mut hi);
        let x1 = (lo[0] + 0.01f32) * 0.0625f32;
        let z1 = (lo[2] + 0.01f32) * 0.0625f32;
        let x2 = (hi[0] + -0.01f32) * 0.0625f32;
        let z2 = (hi[2] + -0.01f32) * 0.0625f32;
        r.x1 = magic_floor(x1);
        r.y1 = magic_floor(z1);
        r.x2 = magic_floor(x2);
        r.y2 = magic_floor(z2);
    }

    /// Flag 1 increments the flag-1 removal counter and flag 2 the flag-2 counter (wrapping u8).
    pub fn set_removal_flags(&self, a: i32) {
        let a = a.trunc::<u8>();
        let v = self.removal.get();
        let lo = v.trunc::<u8>();
        let mut hi = (v >> 8) as u8;
        if a & 1 != 0 {
            hi = hi.wrapping_add(1);
            self.removal.set(u16::from(lo) | u16::from(hi) << 8);
        }
        if a & 2 == 0 {
            return;
        }
        self.removal.set(u16::from(lo.wrapping_add(1)) | u16::from(hi) << 8);
    }

    /// Decrements the matching removal counter for each flag.
    pub fn unset_removal_flags(&self, a: i32) {
        let a = a.trunc::<u8>();
        let v = self.removal.get();
        let lo = v.trunc::<u8>();
        let mut hi = (v >> 8) as u8;
        if a & 1 != 0 {
            hi = hi.wrapping_sub(1);
            self.removal.set(u16::from(lo) | u16::from(hi) << 8);
        }
        if a & 2 == 0 {
            return;
        }
        self.removal.set(u16::from(lo.wrapping_add(255)) | u16::from(hi) << 8);
    }

    /// Flag 1 answers from the flag-1 counter and returns; flag 2 answers from the flag-2 counter; any other flag returns true.
    pub fn can_remove(&self, a: i32) -> bool {
        let a = a.trunc::<u8>();
        if a & 1 != 0 {
            return self.removal.get() < 256;
        }
        if a & 2 == 0 {
            return true;
        }
        self.removal.get().trunc::<u8>() == 0
    }

    /// Reads the occupant-groups property from the holder and does a linear search for `id`.
    pub fn is_occupant_group(&self, this: &dyn OccupantInterface, id: u32) -> bool {
        let h = this.as_property_holder().expect("AsPropertyHolder null (the original does not check)");
        // Scans the group array in place: occupant filters ask this for every occupant they visit.
        h.get_property(PROP_OCCUPANT_GROUPS).is_some_and(|p| p.get_property_value().uint32_values_contain(id))
    }

    /// Clears the set, fills it with the non-zero group values in order, and returns true when the set is not empty.
    pub fn get_occupant_groups(&self, this: &dyn OccupantInterface, set: &mut BTreeSet<u32>) -> bool {
        set.clear();
        let h = this.as_property_holder().expect("AsPropertyHolder null (the original does not check)");
        let mut v = Vec::new();
        prop_u32s(&*h, PROP_OCCUPANT_GROUPS, &mut v);
        for g in v {
            if g != 0 {
                set.insert(g);
            }
        }
        !set.is_empty()
    }

    /// Adds a group if it is not already present: pushes it, updates the property, and posts message 0xebff18a3 with the group.
    pub fn add_occupant_group(&self, this: &dyn OccupantInterface, id: u32) {
        let h = this.as_property_holder().expect("AsPropertyHolder null (the original does not check)");
        let mut v = Vec::new();
        prop_u32s(&*h, PROP_OCCUPANT_GROUPS, &mut v);
        if v.contains(&id) {
            return;
        }
        v.push(id);
        PropertyHelp::set_property_value_uint32_array(&*h, PROP_OCCUPANT_GROUPS, &v);
        this.post_occupant_message(MSG_OCCUPANT_GROUP_ADDED, id);
    }

    /// Checks whether the exemplar for `key`, fetched from the resource manager, lists the group `id`, then releases the exemplar.
    pub fn is_occupant_group_of_key(key: &PersistResourceKey, id: u32) -> bool {
        let Some((ex, h)) = sp_rm_exemplar_holder(key) else { return false };
        let r = h.get_property(PROP_OCCUPANT_GROUPS).is_some_and(|p| p.get_property_value().uint32_values_contain(id));
        framework::refcount::release(&*ex); // Releases the exemplar.
        r
    }

    /// Clears the vector, then appends the exemplar's occupant groups.
    pub fn get_occupant_groups_of_key(key: &PersistResourceKey, out: &mut Vec<u32>) {
        out.clear();
        let Some((ex, h)) = sp_rm_exemplar_holder(key) else { return };
        if let Some(v) = group_values(&*h, PROP_OCCUPANT_GROUPS) {
            out.extend_from_slice(&v);
        }
        framework::refcount::release(&*ex); // Releases the exemplar.
    }

    /// Builds a standard message carrying this occupant, the visibility flag as data2, the type as data3, and `data` as data4. Message 0x99ef1146 with a placeable object is sent synchronously; all others are posted asynchronously.
    pub fn post_occupant_message(&self, this: &dyn OccupantInterface, msg_type: u32, group_id: u32) {
        let ms2 = message_server2();
        // Every type has the payload of 0x99ef1140 (the same five slots), so the message is that
        // one's with its type replaced.
        let m: MessageRef = framework::message2::make::<msg::OccupantInit>(&msg::OccupantInit {
            occupant_ptr: address_of(this),
            occupant: this.self_occupant(),
            flag4: self.is_flag_set(4),
            occupant_type: this.get_type(),
            data: group_id,
        });
        m.set_type(msg_type);
        if msg_type == MSG_OCCUPANT_SEND_NOW && self.placeable_object.borrow().is_some() {
            ms2.message_send(&m);
        } else {
            ms2.message_post(&m, false);
        }
    }

    /// Stores the new highlight value in the upper nibble of the state byte, reading the old value with `get_highlight`. If initialized: with `post`, posts message 0x99ef1145 with data 0; otherwise posts a 0xe6e85114 message carrying this occupant and the old and new values.
    pub fn set_highlight(&self, this: &dyn OccupantInterface, h: i32, post: bool) {
        let old = this.get_highlight();
        if old == h {
            return;
        }
        self.state.set((self.state.get() & 0xf) | (h << 4).trunc::<u8>());
        if !this.is_initialized() {
            return;
        }
        let ms2 = message_server2();
        if post {
            this.post_occupant_message(MSG_OCCUPANT_VISIBILITY, 0);
            return;
        }
        let m = msg::OccupantHighlight {
            occupant_ptr: address_of(this),
            occupant: this.self_occupant(),
            old_highlight: old,
            highlight: h,
        };
        framework::message2::post::<msg::OccupantHighlight>(&*ms2, &m, false);
    }

    /// Sets the visibility flag. If the flag changes and `post` is set, posts message 0x99ef1145.
    pub fn set_visibility(&self, this: &dyn OccupantInterface, visible: bool, post: bool) {
        let f = self.flags.get();
        let nf = if visible {
            if f & 4 != 0 {
                return;
            }
            f | 4
        } else {
            if f & 4 == 0 {
                return;
            }
            f & 0xfb
        };
        self.flags.set(nf);
        if !post {
            return;
        }
        this.post_occupant_message(MSG_OCCUPANT_VISIBILITY, 0);
    }

    /// Returns the placeable object, if any.
    pub fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        self.placeable_object.borrow().clone()
    }

    /// Returns the placeable object held by this occupant, creating and storing a new one if none exists yet.
    /// The stored object is COM-reference-counted, not only held through the `Rc`: a COM reference is taken when it is created. Its final release drops all of its models once its count falls below 2, so this holder's reference keeps balanced `add_ref/release` calls from other code from emptying it.
    pub fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        if let Some(p) = self.placeable_object.borrow().as_ref() {
            return Some(p.clone());
        }
        let p: Rc<dyn PlaceableObject3DInterface> = crate::placeable_object::PlaceableObject3D::new();
        framework::refcount::add_ref(&*p); // Takes a COM reference on the object before it is returned.
        let old = self.placeable_object.replace(Some(p.clone()));
        if let Some(old) = old {
            framework::refcount::release(&*old); // Releases the COM reference held on the previously stored object.
        }
        Some(p)
    }

    /// Stores the given placeable object, taking a COM reference on it as [`Self::get_or_create_placeable_object`] does, and releases the previously stored one.
    pub fn set_placeable_object(&self, p: Option<&Rc<dyn PlaceableObject3DInterface>>) {
        let same = match (&*self.placeable_object.borrow(), p) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if let Some(p) = p {
            framework::refcount::add_ref(&**p); // Takes a COM reference on the new object.
        }
        let old = self.placeable_object.replace(p.cloned());
        if let Some(old) = old {
            framework::refcount::release(&*old); // Releases the COM reference on the previously stored object.
        }
    }

    /// Sets the given flag bits, calling `set_all_flags` on the interface when the value changes.
    pub fn set_flag(&self, this: &dyn OccupantInterface, f: u32) {
        let cur = u32::from(self.flags.get());
        let v = f | cur;
        if v == cur {
            return;
        }
        this.set_all_flags(v);
    }

    /// Stores the low byte of the given value as the flags; higher bits are discarded.
    pub fn set_all_flags(&self, f: u32) {
        self.flags.set(f.trunc::<u8>());
    }

    /// Clears the given flag bits.
    pub fn clear_flag(&self, this: &dyn OccupantInterface, f: u32) {
        let cur = u32::from(self.flags.get());
        let v = cur & !f;
        if v == cur {
            return;
        }
        this.set_all_flags(v);
    }

    /// Returns true when all bits in `f` are set.
    pub fn is_flag_set(&self, f: u32) -> bool {
        (u32::from(self.flags.get()) & f) == f
    }

    /// Returns the flags as a u32.
    pub fn get_flags(&self) -> u32 {
        u32::from(self.flags.get())
    }

    /// Returns false if the first byte is 0xff; otherwise copies the four bytes out and returns true.
    pub fn get_occupant_manager_b_box(&self, out: &mut [u8; 4]) -> bool {
        let b = self.om_bbox.get();
        if b[0] == 0xff {
            return false;
        }
        *out = b;
        true
    }

    /// Sets the four-byte occupant manager bounding box.
    pub fn set_occupant_manager_b_box(&self, b: &[u8; 4]) {
        self.om_bbox.set(*b);
    }

    /// Always returns false: no lot tag is stored.
    pub fn get_lot_tag(&self, _t: &mut u32) -> bool {
        false
    }

    /// No-op: lot tags are not stored.
    pub fn set_lot_tag(&self, _t: u32) {}

    /// Serializes the occupant: version 4, the counters (u16), the highlight and `flags & 0xdd` (u8), the type (u32), the four bbox bytes and the property holder. Returns whether the stream has no error.
    pub fn write(&self, this: &dyn OccupantInterface, s: &dyn OStream) -> bool {
        s.set_uint16(4);
        s.set_uint16(self.removal.get());
        s.set_uint8(this.get_highlight().trunc::<u8>());
        s.set_uint8(self.flags.get() & 0xdd);
        s.set_uint32(self.occupant_type.get());
        for b in self.om_bbox.get() {
            s.set_uint8(b);
        }
        self.holder.write(s);
        !s.get_error()
    }

    /// Deserializes the occupant; returns false unless the version is 4.
    /// Reads the counters, the highlight (state = `hl << 4 | 2`: loaded, not initialized), the flags, the type, the bbox bytes and the property holder. Returns whether the stream has no error.
    pub fn read(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != 4 {
            return false;
        }
        let mut rem = self.removal.get();
        s.get_uint16(&mut rem);
        self.removal.set(rem);
        let mut hl = 0u8;
        s.get_uint8(&mut hl);
        self.state.set((hl << 4) | 2);
        let mut f = self.flags.get();
        s.get_uint8(&mut f);
        self.flags.set(f);
        let mut t = self.occupant_type.get();
        s.get_uint32(&mut t);
        self.occupant_type.set(t);
        let mut b = self.om_bbox.get();
        for x in &mut b {
            s.get_uint8(x);
        }
        self.om_bbox.set(b);
        self.holder.read(s);
        !s.get_error()
    }
}

/// Implements `OccupantInterface` for a type that embeds an [`Occupant`] in field `$base`,
/// passing itself as `this`. Init/Shutdown/GetPosition/SetPosition/GetBoundingBox come from `$t`'s inherent `occ_init`,
/// `occ_shutdown`, `occ_get_position`, `occ_set_position` and `occ_get_bounding_box` (the usual
/// overrides). `kind { fn as_foo_occupant(&self) -> ... }` adds the typed accessors the class answers.
#[macro_export]
macro_rules! sc4_occupant_impl {
    ($t:ty, $base:ident $(, self_handle $me:ident)? $(, kind { $($kind:tt)* })?) => {
        impl ::av_iface::OccupantInterface for $t {
            // the typed `as_*` accessors this kind of occupant answers
            $($($kind)*)?
            // a converted class (COM pass 3) gives its `Rc` from its self handle
            $(fn self_occupant(&self) -> Option<::std::rc::Rc<dyn ::av_iface::OccupantInterface>> {
                self.$me.upgrade().map(|m| m as ::std::rc::Rc<dyn ::av_iface::OccupantInterface>)
            })?
            fn init(&self) -> bool { self.occ_init() }
            fn shutdown(&self) -> bool { self.occ_shutdown() }
            fn is_initialized(&self) -> bool { self.$base.is_initialized() }
            fn as_property_holder(&self) -> Option<::std::rc::Rc<dyn ::av_iface::PropertyHolderInterface>> { self.$base.as_property_holder() }
            fn get_type(&self) -> u32 { self.$base.get_type() }
            fn get_position(&self, out_position: &mut [f32; 3]) { self.occ_get_position(out_position) }
            fn set_position(&self, vector: &[f32; 3]) { self.occ_set_position(vector) }
            fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) { self.occ_get_bounding_box(out_min, out_max) }
            fn get_bounding_city_cells(&self, out_rect: &mut ::av_iface::GridRect<i32>) { self.$base.get_bounding_city_cells(self, out_rect) }
            fn set_removal_flags(&self, removal_flags: i32) { self.$base.set_removal_flags(removal_flags) }
            fn unset_removal_flags(&self, value: i32) { self.$base.unset_removal_flags(value) }
            fn can_remove(&self, remove: i32) -> bool { self.$base.can_remove(remove) }
            fn post_occupant_message(&self, msg_arg: u32, msg_data: u32) { self.$base.post_occupant_message(self, msg_arg, msg_data) }
            fn get_highlight(&self) -> i32 { self.$base.get_highlight() }
            fn set_highlight(&self, highlight: i32, highlight_flag: bool) { self.$base.set_highlight(self, highlight, highlight_flag) }
            fn set_visibility(&self, visible: bool, show_flag: bool) { self.$base.set_visibility(self, visible, show_flag) }
            fn get_placeable_object(&self) -> Option<::std::rc::Rc<dyn ::av_iface::PlaceableObject3DInterface>> { self.$base.get_placeable_object() }
            fn get_or_create_placeable_object(&self) -> Option<::std::rc::Rc<dyn ::av_iface::PlaceableObject3DInterface>> { self.$base.get_or_create_placeable_object() }
            fn set_placeable_object(&self, sc43_d_placeable_object: Option<&::std::rc::Rc<dyn ::av_iface::PlaceableObject3DInterface>>) { self.$base.set_placeable_object(sc43_d_placeable_object) }
            fn is_occupant_group(&self, occupant_group: u32) -> bool { self.$base.is_occupant_group(self, occupant_group) }
            fn add_occupant_group(&self, group: u32) { self.$base.add_occupant_group(self, group) }
            fn get_occupant_groups(&self, out_values: &mut ::std::collections::BTreeSet<u32>) -> bool { self.$base.get_occupant_groups(self, out_values) }
            fn get_occupant_manager_b_box(&self, out_values: &mut [u8; 4]) -> bool { self.$base.get_occupant_manager_b_box(out_values) }
            fn set_occupant_manager_b_box(&self, values: &[u8; 4]) { self.$base.set_occupant_manager_b_box(values) }
            fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool { self.$base.get_lot_tag(out_lot_tag) }
            fn set_lot_tag(&self, lot_tag: u32) { self.$base.set_lot_tag(lot_tag) }
            fn set_flag(&self, flag_bits: u32) { self.$base.set_flag(self, flag_bits) }
            fn set_all_flags(&self, all_flags: u32) { self.$base.set_all_flags(all_flags) }
            fn clear_flag(&self, value: u32) { self.$base.clear_flag(self, value) }
            fn is_flag_set(&self, flag_set: u32) -> bool { self.$base.is_flag_set(flag_set) }
            fn get_flags(&self) -> u32 { self.$base.get_flags() }
            fn creation_serial(&self) -> u64 { self.$base.creation_serial() }
        }
    };
}

/// A standalone Occupant (the base's own GetPosition/SetPosition/GetBoundingBox).
pub struct OccupantObject {
    pub occ: Occupant,
    me: Weak<OccupantObject>,
}

impl OccupantObject {
    /// Creates a new occupant.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| OccupantObject { occ: Occupant::new(), me: me.clone() })
    }
    fn occ_init(&self) -> bool {
        self.occ.init(self)
    }
    fn occ_shutdown(&self) -> bool {
        self.occ.shutdown(self)
    }
    fn occ_get_position(&self, p: &mut [f32; 3]) {
        self.occ.get_position(p);
    }
    fn occ_set_position(&self, p: &[f32; 3]) {
        self.occ.set_position(p);
    }
    fn occ_get_bounding_box(&self, a: &mut [f32; 3], b: &mut [f32; 3]) {
        self.occ.get_bounding_box(a, b);
    }
}

impl Object for OccupantObject {
    // Declares the COM interfaces this occupant exposes through query-interface.
    framework::interfaces! { OccupantObject {
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn ExemplarPropertyHolderInterface => |o| o.occ.exemplar_holder_face(),
        dyn PropertyHolderInterface => |o| o.occ.property_holder_face(),
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // The reference count belongs to the occupant itself: add_ref and release act on it, and it is finally released when the count reaches zero. Every occupant class forwards its count operations here.
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            framework::refcount::Op::Release => self.occ.release(),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

impl Serializable for OccupantObject {
    fn write(&self, s: &dyn OStream) -> bool {
        self.occ.write(self, s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        self.occ.read(s)
    }
    framework::gzclsid! {
        /// Returns the occupant's COM class ID.
        return CLSID_OCCUPANT
    }
}

crate::sc4_occupant_impl!(OccupantObject, occ, self_handle me);

#[cfg(test)]
mod tests_creation_serial;

#[cfg(test)]
mod tests_group_no_alloc;

#[cfg(test)]
mod tests_init_shutdown_messages;

#[cfg(test)]
mod tests_placeable_object_reference;

/// The base occupant has no position of its own. The occupant manager's cell box is derived from the position, so a
/// shift resets it to "unset" and the occupant manager computes it again when the occupant is inserted.
impl av_iface::world_translate::WorldTranslate for Occupant {
    fn translate_world(&self, _dx_cells: i32, _dz_cells: i32) {
        self.om_bbox.set([0xff, 0, 0, 0]);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn shift_resets_the_manager_box() {
        let o = Occupant::new();
        o.set_occupant_manager_b_box(&[3, 4, 5, 6]);
        o.translate_world(64, 64);
        let mut b = [0u8; 4];
        assert!(!o.get_occupant_manager_b_box(&mut b));
    }

    #[test]
    fn shift_keeps_an_unset_box_unset() {
        let o = Occupant::new();
        o.translate_world(-1, 2);
        let mut b = [0u8; 4];
        assert!(!o.get_occupant_manager_b_box(&mut b));
    }
}
