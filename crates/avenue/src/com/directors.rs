//! Each function builds its director by calling `AddCls` in order, then calls `add(fw, director)` (`AddDirector`) and `OnStart` where the constructor does, and returns `true`.
//! A class registered without a COM port uses `not_ported_factory!` in place of the factory. Its CLSID stays in the table, and whoever asks for the object gets one that answers no IID, so `GetClassObject` fails and the boot reports the class.
//! Here the assembled `COMDllDirector` is handed to the root director by value, as `SCLua` in `com_director.rs` is, rather than being a local static accessed through a getter.

use std::rc::Rc;

use av_base::Framework;
#[cfg(test)]
use av_iface::ExemplarCacheInterface;
#[cfg(test)]
use av_iface::IID_ISC_EXEMPLAR_CACHE;
use av_res::res_lib_com_director::{self as reslib, ResourceLibCOMDirector};
use framework::Object;
use framework::class_registry::COMDllDirector;

use crate::app::services::hosted::Hosted;
use crate::com_factory;
use crate::ids::{CLSID_GZPERSISTRESOURCEMANAGER, IID_IGZPERSISTRESOURCEMANAGER, SID_RESOURCE_MANAGER};

pub type Add = fn(&Framework, COMDllDirector);

// ---------------------------------------------------------------------------------------------
// ResManCOMDirector (Persist)
// ---------------------------------------------------------------------------------------------

/// Creates the resource manager as `crate::res::ResourceManager`, the same class `AddSystemServices` registers when COM provides nothing. The class object is a [`ComService`](super::ComService) that answers `PersistResourceManagerInterface`, `SystemServiceInterface` and `1`, and the resulting service is the same as on the path without COM.
fn create_gz_resource_manager() -> Box<dyn Object> {
    Box::new(crate::com::ComRc(std::rc::Rc::new(super::ComService::new(
        "cGZPersistResourceManager",
        &[IID_IGZPERSISTRESOURCEMANAGER, 0x287fb697, 0x00000001],
        || {
            crate::res::register_service_faces(&crate::res::ResourceManager::new());
            Hosted::new("cGZPersistResourceManager", SID_RESOURCE_MANAGER, 1_000_000).build()
        },
    ))))
}

/// Registers 15 classes via `AddCls`, in order. The parent director does not call this one's `OnStart`.
/// The factories build: a [`crate::db_segment::DBSegmentPackedFile`]; a `persist::iface` resource key list; the resource manager described above; a [`crate::db_sdf_segment`] directory-files segment; and a [`crate::sl_token`] token resource factory.
pub fn gzresman(fw: &Framework, add: Add) -> bool {
    let mut d = COMDllDirector::new();
    // Creates a DB serial record exposed as an `FileInterface`, constructed with a null argument.
    d.add_class_rc(0x0a32c0da, || ::av_lib::utility::DBSerialRecordAsFile::new(None) as Rc<dyn framework::Object>);
    // Creates a DB-segment multi-packed-files object.
    d.add_class(0x090f8619, com_factory!(crate::res::DirectoryFilesSegment::new()));
    d.add_class(0x086d4a89, com_factory!(crate::db_segment::DBSegmentPackedFile::new()));
    d.add_class(0xa079ce1b, com_factory!(crate::db_sdf_segment::DBSegmentDirectoryFiles::new()));
    d.add_class(0x656b8f2d, com_factory!(persist::iface::PersistResourceKeyList::new()));
    // Creates a persistent resource factory for string resources.
    d.add_class(0x00436eb4, super::classes_misc::create_string_resource_factory);
    d.add_class(CLSID_GZPERSISTRESOURCEMANAGER, create_gz_resource_manager);
    d.add_class(0x02ae197f, super::classes_misc::create_sl_token_resource_factory);
    d.add_class(0x42e411c2, super::classes_misc::create_gz_win_key_accelerator_res_factory);
    d.add_class(0xbb194c78, com_factory!(crate::persist_serializer::PersistSurveyorWriter::new()));
    d.add_class(0x5b101e6b, com_factory!(crate::persist_serializer::PersistBinaryReader::new()));
    d.add_class(0xbb100367, com_factory!(crate::persist_serializer::PersistBinaryWriter::new()));
    d.add_class(0x3b0ab2b4, com_factory!(crate::persist_serializer::PersistASCIIWriter::new()));
    d.add_class(0x035990a3, com_factory!(persist::fast_compression::FastCompression3::new()));
    d.add_class(0x0a63df8c, super::classes_misc::create_binary_resource_factory);
    add(fw, d);
    true
}

// ---------------------------------------------------------------------------------------------
// ResourceCOMDirectorW32 (Persist/Win32)
// ---------------------------------------------------------------------------------------------

/// Registers 4 classes via `AddCls`. Its `OnStart` is the base director's, which returns 1.
pub fn gzresource_w32(fw: &Framework, add: Add) -> bool {
    let mut d = COMDllDirector::new();
    // Creates a persistent buffer resource factory.
    d.add_class(
        super::classes_persist_buffer::CLSID_GZ_PERSIST_BUFFER_RESOURCE_FACTORY,
        super::classes_persist_buffer::create_gz_persist_buffer_resource_factory,
    );
    // Creates a buffer resource factory.
    d.add_class(
        super::classes_buffer::CLSID_GZ_BUFFER_RESOURCE_FACTORY,
        super::classes_buffer::create_gz_buffer_resource_factory,
    );
    d.add_class(super::classes_persist::CLSID_RZ_CURSOR, super::classes_persist::create_rz_cursor);
    d.add_class(0xc8696797, super::classes_persist::create_rz_cursor_resource_factory);
    add(fw, d);
    true
}

// ---------------------------------------------------------------------------------------------
// cGXCOMDirector (image codecs)
// ---------------------------------------------------------------------------------------------

/// Registers 3 classes via `AddCls`. Its `OnStart` is the base's, which returns 1.
pub fn gimex(fw: &Framework, add: Add) -> bool {
    let mut d = COMDllDirector::new();
    // Creates an image factory.
    d.add_class(0xa2ffb5d3, crate::com_factory!(crate::gimex_factory::GimexFactory::new()));
    // Creates an image reader.
    d.add_class(crate::gimex_rw::CLSID_GZ_GIMEX_READER, crate::com_factory!(crate::gimex_rw::GimexReader::new()));
    // Creates an image writer.
    d.add_class(crate::gimex_rw::CLSID_GZ_GIMEX_WRITER, crate::com_factory!(crate::gimex_rw::GimexWriter::new()));
    add(fw, d);
    true
}

// ---------------------------------------------------------------------------------------------
// ResourceLibCOMDirector (Res)
// ---------------------------------------------------------------------------------------------

/// The av_res director registers 25 classes via `AddCls` in its constructor. Its `OnStart`, using the game context (`ctx().fw()`, `ctx().create`), installs the exemplar cache as a system service and adds the director as a hook. The hook's `PreAppInit` registers the exemplar and cohort factories with the resource manager service.
/// Here the director is the `Rc` returned by `get_sc4_resource_lib_com_director`. The root director receives by value a `COMDllDirector` with the same table ([`reslib::CLASS_TABLE`], registered in the same order); the `Rc`'s base is not produced from it.
pub fn register_resource_lib(fw: &Framework, add: Add) -> bool {
    let d: Rc<ResourceLibCOMDirector> = crate::com_director::get_resource_lib_com_director();
    let mut base = COMDllDirector::new();
    for (clsid, f) in reslib::CLASS_TABLE {
        // The three resource factories go out as PersistResourceFactory faces the persist
        // resource manager can hold (`com/classes_misc.rs`); the table's own entries only answer
        // The interface lookup by reference.
        let f = match clsid {
            reslib::CLSID_SC_RES_EXEMPLAR_FACTORY => super::classes_misc::create_sc_res_exemplar_factory,
            reslib::CLSID_SC_RES_EXEMPLAR_COHORT_FACTORY => super::classes_misc::create_sc_res_exemplar_cohort_factory,
            reslib::CLSID_S3D_RES_SPRITE_ANIM_FACTORY => super::classes_misc::create_res_sprite_anim_factory,
            _ => f,
        };
        base.add_class(clsid, f);
    }
    add(fw, base);
    d.on_start()
}

// ---------------------------------------------------------------------------------------------
// ScriptCOMDirector (Script)
// ---------------------------------------------------------------------------------------------

/// Registers 2 classes via `AddCls`. Its `OnStart` only returns 1.
pub fn gzscript(fw: &Framework, add: Add) -> bool {
    let mut d = COMDllDirector::new();
    // Creates a script terp.
    d.add_class(0xba2e7953, create_script_terp);
    // Creates a script vocab.
    d.add_class(0xba2e7954, create_script_vocab);
    add(fw, d);
    // The start hook does nothing beyond returning 1 (true).
    true
}

/// The COM object of a script class (the terp, vocab, scriptable control set and legacy control
/// classes): the reference count and the Rust object. The original's interface answers the class's
/// IIDs (all with the same Rust object: the port has no subobjects) and the `AddRef` of a hit is
/// `GetClassObject`'s; `obj` is the `Rc<RefCell<T>>`.
///
/// Unlike the original game, the object is freed by the `Drop` of the last `Rc`, not by a `delete
/// this` on the last Release.
pub struct ScriptCom<T: 'static> {
    pub class_name: &'static str,
    iids: &'static [u32],
    pub obj: Rc<std::cell::RefCell<T>>,
}

impl<T: 'static> ScriptCom<T> {
    pub fn new(class_name: &'static str, iids: &'static [u32], obj: T) -> Self {
        ScriptCom { class_name, iids, obj: Rc::new(std::cell::RefCell::new(obj)) }
    }
}

impl<T: 'static> Object for ScriptCom<T> {
    // The IIDs of the class's interface lookup: every one answers the same Rust object. The AddRef
    // of a hit is GetClassObject's (it takes it when `query_face` answers). Unlike the original
    // game, the Rust object (`obj`) is read through the class itself, so the face under each IID is
    // the object as a Object (the original hands out the object itself for every one).
    framework::interfaces! { ScriptCom<T> {
        _ id => |o, iid| o.iids.contains(&iid).then(|| framework::answer!(dyn Object, o.clone())),
    } }
}

/// Creates a script terp. Its interface answers `ScriptTerp` (`0x5a2c1570`) and `1`.
fn create_script_terp() -> Box<dyn Object> {
    Box::new(crate::com::ComRc(std::rc::Rc::new(ScriptCom::new(
        "cGZScriptTerp",
        &[0x0000_0001, 0x5a2c_1570],
        script::terp::ScriptTerp::new(),
    ))))
}

/// Creates a script vocab. Its interface answers `ScriptVocab` (`0x1a2bdebb`) and `1`.
fn create_script_vocab() -> Box<dyn Object> {
    Box::new(crate::com::ComRc(std::rc::Rc::new(ScriptCom::new(
        "cGZScriptVocab",
        &[0x0000_0001, 0x1a2b_debb],
        script::terp::Vocab::new(),
    ))))
}

/// Creates a UI script service, a system service with ID `0x5a356e15` and priority `-3000000`. The IIDs it answers are those of its own query and of the system service base's query.
fn create_script_service() -> Box<dyn Object> {
    Box::new(crate::com::ComRc(std::rc::Rc::new(crate::com::ComService::new(
        "cGZUIScriptService",
        &[0xfa35_62fa, 0x0000_0001, 0x1a2b_deb8, 0x1a2b_deb9, 0x1a2b_deba, 0x7a4a_48ed, 0x287f_b697],
        crate::app::services::new_ui_script_service,
    ))))
}

/// Creates a scriptable control set. Its interface answers `RenderControlSet` (`0xfa35615f`), `1`, and `ScriptableControlSet` (`0x1a35608a`).
fn create_script_control_set() -> Box<dyn Object> {
    Box::new(crate::com::ComRc(std::rc::Rc::new(ScriptCom::new(
        "cGZScriptableControlSet",
        &[0xfa35_615f, 0x0000_0001, 0x1a35_608a],
        script::ui::service::ScriptableControlSet::default(),
    ))))
}

/// Creates a legacy control. Its interface answers `LegacyControl` (`0x9a4527cb`), `1`, `RenderControl` (`0x5a356159`) and `ScriptableControl` (`0x1a356083`).
fn create_legacy_control() -> Box<dyn Object> {
    Box::new(crate::com::ComRc(std::rc::Rc::new(ScriptCom::new(
        "cGZLegacyControl",
        &[0x9a45_27cb, 0x0000_0001, 0x5a35_6159, 0x1a35_6083],
        script::ui::legacy_control::LegacyControl::new(),
    ))))
}

// ---------------------------------------------------------------------------------------------
// UIScriptCOMDirector (UIScript)
// ---------------------------------------------------------------------------------------------

/// Creates a custom window, returned as a COM object. The class is av_win's (`av_win::controls::custom`, in av_win's window registry). The object is the window wrapped in av_res's `ComWin` adapter, which answers the same queries as the window's the interface lookup.
fn create_gz_win_custom() -> Box<dyn Object> {
    let w = av_win::com::create_window(av_win::controls::custom::CLSID_GZWIN_CUSTOM)
        .expect("cGZWinCustom registrada no av-win (controls::custom::register)");
    Box::new(reslib::ComRc(reslib::ComWin::new(w)))
}

/// Registers 4 classes via `AddCls`, then runs `OnStart`.
/// The UI script service is a [`ComService`](crate::com::ComService): `OnStart` puts it in the framework, and `AddSystemServices` (`app/services.rs`) only performs the `GetSystemService` lookup. It is the service's only object.
pub fn gzuiscript(fw: &Framework, add: Add) -> bool {
    let mut d = COMDllDirector::new();
    // Creates the UI script service.
    d.add_class(0xfa3562fb, create_script_service);
    // Creates a scriptable control set.
    d.add_class(0x5a354595, create_script_control_set);
    // Creates a legacy control.
    d.add_class(0xfa450242, create_legacy_control);
    d.add_class(av_win::controls::custom::CLSID_GZWIN_CUSTOM, create_gz_win_custom);
    add(fw, d);
    gzuiscript_on_start(fw)
}

/// Requests the class object for `0xfa3562fb` from COM, asking for the system-service interface (`0x287fb697`). If one is obtained, it is added to the framework as a system service and then released. Returns 1.
fn gzuiscript_on_start(fw: &Framework) -> bool {
    let obj = fw.com_ref().get_class_object_rc(0xfa3562fb, 0x287fb697);
    if let Some(obj) = obj
        && let Some(s) = super::com_service(&obj).and_then(|c| c.take_service())
    {
        fw.add_system_service(s);
    }
    true
}

#[cfg(test)]
mod tests;
