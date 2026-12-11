//! The table holds a reference count and its key vector. The enumerator holds a reference count, a copy of the table's keys and a cursor into that copy.
//! The cursor is an index into the enumerator's own copy. `Next` hands out pointers into that copy, which stay valid while the enumerator lives because the copy never changes.
//! The enumerator's constructor leaves the cursor uninitialized, and `Clone` does not reset it, so a clone could start with garbage. Here a clone starts at the beginning, as after `Reset`.
//! `GetEntry` does no bounds check and would read past the vector; here an out-of-range index panics.
//! `Read` leaves the count uninitialized when reading it fails; here it is 0.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;

use av_iface::*;
use framework::cast::*;

/// Class ID under which the key table is registered with the COM director.
pub const CLSID_SC_RES_KEY_TABLE: u32 = 0x67336285;
/// IID Serializable (0xe4fda3d4), answered by the interface lookup with this.
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fda3d4;

fn key_zero() -> PersistResourceKey {
    PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }
}

pub struct ResKeyTable {
    // The reference count is not kept (see the Object impl).
    /// A list of persistent resource keys.
    keys: RefCell<Vec<PersistResourceKey>>,
}

impl ResKeyTable {
    /// Creates a new table with a zero reference count and an empty key vector.
    pub fn create() -> Rc<Self> {
        Rc::new(Self { keys: RefCell::new(Vec::new()) })
    }

    /// The keys, for the views that show the table.
    pub fn keys(&self) -> Vec<PersistResourceKey> {
        self.keys.borrow().clone()
    }
}

// Dropping the table frees the key vector's storage.

impl Object for ResKeyTable {
    // interface answers for IUnknown (1), Serializable (0xe4fda3d4) and ISCResKeyTable (0x273362a2), returning this with a reference added. `AddRef` and `Release` use the reference count, which frees the table only at zero.
    framework::interfaces! { ResKeyTable {
        dyn Serializable,
        dyn ResKeyTableInterface,
        dyn Object,
    } }
}

impl Serializable for ResKeyTable {
    fn write(&self, stream: &dyn OStream) -> bool {
        ResKeyTableInterface::write(self, stream)
    }
    fn read(&self, stream: &dyn IStream) -> bool {
        ResKeyTableInterface::read(self, stream)
    }
    framework::gzclsid! {
        return CLSID_SC_RES_KEY_TABLE
    }
}

impl ResKeyTableInterface for ResKeyTable {
    /// Writes the key count as a uint32, then the type, group and instance of each key. Returns true only if the stream reports no error.
    fn write(&self, stream: &dyn OStream) -> bool {
        let keys = self.keys.borrow();
        stream.set_uint32(keys.len().trunc::<u32>());
        for k in keys.iter() {
            stream.set_uint32(k.type_id);
            stream.set_uint32(k.group_id);
            stream.set_uint32(k.instance_id);
        }
        !stream.get_error()
    }

    /// Reads the key count as a uint32 and resizes the vector to it, then reads the type, group and instance of each key in place. Returns true only if the stream reports no error.
    fn read(&self, stream: &dyn IStream) -> bool {
        let mut count = 0u32;
        stream.get_uint32(&mut count);
        self.keys.borrow_mut().resize(count as usize, key_zero());
        for i in 0..count as usize {
            let (mut t, mut g, mut n) = {
                let k = self.keys.borrow()[i];
                (k.type_id, k.group_id, k.instance_id)
            };
            stream.get_uint32(&mut t);
            stream.get_uint32(&mut g);
            stream.get_uint32(&mut n);
            self.keys.borrow_mut()[i] = PersistResourceKey { type_id: t, group_id: g, instance_id: n };
        }
        !stream.get_error()
    }

    /// Returns the class ID 0x67336285.
    fn get_gzclsid(&self) -> i32 {
        CLSID_SC_RES_KEY_TABLE.cast_signed()
    }

    /// Copies the key at the given index into `key`. Panics if the index is out of range.
    fn get_entry(&self, index: u32, key: &mut PersistResourceKey) {
        *key = self.keys.borrow()[index as usize];
    }

    /// If the table has at most `index` entries, it grows to `index + 1` first, with new keys zeroed. Then it stores the key at `index`.
    fn set_entry(&self, index: u32, key: &PersistResourceKey) {
        if (self.size().cast_unsigned()) <= index {
            self.resize(index.wrapping_add(1));
        }
        self.keys.borrow_mut()[index as usize] = *key;
    }

    /// Adds keys from the property's uint32 array, read as triples of group, type and instance, and adds each through `add_entry`. The loop runs while i <= count, with i stepping 3 from 3.
    fn add_entries(&self, property: Option<&Rc<dyn PropertyInterface>>) {
        let prop = property.expect("cSCResKeyTable::AddEntries: the original calls through the pointer without a test");
        let p = prop.get_property_value().uint32_values();
        let count = prop.get_property_value().get_count();
        let mut key = key_zero();
        let mut i = 3u32;
        while i <= count {
            key.group_id = p[(i - 3) as usize];
            key.type_id = p[(i - 2) as usize];
            key.instance_id = p[(i - 1) as usize];
            self.add_entry(&key);
            i += 3;
        }
    }

    /// Appends the key to the end of the table.
    fn add_entry(&self, key: &PersistResourceKey) {
        self.keys.borrow_mut().push(*key);
    }

    /// Removes the key at the given index. Does nothing when the index is out of range.
    fn remove_entry(&self, index: u32) {
        if (self.size().cast_unsigned()) <= index {
            return;
        }
        self.keys.borrow_mut().remove(index as usize);
    }

    /// Removes the first key whose type, group and instance all match the given key.
    fn remove_entry_key(&self, key: &PersistResourceKey) {
        let mut keys = self.keys.borrow_mut();
        if let Some(i) = keys
            .iter()
            .position(|k| k.type_id == key.type_id && k.group_id == key.group_id && k.instance_id == key.instance_id)
        {
            keys.remove(i);
        }
    }

    /// Calls the callback with each key in order, front to back, passing the caller's data pointer.
    fn enum_entries(&self, callback: fn(&PersistResourceKey, *mut c_void), callback_data: *mut c_void) {
        // The original walks the live vector; a copy keeps a callback that edits the table from
        // tripping the RefCell (the original would read freed storage then).
        let keys = self.keys.borrow().clone();
        for k in &keys {
            callback(k, callback_data);
        }
    }

    /// Creates an enumerator over a copy of the keys, reset to the start, and returns it with a reference added.
    fn create_enumerator(&self) -> Option<Rc<dyn ResKeyEnumeratorInterface>> {
        let e = ResKeyEnumerator::new(&self.keys.borrow());
        framework::refcount::add_ref(&*e);
        e.reset();
        Some(e)
    }

    /// Number of keys: the vector's byte length divided by 12, the size of one key.
    fn size(&self) -> i32 {
        self.keys.borrow().len().trunc::<i32>()
    }

    /// Resizes the key vector. Newly added keys are zeroed.
    fn resize(&self, count: u32) {
        self.keys.borrow_mut().resize(count as usize, key_zero());
    }

    /// Removes all keys from the table.
    fn clear(&self) {
        self.keys.borrow_mut().clear();
    }

    /// Always reports the table as explicit (returns true).
    fn is_explicit(&self) -> bool {
        true
    }
}

pub struct ResKeyEnumerator {
    // The reference count is not kept (see the Object impl).
    /// A copy of the table's list of keys.
    keys: Vec<PersistResourceKey>,
    /// Index into `keys`.
    cursor: Cell<usize>,
}

impl ResKeyEnumerator {
    /// Creates an enumerator with a zero reference count and a copy of the given keys. The constructor does not set the cursor.
    pub fn new(keys: &[PersistResourceKey]) -> Rc<Self> {
        Rc::new(Self { keys: keys.to_vec(), cursor: Cell::new(0) })
    }
}

// Dropping the enumerator frees its copy of the keys.

impl Object for ResKeyEnumerator {
    // interface answers for IUnknown (1) and ISCResKeyEnumerator (0xa787d86b), returning this with a reference added. `AddRef` and `Release` use the reference count, which frees the enumerator only at zero.
    framework::interfaces! { ResKeyEnumerator {
        dyn Object,
        dyn ResKeyEnumeratorInterface,
    } }
}

impl ResKeyEnumeratorInterface for ResKeyEnumerator {
    /// Fills up to `count` pointers to the following keys into `keys`, and writes the number filled into `fetched`. Returns true when all `count` slots were filled.
    fn next(&self, count: u32, keys: &mut [*const PersistResourceKey], fetched: &mut u32) -> bool {
        let mut n = 0u32;
        while n < count {
            let c = self.cursor.get();
            if c == self.keys.len() {
                break;
            }
            keys[n as usize] = &raw const self.keys[c];
            self.cursor.set(c + 1);
            n += 1;
        }
        *fetched = n;
        n == count
    }

    /// Advances the cursor by `count` keys, but only if the new position stays strictly before the end. The check uses unsigned arithmetic. Returns whether the skip happened.
    fn skip(&self, count: u32) -> bool {
        let to = self.cursor.get() + count as usize;
        if to >= self.keys.len() {
            return false;
        }
        self.cursor.set(to);
        true
    }

    /// Resets the cursor to the first key.
    fn reset(&self) {
        self.cursor.set(0);
    }

    /// Creates a new enumerator over a copy of this one's keys, starting at the beginning, and returns it with a reference added. Returns true.
    fn clone(&self) -> Option<Rc<dyn ResKeyEnumeratorInterface>> {
        let e = ResKeyEnumerator::new(&self.keys);
        framework::refcount::add_ref(&*e);
        Some(e)
    }
}
