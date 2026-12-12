//! The object events API 1.3 adds (hook 78, `ObjectChanged`): one record per change of a lot, building, network
//! piece or vehicle that a mod's object handler ([`crate::Registrar::object_handler`]) selects.
//!
//! An object is named by an [`ObjectKey`] the host allocates: `saved` is never reused within a city's lifetime and
//! survives a save, and `generation` counts the objects made at the same anchor, so a guest can tell a recycled anchor
//! from the object that stood there before. `live` is the object's handle in this run, for the `SimHost` queries
//! that take one; it is 0 once the object is gone and is never durable.

use crate::types::{CellXZ, ObjRef};
use crate::wire::wire_struct;

/// The kind of object a handler selects, as [`ObjectChangeEvent::kind`] carries it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
#[repr(u8)]
pub enum ObjectKind {
    /// A lot: its configuration id is the type.
    Lot = 0,
    /// The building of a lot: its building type is the type. It shares its lot's key.
    Building = 1,
    /// A network piece at a cell: its network type is the type. Keyed by its cell, generation 0.
    Network = 2,
    /// A vehicle: its vehicle type is the type. Never saved: `saved` is 0 and `generation` counts the spawns.
    Vehicle = 3,
}

impl ObjectKind {
    /// Every kind, in wire order.
    pub const ALL: [ObjectKind; 4] = [ObjectKind::Lot, ObjectKind::Building, ObjectKind::Network, ObjectKind::Vehicle];

    /// The kind of a wire byte; `None` for a byte no kind has.
    #[must_use]
    pub const fn from_u8(byte: u8) -> Option<ObjectKind> {
        match byte {
            0 => Some(ObjectKind::Lot),
            1 => Some(ObjectKind::Building),
            2 => Some(ObjectKind::Network),
            3 => Some(ObjectKind::Vehicle),
            _ => None,
        }
    }
}

/// What happened to an object, as [`ObjectChangeEvent::change`] carries it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub enum ChangeKind {
    /// The object was made.
    Created = 0,
    /// The object changed in place (a lot abandoned, a building replaced).
    Updated = 1,
    /// The object is gone; its key is never given again.
    Removed = 2,
    /// The object was there when the city opened or when the mod was enabled.
    Restored = 3,
}

impl ChangeKind {
    /// The change of a wire byte; `None` for a byte no change has.
    #[must_use]
    pub const fn from_u8(byte: u8) -> Option<ChangeKind> {
        match byte {
            0 => Some(ChangeKind::Created),
            1 => Some(ChangeKind::Updated),
            2 => Some(ChangeKind::Removed),
            3 => Some(ChangeKind::Restored),
            _ => None,
        }
    }

    /// The change's bit in a handler's event mask ([`object_events`]).
    #[must_use]
    pub const fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// The bits of a handler's event mask: which changes it gets.
pub mod object_events {
    use super::ChangeKind;

    pub const CREATED: u8 = ChangeKind::Created.bit();
    pub const UPDATED: u8 = ChangeKind::Updated.bit();
    pub const REMOVED: u8 = ChangeKind::Removed.bit();
    pub const RESTORED: u8 = ChangeKind::Restored.bit();
    /// Every change.
    pub const ALL: u8 = CREATED | UPDATED | REMOVED | RESTORED;
}

/// The host's name of an object: never reused within a city, saved with it (vehicles excepted).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, PartialOrd, Ord)]
pub struct ObjectKey {
    /// The saved id: never reused within the city's lifetime.
    pub saved: u64,
    /// How many objects were made at the object's anchor, this one included.
    pub generation: u32,
}

wire_struct!(ObjectKey { saved, generation });

/// One change of one object, for one handler of the mod (hook 78). A mod whose handlers both select a change gets
/// one record per handler.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ObjectChangeEvent {
    /// The id the handler was registered with.
    pub handler: u32,
    /// An [`ObjectKind`] byte.
    pub kind: u8,
    /// A [`ChangeKind`] byte.
    pub change: u8,
    pub key: ObjectKey,
    /// The lot configuration, building type, network type or vehicle type.
    pub type_id: u32,
    /// The object's anchor cell (a lot's first cell, a network piece's cell).
    pub cell: CellXZ,
    /// The object's handle in this run (in a removal, the handle it had until now). Never durable.
    pub live: ObjRef,
}

wire_struct!(ObjectChangeEvent { handler, kind, change, key, type_id, cell, live });

impl ObjectChangeEvent {
    /// The kind of object; `None` for a kind this API line does not know.
    #[must_use]
    pub const fn object_kind(&self) -> Option<ObjectKind> {
        ObjectKind::from_u8(self.kind)
    }

    /// What happened; `None` for a change this API line does not know.
    #[must_use]
    pub const fn change_kind(&self) -> Option<ChangeKind> {
        ChangeKind::from_u8(self.change)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{from_bytes, to_bytes};

    /// Behaviour: one change encodes to exactly these bytes: the handler, the kind and change bytes, the key (saved
    /// `u64`, generation `u32`), the type, the cell (`x`, `z` as `i32`) and the live handle, all little-endian.
    /// Why: the layout is frozen for 1.x once shipped; an older guest's decoder refuses trailing bytes and a field
    /// moved would silently misroute every record.
    #[test]
    fn object_change_event_golden_bytes() {
        let event = ObjectChangeEvent {
            handler: 0x0102_0304,
            kind: ObjectKind::Building as u8,
            change: ChangeKind::Removed as u8,
            key: ObjectKey { saved: 0x1112_1314_1516_1718, generation: 0x2122_2324 },
            type_id: 0x3132_3334,
            cell: CellXZ { x: -2, z: 5 },
            live: ObjRef::from_raw(0x4142_4344_4546_4748),
        };
        let bytes = to_bytes(&event);
        let expected: [u8; 38] = [
            0x04, 0x03, 0x02, 0x01, // handler
            0x01, // kind: building
            0x02, // change: removed
            0x18, 0x17, 0x16, 0x15, 0x14, 0x13, 0x12, 0x11, // key.saved
            0x24, 0x23, 0x22, 0x21, // key.generation
            0x34, 0x33, 0x32, 0x31, // type_id
            0xfe, 0xff, 0xff, 0xff, // cell.x = -2
            0x05, 0x00, 0x00, 0x00, // cell.z = 5
            0x48, 0x47, 0x46, 0x45, 0x44, 0x43, 0x42, 0x41, // live
        ];
        assert_eq!(bytes, expected);
        assert_eq!(from_bytes::<ObjectChangeEvent>(&bytes), Ok(event));
        assert!(from_bytes::<ObjectChangeEvent>(&[bytes.as_slice(), &[0]].concat()).is_err());
        assert_eq!((event.object_kind(), event.change_kind()), (Some(ObjectKind::Building), Some(ChangeKind::Removed)));
    }

    /// Behaviour: the kind and change bytes are 0..4 and read back; others read as unknown; each change has its own
    /// mask bit. Why: the bytes are frozen once shipped and an older guest must read a newer value as unknown.
    #[test]
    fn kind_and_change_bytes_are_pinned() {
        for (index, kind) in ObjectKind::ALL.into_iter().enumerate() {
            assert_eq!(kind as usize, index);
            assert_eq!(ObjectKind::from_u8(kind as u8), Some(kind));
        }
        assert_eq!(ObjectKind::from_u8(4), None);
        assert_eq!(ChangeKind::from_u8(3), Some(ChangeKind::Restored));
        assert_eq!(ChangeKind::from_u8(4), None);
        assert_eq!(
            [object_events::CREATED, object_events::UPDATED, object_events::REMOVED, object_events::RESTORED],
            [1, 2, 4, 8]
        );
        assert_eq!(object_events::ALL, 0b1111);
    }
}
