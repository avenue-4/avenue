//! Landfill occupant: marks a landfill tile. It holds the embedded base occupant, the position, the bounding box (min x, y, z, then max x, y, z), the tile id, the orientation and an empty-landfill-tile flag.

use std::cell::Cell;
use std::rc::{Rc, Weak};

use ::av_lib::load_save_help::{read_s3d_vector3, write_s3d_vector3};
use ::av_lib::occupant::Occupant;
use av_iface::*;

/// The class id identifying this occupant type.
pub const CLSID_LANDFILL_OCCUPANT: u32 = 0x8a22_bebe;
/// Occupant type id stored on construction; landfill occupants use the landfill type.
pub const OCCUPANT_TYPE_LANDFILL: u32 = 0x6a11_bd2b;
/// Version written first in the serialized form and required when reading.
pub const LANDFILL_OCCUPANT_VERSION: u16 = 3;

/// LandfillOccupant.
pub struct LandfillOccupant {
    /// The base occupant data.
    pub occ: Occupant,
    /// The location.
    position: Cell<Vector3>,
    /// Minimum x, y, z, then maximum x, y, z.
    bbox: Cell<[f32; 6]>,
    /// The identifier of the tile.
    tile_id: Cell<u32>,
    orientation: Cell<i32>,
    empty_tile: Cell<bool>,
    /// Self handle: `as_occupant` and `self_occupant` hand out `this` and run through `&self` (no `Rc` reaches them).
    me: Weak<LandfillOccupant>,
}

/// Bounding box around a position: 8 units each way in x and z, and from the position up 16 in y.
fn landfill_bbox(p: Vector3) -> [f32; 6] {
    [p.x + -8.0f32, p.y, p.z + -8.0f32, p.x + 8.0f32, p.y + 16.0f32, p.z + 8.0f32]
}

impl LandfillOccupant {
    /// Creates an occupant with the given tile id and orientation. The position and bounding box start zeroed and the empty-tile flag starts false. The base occupant already holds the flag value that would be set here, so no flag is set.
    pub fn new(tile_id: u32, orientation: i32) -> Rc<Self> {
        let occ = Occupant::new();
        occ.set_type(OCCUPANT_TYPE_LANDFILL);
        let r = Rc::new_cyclic(|me| LandfillOccupant {
            occ,
            position: Cell::new(Vector3 { x: 0.0, y: 0.0, z: 0.0 }),
            bbox: Cell::new([0.0; 6]),
            tile_id: Cell::new(tile_id),
            orientation: Cell::new(orientation),
            empty_tile: Cell::new(false),
            me: me.clone(),
        });
        r.occ.set_flag(&*r, 4);
        r
    }

    /// Creates an occupant with the default tile id 0x02f10000 and orientation 0. As in [`Self::new`], the base flag step is skipped because it has no effect.
    pub fn new_com() -> Rc<Self> {
        Self::new(0x02f1_0000, 0)
    }

    /// The tile id in `tile_id` (for the tests and the landfill zone).
    pub fn tile_id(&self) -> u32 {
        self.tile_id.get()
    }

    /// Sets or clears the empty-landfill-tile flag. The landfill zone writes this flag directly when it creates the occupant.
    pub fn set_empty_landfill_tile(&self, empty: bool) {
        self.empty_tile.set(empty);
    }

    /// Initialises the base occupant.
    fn occ_init(&self) -> bool {
        self.occ.init(self)
    }

    /// Shuts down the base occupant.
    fn occ_shutdown(&self) -> bool {
        self.occ.shutdown(self)
    }

    /// Returns the stored position.
    fn occ_get_position(&self, p: &mut [f32; 3]) {
        let v = self.position.get();
        *p = [v.x, v.y, v.z];
    }

    /// Stores the position and rebuilds the bounding box from it: 8 units each way in x and z, and up 16 in y.
    fn occ_set_position(&self, p: &[f32; 3]) {
        let v = Vector3 { x: p[0], y: p[1], z: p[2] };
        self.position.set(v);
        self.bbox.set(landfill_bbox(v));
    }

    /// Returns the bounding box as its minimum and maximum corners.
    fn occ_get_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        let b = self.bbox.get();
        *lo = [b[0], b[1], b[2]];
        *hi = [b[3], b[4], b[5]];
    }

    /// Serializes the occupant. Writes version 3, then the base occupant data; if that fails, returns false immediately. Then writes the tile id, orientation, position and the empty-tile flag as a byte. Returns whether the stream reported no error.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(LANDFILL_OCCUPANT_VERSION);
        if !self.occ.write(self, s) {
            return false;
        }
        let empty = self.empty_tile.get();
        s.set_uint32(self.tile_id.get());
        s.set_sint32(self.orientation.get());
        write_s3d_vector3(s, &self.position.get());
        s.set_uint8(u8::from(empty));
        !s.get_error()
    }

    /// Deserializes the occupant. Rejects a version other than 3 or a failed base read. Otherwise reads the tile id, orientation, position and a flag byte, which sets the empty-tile flag when it equals 1. Rebuilds the bounding box from the position and returns whether the stream reported no error. Fields default to 0 if a read fails.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != LANDFILL_OCCUPANT_VERSION {
            return false;
        }
        if !self.occ.read(s) {
            return false;
        }
        let mut t = self.tile_id.get();
        s.get_uint32(&mut t);
        self.tile_id.set(t);
        let mut o = self.orientation.get();
        s.get_sint32(&mut o);
        self.orientation.set(o);
        let mut p = self.position.get();
        read_s3d_vector3(s, &mut p);
        self.position.set(p);
        let mut b = 0u8;
        s.get_uint8(&mut b);
        self.empty_tile.set(b == 1);
        self.bbox.set(landfill_bbox(p));
        !s.get_error()
    }

    /// Sets the tile id and returns the previous one. Setting the same id leaves everything unchanged. Otherwise the default exemplar is reached through the property holder's `GetDefaultExemplar` accessor, which is the only access path to it. Its reference count is held while its key is read into a zeroed key, the instance is replaced by the new id, and the key is written back.
    pub fn set_tile_id_impl(&self, id: u32) -> u32 {
        let old = self.tile_id.get();
        if old == id {
            return old;
        }
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        self.tile_id.set(id);
        let ex = self
            .occ
            .holder()
            .get_default_exemplar()
            .expect("cSC4LandfillOccupant::SetTileID: no default exemplar (the original crashes)");
        ex.get_key(&mut key);
        key.instance_id = id;
        ex.set_key(&key);
        old
    }
}

impl Drop for LandfillOccupant {
    /// Dropping the occupant only drops the base occupant, which happens automatically.
    fn drop(&mut self) {}
}

::av_lib::sc4_occupant_impl!(LandfillOccupant, occ, self_handle me, kind {
    fn as_landfill_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::LandfillOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::LandfillOccupantInterface>)
    }
});

impl Object for LandfillOccupant {
    // Supports the serializable, occupant, unknown and landfill-occupant interfaces. Any other interface is refused without forwarding to the base occupant, so the base's interfaces are not exposed.
    framework::interfaces! { LandfillOccupant {
        dyn Serializable,
        dyn Object,
        dyn OccupantInterface,
        dyn LandfillOccupantInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference by delegating to the base occupant's reference count.
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            // Releases a reference by delegating to the base occupant's reference count.
            framework::refcount::Op::Release => self.occ.release(),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

impl Serializable for LandfillOccupant {
    fn write(&self, s: &dyn OStream) -> bool {
        self.write_impl(s)
    }
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_impl(s)
    }
    framework::gzclsid! {
        /// Returns the class id identifying this occupant type.
        return CLSID_LANDFILL_OCCUPANT
    }
}

impl LandfillOccupantInterface for LandfillOccupant {
    /// Initialises the base occupant.
    fn init(&self) -> bool {
        self.occ_init()
    }
    /// Shuts down the base occupant.
    fn shutdown(&self) -> bool {
        self.occ_shutdown()
    }
    /// Returns this occupant as the base occupant interface.
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>)
    }
    fn set_tile_id(&self, tile_id: u32) -> i32 {
        self.set_tile_id_impl(tile_id).cast_signed()
    }
    /// Returns the orientation.
    fn get_orientation(&self) -> i32 {
        self.orientation.get()
    }
    /// Sets the orientation and returns true.
    fn set_orientation(&self, orientation: i32) -> bool {
        self.orientation.set(orientation);
        true
    }
    /// Returns whether this is an empty landfill tile.
    fn is_empty_landfill_tile(&self) -> bool {
        self.empty_tile.get()
    }
}

#[cfg(test)]
impl LandfillOccupant {}

#[cfg(test)]
mod tests;
