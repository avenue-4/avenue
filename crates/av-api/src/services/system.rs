//! Typed accessors of the framework's system services.
//!
//! Each one names a service the game registers in the framework and returns the interface its
//! callers work with, so the numeric service and interface IDs stay here. They read the context's
//! registry of system services: a service answers from the moment its owner registers it until
//! the owner (or the teardown) removes it, in the same order as before.
//!
//! Five of these services also have an SL global (`try_ms2()`, `try_rm()`, ...), stored at app or
//! city init. The `*_service` accessors here are the registry side of the same object: they answer
//! as soon as the service is registered, before the global is stored, which the boot and the COM
//! directors rely on.

use std::cell::RefCell;
use std::rc::Rc;

use av_core::ServiceTable;
use av_win::controls::text_edit::ClipboardManagerInterface;
use av_win::mgr::WinMgrInterface;
use framework::message2::MessageServer2Interface;
use framework::object::InterfaceId;

use super::Services;
use crate::ids::{
    IID_IGZLUASCRIPTSERVER, IID_IGZMESSAGESERVER, IID_IGZREALTIMEDEBUGDISPLAY, IID_IGZREGISTRY, IID_IGZSNDSYS,
    IID_IGZUISCRIPTSERVICE, SID_COMMAND_SERVER, SID_MESSAGE_SERVER, SID_MESSAGE_SERVER2, SID_REALTIME_DEBUG_DISPLAY,
    SID_REGISTRY, SID_RESOURCE_MANAGER, SID_SOUND_SYSTEM, SID_TEXTURE_BINDING_FACTORY, SID_UI_SCRIPT_SERVICE,
};
use crate::{
    AEMSEvents, AnimationTickManagerInterface, AudioScapeManagerInterface, GameDataRegistryInterface,
    SERVICE_ANIMATION_TICK_MANAGER, SERVICE_AUDIO_SCAPE_MANAGER, SERVICE_GAME_DATA_REGISTRY, SimulatorInterface,
    TextureBindingFactoryInterface,
};

/// Service ID of the AEMS event system.
const SERVICE_AEMS_EVENTS: u32 = 0xac1f_ae31;
/// Service ID of the simulator.
const SERVICE_SIMULATOR: u32 = 0x4695_6659;
/// Service and interface ID of the clipboard manager.
const SERVICE_CLIPBOARD_MANAGER: u32 = framework::clipboard::CLIPBOARD_SERVICE_ID;
const IID_CLIPBOARD_MANAGER: u32 = 0x07ec_0010;
/// Service ID of the Lua script server.
const SID_LUA_SCRIPT_SERVER: u32 = 0x4bd1_0133;

impl Services {
    /// The system service `sid` as its interface `I`: the face registered for it, else the
    /// service object asked for `I`, else what a unit test's lookup bridge answers.
    fn system<I: InterfaceId + framework::concrete_slot::Role + ?Sized>(&self, sid: u32) -> Option<Rc<I>> {
        let reg = self.registry();
        reg.service::<I>(sid)
            .or_else(|| reg.service_any::<I>(sid, I::IID))
            .or_else(|| crate::sl::test_system_service::<I>(sid, I::IID))
    }

    /// The game data registry; `None` while it is not registered.
    pub fn try_game_data_registry(&self) -> Option<Rc<dyn GameDataRegistryInterface>> {
        self.system(SERVICE_GAME_DATA_REGISTRY)
    }

    /// The animation tick manager; `None` while it is not registered (before the 3D renderer
    /// starts it, after it shuts down).
    pub fn try_animation_tick_manager(&self) -> Option<Rc<dyn AnimationTickManagerInterface>> {
        self.system(SERVICE_ANIMATION_TICK_MANAGER)
    }

    /// The audio scape manager; `None` while it is not registered.
    pub fn try_audio_scape_manager(&self) -> Option<Rc<dyn AudioScapeManagerInterface>> {
        self.system(SERVICE_AUDIO_SCAPE_MANAGER)
    }

    /// The AEMS event system, as its events interface; `None` while it is not registered.
    pub fn try_aems_events(&self) -> Option<Rc<dyn AEMSEvents>> {
        self.system(SERVICE_AEMS_EVENTS)
    }

    /// The window manager; `None` while it is not registered.
    pub fn try_win_mgr(&self) -> Option<Rc<dyn WinMgrInterface>> {
        self.system(av_win::ids::SERVICE_GZWIN_MGR)
    }

    /// The clipboard manager; `None` while it is not registered.
    pub fn try_clipboard_manager(&self) -> Option<Rc<dyn ClipboardManagerInterface>> {
        self.registry()
            .service_any::<dyn ClipboardManagerInterface>(SERVICE_CLIPBOARD_MANAGER, IID_CLIPBOARD_MANAGER)
            .or_else(|| crate::sl::test_system_service(SERVICE_CLIPBOARD_MANAGER, IID_CLIPBOARD_MANAGER))
    }

    /// Message server 2 as registered in the framework; `None` while it is not registered.
    /// `try_ms2()` is its SL global, stored at the first app-init step.
    pub fn try_ms2_service(&self) -> Option<Rc<dyn MessageServer2Interface>> {
        self.system(SID_MESSAGE_SERVER2)
    }

    /// The persist resource manager as registered in the framework; `None` while it is not
    /// registered. `try_rm()` is its SL global, stored at the first app-init step.
    pub fn try_rm_service(&self) -> Option<Rc<dyn persist::iface::PersistResourceManagerInterface>> {
        self.system(SID_RESOURCE_MANAGER)
    }

    /// The texture binding factory as registered in the framework; `None` while it is not
    /// registered. `try_texture_binding_factory()` is its SL global.
    pub fn try_texture_binding_factory_service(&self) -> Option<Rc<dyn TextureBindingFactoryInterface>> {
        self.system(SID_TEXTURE_BINDING_FACTORY)
    }

    /// The simulator as registered in the framework (from its init to its shutdown); `None`
    /// otherwise. `try_simulator()` is its SL global, stored at city init.
    pub fn try_simulator_service(&self) -> Option<Rc<dyn SimulatorInterface>> {
        self.system(SERVICE_SIMULATOR)
    }

    /// The command server as registered in the framework; `None` while it is not registered.
    /// `try_command_server()` is its SL global, stored at the first app-init step.
    pub fn try_command_server_service(&self) -> Option<Rc<dyn crate::sl::CommandServerInterface>> {
        self.system(SID_COMMAND_SERVER)
    }

    /// The language manager; `None` while it is not registered.
    pub fn try_language_manager(&self) -> Option<Rc<RefCell<framework::language::LanguageManager>>> {
        self.registry()
            .service_face(framework::language::LANGUAGE_SERVICE_ID, framework::language::LANGUAGE_MANAGER_IID)
    }

    /// The framework's registry of named categories; `None` while it is not registered.
    pub fn try_registry_service(&self) -> Option<Rc<RefCell<framework::registry::Registry>>> {
        self.registry().service_face(SID_REGISTRY, IID_IGZREGISTRY)
    }

    /// The first-generation message server as registered in the framework; `None` while it is
    /// not registered. `try_ms()` is its SL global, stored at the first app-init step.
    pub fn try_ms_service(&self) -> Option<Rc<av_win::rz::MessageServer>> {
        self.registry().service_face(SID_MESSAGE_SERVER, IID_IGZMESSAGESERVER)
    }

    /// The graphic system as registered in the framework, as the window toolkit sees it; `None`
    /// while it is not registered.
    pub fn try_graphic_system_service(&self) -> Option<Rc<dyn av_win::draw::GraphicSystemInterface>> {
        self.registry().service(av_win::ids::SERVICE_GRAPHIC_SYSTEM)
    }

    /// The realtime debug display as registered in the framework; `None` while it is not
    /// registered. `try_rdd()` is its SL global, stored at the first app-init step.
    pub fn try_rdd_service(&self) -> Option<Rc<dyn crate::sl::RealtimeDebugDisplay>> {
        self.registry()
            .service_any(SID_REALTIME_DEBUG_DISPLAY, IID_IGZREALTIMEDEBUGDISPLAY)
            .or_else(|| crate::sl::test_system_service(SID_REALTIME_DEBUG_DISPLAY, IID_IGZREALTIMEDEBUGDISPLAY))
    }

    /// The sound system as registered in the framework; `None` while it is not registered.
    /// `try_ss()` is its SL global, stored at the first app-init step.
    pub fn try_snd_sys_service(&self) -> Option<Rc<dyn crate::sl::SndSysInterface>> {
        self.registry()
            .service_any(SID_SOUND_SYSTEM, IID_IGZSNDSYS)
            .or_else(|| crate::sl::test_system_service(SID_SOUND_SYSTEM, IID_IGZSNDSYS))
    }

    /// The Lua script server; `None` while it is not registered.
    pub fn try_lua_script_server(&self) -> Option<Rc<RefCell<script::lua::LuaScriptServer>>> {
        self.registry().service_face(SID_LUA_SCRIPT_SERVER, IID_IGZLUASCRIPTSERVER)
    }

    /// The UI script service (the one that builds windows from UI scripts); `None` while it is
    /// not registered.
    pub fn try_ui_script_service(&self) -> Option<Rc<RefCell<script::ui::UIScriptService>>> {
        self.registry().service_face(SID_UI_SCRIPT_SERVICE, IID_IGZUISCRIPTSERVICE)
    }
}
