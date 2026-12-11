//! Flora occupant: a port of the flora occupant type, holding the base occupant, flora type, lot tag, position, birth and last seeding dates, a reference to its static flora data, and a state and orientation byte.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::{Rc, Weak};

use crate::flora_simulator::StaticFloraData as FloraData;
use ::av_lib::load_save_help::{read_s3d_vector3, write_s3d_vector3};
use ::av_lib::occupant::Occupant;
use av_iface::*;
use framework::cast::*;

/// Returns the class ID of this occupant type.
pub const CLSID_FLORA_OCCUPANT: u32 = 0xa9c0_5c85;
/// A second interface ID that the query-interface entry point also accepts for this type.
pub const IID_FLORA_OCCUPANT_ALT: u32 = 0xc83d_d057;
/// The occupant type stored by the constructor.
pub const OCCUPANT_TYPE_FLORA: u32 = 0x7475_8926;
/// Format version written first in the serialized data and required when reading it back.
pub const FLORA_OCCUPANT_VERSION: u16 = 3;

/// FloraOccupant.
pub struct FloraOccupant {
    /// The base occupant.
    pub occ: Occupant,
    flora_type: Cell<u32>,
    /// The lot tag (0xffffffff = none).
    lot_tag: Cell<u32>,
    /// The 3D vector.
    position: Cell<Vector3>,
    birth_date: Cell<u32>,
    last_seeding_date: Cell<u32>,
    /// The static flora data. Its reference count includes this reference.
    data: RefCell<Option<Rc<FloraData>>>,
    state: Cell<i8>,
    orientation: Cell<u8>,
    /// Self handle: `as_occupant` and `self_occupant` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<FloraOccupant>,
}

impl FloraOccupant {
    /// Creates the base occupant with flora type 0, no static flora data, state and orientation 0, and position and date fields zeroed. The type tag is set and flag bit 8 is on. The constructor does not initialise the lot tag, which is 0 here.
    pub fn new() -> Rc<Self> {
        let occ = Occupant::new();
        occ.set_type(OCCUPANT_TYPE_FLORA);
        occ.set_all_flags(occ.get_flags() | 8);
        Rc::new_cyclic(|me| FloraOccupant {
            occ,
            flora_type: Cell::new(0),
            lot_tag: Cell::new(0),
            position: Cell::new(Vector3 { x: 0.0, y: 0.0, z: 0.0 }),
            birth_date: Cell::new(0),
            last_seeding_date: Cell::new(0),
            data: RefCell::new(None),
            state: Cell::new(0),
            orientation: Cell::new(0),
            me: me.clone(),
        })
    }

    /// Stores the data the way the original setter does (reference count + 1), but without
    /// the holder's `set_default_exemplar` call (seam for the box tests: the driver writes
    /// the `data` field directly).
    pub fn set_static_flora_data_raw(&self, d: Option<Rc<FloraData>>) {
        if let Some(d) = &d {
            d.ref_count.set(d.ref_count.get() + 1);
        }
        let old = self.data.replace(d);
        if let Some(old) = old {
            old.release();
        }
    }

    /// Sets the static flora data. Setting the same pointer again does nothing. Otherwise the new data's reference count is incremented, the old data is released, and the default exemplar is updated to the new data's exemplar, or cleared if there is none.
    pub fn set_static_flora_data_impl(&self, d: Option<Rc<FloraData>>) {
        let same = match (&*self.data.borrow(), &d) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if let Some(d) = &d {
            d.ref_count.set(d.ref_count.get() + 1);
        }
        let old = self.data.borrow_mut().take();
        if let Some(old) = old {
            old.release();
        }
        // The exemplar the data holds (an `Rc<dyn ISCResExemplar>` in the box).
        let ex = d.as_ref().and_then(|d| d.exemplar.clone());
        *self.data.borrow_mut() = d;
        ExemplarPropertyHolderInterface::set_default_exemplar(&**self.occ.holder(), ex.as_ref());
    }

    /// Returns the stored position.
    fn occ_get_position(&self, p: &mut [f32; 3]) {
        let v = self.position.get();
        *p = [v.x, v.y, v.z];
    }

    /// Stores the given position.
    fn occ_set_position(&self, p: &[f32; 3]) {
        self.position.set(Vector3 { x: p[0], y: p[1], z: p[2] });
    }

    /// Returns the bounding box. If no static flora data is attached, it is first loaded from the flora simulator for this flora type. The radius and height come from that data, or default to 1 if none is available. The box spans from x minus the radius to x plus the radius, from y up to y plus the height, and from z minus the radius to z plus the radius.
    fn occ_get_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        if self.data.borrow().is_none() {
            let fs = ctx().flora_sim();
            let d = fs.get_static_flora_data(self.flora_type.get());
            FloraOccupantInterface::set_static_flora_data(self, d.as_ref());
        }
        let (r, h) = match &*self.data.borrow() {
            Some(d) => (d.float_38, d.float_44),
            None => (1.0f32, 1.0f32),
        };
        let p = self.position.get();
        lo[0] = p.x - r;
        lo[1] = p.y;
        lo[2] = p.z - r;
        hi[0] = p.x + r;
        hi[1] = h + p.y;
        hi[2] = r + p.z;
    }

    /// Writes version 3. If the base occupant writes successfully, also writes the flora type, position, birth date, last seeding date, state, orientation and lot tag. Returns true when the stream has no error.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(FLORA_OCCUPANT_VERSION);
        if self.occ.write(self, s) {
            s.set_uint32(self.flora_type.get());
            write_s3d_vector3(s, &self.position.get());
            s.set_uint32(self.birth_date.get());
            s.set_uint32(self.last_seeding_date.get());
            s.set_sint8(self.state.get());
            s.set_uint8(self.orientation.get());
            s.set_uint32(self.lot_tag.get());
        }
        !s.get_error()
    }

    /// Reads the data, returning false unless the version is 3. If the base occupant reads successfully, reads the fields in the same order they were written. Returns true when the stream has no error. A version that fails to read is treated as 0.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != FLORA_OCCUPANT_VERSION {
            return false;
        }
        if self.occ.read(s) {
            let mut v = self.flora_type.get();
            s.get_uint32(&mut v);
            self.flora_type.set(v);
            let mut p = self.position.get();
            read_s3d_vector3(s, &mut p);
            self.position.set(p);
            let mut v = self.birth_date.get();
            s.get_uint32(&mut v);
            self.birth_date.set(v);
            let mut v = self.last_seeding_date.get();
            s.get_uint32(&mut v);
            self.last_seeding_date.set(v);
            let mut st = self.state.get();
            s.get_sint8(&mut st);
            self.state.set(st);
            let mut o = self.orientation.get();
            s.get_uint8(&mut o);
            self.orientation.set(o);
            let mut v = self.lot_tag.get();
            s.get_uint32(&mut v);
            self.lot_tag.set(v);
        }
        !s.get_error()
    }

    /// Returns the lot tag, or `None` when no tag is set.
    pub fn lot_tag_value(&self) -> Option<u32> {
        let v = self.lot_tag.get();
        (v != u32::MAX).then_some(v)
    }

    /// Stores the lot tag.
    pub fn set_lot_tag_impl(&self, t: u32) {
        self.lot_tag.set(t);
    }
}

impl Drop for FloraOccupant {
    /// Releases and clears the static flora data, then drops the base occupant.
    fn drop(&mut self) {
        if let Some(d) = self.data.get_mut().take() {
            d.release();
        }
    }
}

impl OccupantInterface for FloraOccupant {
    fn as_flora_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::FloraOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::FloraOccupantInterface>)
    }
    fn self_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>)
    }
    fn init(&self) -> bool {
        self.occ.init(self)
    }
    fn shutdown(&self) -> bool {
        self.occ.shutdown(self)
    }
    framework::delegate! { to self.occ;
        fn is_initialized(&self) -> bool;
        fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>>;
        fn get_type(&self) -> u32;
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        self.occ_get_position(out_position);
    }
    fn set_position(&self, vector: &[f32; 3]) {
        self.occ_set_position(vector);
    }
    fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
        self.occ_get_bounding_box(out_min, out_max);
    }
    fn get_bounding_city_cells(&self, out_rect: &mut GridRect<i32>) {
        self.occ.get_bounding_city_cells(self, out_rect);
    }
    framework::delegate! { to self.occ;
        fn set_removal_flags(&self, flags: i32);
        fn unset_removal_flags(&self, flags: i32);
        fn can_remove(&self, removal_flags: i32) -> bool;
    }
    fn post_occupant_message(&self, msg_type: u32, msg_data: u32) {
        self.occ.post_occupant_message(self, msg_type, msg_data);
    }
    fn get_highlight(&self) -> i32 {
        self.occ.get_highlight()
    }
    fn set_highlight(&self, highlight: i32, highlight_on: bool) {
        self.occ.set_highlight(self, highlight, highlight_on);
    }
    fn set_visibility(&self, visible: bool, selectable: bool) {
        self.occ.set_visibility(self, visible, selectable);
    }
    framework::delegate! { to self.occ;
        fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        fn set_placeable_object(&self, placeable_object: Option<&Rc<dyn PlaceableObject3DInterface>>);
    }
    framework::delegate! { to self.occ, hooks self;
        fn is_occupant_group(&self, group: u32) -> bool;
        fn add_occupant_group(&self, group: u32);
        fn get_occupant_groups(&self, out_groups: &mut BTreeSet<u32>) -> bool;
    }
    framework::delegate! { to self.occ;
        fn get_occupant_manager_b_box(&self, out_box: &mut [u8; 4]) -> bool;
        fn set_occupant_manager_b_box(&self, box_values: &[u8; 4]);
    }
    /// Occupant-interface getter for the lot tag.
    fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool {
        match self.lot_tag_value() {
            Some(v) => {
                *out_lot_tag = v;
                true
            }
            None => false,
        }
    }
    /// Occupant-interface setter for the lot tag.
    fn set_lot_tag(&self, lot_tag: u32) {
        self.set_lot_tag_impl(lot_tag);
    }
    fn set_flag(&self, flag: u32) {
        self.occ.set_flag(self, flag);
    }
    fn set_all_flags(&self, all_flags: u32) {
        self.occ.set_all_flags(all_flags);
    }
    fn clear_flag(&self, flag: u32) {
        self.occ.clear_flag(self, flag);
    }
    framework::delegate! { to self.occ;
        fn is_flag_set(&self, flag: u32) -> bool;
        fn get_flags(&self) -> u32;
        fn creation_serial(&self) -> u64;
    }
}

impl Object for FloraOccupant {
    // Answers this type's own interface IDs with this object. All other IDs are forwarded to the base occupant, which handles the serializable, occupant, unknown and property-holder interfaces.
    framework::interfaces! { FloraOccupant {
        dyn FloraOccupantInterface,
        id IID_FLORA_OCCUPANT_ALT => |o| framework::answer!(dyn FloraOccupantInterface, Rc::clone(o)),
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn ExemplarPropertyHolderInterface => |o| o.occ.exemplar_holder_face(),
        dyn PropertyHolderInterface => |o| o.occ.property_holder_face(),
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Increments the reference count through the base occupant.
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            // Decrements the reference count through the base occupant.
            framework::refcount::Op::Release => self.occ.release(),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

impl Serializable for FloraOccupant {
    fn write(&self, s: &dyn OStream) -> bool {
        self.write_impl(s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_impl(s)
    }
    framework::gzclsid! {
        /// Returns the class ID.
        return CLSID_FLORA_OCCUPANT
    }
}

impl FloraOccupantInterface for FloraOccupant {
    fn as_serializable(self: Rc<Self>) -> Option<Rc<dyn Serializable>> {
        Some(self)
    }
    /// Returns the base occupant as an occupant interface.
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>)
    }
    /// Returns the flora type.
    fn get_flora_type(&self) -> i32 {
        self.flora_type.get().cast_signed()
    }
    /// Sets the flora type.
    fn set_flora_type(&self, flora_type: u32) {
        self.flora_type.set(flora_type);
    }
    /// Returns the birth date.
    fn get_birth_date(&self) -> i32 {
        self.birth_date.get().cast_signed()
    }
    /// Sets the birth date.
    fn set_birth_date(&self, birth_date: u32) {
        self.birth_date.set(birth_date);
    }
    /// Returns the last seeding date.
    fn get_last_seeding_date(&self) -> i32 {
        self.last_seeding_date.get().cast_signed()
    }
    /// Sets the last seeding date.
    fn set_last_seeding_date(&self, last_seeding_date: u32) {
        self.last_seeding_date.set(last_seeding_date);
    }
    /// Returns the state as a signed byte.
    fn get_state(&self) -> i32 {
        i32::from(self.state.get())
    }
    /// Stores the low byte of the state.
    fn set_state(&self, state: i32) {
        self.state.set(state.trunc::<i8>());
    }
    /// Returns the orientation as an unsigned byte.
    fn get_orientation(&self) -> i32 {
        i32::from(self.orientation.get())
    }
    /// Stores the low byte of the orientation.
    fn set_orientation(&self, orientation: u32) {
        self.orientation.set(orientation.trunc::<u8>());
    }
    /// Sets the static flora data from an optional reference.
    fn set_static_flora_data(&self, static_flora_data: Option<&Rc<StaticFloraData>>) {
        let d: Option<Rc<FloraData>> = static_flora_data.cloned();
        self.set_static_flora_data_impl(d);
    }
}

#[cfg(test)]
mod tests_flora_and_landfill;

/// Moves the position in x and z; the height and everything else stay. The base occupant resets its cached cell box.
impl av_iface::world_translate::WorldTranslate for FloraOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        let p = self.position.get();
        self.position.set(Vector3 { x: p.x + dx, y: p.y, z: p.z + dz });
        self.occ.translate_world(dx_cells, dz_cells);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn flora_lands_at_300_and_resets_the_box() {
        let f = FloraOccupant::new();
        f.position.set(Vector3 { x: 720.0, y: 5.0, z: 736.0 });
        f.occ.set_occupant_manager_b_box(&[45, 46, 45, 46]);
        f.translate_world(256, 256);
        let p = f.position.get();
        assert_eq!((p.x, p.y, p.z), (720.0 + 4096.0, 5.0, 736.0 + 4096.0));
        assert!(p.x / 16.0 >= 300.0 && p.z / 16.0 >= 300.0);
        let mut b = [0u8; 4];
        assert!(!f.occ.get_occupant_manager_b_box(&mut b));
    }
}
