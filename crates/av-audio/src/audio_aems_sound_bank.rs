//! A module bank read whole from a resource. It holds a reference count, the byte vector, the resource key, and the module bank handle.
//! Unlike the original game, the three file slots here are typed as [`AEMSFile`] (test doubles implement it). The file returned by `sc4_get_resource_as_gz_file` reaches them
//! through [`FileFace`].
//! Unlike the original game, releasing with the count below 2 does not free the vector and the object. Here the memory belongs to the owner's `Rc`, so only the return value
//! (0) is kept.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;

/// FileInterface (IID 0xe0203645), the slots of DiskFile this class calls.
pub trait AEMSFile {
    /// Closes the file.
    fn close(&self) -> bool;
    /// Returns the file's length.
    fn length(&self) -> u32;
    /// Reads `len` bytes from the file into `buf`.
    fn read(&self, buf: &mut [u8], len: u32) -> bool;
}

/// The file returned by the resource lookup, exposed through the [`AEMSFile`] slots.
pub struct FileFace(pub Rc<dyn framework::file::FileInterface>);

impl AEMSFile for FileFace {
    framework::delegate! { to self.0;
        fn close(&self) -> bool;
        fn length(&self) -> u32;
    }
    /// `Read(buf, len)`: the first `len` bytes of `buf` (the callers pass the buffer's length).
    fn read(&self, buf: &mut [u8], len: u32) -> bool {
        self.0.read(&mut buf[..len as usize])
    }
}

/// Looks up the resource's file. Returns `None` where the lookup fails; the file is exposed as [`AEMSFile`].
pub fn get_resource_as_file(key: &PersistResourceKey) -> Option<Rc<dyn AEMSFile>> {
    ::av_lib::utility::get_resource_file(key, false).map(|f| Rc::new(FileFace(f)) as Rc<dyn AEMSFile>)
}

/// AudioAEMSSoundBank.
pub struct AudioAEMSSoundBank {
    /// The bank bytes.
    pub data: RefCell<Vec<u8>>,
    /// The identifier of the resource this bank came from.
    pub key: Cell<PersistResourceKey>,
    pub module_bank_handle: Cell<i32>,
}

impl AudioAEMSSoundBank {
    /// Starts with count 0, an empty vector, a zeroed key and a handle of 0.
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            data: RefCell::new(Vec::new()),
            key: Cell::new(PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }),
            module_bank_handle: Cell::new(0),
        })
    }

    /// Looks up the file for `key` and loads it. On success the key is stored and the result is the file's `close()` result. On failure the file is closed and false is returned. The file is released at the end.
    pub fn load_from_resource(&self, key: &PersistResourceKey) -> bool {
        let Some(file) = get_resource_as_file(key) else { return false };
        self.load_from_resource_file(key, Some(&file))
    }

    /// The part of `load_from_resource` that runs after the file lookup succeeds.
    pub fn load_from_resource_file(&self, key: &PersistResourceKey, file: Option<&Rc<dyn AEMSFile>>) -> bool {
        if !self.load_from_file(file) {
            file.expect("null cIGZFile* (the original crashes)").close();
            return false;
        }
        self.key.set(*key);
        file.expect("null cIGZFile*").close()
    }

    /// Loads the bytes of `file`. A null file gives false. Otherwise the vector is resized to the file's length (zero-filled when it grows), and the result is the result of reading that length.
    pub fn load_from_file(&self, file: Option<&Rc<dyn AEMSFile>>) -> bool {
        let Some(f) = file else { return false };
        let n = f.length() as usize;
        self.data.borrow_mut().resize(n, 0);
        let len = f.length();
        let mut d = self.data.borrow_mut();
        f.read(&mut d, len)
    }

    /// Copies the stored resource key into `out`.
    pub fn get_key(&self, out: &mut PersistResourceKey) {
        *out = self.key.get();
    }

    /// Stores the module bank handle.
    pub fn set_module_bank_handle(&self, h: i32) {
        self.module_bank_handle.set(h);
    }

    /// Returns the stored module bank handle.
    pub fn get_module_bank_handle(&self) -> i32 {
        self.module_bank_handle.get()
    }

    /// Borrows the vector holding the bank's bytes.
    pub fn data(&self) -> std::cell::Ref<'_, Vec<u8>> {
        self.data.borrow()
    }

    /// The AEMS allocator callback. It ignores its arguments and returns this bank's own storage.
    pub fn modulebankmalloc(&self, _p: *mut std::ffi::c_void, _a: i32, _b: i32) -> *const Self {
        std::ptr::from_ref::<Self>(self)
    }
}

impl Object for AudioAEMSSoundBank {
    // Interface query only answers IID 1. AddRef and Release use a count whose last release would only free the vector and the memory: the defaults.
    framework::interfaces! { AudioAEMSSoundBank {
        dyn Object,
    } }
}

#[cfg(test)]
mod tests;
