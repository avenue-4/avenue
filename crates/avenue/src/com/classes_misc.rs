//! COMDirector factories: Lib/effects/path info/prop placement properties (`factory_s3d`,
//! sheet J1-F-s3d) and UI, Lua console and framework (`factory_ui`, sheet J1-F-ui). Same format as `classes.rs`.

use std::rc::Rc;

use av_iface::PersistDBSerialRecord;
use framework::Object;
use framework::class_registry::ClassObjectFactory;
use framework::object::RoleLookup as _;
use persist::iface::{PersistDBRecord, PersistResourceFactory, PersistResourceInterface};

use crate::com_factory;
use framework::cast::*;

pub fn factory(clsid: u32) -> Option<ClassObjectFactory> {
    factory_s3d(clsid).or_else(|| factory_ui(clsid))
}

/// A system service of the table as [`super::ComService`] (the IIDs its interface answers,
/// `tools/sc4skel.py`): `AddSystemServices` takes the service from it.
macro_rules! service_factory {
    ($name:literal, [$($iid:literal),*], $make:path) => {{
        fn factory() -> Box<dyn ::framework::Object> {
            Box::new(crate::com::ComRc(std::rc::Rc::new(super::ComService::new($name, &[$($iid),*], $make))))
        }
        factory as ClassObjectFactory
    }};
}

/// J1-F-s3d: the `Lib` classes, PathInfoFactory and EffectsResourceFactory.
fn factory_s3d(clsid: u32) -> Option<ClassObjectFactory> {
    Some(match clsid {
        // Camera
        0xe9c6262a => com_factory!(av_scene3d::com::CameraCom::new()),
        // FSHTextureFactory
        0x3ab50e2a => com_factory!(PersistFactory::new(av_scene3d::fsh_texture::FSHTextureFactory)),
        // ResModelFactory
        0xfad0f0b6 => com_factory!(PersistFactory::new(av_scene3d::res_model::ResModelFactory)),
        // PathInfoFactory
        0x496678fe => com_factory!(PersistFactory::new(av_automata::path_info::PathInfoFactory)),
        // EffectsResourceFactory
        0xea5118b5 => com_factory!(av_effects::effects_resource::EffectsResourceFactory::new()),
        0xa83479ea => create_prop_placement_properties_factory as ClassObjectFactory,
        0x9ac0e23c => service_factory!(
            "cS3DTextureBindingFactory",
            [0xfac0e219, 0x00000001, 0x088ceb67, 0x287fb697],
            crate::app::services::new_texture_binding_factory
        ),
        0x9ac0e23d => service_factory!(
            "cS3DMaterialManager",
            [0xfac0e21a, 0x287fb697, 0x00000001],
            crate::app::services::new_material_manager
        ),
        _ => return None,
    })
}

// Resource factories built on the shared persist-resource base factory.

/// What a PersistResourceFactory child overrides: slot 9 CreateInstance(type, iid, void**),
/// slot 11 `SerialRead` and slot 12 `SerialWrite`. `face` is `Some` when the resources it makes are
/// PersistResourceInterface objects in the port, so the base's PersistResourceFactory works.
pub(super) trait ResourceFactoryChild: 'static {
    fn create_instance(&self, type_id: u32, iid: u32) -> Option<framework::DynObj>;
    /// The child's own interface, which its interface answers before the base's (0 means none). `query_rc` of it gives the `Rc<PersistFactory<F>>`.
    const OWN_IID: u32 = 0;
    fn serial_read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool;
    fn serial_write(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool;
    const FACE: bool;
    /// Exists only in Avenue: a resource of this factory was just read from a record and handed out through
    /// `iid`. Nothing happens by default; the exemplar factory applies exemplar patches here when a mod turns
    /// them on.
    fn loaded_from_record(&self, _res: &Rc<dyn PersistResourceInterface>, _iid: u32) {}
}

impl ResourceFactoryChild for persist::PersistBinaryResourceFactory {
    fn create_instance(&self, type_id: u32, iid: u32) -> Option<framework::DynObj> {
        persist::PersistBinaryResourceFactory::create_instance(self, type_id, iid)
    }
    /// Accepts only type `0xca63e2a3` and the `0xca63d8e9` face; otherwise returns false.
    /// A record of size 0 is `SetData(null, 0)`. Otherwise allocates `size` bytes, reads the whole size with `GetFieldVoid` (returning false if that fails) and passes it to `SetData`.
    fn serial_read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        use persist::binary_resource::PERSIST_BINARY_RESOURCE_TYPE;
        if res.get_type() != PERSIST_BINARY_RESOURCE_TYPE {
            return false;
        }
        // The interface lookup (0xca63d8e9): the typed accessor of the binary resource
        let Some(bin) = res.as_binary_resource() else {
            return false;
        };
        let n = rec.get_size();
        if n == 0 {
            return bin.set_data(None);
        }
        let mut buf = vec![0u8; n as usize];
        if !rec.get_field_void(&mut buf, n) {
            return false;
        }
        bin.set_data(Some(&buf))
    }
    /// Type and face are checked as in `serial_read`. No data or a length of 0 returns true without writing.
    /// Otherwise writes `length` bytes with `SetFieldVoid`.
    fn serial_write(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        use persist::binary_resource::PERSIST_BINARY_RESOURCE_TYPE;
        if res.get_type() != PERSIST_BINARY_RESOURCE_TYPE {
            return false;
        }
        // The interface lookup (0xca63d8e9): the typed accessor of the binary resource
        let Some(bin) = res.as_binary_resource() else {
            return false;
        };
        let n = bin.get_data_length() as usize;
        match bin.get_data() {
            Some(d) if n != 0 => rec.set_field_void(&d[..n]),
            _ => true,
        }
    }
    const FACE: bool = true;
}

/// Hands out the binary resource factory as an `PersistResourceFactory` through COM.
pub fn create_binary_resource_factory() -> Box<dyn Object> {
    Box::new(crate::com::ComRc(PersistFactory::new(persist::PersistBinaryResourceFactory)))
}

impl ResourceFactoryChild for persist::string_resource::StringResourceFactory {
    fn create_instance(&self, type_id: u32, iid: u32) -> Option<framework::DynObj> {
        persist::string_resource::StringResourceFactory::create_instance(self, type_id, iid)
    }
    /// Accepts only type `0x2026960b` and the `StringInterface` face (`0x089b7dc8`); otherwise returns false.
    /// Then reads the field as a string with `GetFieldString` into that face.
    fn serial_read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        use persist::string_resource::STRING_RESOURCE_TYPE;
        if res.get_type() != STRING_RESOURCE_TYPE {
            return false;
        }
        let Some(s) = res.as_string() else {
            return false;
        };
        let mut text = framework::string::EngineString::new();
        let ok = rec.get_field_string(&mut text);
        s.from_char(text.as_str());
        ok
    }
    /// Same checks as `serial_read`, but writes with `SetFieldString`.
    fn serial_write(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        use persist::string_resource::STRING_RESOURCE_TYPE;
        if res.get_type() != STRING_RESOURCE_TYPE {
            return false;
        }
        let Some(s) = res.as_string() else {
            return false;
        };
        rec.set_field_string(&framework::string::EngineString::from_str(&s.to_char()))
    }
    const FACE: bool = true;
}

impl ResourceFactoryChild for crate::sl_token::SLTokenResourceFactory {
    fn create_instance(&self, type_id: u32, iid: u32) -> Option<framework::DynObj> {
        crate::sl_token::SLTokenResourceFactory::create_instance(self, type_id, iid)
    }
    fn serial_read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        crate::sl_token::SLTokenResourceFactory::serial_read(self, res, rec)
    }
    fn serial_write(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        crate::sl_token::SLTokenResourceFactory::serial_write(self, res, rec)
    }
    const FACE: bool = true;
}

/// Allocates a new SL token resource factory, a persist resource factory, and returns it as a `dyn Object`.
pub fn create_sl_token_resource_factory() -> Box<dyn Object> {
    Box::new(crate::com::ComRc(PersistFactory::new(crate::sl_token::SLTokenResourceFactory)))
}

/// Allocates a 32-byte persist resource factory around the string resource factory.
pub fn create_string_resource_factory() -> Box<dyn Object> {
    Box::new(crate::com::ComRc(PersistFactory::new(persist::string_resource::StringResourceFactory)))
}

impl ResourceFactoryChild for av_automata::path_info::PathInfoFactory {
    /// Returns the requested face (the persist-resource face or `PathInfoInterface`) of a newly created path info object.
    fn create_instance(&self, type_id: u32, iid: u32) -> Option<framework::DynObj> {
        let p = av_automata::path_info::PathInfoFactory::create_instance(self, type_id, iid)?;
        p.by_id(iid)
    }
    /// Reads the resource's type (via `GetType`) and the path info object behind it.
    fn serial_read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let Some(info) = av_automata::path_info::PathInfo::concrete(res) else { return false };
        av_automata::path_info::PathInfoFactory::serial_read(self, res.get_type(), &info, &**rec)
    }
    /// Always returns false.
    fn serial_write(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let _ = (res, rec);
        false
    }
    const FACE: bool = true;
}

/// FSHTextureFactory (av_scene3d): the textures are [`av_scene3d::res_com::FSHTextureRes`].
impl ResourceFactoryChild for av_scene3d::fsh_texture::FSHTextureFactory {
    /// The three-argument variant of this call passes 0, 0 for the extra arguments.
    fn create_instance(&self, type_id: u32, iid: u32) -> Option<framework::DynObj> {
        let t = av_scene3d::res_com::FSHTextureRes::create(type_id, iid)?;
        t.by_id(iid)
    }
    fn serial_read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let Some(t) = av_scene3d::res_com::FSHTextureRes::concrete(res) else { return false };
        t.serial_read(&**rec)
    }
    /// Always returns false.
    fn serial_write(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let _ = (res, rec);
        false
    }
    const FACE: bool = true;
}

/// ResModelFactory (av_scene3d): the models are [`av_scene3d::res_com::ResModelRes`].
impl ResourceFactoryChild for av_scene3d::res_model::ResModelFactory {
    fn create_instance(&self, type_id: u32, iid: u32) -> Option<framework::DynObj> {
        let m = av_scene3d::res_com::ResModelRes::create(type_id, iid)?;
        m.by_id(iid)
    }
    fn serial_read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let Some(m) = av_scene3d::res_com::ResModelRes::concrete(res) else { return false };
        m.serial_read(&**rec)
    }
    /// Always returns false.
    fn serial_write(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let _ = (res, rec);
        false
    }
    const FACE: bool = true;
}

/// ResSpriteAnimFactory (av_scene3d): the animations and tables are
/// [`av_scene3d::res_com::ResSpriteAnimRes`] / [`av_scene3d::res_com::ResSpriteAnimTableRes`].
impl ResourceFactoryChild for av_scene3d::res_sprite_anim::ResSpriteAnimFactory {
    fn create_instance(&self, type_id: u32, iid: u32) -> Option<framework::DynObj> {
        av_scene3d::res_com::create_sprite_anim_resource(type_id, iid)
    }
    fn serial_read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        av_scene3d::res_com::sprite_anim_serial_read(res, &**rec)
    }
    /// Always returns false.
    fn serial_write(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let _ = (res, rec);
        false
    }
    const FACE: bool = true;
}

/// cSCResExemplarFactory (av_lib), in a `RefCell` for `SerialWrite`'s `&mut self` (the write mode
/// and the names it loads).
impl ResourceFactoryChild for std::cell::RefCell<::av_lib::sc_res_exemplar_factory::ResExemplarFactory> {
    /// Returns the `PersistResourceInterface` face that the base class requests.
    fn create_instance(&self, type_id: u32, iid: u32) -> Option<framework::DynObj> {
        let ex = self.borrow().create_instance(type_id, iid)?;
        // The QI inside create_instance already counted the caller's reference.
        Some(if iid == persist::iface::IID_IGZ_PERSIST_RESOURCE {
            framework::answer!(dyn PersistResourceInterface, ex)
        } else {
            (ex.clone().by_id(iid)?) as _
        })
    }
    fn serial_read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let Some(ex) = ::av_lib::sc_res_exemplar::ResExemplar::concrete(res) else { return false };
        self.borrow().serial_read(&ex, &**rec)
    }
    fn serial_write(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let Some(ex) = ::av_lib::sc_res_exemplar::ResExemplar::concrete(res) else { return false };
        self.borrow_mut().serial_write(&ex, &**rec)
    }
    const FACE: bool = true;
    /// Exists only in Avenue: exemplar patching, which is off unless a mod turns it on.
    fn loaded_from_record(&self, res: &Rc<dyn PersistResourceInterface>, iid: u32) {
        ::av_res::exemplar_patches::resource_loaded(res, iid);
    }
}

/// cSCResExemplarCohortFactory (av_res), the twin of the exemplar's.
impl ResourceFactoryChild for std::cell::RefCell<::av_res::res_exemplar::ResExemplarCohortFactory> {
    fn create_instance(&self, type_id: u32, iid: u32) -> Option<framework::DynObj> {
        let c = self.borrow().create_instance(type_id, iid)?;
        Some(if iid == persist::iface::IID_IGZ_PERSIST_RESOURCE {
            framework::answer!(dyn PersistResourceInterface, c)
        } else {
            (c.clone().by_id(iid)?) as _
        })
    }
    fn serial_read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let Some(c) = ::av_res::res_exemplar::ResExemplarCohort::concrete(res) else { return false };
        self.borrow().serial_read(&c, &**rec)
    }
    fn serial_write(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let Some(c) = ::av_res::res_exemplar::ResExemplarCohort::concrete(res) else { return false };
        self.borrow_mut().serial_write(&c, &**rec)
    }
    const FACE: bool = true;
}

/// Exposed to COM as [`create_sc_res_exemplar_factory`].
pub fn create_sc_res_exemplar_cohort_factory() -> Box<dyn Object> {
    Box::new(crate::com::ComRc(PersistFactory::new(std::cell::RefCell::new(
        ::av_res::res_lib_com_director::ResourceLibCOMDirector::create_sc_res_exemplar_cohort_factory(),
    ))))
}

/// Returns the sprite animation resource factory as the `PersistResourceFactory` that the resource manager's `RegisterObjectFactory` requests through COM.
pub fn create_res_sprite_anim_factory() -> Box<dyn Object> {
    Box::new(crate::com::ComRc(PersistFactory::new(
        ::av_res::res_lib_com_director::ResourceLibCOMDirector::create_res_sprite_anim_factory(),
    )))
}

/// Returns the exemplar factory as the `PersistResourceFactory` that the resource manager's `RegisterObjectFactory` requests through COM.
pub fn create_sc_res_exemplar_factory() -> Box<dyn Object> {
    Box::new(crate::com::ComRc(PersistFactory::new(std::cell::RefCell::new(
        ::av_res::res_lib_com_director::ResourceLibCOMDirector::create_sc_res_exemplar_factory(),
    ))))
}

/// A child of the persist resource factory, handed out as a COM object by COM.
/// Unlike the original game, the reference count is the `Rc`'s, and no critical section is kept,
/// because the port's resource manager runs on the game thread.
pub(super) struct PersistFactory<F: ResourceFactoryChild> {
    pub(super) child: F,
}

impl<F: ResourceFactoryChild> PersistFactory<F> {
    /// Builds the base persist resource factory around the child factory.
    pub(super) fn new(child: F) -> Rc<Self> {
        Rc::new(PersistFactory { child })
    }
}

impl<F: ResourceFactoryChild> Object for PersistFactory<F> {
    // The IIDs `0xa56b8f17` and `1` return `this`. The child's own IID (`F::OWN_IID`) returns the concrete factory.
    // The `PersistResourceFactory` face is handed out only when `F::FACE` is set.
    // The child's own IID identifies the concrete face, i.e. the interface for `PersistFactory<F>`.
    framework::interfaces! { PersistFactory<F> {
        dyn PersistResourceFactory => |o| if F::FACE { Some(o.clone() as Rc<dyn PersistResourceFactory>) } else { None },
        dyn Object,
        _ id => |o, iid| (F::OWN_IID != 0 && iid == F::OWN_IID).then(|| o.clone() as framework::DynObj),
    } }
}

impl<F: ResourceFactoryChild> PersistFactory<F> {
    /// The body shared by Read and Write: asks the record for its serial-record interface. Returns false without it; otherwise calls `SerialRead` or `SerialWrite` and releases the serial record.
    fn serial(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBRecord>, write: bool) -> bool {
        let Some(serial) = Rc::clone(rec).as_serial_record() else {
            return false;
        };
        if write { self.child.serial_write(res, &serial) } else { self.child.serial_read(res, &serial) }
    }
}

impl<F: ResourceFactoryChild> PersistResourceFactory for PersistFactory<F> {
    /// Forwards to the three-argument `CreateInstance`; `out` is written only on success.
    fn create_instance(
        &self,
        type_id: u32,
        iid: u32,
        out: &mut Option<framework::DynObj>,
        _a3: u32,
        _outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        match self.child.create_instance(type_id, iid) {
            Some(o) => {
                *out = Some(o);
                true
            }
            None => false,
        }
    }
    /// Creates a resource of the record's type through the child factory's `CreateInstance`. When the flag is zero and no outer object is given, the first create path is used; otherwise the second, and both reach the child here. Sets the resource's key from the record, reads it from the record, and if that succeeds queries the resource for the requested interface. The resource is released in both cases. No lock is taken, since the resource manager runs on the game thread.
    fn create_instance_from_record(
        &self,
        rec: &Rc<dyn PersistDBRecord>,
        iid: u32,
        out: &mut Option<framework::DynObj>,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        let mut obj = None;
        if !PersistResourceFactory::create_instance(
            self,
            rec.get_key().type_id,
            persist::iface::IID_IGZ_PERSIST_RESOURCE,
            &mut obj,
            flags,
            outer,
        ) {
            return false;
        }
        let Some(res) = obj.and_then(|b| b.role::<dyn PersistResourceInterface>()) else {
            return false;
        };
        res.set_key(&rec.get_key());
        if !self.read(&res, rec) {
            return false;
        }
        match res.clone().by_id(iid) {
            Some(b) => {
                *out = Some(b);
                self.child.loaded_from_record(&res, iid);
                true
            }
            None => false,
        }
    }
    fn read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBRecord>) -> bool {
        self.serial(res, rec, false)
    }
    fn write(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBRecord>) -> bool {
        self.serial(res, rec, true)
    }
}

/// UI factories for the `Frame` and framework entries of the director's class table. The `Frame` tools Lua console and its views have no port yet and remain `not_ported_factory!`.
fn factory_ui(clsid: u32) -> Option<ClassObjectFactory> {
    Some(match clsid {
        // Allocates a message queue manager and returns its interface.
        0x452294df => com_factory!(::framework::message_queue2::MessageQueueManager2::new()),
        0x46df45e7 => com_factory!(::framework::message2::StandardMessage::new()),
        0xeba2be1a => create_gz_win_lua_script_console as ClassObjectFactory,
        0x6ba6cd0c => create_gz_win_lua_script_view as ClassObjectFactory,
        0xabd63ed3 => create_gz_win_lua_script_view_call_stack as ClassObjectFactory,
        0x6bd941eb => create_gz_win_lua_script_view_variables as ClassObjectFactory,
        0xebd9423c => create_gz_win_lua_script_view_breakpoints as ClassObjectFactory,
        _ => return None,
    })
}

// ---------------------------------------------------------------------------------------------
// The Lua script debugger windows
// ---------------------------------------------------------------------------------------------

/// What av_win's Lua script windows take from the framework: the LuaScriptServer face
/// (0x4bd10133, 0x4bd10129; its `RefCell` behind `ScriptServerFace`, which never blocks on a
/// borrowed server), the MessageServer2Interface, the UI script service (`CreateWindowFromScript`
/// with the key {0, 0x96a006b0, instance}) and `DDir`.
struct LuaScriptWinHost;

impl av_win::lua_script::LuaScriptHost for LuaScriptWinHost {
    fn script_server(&self) -> Option<Rc<dyn script::lua::LuaScriptServerInterface>> {
        let s = av_iface::prelude::ctx().try_lua_script_server()?;
        Some(Rc::new(script::lua::ScriptServerFace(s)))
    }
    fn message_server2(&self) -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
        av_iface::prelude::ctx().try_ms2_service()
    }
    fn create_window_from_script(
        &self,
        instance: u32,
        parent: Option<&av_win::WinRef>,
        id: u32,
    ) -> Option<av_win::WinRef> {
        let key =
            crate::iface::ResourceKey { type_id: 0, group_id: av_win::lua_script::SCRIPT_GROUP, instance_id: instance };
        // The original passes the parent as is; the port's helper needs one.
        crate::sl::create_window_from_script_key(&key, parent?, id)
    }
    fn data_dir(&self) -> String {
        let mut s = framework::accessor::data_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        if !s.ends_with('/') {
            s.push('/');
        }
        s
    }
}

/// The Lua script windows' host is installed the first time one of their classes is made
/// (nothing else reaches those windows).
fn lua_script_window(clsid: u32) -> Box<dyn Object> {
    av_win::lua_script::set_host(Some(Rc::new(LuaScriptWinHost)));
    ui_window(av_win::lua_script::create_window(clsid).expect("a Lua script window class"))
}

/// Allocates a new Lua script console window.
pub fn create_gz_win_lua_script_console() -> Box<dyn Object> {
    lua_script_window(av_win::lua_script::CLSID_GZWIN_LUA_SCRIPT_CONSOLE)
}
/// Allocates a new Lua script view window.
pub fn create_gz_win_lua_script_view() -> Box<dyn Object> {
    lua_script_window(av_win::lua_script::CLSID_GZWIN_LUA_SCRIPT_VIEW)
}
pub fn create_gz_win_lua_script_view_call_stack() -> Box<dyn Object> {
    lua_script_window(av_win::lua_script::CLSID_GZWIN_LUA_SCRIPT_VIEW_CALL_STACK)
}
pub fn create_gz_win_lua_script_view_variables() -> Box<dyn Object> {
    lua_script_window(av_win::lua_script::CLSID_GZWIN_LUA_SCRIPT_VIEW_VARIABLES)
}
pub fn create_gz_win_lua_script_view_breakpoints() -> Box<dyn Object> {
    lua_script_window(av_win::lua_script::CLSID_GZWIN_LUA_SCRIPT_VIEW_BREAKPOINTS)
}

/// The UI windows of the scripted window director. A window with its own `Object` port (`MiniMap`, `AuraBar`) goes in a `ComRc` (its `query_rc` gives the faces); the others go in the director's `ComWindow`, like the other scripted windows.
fn ui_window(w: av_win::WinRef) -> Box<dyn Object> {
    Box::new(crate::com::ComRc(std::rc::Rc::new(crate::com_director2::ComWindow(w))))
}

/// Allocates an advice list window and returns its interface.
pub fn create_win_advice_list() -> Box<dyn Object> {
    ui_window(::av_ui::win_advice_list::WinAdviceList::new())
}

/// Allocates a mini map window and returns its interface.
pub fn create_win_mini_map() -> Box<dyn Object> {
    Box::new(super::ComRc(::av_ui::win_mini_map::WinMiniMap::new()))
}

/// Allocates an aura bar window and returns its interface.
pub fn create_win_aura_bar() -> Box<dyn Object> {
    Box::new(super::ComRc(::av_ui::win_aura_bar::WinAuraBar::new()))
}

/// Allocates an alert border window and returns its interface.
pub fn create_win_alert_border() -> Box<dyn Object> {
    ui_window(::av_ui::win_alert_border::WinAlertBorder::new())
}

/// Allocates a map view window and returns its interface.
pub fn create_win_map_view() -> Box<dyn Object> {
    ui_window(::av_ui::win_map_view::WinMapView::new())
}
// The IME candidate list window is created by `com_director2::create_sc4_win_ime_candidate_list`.

/// The key-config resource type, and the group shared by the game's three key configs.
pub const KEY_CONFIG_TYPE: u32 = 0xa2e3_d533;
pub const KEY_CONFIG_GROUP: u32 = 0x6a23_1eaa;
/// The resource's own interface ID.
pub const IID_RZ_WIN_KEY_ACCELERATOR_RES: u32 = 0x42e3_ea4b;

/// WinKeyAcceleratorRes as a COM object (sizeof 0x40): the PersistResource base (count, key)
/// and the parser's map (`av_win::key_accelerator::WinKeyAcceleratorRes`, see its divergence).
pub struct KeyAcceleratorResource {
    key: std::cell::Cell<persist::iface::PersistResourceKey>,
    pub res: av_win::key_accelerator::WinKeyAcceleratorRes,
}

framework::concrete_slot!(KeyAcceleratorResource);

impl KeyAcceleratorResource {
    /// Allocates a 0x40-byte resource on top of the persist base.
    pub fn new() -> Rc<Self> {
        {
            let rc = Rc::new(KeyAcceleratorResource {
                key: std::cell::Cell::new(persist::iface::PersistResourceKey {
                    type_id: 0,
                    group_id: 0,
                    instance_id: 0,
                }),
                res: av_win::key_accelerator::WinKeyAcceleratorRes::new(),
            });
            KeyAcceleratorResource::publish_concrete(&rc);
            rc
        }
    }
}

impl Object for KeyAcceleratorResource {
    // Answers the resource's own interface ID; otherwise defers to the persist base, which answers the persist-resource interface. The last face is the port's concrete type: the factory's serial read casts the resource, which has no interface ID of its own.
    framework::interfaces! { KeyAcceleratorResource {
        dyn av_win::key_accelerator::WinKeyAcceleratorResInterface,
        dyn PersistResourceInterface,
        dyn Object,
        struct KeyAcceleratorResource,
    } }
}

/// Interface ID used only by this port for the concrete resource type; it is not a registered ID.
pub const IID_PORT_RZ_WIN_KEY_ACCELERATOR_RES: u32 = 0xffff_0d15;
impl framework::object::InterfaceId for KeyAcceleratorResource {
    const IID: u32 = IID_PORT_RZ_WIN_KEY_ACCELERATOR_RES;
}
framework::role_slot!(KeyAcceleratorResource);

impl av_win::key_accelerator::WinKeyAcceleratorResInterface for KeyAcceleratorResource {
    /// Registers this resource with the given key accelerator.
    fn register_resources(&self, acc: &dyn av_win::key_accelerator::WinKeyAcceleratorInterface) -> bool {
        self.res.register_resources(acc)
    }
}

// Delegates the key and count accessors to the persist base.
persist::persist_resource_base!(KeyAcceleratorResource);

/// WinKeyAcceleratorResFactory (the PersistResourceFactory child, no state).
pub struct WinKeyAcceleratorResFactory;

impl ResourceFactoryChild for WinKeyAcceleratorResFactory {
    /// Only handles type `0xa2e3d533`: creates a new resource, then answers the requested interface ID `0x42e3ea4b` (adding a reference) or defers to the base the interface lookup.
    fn create_instance(&self, type_id: u32, iid: u32) -> Option<framework::DynObj> {
        if type_id != KEY_CONFIG_TYPE {
            return None;
        }
        let r = KeyAcceleratorResource::new();
        r.by_id(iid)
    }
    /// Delegates to the resource's serial read, which reads bytes with `GetFieldVoid`.
    fn serial_read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let Some(r) = KeyAcceleratorResource::concrete(res) else { return false };
        r.res.serial_read(&mut |b: &mut u8| {
            let mut one = [0u8; 1];
            let ok = rec.get_field_void(&mut one, 1);
            *b = one[0];
            ok
        })
    }
    /// Serial write is not supported: always returns false.
    fn serial_write(&self, res: &Rc<dyn PersistResourceInterface>, _rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        KeyAcceleratorResource::concrete(res).is_some_and(|r| r.res.serial_write())
    }
    const FACE: bool = true;
}

/// Creates the key-config resource factory, which the resource manager registers for type `0xa2e3d533`.
pub fn create_gz_win_key_accelerator_res_factory() -> Box<dyn Object> {
    Box::new(crate::com::ComRc(PersistFactory::new(WinKeyAcceleratorResFactory)))
}

/// Shared by the 3D view, app and region screen init: loads the key-config resource for this instance (type `0xa2e3d533`, group `0x6a231eaa`) through the resource manager, then creates the accelerator via the COM director (`0x42e967be`, `0xe2c1b3c4`) and registers the resource with it. The accelerator is not initialised here. Returns None when the resource or the accelerator is missing.
pub fn load_key_accelerator(instance: u32) -> Option<Rc<dyn av_win::key_accelerator::WinKeyAcceleratorInterface>> {
    let key = persist::iface::PersistResourceKey {
        type_id: KEY_CONFIG_TYPE,
        group_id: KEY_CONFIG_GROUP,
        instance_id: instance,
    };
    let res = av_iface::sl::get_resource::<dyn av_win::key_accelerator::WinKeyAcceleratorResInterface>(&key)?;
    let acc = match av_win::com::get_class_object(
        av_win::ids::CLSID_GZWIN_KEY_ACCELERATOR,
        av_win::ids::IID_IGZWINKEYACCELERATOR,
    )? {
        av_win::com::WinObject::KeyAccelerator(a) => a as Rc<dyn av_win::key_accelerator::WinKeyAcceleratorInterface>,
        _ => return None,
    };
    res.register_resources(&*acc);
    Some(acc)
}

#[cfg(test)]
mod tests_exemplar_patches;
#[cfg(test)]
mod tests_path_info_factory;

/// The placement-properties resource as a COM object: the persist base (its count and key),
/// then the serialized fields ([`av_lib::prop_occupant::PropPlacementProperties`]).
/// It uses the persist base's interface, and its destructors only run `Drop`.
pub struct PropPlacementPropertiesResource {
    key: std::cell::Cell<persist::iface::PersistResourceKey>,
    pub props: std::cell::RefCell<::av_lib::prop_occupant::PropPlacementProperties>,
}

framework::concrete_slot!(PropPlacementPropertiesResource);

impl PropPlacementPropertiesResource {
    /// Allocates the 0xc0-byte object, constructs the persist-resource base, and zeroes the four vectors at offset 0x24 in `create_instance`; see [`av_lib::prop_occupant::PropPlacementProperties::new`] for the other fields.
    pub fn new() -> Rc<Self> {
        {
            let rc = Rc::new(PropPlacementPropertiesResource {
                key: std::cell::Cell::new(persist::iface::PersistResourceKey {
                    type_id: 0,
                    group_id: 0,
                    instance_id: 0,
                }),
                props: std::cell::RefCell::new(::av_lib::prop_occupant::PropPlacementProperties::new()),
            });
            PropPlacementPropertiesResource::publish_concrete(&rc);
            rc
        }
    }
}

impl Object for PropPlacementPropertiesResource {
    // Answers the IIDs 0x456b8f1d and 1, each with an AddRef. The last face is this port's concrete type; `serial_read` and `serial_write` cast the resource they are given to it, and that resource has no interface ID to query for.
    framework::interfaces! { PropPlacementPropertiesResource {
        dyn PersistResourceInterface,
        dyn Object,
        struct PropPlacementPropertiesResource,
    } }
}

/// Interface ID for the concrete placement-properties face.
/// This exists only in Avenue; the game itself never defines it.
pub const IID_PORT_PROP_PLACEMENT_PROPERTIES: u32 = 0xffff_0d14;
impl framework::object::InterfaceId for PropPlacementPropertiesResource {
    const IID: u32 = IID_PORT_PROP_PLACEMENT_PROPERTIES;
}
framework::role_slot!(PropPlacementPropertiesResource);

// The persist-resource base supplies the type key and the count for this resource.
persist::persist_resource_base!(PropPlacementPropertiesResource);

/// Record accessors used by the serial functions: `GetFieldUint8(&mut u8)`, `GetFieldFloat32(&mut f32)`, `GetFieldVoid`, `SetFieldUint8`, `SetFieldFloat32` and `SetFieldVoid`.
struct SerialFields<'a>(&'a dyn PersistDBSerialRecord);

impl ::av_lib::prop_occupant::SerialRecordFields for SerialFields<'_> {
    fn get_field_uint8(&mut self, v: &mut u8) -> bool {
        self.0.get_field_uint8_ref(v)
    }
    fn get_field_float32(&mut self, v: &mut f32) -> bool {
        self.0.get_field_float32(v)
    }
    fn get_field_void(&mut self, v: &mut [u8]) -> bool {
        let n = v.len().trunc::<u32>();
        self.0.get_field_void(v, n)
    }
    fn set_field_uint8(&mut self, v: u8) -> bool {
        self.0.set_field_uint8(v)
    }
    fn set_field_float32(&mut self, v: f32) -> bool {
        self.0.set_field_float32(v)
    }
    fn set_field_void(&mut self, v: &[u8]) -> bool {
        self.0.set_field_void(v)
    }
}

impl ResourceFactoryChild for ::av_lib::prop_occupant::PropPlacementPropertiesFactory {
    /// Only type 0xa83479d3 is accepted. Creates a new placement-properties object and queries it for `iid`. If that query fails, the object is dropped and the result is `None`.
    fn create_instance(&self, type_id: u32, iid: u32) -> Option<framework::DynObj> {
        if type_id != ::av_lib::prop_occupant::TYPE_ID_PROP_PLACEMENT_PROPERTIES {
            return None;
        }
        let r = PropPlacementPropertiesResource::new();
        r.by_id(iid)
    }
    /// Reads the placement-properties fields from the resource, using the av_lib layout. A resource that is not a placement-properties object has no such fields here, so this returns false.
    /// The fields are read into a copy and stored after the record calls, so no borrow of the resource is held while the record runs.
    fn serial_read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let Some(r) = PropPlacementPropertiesResource::concrete(res) else { return false };
        let mut p = r.props.borrow().clone();
        let ok = ::av_lib::prop_occupant::PropPlacementPropertiesFactory::serial_read(
            self,
            &mut p,
            &mut SerialFields(&**rec),
        );
        *r.props.borrow_mut() = p;
        ok
    }
    /// Writes the same fields in the same order as av_lib. A foreign resource returns false, as `serial_read` does, and the fields are copied out before the record calls.
    fn serial_write(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBSerialRecord>) -> bool {
        let Some(r) = PropPlacementPropertiesResource::concrete(res) else { return false };
        let p = r.props.borrow().clone();
        ::av_lib::prop_occupant::PropPlacementPropertiesFactory::serial_write(self, &p, &mut SerialFields(&**rec))
    }
    const FACE: bool = true;
}

/// Allocates the 32-byte factory and initialises its persist-resource-factory base. The resource manager registers it for type 0xa83479d3 (see `app::reg::RESOURCE_FACTORIES`).
pub fn create_prop_placement_properties_factory() -> Box<dyn Object> {
    Box::new(crate::com::ComRc(PersistFactory::new(::av_lib::prop_occupant::PropPlacementPropertiesFactory)))
}

#[cfg(test)]
mod prop_placement_tests;
