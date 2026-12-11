//! Foundation occupant record layout: the `OccupantInterface` interface sits at offset 0, the base occupant at offset 0x8 (its reference count at 0x20), foundation type at 0x68, max height at 0x6c, position at 0x70, size at 0x7c, usage at 0x88 and orientation at 0x89. The record is 0x90 bytes.

use std::cell::Cell;
use std::rc::{Rc, Weak};

use av_iface::{FoundationOccupantInterface, IStream, OStream, Object, OccupantInterface, Serializable};

use crate::load_save_help::{read_s3d_vector3, write_s3d_vector3};
use crate::occupant::Occupant;
use av_iface::Vector3;
use framework::cast::*;

fn vec3(a: [f32; 3]) -> Vector3 {
    Vector3 { x: a[0], y: a[1], z: a[2] }
}

pub const CLSID_FOUNDATION_OCCUPANT: u32 = 0x49c0_5c8f;

/// The occupant type the constructor stores at offset 0x50 (0x48 within the base occupant).
pub const OCCUPANT_TYPE_FOUNDATION: u32 = 0x68fd_0c69;

/// FoundationOccupant.
pub struct FoundationOccupant {
    pub occ: Occupant,
    foundation_type: Cell<u32>,
    max_height: Cell<f32>,
    position: Cell<[f32; 3]>,
    size: Cell<[f32; 3]>,
    usage: Cell<u8>,
    orientation: Cell<u8>,
    me: Weak<FoundationOccupant>,
}

impl FoundationOccupant {
    /// Constructs the record with the base occupant initialised, the 34 bytes from offset 0x68 zeroed, and the type set to 0x68fd0c69. Allocation is handled by Rc rather than a fixed-size allocator. Dropping the record only drops the base occupant `occ`.
    pub fn new() -> Rc<Self> {
        let occ = Occupant::new();
        occ.set_type(OCCUPANT_TYPE_FOUNDATION);
        Rc::new_cyclic(|me| FoundationOccupant {
            occ,
            foundation_type: Cell::new(0),
            max_height: Cell::new(0.0),
            position: Cell::new([0.0; 3]),
            size: Cell::new([0.0; 3]),
            usage: Cell::new(0),
            orientation: Cell::new(0),
            me: me.clone(),
        })
    }

    fn occ_init(&self) -> bool {
        self.occ.init(self)
    }
    fn occ_shutdown(&self) -> bool {
        self.occ.shutdown(self)
    }

    /// Copies the position stored at offset 0x70 out.
    fn occ_get_position(&self, p: &mut [f32; 3]) {
        *p = self.position.get();
    }

    /// Stores the position.
    fn occ_set_position(&self, p: &[f32; 3]) {
        self.position.set(*p);
    }

    /// Bounding box: x and z are centred on the position, extending half the size each way. y runs from `pos.y - size.y` up to `pos.y`.
    fn occ_get_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        let p = self.position.get();
        let s = self.size.get();
        lo[0] = p[0] - s[0] * 0.5f32;
        hi[0] = s[0] * 0.5f32 + p[0];
        lo[1] = p[1] - s[1];
        hi[1] = p[1];
        lo[2] = p[2] - s[2] * 0.5f32;
        hi[2] = 0.5f32 * s[2] + p[2];
    }

    /// Decrements the reference count while it is above one. On the last release, shuts down the base occupant and drops the record.
    pub fn release_ref(&self) -> u32 {
        let c = self.occ.ref_count();
        if c >= 2 {
            return self.occ.release();
        }
        OccupantInterface::shutdown(self);
        self.occ.final_release();
        0
    }
}

crate::sc4_occupant_impl!(FoundationOccupant, occ, self_handle me, kind {
    fn as_foundation_occupant(&self) -> Option<std::rc::Rc<dyn av_iface::FoundationOccupantInterface>> {
        self.me.upgrade().map(|m| m as std::rc::Rc<dyn av_iface::FoundationOccupantInterface>)
    }
});

impl Object for FoundationOccupant {
    // Interface query: the 0xc8fce101 interface returns this record; any other interface is delegated to the base occupant.
    framework::interfaces! { FoundationOccupant {
        dyn FoundationOccupantInterface,
        dyn Serializable,
        dyn OccupantInterface,
        dyn Object,
        dyn av_iface::ExemplarPropertyHolderInterface => |o| o.occ.exemplar_holder_face(),
        dyn av_iface::PropertyHolderInterface => |o| o.occ.property_holder_face(),
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference by incrementing the base occupant's count.
            framework::refcount::Op::AddRef => self.occ.add_ref(),
            framework::refcount::Op::Release => self.release_ref(),
            framework::refcount::Op::Get => self.occ.ref_count(),
        }
    }
}

impl Serializable for FoundationOccupant {
    /// Writes version 2 as a u16, then the base occupant's data. If that succeeds, writes the type (u32), max height (f32), position and size, then usage and orientation (s8). Returns true only if the stream reports no error.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        if self.occ.write(self, s) {
            s.set_uint32(self.foundation_type.get());
            s.set_float32(self.max_height.get());
            write_s3d_vector3(s, &vec3(self.position.get()));
            write_s3d_vector3(s, &vec3(self.size.get()));
            s.set_sint8(self.usage.get().cast_signed());
            s.set_sint8(self.orientation.get().cast_signed());
        }
        !s.get_error()
    }
    /// Accepts only version 2, otherwise returns false. Reads the base occupant, then the same fields Write writes. Returns true only if the stream reports no error.
    fn read(&self, s: &dyn IStream) -> bool {
        let mut ver = 0u16;
        s.get_uint16(&mut ver);
        if ver != 2 {
            return false;
        }
        if self.occ.read(s) {
            let mut t = self.foundation_type.get();
            s.get_uint32(&mut t);
            self.foundation_type.set(t);
            let mut h = self.max_height.get();
            s.get_float32(&mut h);
            self.max_height.set(h);
            let mut v = vec3(self.position.get());
            read_s3d_vector3(s, &mut v);
            self.position.set([v.x, v.y, v.z]);
            let mut v = vec3(self.size.get());
            read_s3d_vector3(s, &mut v);
            self.size.set([v.x, v.y, v.z]);
            for c in [&self.usage, &self.orientation] {
                let mut b = c.get().cast_signed();
                s.get_sint8(&mut b);
                c.set(b.cast_unsigned());
            }
        }
        !s.get_error()
    }
    framework::gzclsid! {
        return CLSID_FOUNDATION_OCCUPANT
    }
}

impl FoundationOccupantInterface for FoundationOccupant {
    /// Returns the base occupant at offset 0x8 as the occupant interface.
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn OccupantInterface>)
    }
    /// Returns the foundation type at offset 0x68.
    fn get_foundation_type(&self) -> i32 {
        self.foundation_type.get().cast_signed()
    }
    /// Sets the foundation type.
    fn set_foundation_type(&self, a: u32) {
        self.foundation_type.set(a);
    }
    /// Returns the max height at offset 0x6c.
    fn get_max_height(&self) -> f32 {
        self.max_height.get()
    }
    /// Sets the max height.
    fn set_max_height(&self, a: f32) {
        self.max_height.set(a);
    }
    /// Stores the size at offset 0x7c; always returns true.
    fn set_size(&self, a: &[f32; 3]) -> bool {
        self.size.set(*a);
        true
    }
    /// Returns the usage byte at offset 0x88, sign-extended.
    fn get_usage(&self) -> i32 {
        i32::from(self.usage.get().cast_signed())
    }
    /// Stores the low byte of the given usage value.
    fn set_usage(&self, a: i32) {
        self.usage.set(a.trunc::<u8>());
    }
    /// Returns the orientation byte at offset 0x89, sign-extended.
    fn get_orientation(&self) -> i32 {
        i32::from(self.orientation.get().cast_signed())
    }
    /// Sets orientation, clamped to 0..=3; always returns true.
    fn set_orientation(&self, a: i32) -> bool {
        let v = a.max(0);
        self.orientation.set(if v >= 3 { 3 } else { v.trunc::<u8>() });
        true
    }
}

/// Moves the position in x and z; the height and size stay. The bounding box is derived from the position.
impl av_iface::world_translate::WorldTranslate for FoundationOccupant {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32) {
        let (dx, dz) = av_iface::world_translate::cells_to_meters(dx_cells, dz_cells);
        let p = self.position.get();
        self.position.set([p[0] + dx, p[1], p[2] + dz]);
        self.occ.translate_world(dx_cells, dz_cells);
    }
}

#[cfg(test)]
mod tests_world_translate {
    use super::*;
    use av_iface::world_translate::WorldTranslate;

    #[test]
    fn position_and_derived_box_move() {
        let f = FoundationOccupant::new();
        f.occ_set_position(&[48.0, 9.0, 64.0]);
        f.size.set([32.0, 3.0, 16.0]);
        f.occ.set_occupant_manager_b_box(&[1, 1, 2, 2]);
        f.translate_world(-3, 4);
        let mut p = [0.0; 3];
        f.occ_get_position(&mut p);
        assert_eq!(p, [0.0, 9.0, 128.0]);
        assert_eq!(f.size.get(), [32.0, 3.0, 16.0]);
        let (mut lo, mut hi) = ([0.0; 3], [0.0; 3]);
        f.occ_get_bounding_box(&mut lo, &mut hi);
        assert_eq!(lo, [-16.0, 6.0, 120.0]);
        assert_eq!(hi, [16.0, 9.0, 136.0]);
        let mut b = [0u8; 4];
        assert!(!f.occ.get_occupant_manager_b_box(&mut b));
    }
}
