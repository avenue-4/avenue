//! What `cSLString::Load` and `cSLBuffer::Load` reach above av_lib (the static-class slots
//! `ctx().sl_string_env()` and `ctx().rm_buffer()` of the services table,
//! [`av_core::Scope::Static`]): the language and the LTEXT fetch of `SL::spRM`, and its
//! `GetResource` for the PNG buffers.

use crate::*;
use std::rc::Rc;

/// What the string loader reaches above av_lib: the current language from the language manager
/// and the LTEXT text of the persistent resource manager's GetResource(key, 0x089b7dc8)
/// (`None`: not found).
///
/// Unlike the original game, the avenue stores its implementer at boot in the static-class slot
/// `ctx().sl_string_env()`; the original calls the language manager and the resource manager
/// directly.
pub trait SLStringEnv {
    /// The current language, from the language manager.
    fn current_language(&self) -> u32;
    /// The LTEXT text of the record for the key, fetched from the persistent resource
    ///     manager with type 0x089b7dc8.
    fn get_ltext(&self, rm: &Rc<dyn PersistResourceManagerInterface>, key: &PersistResourceKey) -> Option<String>;
}

/// The buffer resource the persistent resource manager hands out for the buffer IID
/// (0x06f1568e): the buffer loader only
/// calls `get_buffer`, which returns the buffer with a reference taken.
pub trait BufferResource {
    /// The image's buffer.
    fn get_buffer(&self) -> Option<Rc<dyn BufferInterface>>;
}

/// The methods of the persistent resource manager that the buffer loader and the other
/// callers of `get_resource` as the buffer IID call.
///
/// Unlike the original game, the avenue stores its implementer at boot in the static-class slot
/// `ctx().rm_buffer()`.
pub trait SLBufferResourceManager {
    /// Tests whether the persistent resource manager holds a resource for the given key.
    fn test_for_key(&self, key: &mut PersistResourceKey) -> bool;
    /// Fetches a resource for a key from the persistent resource manager, returning an interface pointer.
    /// `Load` passes the color type and a null last argument.
    fn get_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: &mut Option<Rc<dyn BufferResource>>,
        color_type: u32,
    ) -> bool;
    /// Fetches a private resource for a key from the persistent resource manager.
    fn get_private_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: &mut Option<Rc<dyn BufferResource>>,
        color_type: u32,
    ) -> bool;
}
