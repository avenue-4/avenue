//! Resource factory the UI script service uses to fetch buffers and strings by resource key.
//! av_iface has no trait for this interface, since the UI script service lives in av_win above av_lib, so its slots are inherent methods.

use std::rc::Rc;

use av_iface::{BufferInterface, EngineString, Object, PersistResourceKey};

use crate::sl_buffer::SLBuffer;
use crate::sl_string::load_string;

/// Interface ID identifying the UI script service resource factory interface, used when querying for it.
pub const IID_IGZUI_SCRIPT_SERVICE_RESOURCE_FACTORY: u32 = 0x8aa2_2237;

/// `ScriptServiceResourceFactory` (sizeof 0x10).
pub struct ScriptServiceResourceFactory {
    /// The object's own `Rc` once [`ScriptServiceResourceFactory::into_rc`] made it.
    me: crate::occupant_filter::ComSelf<Self>,
}

impl Default for ScriptServiceResourceFactory {
    fn default() -> Self {
        Self::new()
    }
}

impl ScriptServiceResourceFactory {
    /// Creates the factory with its reference count set to zero.
    pub fn new() -> Self {
        Self { me: crate::occupant_filter::ComSelf::default() }
    }

    /// The object as a COM object: in its `Rc`, which interface lookup hands out.
    pub fn into_rc(self) -> Rc<Self> {
        let rc = Rc::new(self);
        rc.me.set(&rc);
        rc
    }

    /// Loads a buffer for the key by creating a temporary buffer with color type 1 and no flags, giving the returned buffer an extra reference, then dropping the temporary, which releases its own reference.
    /// Returns the buffer, or None on failure.
    pub fn gzui_script_load_buffer(&self, key: &PersistResourceKey) -> Option<Rc<dyn BufferInterface>> {
        let sl = SLBuffer::from_key(key, 1, false);
        let buffer = sl.buffer.clone();
        drop(sl);
        buffer
    }

    /// Loads a string for the key into a new `EngineString` with an added reference.
    /// On failure, releases that reference (deleting the string once the count reaches zero) and returns None.
    pub fn gzui_script_load_string(&self, key: &PersistResourceKey) -> Option<EngineString> {
        let mut s = EngineString::new();
        if load_string(&mut s, key.group_id, key.instance_id, None) {
            return Some(s);
        }
        None
    }

    /// Loads the key's string directly into the caller's output string and returns whether the load succeeded.
    pub fn gzui_script_load_string_into(&self, key: &PersistResourceKey, out: &mut EngineString) -> bool {
        load_string(out, key.group_id, key.instance_id, None)
    }
}

impl Drop for ScriptServiceResourceFactory {
    /// No cleanup is needed beyond dropping the fields.
    fn drop(&mut self) {}
}

impl Object for ScriptServiceResourceFactory {
    // Answers queries for ID 1 and for the UI script service resource factory ID 0x8aa22237 by returning this with an added reference.
    // Any other ID returns false.
    framework::interfaces! { ScriptServiceResourceFactory {
        dyn Object,
        id IID_IGZUI_SCRIPT_SERVICE_RESOURCE_FACTORY => |o| o.me.upgrade().map(|m| m as framework::DynObj),
    } }

    // AddRef and Release have no special last-release action; the Rc manages the count.
}
