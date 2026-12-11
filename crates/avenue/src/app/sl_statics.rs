//! The avenue side of the static-class slots `ctx().sl_string_env()` and `ctx().rm_buffer()`
//! (set in [`super::statics::install_static_slots`]): `cSLString::Load` / `LoadString` and
//! `cSLBuffer::Load` read the language and the resource manager through them.

use framework::object::RoleLookup;
use std::rc::Rc;

use av_iface::PersistResourceKey;

/// The real PersistResourceManagerImpl (persist) behind the app's service 0x056b906e.
pub fn real_rm() -> Option<Rc<persist::PersistResourceManagerImpl>> {
    let rm = crate::res::resource_manager_service()?;
    crate::res::persist_rm_of(&rm)
}

/// Loads a localized string for the active language and the LTEXT record.
/// Unlike `crate::sl::sl_string_load`, this does not go through a string resource factory. The text is read directly from the record's bytes, using `FindDBSegment` and `ReadRecord` on the real RM.
pub struct AppSLStringEnv;

impl ::av_lib::sl_string::SLStringEnv for AppSLStringEnv {
    /// `LM()->GetCurrentLanguage()`.
    fn current_language(&self) -> u32 {
        av_iface::prelude::ctx().try_language_manager().map_or(0, |l| l.borrow().get_current_language())
    }
    /// Fetches the record's LTEXT through the resource manager.
    fn get_ltext(
        &self,
        _rm: &Rc<dyn av_iface::PersistResourceManagerInterface>,
        key: &PersistResourceKey,
    ) -> Option<String> {
        let rm = real_rm()?;
        let seg = persist::iface::PersistResourceManagerInterface::find_db_segment(&*rm, key)?;
        let bytes = crate::res::read_segment_record(&*seg, key)?;
        av_win::script_props::ltext_from_bytes(&bytes)
    }
}

/// `SL::spRM` of `cSLBuffer::Load`: the real RM.
pub struct AppSLBufferRm;

impl AppSLBufferRm {
    /// Answers a `GetResource` request for the persist-buffer interface (IID `0x06f1568e`). This is the only face whose `GetBuffer` method the buffer loader calls.
    fn buffer_resource(b: Option<framework::DynObj>) -> Option<Rc<dyn ::av_lib::sl_buffer::BufferResource>> {
        let b = b?;
        let res = b
            .role::<dyn crate::com::classes_persist_buffer::PersistBufferResourceInterface>()
            .unwrap_or_else(|| panic!("GetResource gave a resource without cSLBuffer's buffer face"));
        Some(Rc::new(PersistBufferFace(res)))
    }
}

/// The persist buffer resource, as the `BufferResource` that the buffer loader reads.
struct PersistBufferFace(Rc<dyn crate::com::classes_persist_buffer::PersistBufferResourceInterface>);

impl ::av_lib::sl_buffer::BufferResource for PersistBufferFace {
    fn get_buffer(&self) -> Option<Rc<dyn ::av_iface::BufferInterface>> {
        self.0.get_buffer()
    }
}

/// The persist buffer resource that the image factory (0xa2ffb5d3, the factory of type
/// 0x856ddbac) returns: only the buffer.
struct PngBufferResource(Option<Rc<dyn ::av_iface::BufferInterface>>);

impl ::av_lib::sl_buffer::BufferResource for PngBufferResource {
    fn get_buffer(&self) -> Option<Rc<dyn ::av_iface::BufferInterface>> {
        self.0.clone()
    }
}

impl AppSLBufferRm {
    /// Loads a PNG image resource: the record is read from the resource manager and decoded by
    /// the av_image loader (as `crate::sl::sl_buffer_load_key`), since the resource manager has no
    /// image factory registered for the type. `None` when the key is not a PNG, the record is
    /// missing, or the image is invalid.
    fn png_resource(key: &PersistResourceKey) -> Option<Rc<dyn ::av_lib::sl_buffer::BufferResource>> {
        if key.type_id != ::av_lib::sl_buffer::TYPE_PNG {
            return None;
        }
        let buf = crate::sl::sl_buffer_load_key(key.type_id, key.group_id, key.instance_id)?;
        Some(Rc::new(PngBufferResource(Some(buf))))
    }
}

impl ::av_lib::sl_buffer::SLBufferResourceManager for AppSLBufferRm {
    fn test_for_key(&self, key: &mut PersistResourceKey) -> bool {
        real_rm().is_some_and(|rm| persist::iface::PersistResourceManagerInterface::test_for_key(&*rm, key))
    }
    fn get_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: &mut Option<Rc<dyn ::av_lib::sl_buffer::BufferResource>>,
        color_type: u32,
    ) -> bool {
        if key.type_id == ::av_lib::sl_buffer::TYPE_PNG {
            let Some(res) = Self::png_resource(key) else { return false };
            *out = Some(res);
            return true;
        }
        let Some(rm) = real_rm() else { return false };
        let mut b = None;
        let ok =
            persist::iface::PersistResourceManagerInterface::get_resource(&*rm, key, iid, &mut b, color_type, None);
        if ok {
            *out = Self::buffer_resource(b);
        }
        ok
    }
    fn get_private_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: &mut Option<Rc<dyn ::av_lib::sl_buffer::BufferResource>>,
        color_type: u32,
    ) -> bool {
        if key.type_id == ::av_lib::sl_buffer::TYPE_PNG {
            let Some(res) = Self::png_resource(key) else { return false };
            *out = Some(res);
            return true;
        }
        let Some(rm) = real_rm() else { return false };
        let mut b = None;
        let ok = persist::iface::PersistResourceManagerInterface::get_private_resource(
            &*rm, key, iid, &mut b, color_type, None,
        );
        if ok {
            *out = Self::buffer_resource(b);
        }
        ok
    }
}
