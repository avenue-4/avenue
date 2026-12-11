//! A raw byte blob resource: the whole record is the data (no length prefix). The Lua scripts (type 0xca63e2a3) come out of the resource manager as this class.
//! Serial read and write for the factory take a serial-record trait defined in `av_iface` (above this crate). That trait is implemented in `avenue::com::classes_misc` over [`PersistBinaryResource`].

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::DynObj;
use framework::Object;

use crate::iface::PersistResourceKey;
use framework::cast::*;

/// Interface ID of the binary-resource interface.
pub const IID_IGZ_PERSIST_BINARY_RESOURCE: u32 = 0xca63_d8e9;
/// The only resource type the factory creates.
pub const PERSIST_BINARY_RESOURCE_TYPE: u32 = 0xca63_e2a3;
/// Class ID of the binary-resource factory.
pub const CLSID_GZ_PERSIST_BINARY_RESOURCE_FACTORY: u32 = 0x0a63_df8c;

/// Methods of the binary-resource interface.
pub trait PersistBinaryResourceInterface: Object {
    /// Sets the data. `None` stands for a null pointer.
    fn set_data(&self, bytes: Option<&[u8]>) -> bool;
    /// Returns the buffer (`None` when null). The buffer may be longer than [`Self::get_data_length`]; it only grows.
    fn get_data(&self) -> Option<Vec<u8>>;
    /// Returns the length of the stored data.
    fn get_data_length(&self) -> u32;
}
framework::interface_id!(dyn PersistBinaryResourceInterface = IID_IGZ_PERSIST_BINARY_RESOURCE);

/// Binary resource persisted by the game. It builds on the base resource, which holds the reference
/// count and the key (`key`).
/// The binary resource interface, the data buffer (`data`), its capacity, and its length (`length`)
/// are stored alongside.
/// Unlike the original game, the count is the `Rc`'s; `GetData` hands out a copy of the buffer.
pub struct PersistBinaryResource {
    key: Cell<PersistResourceKey>,
    /// The heap buffer, allocated with `new[]` to the capacity; the capacity is its length.
    data: RefCell<Option<Vec<u8>>>,
    length: Cell<u32>,
}

impl PersistBinaryResource {
    /// The base resource is initialised first, then data, capacity and length are zeroed.
    pub fn new() -> Rc<Self> {
        Rc::new(PersistBinaryResource {
            key: Cell::new(PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }),
            data: RefCell::new(None),
            length: Cell::new(0),
        })
    }
}

impl Object for PersistBinaryResource {
    // Answers the binary-resource interface ID with this object's secondary face. Otherwise it defers to the base resource, which answers Object (ID 1) and the base persist-resource interface (0x456b8f1d).
    framework::interfaces! { PersistBinaryResource {
        dyn crate::binary_resource::PersistBinaryResourceInterface,
        dyn framework::Object,
        dyn crate::iface::PersistResourceInterface,
    } }
    // AddRef/Release: the `Rc` (the original's count has no last-release action and no reader).
}

crate::persist_resource_base! { PersistBinaryResource;
    /// The binary-resource interface face is the object itself.
    fn as_binary_resource(&self) -> Option<&dyn PersistBinaryResourceInterface> {
        Some(self)
    }
}

impl PersistBinaryResourceInterface for PersistBinaryResource {
    /// Null or 0 bytes frees the buffer and zeroes capacity and length. Otherwise the buffer grows to exactly `n` when its capacity is smaller (it never shrinks), the length becomes `n`, and the bytes are copied. Always returns true.
    fn set_data(&self, bytes: Option<&[u8]>) -> bool {
        let mut buf = self.data.borrow_mut();
        match bytes {
            Some(src) if !src.is_empty() => {
                let n = src.len();
                if buf.as_ref().map_or(0, std::vec::Vec::len) < n {
                    *buf = Some(vec![0u8; n]);
                }
                buf.as_mut().unwrap()[..n].copy_from_slice(src);
                self.length.set(n.trunc::<u32>());
            }
            _ => {
                *buf = None;
                self.length.set(0);
            }
        }
        true
    }
    /// Returns the stored buffer.
    fn get_data(&self) -> Option<Vec<u8>> {
        self.data.borrow().clone()
    }
    /// Returns the stored data length.
    fn get_data_length(&self) -> u32 {
        self.length.get()
    }
}

/// The factory holds no state of its own.
#[derive(Default)]
pub struct PersistBinaryResourceFactory;

impl PersistBinaryResourceFactory {
    /// Only type 0xca63e2a3 is accepted. Creates a new resource, queries it for the requested interface ID, then releases it.
    pub fn create_instance(&self, type_id: u32, iid: u32) -> Option<DynObj> {
        if type_id != PERSIST_BINARY_RESOURCE_TYPE {
            return None;
        }
        PersistBinaryResource::new().by_id(iid)
    }
}

#[cfg(test)]
mod tests;
