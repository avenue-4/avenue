//! Persist classes for the Win32 COM director: the cursor resource and its factory, built on the persist-resource factory base in [`super::classes_misc`].

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::PersistDBSerialRecord;
use av_iface::gz::{CursorInterface, IID_IGZ_CURSOR};
use framework::DynObj;
use framework::Object;
use persist::iface::{IID_IGZ_PERSIST_RESOURCE, PersistResourceInterface, PersistResourceKey};

use super::classes_misc::{PersistFactory, ResourceFactoryChild};

fn zero_key() -> PersistResourceKey {
    PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }
}

// ---------------------------------------------------------------------------------------------
// CursorResource / CursorResourceFactory
// ---------------------------------------------------------------------------------------------

/// Type id identifying cursor resources; the factory accepts only this type.
pub const CURSOR_RESOURCE_TYPE: u32 = 0x686a_a4b0;
/// IID of the cursor resource interface.
pub const IID_IGZ_CURSOR_RESOURCE: u32 = 0x8869_6706;
/// IID of the cursor resource factory interface.
pub const IID_IGZ_CURSOR_RESOURCE_FACTORY: u32 = 0x0869_6779;
/// Class id under which cursor objects are created through the COM directory.
pub const CLSID_RZ_CURSOR: u32 = 0x286a_98a8;

/// Methods of the cursor resource interface, for setting and getting the cursor.
pub trait CursorResourceInterface: Object {
    /// Slot 3: `SetCursor`, which takes a cursor pointer.
    fn set_cursor(&self, c: Option<&Rc<dyn CursorInterface>>) -> bool;
    /// The held cursor as an `CursorInterface`, or `None` without a cursor.
    fn cursor(&self) -> Option<Rc<dyn CursorInterface>>;
    /// The held cursor viewed through interface `iid`, or `None` without a cursor or when it
    /// does not answer that interface.
    fn cursor_as(&self, iid: u32) -> Option<DynObj>;
    /// Slot 6: `LoadFromSerialRecord`, which reads the cursor from a persist serial record.
    fn load_from_serial_record(&self, rec: Option<&Rc<dyn PersistDBSerialRecord>>) -> bool;
}
framework::interface_id!(dyn CursorResourceInterface = IID_IGZ_CURSOR_RESOURCE);

/// The persist resource base, holding the count and key, and the cursor.
pub struct CursorResource {
    key: Cell<PersistResourceKey>,
    cursor: RefCell<Option<Rc<dyn CursorInterface>>>,
}

framework::concrete_slot!(CursorResource);

impl CursorResource {
    /// Creates a cursor resource: builds the base, then creates the cursor object (class id `0x286a98a8`, cursor interface `0x834c471e`) through the COM directory and stores it in the cursor field.
    pub fn new() -> Rc<Self> {
        let cursor = ctx().create_any::<dyn CursorInterface>(CLSID_RZ_CURSOR, IID_IGZ_CURSOR);
        Self::with_cursor(cursor)
    }

    /// The cursor's the interface lookup: answers the IIDs it supports first.
    fn cursor_face(&self, iid: u32) -> Option<DynObj> {
        let c = self.cursor.borrow().clone();
        c.and_then(|c| c.by_id(iid))
    }

    /// The object with the cursor the ctor's `CreateInstance` gave.
    pub fn with_cursor(cursor: Option<Rc<dyn CursorInterface>>) -> Rc<Self> {
        {
            let rc = Rc::new(CursorResource { key: Cell::new(zero_key()), cursor: RefCell::new(cursor) });
            CursorResource::publish_concrete(&rc);
            rc
        }
    }
}

// Dropping the resource releases the cursor and clears it; the `RefCell`'s drop handles this.

impl Object for CursorResource {
    framework::interfaces! { roles CursorResource { dyn CursorResourceInterface, dyn PersistResourceInterface, dyn Object } }
    // Lookup order: the cursor's own interface lookup first (a hit answers), then the resource
    // answers the cursor-resource ID, the persist-resource ID and 1 with itself.
    fn by_id(self: Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        self.cursor_face(iid).or_else(|| {
            matches!(iid, IID_IGZ_CURSOR_RESOURCE | IID_IGZ_PERSIST_RESOURCE | 1).then(|| self as framework::DynObj)
        })
    }
    fn interface_ids() -> &'static [u32] {
        &[IID_IGZ_CURSOR_RESOURCE, IID_IGZ_PERSIST_RESOURCE, 1]
    }
}

persist::persist_resource_base!(CursorResource);

impl CursorResourceInterface for CursorResource {
    /// Sets the cursor: takes a reference to the new cursor, releases the old one, and returns true.
    fn set_cursor(&self, c: Option<&Rc<dyn CursorInterface>>) -> bool {
        *self.cursor.borrow_mut() = c.cloned();
        true
    }
    /// The held cursor as an `CursorInterface`; `None` without a cursor.
    fn cursor(&self) -> Option<Rc<dyn CursorInterface>> {
        self.cursor.borrow().clone()
    }
    /// The held cursor viewed through interface `iid`; `None` without a cursor or when it does
    /// not answer `iid`.
    fn cursor_as(&self, iid: u32) -> Option<DynObj> {
        let c = self.cursor.borrow().clone()?;
        c.by_id(iid)
    }
    /// Loading from a serial record is a no-op that returns false.
    fn load_from_serial_record(&self, _rec: Option<&Rc<dyn PersistDBSerialRecord>>) -> bool {
        false
    }
}

/// CursorResourceFactory (the PersistResourceFactory child, no state of its own).
pub struct CursorResourceFactory;

impl CursorResourceFactory {
    /// Factory load from serial record: creates a cursor resource and drops it, then returns false; the `out` parameter is left untouched.
    pub fn load_from_serial_record(
        &self,
        _out: &mut Option<Rc<dyn CursorInterface>>,
        _rec: Option<&Rc<dyn PersistDBSerialRecord>>,
    ) -> bool {
        let _ = CursorResource::new();
        false
    }
}

impl ResourceFactoryChild for CursorResourceFactory {
    /// Factory create instance: only the cursor type id is accepted. Creates a new cursor resource, adds a reference, queries it for the requested IID, then releases its own reference.
    fn create_instance(&self, type_id: u32, iid: u32) -> Option<DynObj> {
        if type_id != CURSOR_RESOURCE_TYPE {
            return None;
        }
        CursorResource::new().by_id(iid)
    }
    /// Serial read: the resource must have the cursor type and answer the cursor-resource IID; then its `LoadFromSerialRecord` is called with the record (slot 6).
    fn serial_read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        if res.get_type() != CURSOR_RESOURCE_TYPE {
            return false;
        }
        let Some(face) = CursorResource::concrete(res) else {
            return false;
        };
        let _ = rec;
        face.load_from_serial_record(None)
    }
    /// Serial write is not supported and returns false.
    fn serial_write(&self, _res: &Rc<dyn PersistResourceInterface>, _rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        false
    }
    const FACE: bool = true;
    const OWN_IID: u32 = IID_IGZ_CURSOR_RESOURCE_FACTORY;
}

/// Creates a new cursor object for the COM directory.
pub fn create_rz_cursor() -> Box<dyn Object> {
    Box::new(super::ComRc(av_lib::sl_cursor::Cursor::new_default()))
}

/// Creates a new cursor resource factory for the COM directory.
pub fn create_rz_cursor_resource_factory() -> Box<dyn Object> {
    Box::new(super::ComRc(PersistFactory::new(CursorResourceFactory)))
}

#[cfg(test)]
mod tests;
