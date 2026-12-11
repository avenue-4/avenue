//! Building occupant record. Fields: the base occupant (whose reference count the class's `AddRef` and Release use), building type, bounding box min and max as 3-float vectors, orientation, the lit flag (bit 0), and completion percent.
//! Memory management is left to Rust: the `Rc` allocates the record and its last drop frees it.

use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::{Rc, Weak};

use ::av_lib::occupant::Occupant;
use av_iface::*;
use framework::cast::*;
use framework::message2::{Message2 as Msg2, MessageRef, MessageServer2Interface, StandardMessage};

/// Returns this class's class ID.
pub const CLSID_BUILDING_OCCUPANT: u32 = 0xa9bd_882d;
/// Message type posted when the lit state changes.
pub const MSG_BUILDING_LIT_CHANGED: u32 = <msg::OccupantLitChanged as MessageId>::ID;
/// The user-given name property (-1986331731, SetName/GetName).
pub const PROP_USER_NAME: u32 = 0x899a_fbad;
/// The exemplar's name key property `GetName` tries second (-1975424359).
pub const PROP_ITEM_NAME_KEY: u32 = 0x8a41_6a99;
/// The exemplar name property `GetName` falls back to (32).
pub const PROP_EXEMPLAR_NAME: u32 = 0x20;
/// The occupant message `SetName` posts (-1712385723).
pub const MSG_OCCUPANT_CHANGED: u32 = <msg::OccupantChanged as MessageId>::ID;

/// Occupant type stored in the base occupant record for buildings.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
/// Serialization version (Write's SetUint16(2), Read checks it).
pub const BUILDING_OCCUPANT_VERSION: u16 = 2;
/// The occupant messages `PostOccupantMessage` forwards: 0x99ef1142/0x99ef1143 (`(t | 1) ==
/// -1712385725`).
pub const MSG_OCCUPANT_FORWARD_A: u32 = <av_api::msg::OccupantInserted as av_api::msg::MessageId>::ID;
pub const MSG_OCCUPANT_FORWARD_B: u32 = <av_api::msg::OccupantRemoved as av_api::msg::MessageId>::ID;
/// What they become (-1953813267 for 0x99ef1142, -1953813266 for 0x99ef1143).
pub const MSG_BUILDING_FORWARD_A: u32 = 0x8b8b_2ced;
pub const MSG_BUILDING_FORWARD_B: u32 = 0x8b8b_2cee;

/// Density of zone types 1..=9, checked by the `convert_zone_to_density` test.
pub const ZONE_TO_DENSITY: [u32; 9] = [1, 2, 3, 1, 2, 3, 3, 3, 3];

/// Maps a zone type to its density: `zone - 1` indexes the table when it is in 1..=9; otherwise the result is 0.
pub fn convert_zone_to_density(zone: u32) -> u32 {
    let i = zone.wrapping_sub(1);
    if i <= 8 { ZONE_TO_DENSITY[i as usize] } else { 0 }
}

/// BuildingOccupant.
pub struct BuildingOccupant {
    /// The shared occupant base.
    pub occ: Occupant,
    /// Self handle: `init`/`do_message` are interface methods called through `&dyn` that hand the occupant
    /// to the message server (`me()`), so no `Rc` reaches them (docs/ARCHITECTURE.md "COM in the port").
    me: Weak<BuildingOccupant>,
    building_type: Cell<u32>,
    /// The minimum corner of the bounding box.
    bbox_min: Cell<[f32; 3]>,
    /// The maximum corner of the bounding box.
    bbox_max: Cell<[f32; 3]>,
    orientation: Cell<u8>,
    /// Bit 0 is set when the building is lit.
    lit_flags: Cell<u8>,
    completion: Cell<Percentage>,
}

/// `SL::spMS2` as a MessageServer2Interface.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Reads a string property from a property holder. Returns false if the property is absent; otherwise gets its string value.
fn get_property_string(h: &dyn PropertyHolderInterface, id: u32, out: &mut EngineString) -> bool {
    match h.get_property(id) {
        Some(p) => {
            p.get_property_value().get_val_string(out);
            true
        }
        None => false,
    }
}

impl BuildingOccupant {
    /// Builds a building occupant: the base occupant is built, the type, bounding box, orientation and lit fields are zeroed, completion is set to 1.0, and the occupant type is set to 0x278128a0.
    pub fn new() -> Rc<Self> {
        let s = Self::new_blank();
        s.completion.set(Percentage(f32::from_bits(0x3f80_0000)));
        s.occ.set_type(OCCUPANT_TYPE_BUILDING);
        s
    }

    /// Creates the object with the fields zeroed and the base occupant built. Unlike `new`, it does not set the occupant type or the completion default.
    pub fn new_blank() -> Rc<Self> {
        Rc::new_cyclic(|me| BuildingOccupant {
            occ: Occupant::new(),
            me: me.clone(),
            building_type: Cell::new(0),
            bbox_min: Cell::new([0.0; 3]),
            bbox_max: Cell::new([0.0; 3]),
            orientation: Cell::new(0),
            lit_flags: Cell::new(0),
            completion: Cell::new(Percentage(0.0)),
        })
    }

    fn me(&self) -> Rc<BuildingOccupant> {
        self.me.upgrade().expect("cSC4BuildingOccupant used after its last Rc")
    }

    /// The lit byte, held in `lit_flags`.
    pub fn lit_byte(&self) -> u8 {
        self.lit_flags.get()
    }

    /// Returns the position: x and z are the centers of the bounding box, and y is its bottom.
    pub fn occ_get_position(&self, p: &mut [f32; 3]) {
        let (a, b) = (self.bbox_min.get(), self.bbox_max.get());
        p[0] = (a[0] + b[0]) * 0.5f32;
        p[1] = a[1];
        p[2] = (a[2] + b[2]) * 0.5f32;
    }

    /// Moves the bounding box to the given position while keeping its size, using the same convention as `occ_get_position`.
    pub fn occ_set_position(&self, p: &[f32; 3]) {
        let (mut a, mut b) = (self.bbox_min.get(), self.bbox_max.get());
        let hx = (b[0] - a[0]) * 0.5f32;
        let h = b[1] - a[1];
        let hz = (b[2] - a[2]) * 0.5f32;
        a[0] = p[0] - hx;
        b[0] = hx + p[0];
        a[1] = p[1];
        b[1] = h + p[1];
        a[2] = p[2] - hz;
        b[2] = hz + p[2];
        self.bbox_min.set(a);
        self.bbox_max.set(b);
    }

    /// Returns the bounding box minimum and maximum corners.
    pub fn occ_get_bounding_box(&self, min: &mut [f32; 3], max: &mut [f32; 3]) {
        *min = self.bbox_min.get();
        *max = self.bbox_max.get();
    }

    /// Posts the base occupant message. Then, for message IDs 0x99ef1142 and 0x99ef1143, posts the replacement IDs 0x8b8b2ced and 0x8b8b2cee in a new standard message. That message carries this occupant as its void and unknown pointers, bit 4 of the flags as data2, the building type as data3, and the given data as data4. It is posted on the message server 2, which is taken from the global service locator when the cached pointer is null.
    pub fn building_post_occupant_message(&self, msg_type: u32, extra_data: u32) {
        let this: &dyn OccupantInterface = self;
        self.occ.post_occupant_message(this, msg_type, extra_data);
        if msg_type | 1 != MSG_OCCUPANT_FORWARD_B {
            return;
        }
        // The message server is read directly from the global service locator. It is expected to be present, and the code panics if it is missing.
        let ms2 = ms2().expect("cSC4Occupant::mspMessageServer2 null (the original crashes)");
        let m = StandardMessage::new();
        let mm: &dyn Msg2 = &*m;
        mm.set_type(if msg_type == MSG_OCCUPANT_FORWARD_A { MSG_BUILDING_FORWARD_A } else { MSG_BUILDING_FORWARD_B });
        mm.set_data(1, std::ptr::from_ref::<dyn OccupantInterface>(this).cast::<()>() as u64);
        mm.set_unknown(Some(av_iface::occupant_handle(self.me())));
        mm.set_data(2, u64::from(this.is_flag_set(4)));
        mm.set_data(3, u64::from(this.get_type()));
        mm.set_data(4, u64::from(extra_data));
        let msg: MessageRef = m;
        ms2.message_post(&msg, false);
    }
}

impl Drop for BuildingOccupant {
    /// Drop does nothing extra; dropping the base occupant field releases it.
    fn drop(&mut self) {}
}

// The `_ =>` arm of the COM macro returns, so the macro's `None` tail is unreachable.
#[allow(unreachable_code)]
impl Object for BuildingOccupant {
    // Typed query for the building-occupant interface returns this object without incrementing the count. All other interfaces are delegated to the base occupant. The reference count is the base's, and when its last release happens, Shutdown runs.
    framework::interfaces! { BuildingOccupant {
        dyn BuildingOccupantInterface,
        _ id => |o, iid| o.occ.query_face_with(iid, o.clone() as Rc<dyn OccupantInterface>, o.clone() as Rc<dyn Serializable>),
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Increments the base occupant's reference count and returns the new value.
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            // A count of 2 or more is decremented and returned. Otherwise Shutdown runs and 0 is returned; the last drop of the `Rc` performs the deletion.
            framework::refcount::Op::Release => {
                if self.occ.ref_count() >= 2 {
                    return self.occ.release();
                }
                OccupantInterface::shutdown(self);
                0
            }
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

impl Serializable for BuildingOccupant {
    /// Writes the record to the stream: version 2 as u16, then the base occupant data, the building type as u32, the lit byte as u8, the bounding box min and max, the orientation as i8, and the completion as a float. Returns true if the stream reports no error.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(BUILDING_OCCUPANT_VERSION);
        if !self.occ.write(self, s) {
            return false;
        }
        s.set_uint32(self.building_type.get());
        s.set_uint8(self.lit_flags.get());
        let (a, b) = (self.bbox_min.get(), self.bbox_max.get());
        ::av_lib::load_save_help::write_s3d_vector3(s, &Vector3 { x: a[0], y: a[1], z: a[2] });
        ::av_lib::load_save_help::write_s3d_vector3(s, &Vector3 { x: b[0], y: b[1], z: b[2] });
        s.set_sint8(self.orientation.get().cast_signed());
        s.set_float32(self.completion.get().0);
        !s.get_error()
    }
    /// Reads the record from the stream. The version must be 2. Then the base occupant data is read, followed by the same fields as Write. The completion is read into a local initialised to 0.0.
    fn read(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != BUILDING_OCCUPANT_VERSION {
            return false;
        }
        if !self.occ.read(s) {
            return false;
        }
        let mut t = self.building_type.get();
        s.get_uint32(&mut t);
        self.building_type.set(t);
        let mut f = self.lit_flags.get();
        s.get_uint8(&mut f);
        self.lit_flags.set(f);
        let (a, b) = (self.bbox_min.get(), self.bbox_max.get());
        let mut va = Vector3 { x: a[0], y: a[1], z: a[2] };
        let mut vb = Vector3 { x: b[0], y: b[1], z: b[2] };
        ::av_lib::load_save_help::read_s3d_vector3(s, &mut va);
        self.bbox_min.set([va.x, va.y, va.z]);
        ::av_lib::load_save_help::read_s3d_vector3(s, &mut vb);
        self.bbox_max.set([vb.x, vb.y, vb.z]);
        let mut o = self.orientation.get().cast_signed();
        s.get_sint8(&mut o);
        self.orientation.set(o.cast_unsigned());
        let mut c = 0.0f32;
        s.get_float32(&mut c);
        self.completion.set(Percentage(c));
        !s.get_error()
    }
    framework::gzclsid! {
        /// Returns this class's class ID.
        return CLSID_BUILDING_OCCUPANT
    }
}

impl BuildingOccupantInterface for BuildingOccupant {
    /// Returns the base occupant as a shared occupant handle.
    fn as_occupant(&self) -> Rc<dyn OccupantInterface> {
        self.me()
    }
    /// Returns the building type.
    fn get_building_type(&self) -> i32 {
        self.building_type.get().cast_signed()
    }
    /// Sets the building type.
    fn set_building_type(&self, new_building_type: u32) {
        self.building_type.set(new_building_type);
    }
    /// Returns the building age, which is always 0 here.
    fn get_building_age(&self) -> i32 {
        0
    }
    /// Building age is not stored, so setting it does nothing.
    fn set_building_age(&self, _a0: i32) {}
    /// Sets the bounding box minimum and maximum corners.
    fn set_bounding_box(&self, min_corner: &[f32; 3], max_corner: &[f32; 3]) {
        self.bbox_min.set(*min_corner);
        self.bbox_max.set(*max_corner);
    }
    /// Returns the completion percentage.
    fn get_completion_percent(&self) -> Percentage {
        self.completion.get()
    }
    /// Sets the completion percentage.
    fn set_completion_percent(&self, percent: &Percentage) {
        self.completion.set(*percent);
    }
    /// Returns the building profile for this type from the building development simulator. If the simulator is unavailable, returns a default empty record.
    fn get_building_profile(&self) -> Rc<BuildingOccupant_BuildingProfile> {
        match ctx().try_building_development_sim() {
            Some(sim) => sim.get_building_profile(self.building_type.get()),
            None => Rc::new(BuildingOccupant_BuildingProfile::default()),
        }
    }
    /// Returns the building name for this type from the simulator, or an empty string if there is no simulator.
    fn get_building_name(&self) -> EngineString {
        match ctx().try_building_development_sim() {
            Some(sim) => sim.get_building_name(self.building_type.get()),
            None => EngineString::new(),
        }
    }
    /// Returns the exemplar name for this type from the simulator, or an empty string if there is no simulator.
    fn get_exemplar_name(&self) -> EngineString {
        match ctx().try_building_development_sim() {
            Some(sim) => sim.get_exemplar_name(self.building_type.get()),
            None => EngineString::new(),
        }
    }
    /// Returns the orientation, sign-extended.
    fn get_orientation(&self) -> i32 {
        i32::from(self.orientation.get().cast_signed())
    }
    /// Sets the orientation, clamped to 0..=3. Always returns true.
    fn set_orientation(&self, orientation: i32) -> bool {
        let v = orientation.max(0);
        self.orientation.set(if v >= 3 { 3 } else { v.trunc::<u8>() });
        true
    }
    /// Returns whether the lit flag (bit 0) is set.
    fn is_lit(&self) -> bool {
        self.lit_flags.get() & 1 != 0
    }
    /// Sets the lit flag. A change posts a standard message of type 165208246 that carries this occupant, sent through the message server 2 from the global service locator with `MessagePost(msg, false)`.
    fn set_lit(&self, lit: bool) {
        if (self.lit_flags.get() & 1) ^ u8::from(lit) != 1 {
            return;
        }
        self.lit_flags.set(self.lit_flags.get() ^ 1);
        let ms2 = ms2().expect("SL::spMS2 null (the original crashes)");
        ms2.post(&msg::OccupantLitChanged { occupant: Some(self.as_occupant()) }, false);
    }
    /// Sets the user name in the name property: updates the existing property value, or adds the property if it is missing. Then posts the occupant-changed message with data 0.
    fn set_name(&self, out_name: &mut EngineString) {
        let h: &dyn PropertyHolderInterface = &**self.occ.holder();
        match h.get_property(PROP_USER_NAME) {
            None => h.add_property_string(PROP_USER_NAME, out_name, false),
            Some(p) => p.get_property_value().set_val_string(out_name),
        }
        self.building_post_occupant_message(MSG_OCCUPANT_CHANGED, 0);
    }
    /// Returns the user name property if it is set. Otherwise it loads the exemplar string 0x8a416a99 from the holder, and if that is absent, returns the exemplar name property (0x20).
    fn get_name(&self, out_name: &mut EngineString) -> bool {
        let holder = self.occ.holder().clone();
        if get_property_string(&*holder, PROP_USER_NAME, out_name) {
            return true;
        }
        let h: Rc<dyn PropertyHolderInterface> = holder.clone();
        if ::av_lib::sl_string::load_exemplar_string_from_holder(out_name, Some(&h), PROP_ITEM_NAME_KEY, None) {
            return true;
        }
        get_property_string(&*holder, PROP_EXEMPLAR_NAME, out_name)
    }
}

impl OccupantInterface for BuildingOccupant {
    fn as_building_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::BuildingOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::BuildingOccupantInterface>)
    }
    /// Returns a handle to this object as an occupant. Posting messages from `&self` (as Init and Shutdown do) needs it, and querying through `&self` does not provide it. Without it, posting from Init and Shutdown would fail.
    fn self_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>)
    }
    /// Initialises the occupant once. If it is already initialised, returns true. Otherwise initialises the base occupant and returns true.
    fn init(&self) -> bool {
        if self.is_initialized() {
            return true;
        }
        self.occ.init(self);
        true
    }
    /// Shuts the occupant down by delegating to the base occupant's shutdown, which lives in the embedded base sub-object.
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
    fn set_position(&self, position: &[f32; 3]) {
        self.occ_set_position(position);
    }
    fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
        self.occ_get_bounding_box(out_min, out_max);
    }
    fn get_bounding_city_cells(&self, out_rect: &mut GridRect<i32>) {
        self.occ.get_bounding_city_cells(self, out_rect);
    }
    framework::delegate! { to self.occ;
        fn set_removal_flags(&self, removal_flags: i32);
        fn unset_removal_flags(&self, removal_flags: i32);
        fn can_remove(&self, remove_flag: i32) -> bool;
    }
    fn post_occupant_message(&self, message_type: u32, message_data: u32) {
        self.building_post_occupant_message(message_type, message_data);
    }
    fn get_highlight(&self) -> i32 {
        self.occ.get_highlight()
    }
    fn set_highlight(&self, highlight: i32, highlighted: bool) {
        self.occ.set_highlight(self, highlight, highlighted);
    }
    fn set_visibility(&self, visible: bool, selectable: bool) {
        self.occ.set_visibility(self, visible, selectable);
    }
    framework::delegate! { to self.occ;
        fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        /// Uses the base occupant's get-or-create placeable object behaviour; this type does not override it.
        fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>>;
        fn set_placeable_object(&self, placeable_object: Option<&Rc<dyn PlaceableObject3DInterface>>);
    }
    framework::delegate! { to self.occ, hooks self;
        fn is_occupant_group(&self, occupant_group: u32) -> bool;
        fn add_occupant_group(&self, occupant_group: u32);
        fn get_occupant_groups(&self, out_groups: &mut BTreeSet<u32>) -> bool;
    }
    framework::delegate! { to self.occ;
        fn get_occupant_manager_b_box(&self, out_box: &mut [u8; 4]) -> bool;
        fn set_occupant_manager_b_box(&self, values: &[u8; 4]);
        fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool;
        fn set_lot_tag(&self, lot_tag: u32);
    }
    fn set_flag(&self, flag_bits: u32) {
        self.occ.set_flag(self, flag_bits);
    }
    fn set_all_flags(&self, all_flags: u32) {
        self.occ.set_all_flags(all_flags);
    }
    fn clear_flag(&self, flag_bits: u32) {
        self.occ.clear_flag(self, flag_bits);
    }
    fn is_flag_set(&self, flag_bits: u32) -> bool {
        self.occ.is_flag_set(flag_bits)
    }
    fn get_flags(&self) -> u32 {
        self.occ.get_flags()
    }
    fn creation_serial(&self) -> u64 {
        self.occ.creation_serial()
    }
}

/// Lower crates call this static side directly: zone development calls the zone-to-density conversion, and the building development simulator constructs new occupants. Because the simulator sits below the app in the crate graph, the app stores this in the static slot at boot (`ctx().set_building_occupant_statics`, `app::statics`).
pub struct BuildingOccupantStatics;

impl av_iface::BuildingOccupantStaticsInterface for BuildingOccupantStatics {
    /// Converts the given zone type to the density value used for occupants.
    fn convert_zone_to_density(&self, zone: ZoneManager_ZoneType) -> u32 {
        convert_zone_to_density(zone.0)
    }
    /// Allocates a 144-byte occupant and constructs it in place.
    fn new_building_occupant(&self) -> Rc<dyn BuildingOccupantInterface> {
        BuildingOccupant::new()
    }
}

#[cfg(test)]
mod tests_install;

/// Moves the bounding box in x and z; the position is derived from it. Heights, the type, the orientation and the
/// lit and completion state stay. The base occupant resets its cached cell box.
impl av_iface::world_translate::WorldTranslate for BuildingOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        let (mut a, mut b) = (self.bbox_min.get(), self.bbox_max.get());
        a[0] += dx;
        a[2] += dz;
        b[0] += dx;
        b[2] += dz;
        self.bbox_min.set(a);
        self.bbox_max.set(b);
        self.occ.translate_world(dx_cells, dz_cells);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn building_lands_at_300_with_a_valid_box() {
        let b = BuildingOccupant::new();
        // A building on cells (44, 44)..(47, 47) of a source tile.
        b.bbox_min.set([704.0, 3.0, 704.0]);
        b.bbox_max.set([768.0, 40.0, 768.0]);
        b.occ.set_occupant_manager_b_box(&[44, 44, 47, 47]);
        b.translate_world(256, 256);
        let (mut lo, mut hi) = ([0.0; 3], [0.0; 3]);
        b.occ_get_bounding_box(&mut lo, &mut hi);
        assert_eq!(lo, [704.0 + 4096.0, 3.0, 704.0 + 4096.0]);
        assert_eq!(hi, [768.0 + 4096.0, 40.0, 768.0 + 4096.0]);
        assert!(lo[0] < hi[0] && lo[1] < hi[1] && lo[2] < hi[2]);
        assert!(lo[0] / 16.0 >= 300.0 && lo[2] / 16.0 >= 300.0);
        let mut p = [0.0; 3];
        b.occ_get_position(&mut p);
        assert_eq!(p, [736.0 + 4096.0, 3.0, 736.0 + 4096.0]);
        let mut cells = [0u8; 4];
        assert!(!b.occ.get_occupant_manager_b_box(&mut cells));
        assert_eq!(b.building_type.get(), 0);
    }
}
