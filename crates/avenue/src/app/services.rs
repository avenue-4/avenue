//! Creates the system services in their registration order. Each one is obtained from the class-object factory, with direct construction as the fallback, then registered with the framework and as an rz face.
//! Lookups use `av_iface::prelude::ctx().add_service_face_any(sid, iid, ..)`, because services are held as `Rc<dyn av_base::Service>` and have no interface lookup. The engine registries (`av_win::services::set_*`, `graphic::services::register_graphic_system`) work the same way.
//! The factory is called for every class in order, with the same IID. An answer means direct construction is not needed, but the service face cannot be recovered, so nothing is added. A `NotPorted` object answers no IID. The graphic system and font system come back as Rust objects, and their faces are added. The canvas and window manager have no construction fallback: the Rust type stands in for the director's object, as it does for a fresh graphic system when the factory gives none. The material manager is skipped when the factory gives nothing.
//! Classes without a port are `hosted::Hosted::placeholder` services: allocator, file system, texture binding factory and the audio event system.
//! The WWW system is constructed here (`av_win::www`) and configured: cache directory, cache and cookie usages, post-init, and the UI HTML URL handler.
//! The UI script service is not created here. `new_ui_script_service` adds it when the UI script director starts, and this only looks it up. The script resource factory has no field to go in, because `UIScriptService` takes its resources per call.
//! Always returns true.

use framework::object::RoleLookup;
pub mod hosted;

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_base::{Framework, ServiceRef};
use framework::message2::{MessageServer2, MessageServer2Interface};
use framework::system_service::SystemServiceInterface;

use self::hosted::{Hosted, note};
use super::Application;
use crate::ids::*;

pub use self::hosted::{record_calls, take_calls};

/// AllocatorService ctor: SystemService(0x3ae4bea3, 9000000).
pub const SID_ALLOCATOR: u32 = 0x3ae4bea3;
/// FileSystem ctor: SystemService(0x2073215d, 2000000).
pub const SID_FILE_SYSTEM: u32 = 0x2073215d;
/// LuaScriptServer ctor: SystemService(0x4bd10133, -999999).
pub const SID_LUA_SCRIPT_SERVER: u32 = 0x4bd10133;
/// ClipboardManager ctor: SystemService(0x27ebfffd, 1250100).
pub const SID_CLIPBOARD: u32 = 0x27ebfffd;
/// WinIMEServer ctor: SystemService(0x2ac45447, -999999).
pub const SID_IME_SERVER: u32 = 0x2ac45447;
/// WinIMEProxy ctor: SystemService(0x2ac45449, -1000000).
pub const SID_IME_PROXY: u32 = 0x2ac45449;
/// Service id of the WWW system.
pub const SID_WWW: u32 = 0x449b1939;
/// AudioAEMSEventSystem ctor: SystemService(0xac1fae31, `INT_MIN`).
pub const SID_AUDIO_AEMS: u32 = 0xac1fae31;

/// `GetClassObject(clsid, iid)` through av_base's COM, logged.
fn get_class_object(fw: &Framework, clsid: u32, iid: u32) -> bool {
    note(format!("COM.GetClassObject 0x{clsid:08x} 0x{iid:08x}"));
    fw.com_ref().get_class_object(clsid, iid).is_some()
}

/// `GetClassObject(clsid, iid)` when the director's object is a Graphic
/// crate class (`graphic::director::ComObject<T>`): the `Rc<T>` the factory
/// made, which the original QIs for SystemServiceInterface and adds. `None` when
/// COM has no such class (or hands back another type).
fn class_object<T: framework::object::InterfaceId + framework::concrete_slot::Role + framework::Object>(
    fw: &Framework,
    clsid: u32,
    iid: u32,
) -> Option<Rc<T>> {
    note(format!("COM.GetClassObject 0x{clsid:08x} 0x{iid:08x}"));
    let obj = fw.com_ref().get_class_object_rc(clsid, iid)?;
    let r = graphic::director::com_object::<T>(&obj);
    framework::refcount::release(&*obj); // Releases the reference added by the interface query on the class object.
    r
}

/// Canvas message kinds (init 0, activate 2 and 3, paint 4, resized 5, restored 7) are delivered immediately to the window manager's canvas handler.
struct WinMgrCanvasTarget;

impl graphic::simgl::canvas::CanvasListener for WinMgrCanvasTarget {
    fn on_canvas_message(&self, msg_type: u32) {
        if let Some(wm) = av_win::services::wm() {
            wm.on_canvas_event(msg_type);
        }
    }
}

thread_local! {
    /// The WWW system created by `add_system_services`. The HTML window's init gets it through the framework lookup, by the WWW service id and its interface id.
    static WWW_SYSTEM: RefCell<Option<Rc<av_win::www::WWWSystem>>> = const { RefCell::new(None) };
}

/// Framework service lookup used by the HTML window's init: returns the WWW system for its service id and WWW interface.
fn www_system_service(sid: u32, iid: u32) -> Option<Rc<dyn framework::Object>> {
    if sid != SID_WWW || iid != IID_IGZWWWSYSTEM {
        return None;
    }
    WWW_SYSTEM.with(|w| w.borrow().clone()).map(|s| s as Rc<dyn framework::Object>)
}

/// Loads an image for the HTML document. The image request goes through the WWW system, whose `sc4://` handler reads the resource. The data is written to a temporary file, loaded with the image (av_image) factory via `LoadFromFile(path, buffer, 1)`, and the file is removed afterwards.
/// The steps run synchronously, since the document takes its images when it is set. Returns `None` if no handler served the URL, or the data is not an image the factory can read.
fn html_image_loader(url: &[u8]) -> Option<Rc<dyn av_win::draw::BufferInterface>> {
    let www = WWW_SYSTEM.with(|w| w.borrow().clone())?;
    let u = av_win::www::URL::from_str(&String::from_utf8_lossy(url));
    let mut data = Vec::new();
    if !www.load_handler_document(&u, &mut data) {
        return None;
    }
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("sc4html-{}-{n}.tmp", std::process::id()));
    std::fs::write(&path, &data).ok()?;
    let rz_path = framework::string::EngineString::from_str(&path.to_string_lossy());
    let buf = ::av_lib::load_save_region_view_thumbnail::gimex_factory_load_from_file(&rz_path, 1);
    let _ = std::fs::remove_file(&path);
    buf.map(|b| Rc::new(av_win::graphic_bind::GBuf(b)) as Rc<dyn av_win::draw::BufferInterface>)
}

/// The URL as UIHTMLHook sees it.
struct UrlView<'a>(&'a av_win::www::URL);

impl av_ui::uihtml_hook::URLView for UrlView<'_> {
    fn get_scheme(&self) -> framework::string::EngineString {
        framework::string::EngineString::from_str(&String::from_utf8_lossy(&self.0.get_scheme()))
    }
    fn get_full_url(&self) -> framework::string::EngineString {
        framework::string::EngineString::from_str(&String::from_utf8_lossy(&self.0.get_full_url()))
    }
}

/// The HTML hook as a URL handler: Init, Shutdown, `TestURL` and LoadDocument(a URL, a string).
pub struct UIHookHandler(pub Rc<av_ui::uihtml_hook::UIHTMLHook>);

impl av_win::www::URLHandler for UIHookHandler {
    framework::delegate! { to self.0;
        fn init(&self) -> bool;
        fn shutdown(&self) -> bool;
    }
    fn test_url(&self, url: &av_win::www::URL) -> bool {
        self.0.test_url(&UrlView(url))
    }
    fn load_document(&self, url: &av_win::www::URL, out: &mut Vec<u8>) -> bool {
        self.0.load_document(&UrlView(url), out)
    }
}

/// Adds the service to the framework with `fw.add_system_service(s)`, logged by service ID.
fn add(fw: &Framework, s: ServiceRef) -> bool {
    note(format!("FW.AddSystemService 0x{:08x} prio {}", s.service_id(), s.service_priority()));
    fw.add_system_service(s)
}

/// One `GetClassObject` / `new` / QI / Add block. `make` is the fallback
/// `new` (returns the service and registers its faces). When COM has the
/// class, the original QIs its object for SystemServiceInterface and adds it: the
/// table's ported services are [`crate::com::ComService`]s; any other object
/// COM gives has no service face the port can recover, and nothing is added.
fn block(fw: &Framework, clsid: u32, iid: u32, make: impl FnOnce() -> ServiceRef) {
    note(format!("COM.GetClassObject 0x{clsid:08x} 0x{iid:08x}"));
    let got = fw.com_ref().get_class_object_rc(clsid, iid);
    match got {
        None => {
            add(fw, make());
        }
        Some(obj) => {
            if let Some(s) = crate::com::com_service(&obj).and_then(|c| c.take_service()) {
                add(fw, s);
            }
        }
    }
}

/// Like [`block`], but when COM answers with an object that carries no service the port can recover, `make` still supplies the service. For classes whose COM object is the service itself in the original.
fn block_or_make(fw: &Framework, clsid: u32, iid: u32, make: impl FnOnce() -> ServiceRef) {
    note(format!("COM.GetClassObject 0x{clsid:08x} 0x{iid:08x}"));
    let service = match fw.com_ref().get_class_object_rc(clsid, iid) {
        Some(obj) => crate::com::com_service(&obj).and_then(|c| c.take_service()).unwrap_or_else(make),
        None => make(),
    };
    add(fw, service);
}

/// The resource manager the texture binding factory keeps. Each texture is fetched by key as a texture resource, its buffer info is read, and it is released when the `Rc` is dropped.
/// The manager is the persistent resource manager behind the app's face (`res::persist_rm_of`). The textures are `FSHTextureRes` objects from the texture factory.
struct RmTextures(Rc<persist::PersistResourceManagerImpl>);

impl av_scene3d::texture_binding::TextureSource for RmTextures {
    fn with_texture(
        &self,
        key: &persist::dbpf::TGI,
        f: &mut dyn FnMut(&av_scene3d::texture_binding::TextureBufferInfo<'_>),
    ) {
        use persist::iface::PersistResourceManagerInterface as _;
        let mut out = None;
        if !self.0.get_resource(key, av_iface::IID_IS3_D_RES_TEXTURE, &mut out, 0, None) {
            return;
        }
        let Some(tex) = out.and_then(|b| b.role::<dyn av_iface::ResTexture>()) else { return };
        // SAFETY: GetBufInfo points at the texture's own TextureBufferInfo, alive while `tex` is.
        let info = unsafe { &*tex.get_buf_info() };
        f(info);
    }
}

/// Creates the texture binding factory service with its faces, at priority 1249000. The `crate::sl` slot is a `dyn Any`, so the `av_iface` slot is filled here once the service exists.
/// Init needs the resource manager and the graphics driver, and returns false without either. It then subscribes to message server 2 for the texture reload message (`TextureBindingFactoryCom::subscribe_reload`). Shutdown removes that registration.
pub(crate) fn new_texture_binding_factory() -> ServiceRef {
    let f = av_scene3d::com::TextureBindingFactoryCom::new();
    let face: Rc<dyn av_iface::TextureBindingFactoryInterface> = f.clone();
    av_iface::prelude::ctx().add_service_face_any(
        SID_TEXTURE_BINDING_FACTORY,
        IID_IS3DTEXTUREBINDINGFACTORY,
        face.clone(),
    );
    ctx().set_texture_binding_factory(Some(face));
    let (a, b) = (f.clone(), f);
    Hosted::new("cS3DTextureBindingFactory", SID_TEXTURE_BINDING_FACTORY, 1_249_000)
        .on_init(move |_| {
            let rm = crate::res::resource_manager_service();
            let source = rm
                .and_then(|rm| crate::res::persist_rm_of(&rm))
                .map(|rm| Rc::new(RmTextures(rm)) as Rc<dyn av_scene3d::texture_binding::TextureSource>);
            let driver = graphic::services::graphic_system().and_then(|gs| gs.get_gdriver());
            let ok = a.init(driver, source);
            if ok {
                // The tail of Init: the message server and AddNotification(0x8acaa95f).
                if let Some(ms) = av_iface::prelude::ctx().try_ms2_service() {
                    a.subscribe_reload(ms);
                }
            }
            ok
        })
        .on_shutdown(move |_| b.shutdown())
        .build()
}

/// Creates the material manager service at priority 1249000, with its face. Init and Shutdown are the base service's, both returning true.
pub(crate) fn new_material_manager() -> ServiceRef {
    let m = av_scene3d::com::MaterialManagerSvc::new();
    let face: Rc<dyn av_iface::MaterialManager> = m;
    av_iface::prelude::ctx().add_service_face_any(
        av_scene3d::material::SERVICE_ID_MATERIAL_MANAGER,
        IID_IS3DMATERIALMANAGER,
        face,
    );
    Hosted::new("cS3DMaterialManager", av_scene3d::material::SERVICE_ID_MATERIAL_MANAGER, 1_249_000).build()
}

/// Creates the message server (0x64063387, 5000000) with its faces. The original then turns off
/// always-clear-queue-on-tick; av_win's `MessageServer` has no such switch (it always delivers the
/// whole queue).
pub(crate) fn new_message_server() -> ServiceRef {
    let ms = av_win::rz::MessageServer::new();
    av_iface::prelude::ctx().add_service_face_any(SID_MESSAGE_SERVER, IID_IGZMESSAGESERVER, ms.clone());
    av_win::services::set_ms(Some(ms.clone()));
    // Init adds the server to the framework's tick, and Shutdown removes it.
    Hosted::new("cGZMessageServer", SID_MESSAGE_SERVER, 5_000_000)
        .on_init(|h| match (ctx().try_fw(), h.service_ref()) {
            (Some(fw), Some(me)) => fw.add_to_tick(me),
            _ => false,
        })
        .on_shutdown(|h| match (ctx().try_fw(), h.service_ref()) {
            (Some(fw), Some(me)) => fw.remove_from_tick(&me),
            _ => true,
        })
        .on_tick(move |_, _| {
            ms.on_tick();
            true
        })
        .build()
}

/// Creates the second message server at priority 5000000, with its faces. Init adds it to the tick and Shutdown removes it. Setup then turns off clearing the queue on every tick.
pub(crate) fn new_message_server2() -> ServiceRef {
    let ms2 = MessageServer2::new();
    ms2.set_always_clear_queue_on_tick(false);
    let face: Rc<dyn MessageServer2Interface> = ms2.clone();
    // The graphic crate looks the server up in its own registry. The graphic system's init uses it to subscribe for notifications, and the SimGL driver uses it to post messages.
    graphic::services::register(SID_MESSAGE_SERVER2, face.clone());
    av_iface::prelude::ctx().add_service_face_any(SID_MESSAGE_SERVER2, IID_IGZMESSAGESERVER2, face);
    let (a, b, c) = (ms2.clone(), ms2.clone(), ms2);
    Hosted::new("cGZMessageServer2", SID_MESSAGE_SERVER2, 5_000_000)
        .on_init(move |h| {
            if let (Some(fw), Some(me)) = (ctx().try_fw(), h.service_ref()) {
                fw.add_to_tick(me);
            }
            a.init()
        })
        .on_shutdown(move |h| {
            if let (Some(fw), Some(me)) = (ctx().try_fw(), h.service_ref()) {
                fw.remove_from_tick(&me);
            }
            b.shutdown()
        })
        .on_tick(move |_, n| c.on_tick(n))
        .build()
}

/// Creates the Lua script server at priority -999999, with its face. Its init takes the interpreter from the class factory (the Lua director's class) and gives the command generator its command server, through the Lua adapter's `command_server`.
pub(crate) fn new_lua_script_server() -> ServiceRef {
    let lua = Rc::new(RefCell::new(script::lua::script_server::LuaScriptServer::new()));
    lua.borrow_mut().set_lua_factory(Some(Box::new(|| {
        let fw = ctx().try_fw()?;
        let obj = fw.com_ref().get_class_object_rc(script::ids::CLSID_SCLUA, script::ids::IID_IGZLUA5)?;
        let sc = framework::object::role::<av_lua::lua::Lua, _>(&obj)?;
        Some(sc as Rc<dyn script::lua::script_server::LuaObject>)
    })));
    av_iface::prelude::ctx().add_service_face_any(SID_LUA_SCRIPT_SERVER, IID_IGZLUASCRIPTSERVER, lua.clone());
    let (a, b, c) = (lua.clone(), lua.clone(), lua);
    Hosted::new("cGZLuaScriptServer", SID_LUA_SCRIPT_SERVER, -999_999)
        .on_init(move |h| {
            let cmd = av_iface::prelude::ctx().try_command_server_service().map(|s| {
                Rc::new(av_lua::command_server::GameCommandServer::new(s))
                    as Rc<dyn script::lua::command_generator::CommandServer>
            });
            // Init's AddToTick and Shutdown's RemoveFromTick on this service; weak, so the server
            // does not keep its own service alive.
            let me = h.service_ref().map(|r| Rc::downgrade(&r));
            let mut s = a.borrow_mut();
            s.set_framework_tick(Some(Box::new(move |add| {
                let (Some(fw), Some(me)) = (ctx().try_fw(), me.as_ref().and_then(std::rc::Weak::upgrade)) else {
                    return;
                };
                if add {
                    fw.add_to_tick(me);
                } else {
                    fw.remove_from_tick(&me);
                }
            })));
            s.init(cmd)
        })
        .on_shutdown(move |_| b.borrow_mut().shutdown())
        // A re-entrant tick (a modal loop run from inside a script, e.g. the GameDelay command)
        // finds the server borrowed by the outer OnTick: the original's guard (+tick_guard != 0)
        // makes that call do nothing, which is what skipping it here does.
        .on_tick(move |_, _| c.try_borrow_mut().map_or(true, |mut s| s.on_tick()))
        .build()
}

/// Creates the UI script service at priority -3000000, with its face. The UI script director hands it out when it starts.
pub(crate) fn new_ui_script_service() -> ServiceRef {
    let ui = Rc::new(RefCell::new(script::ui::UIScriptService::new()));
    av_iface::prelude::ctx().add_service_face_any(SID_UI_SCRIPT_SERVICE, IID_IGZUISCRIPTSERVICE, ui.clone());
    // The same service as the typed callers ask it (`ctx().service::<dyn UIScriptService>`: the
    // terrain dialogs' CreateWindowFromScript), over the face above.
    let typed: Rc<dyn av_lib::utility::UIScriptService> = Rc::new(AppUIScriptService);
    av_iface::prelude::ctx().add_service_face_any(SID_UI_SCRIPT_SERVICE, IID_IGZUISCRIPTSERVICE, typed);
    let (a, b) = (ui.clone(), ui);
    Hosted::new("cGZUIScriptService", SID_UI_SCRIPT_SERVICE, -3_000_000)
        .on_init(move |_| a.borrow_mut().init())
        .on_shutdown(move |_| b.borrow_mut().shutdown())
        .build()
}

impl Application {
    /// Creates and registers the app's system services.
    pub fn add_system_services(&self) -> bool {
        let Some(fw) = ctx().try_fw() else { return false };
        let fw = &*fw;
        // One registry of system services: what the framework's RemoveSystemService erases leaves
        // the game context's lookup too (`ctx().service`, where the faces below go).
        ::av_iface::services::link_framework(fw);

        // AllocatorService, FileSystem: not ported (Rust's allocator; FS).
        block(fw, CLSID_GZALLOCATORSERVICE, IID_IGZALLOCATORSERVICE, || {
            Hosted::placeholder("cGZAllocatorService", "GZFramework", SID_ALLOCATOR, 9_000_000)
        });
        block(fw, CLSID_GZFILESYSTEM, IID_IGZFILESYSTEM, || {
            Hosted::placeholder("cGZFileSystem", "GZFramework", SID_FILE_SYSTEM, 2_000_000)
        });
        self.find_and_possibly_fix_ini_files();

        // Creates the message server (0x64063387, 5000000). The original then turns off
        // always-clear-queue-on-tick; av_win's `MessageServer` has no such switch (it always
        // delivers the whole queue).
        block(fw, CLSID_GZMESSAGESERVER, IID_IGZMESSAGESERVER, new_message_server);

        // MessageServer2: the COMDirector table's class (0x252294e9),
        // else `new`.
        block(fw, CLSID_GZMESSAGESERVER2, IID_IGZMESSAGESERVER2, new_message_server2);

        // Log::cService: always `new`.
        let log_svc = Rc::new(RefCell::new(tools::log::service::LogService::new()));
        // GetSystemService(0x9b69c4e, 0x9b69c46) answers the same object (its cIService
        // face); CreateLog (av_lib) reaches it through the source below.
        av_iface::prelude::ctx().add_service_face_any(
            tools::ids::SID_LOG_SERVICE,
            tools::ids::IID_LOG_SERVICE,
            log_svc.clone(),
        );
        av_lib::command_support::set_gz_log_service_source(Some(log::service_source));
        add(fw, log::host(log_svc));

        // A null output stream on StdOut and StdErr (the framework's stream slot, twice): av_base
        // makes the null stream when the slot is empty.
        fw.set_stream(0, None);
        let null = fw.get_stream(0, IID_IGZUNKNOWN);
        note("FW.SetStream 0".into());
        fw.set_stream(0, null.clone());
        note("FW.SetStream 1".into());
        fw.set_stream(1, null);

        // The command server, at priority -1000000. Its dispatcher's init asks the framework for message server 2.
        block(fw, CLSID_GZCOMMANDSERVER, IID_IGZCOMMANDSERVER, || {
            let cmd = av_lib::command::CommandServerImpl::new(Rc::new(|| av_iface::prelude::ctx().try_ms2_service()));
            let face: Rc<dyn av_iface::sl::CommandServerInterface> = cmd.clone();
            av_iface::prelude::ctx().add_service_face_any(SID_COMMAND_SERVER, IID_IGZCOMMANDSERVER, face);
            let (a, b) = (cmd.clone(), cmd);
            Hosted::new("cGZCommandServer", SID_COMMAND_SERVER, -1_000_000)
                .on_init(move |_| a.init())
                .on_shutdown(move |_| b.shutdown())
                .build()
        });

        // The game data registry, at priority -1000000. No factory class is registered for it, so it is constructed directly. Its init adds it to the tick.
        block(fw, CLSID_GAMEDATAREGISTRY, IID_GAMEDATAREGISTRY, || {
            let gdr = crate::game_data_registry::GameDataRegistry::new();
            av_iface::prelude::ctx().add_service_face_any(
                crate::game_data_registry::SERVICE_ID,
                IID_GAMEDATAREGISTRY,
                gdr.clone() as Rc<dyn av_iface::GameDataRegistryInterface>,
            );
            gdr
        });

        // LuaScriptServer: the table's class (0xcbd101a9), else `new`.
        block(fw, CLSID_GZLUASCRIPTSERVER, IID_IGZLUASCRIPTSERVER, new_lua_script_server);

        // LanguageManager (0x441e5070, -3000000).
        block(fw, CLSID_RZLANGUAGEMANAGER, IID_IGZLANGUAGEMANAGER, || {
            use framework::language::{LANGUAGE_MANAGER_IID, LANGUAGE_SERVICE_ID, LanguageManager};
            let lm = Rc::new(RefCell::new(LanguageManager::new()));
            // Takes the language utility for index 0 from the language manager.
            av_win::controls::value_support::set_language_utility(Some(Rc::new(
                av_win::controls::value_support::LanguageManagerUtility::new(lm.clone()),
            )));
            av_iface::prelude::ctx().add_service_face_any(LANGUAGE_SERVICE_ID, LANGUAGE_MANAGER_IID, lm);
            Hosted::new("cRZLanguageManager", LANGUAGE_SERVICE_ID, -3_000_000).build()
        });

        // Graphic system (no fallback): the platform director's object (0xa499932c). Querying the
        // graphic system 2 interface gives the driver settings ini path; querying the system
        // service interface gives Add. Once the framework took it, it is GS()
        // (`register_graphic_system`).
        {
            use graphic::simgl::graphic_system::GraphicSystemImpl;
            let gs = class_object::<GraphicSystemImpl>(fw, CLSID_GRAPHIC_SYSTEM, IID_IGZGRAPHICSYSTEM)
                .unwrap_or_else(GraphicSystemImpl::new);
            gs.set_driver_settings_ini_file_path(&self.get_app_ini_file_path());
            // MacDisplay and the drivers of the front end (crate::platform).
            if let Some(d) = crate::platform::display() {
                gs.set_platform(d);
            }
            // CallbackDriverLoad's COM()->GetClassObject(clsid, GDriverInterface): the class
            // objects are the drivers of the front end, each under the class ID of the driver
            // it replaces.
            gs.set_driver_class_object(Some(Rc::new(|clsid| {
                driver_for_class(&crate::platform::gdrivers(), clsid, |d| d.get_gz_clsid())
            })));
            let (id, prio) = (SystemServiceInterface::service_id(&*gs), SystemServiceInterface::service_priority(&*gs));
            let (a, b, c) = (gs.clone(), gs.clone(), gs.clone());
            // The graphic system's init ends by adding it to the framework tick. Its tick handler is Draw, which asks the canvas for the paint the window manager draws on.
            let added = add(
                fw,
                Hosted::new("cGZGraphicSystem", id, prio)
                    .on_init(move |h| {
                        // LoadAllDrivers' app directory (ADir(), taken from the file
                        // system), read when Init runs.
                        a.set_app_directory(
                            &super::pre_init::file_system().map(|fs| fs.app_directory()).unwrap_or_default(),
                        );
                        let ok = a.init();
                        if let (true, Some(fw), Some(me)) = (ok, ctx().try_fw(), h.service_ref()) {
                            fw.add_to_tick(me);
                        }
                        ok
                    })
                    .on_shutdown(move |h| {
                        if let (Some(fw), Some(me)) = (ctx().try_fw(), h.service_ref()) {
                            fw.remove_from_tick(&me);
                        }
                        b.shutdown()
                    })
                    .on_tick(move |_, n| c.on_tick(n))
                    .build(),
            );
            if added {
                graphic::services::register_graphic_system(&gs);
            }
        }

        // Canvas: there is no fallback. The graphic system's init looks it up in the framework, but here the canvas is handed in instead; its init subscribes to the canvas messages. The window manager's init subscribes its canvas message target to it.
        // The window manager has its own platform queue, so canvas messages are forwarded to `WinMgrCanvasTarget`.
        {
            use graphic::simgl::canvas::{PRIORITY_GZCANVAS, SERVICE_GZCANVAS, WindowCanvas};
            // COM's CanvasW32 (graphic's platform director); `new` only when no director
            // registered it (tests that boot without AddCOMDirectors).
            let canvas =
                class_object::<WindowCanvas>(fw, CLSID_CANVAS, IID_IGZCANVAS).unwrap_or_else(WindowCanvas::new);
            canvas.add_listener(Rc::new(WinMgrCanvasTarget));
            let canvas_for_init = canvas.clone();
            if let Some(gs) = graphic::services::get::<Rc<graphic::simgl::graphic_system::GraphicSystemImpl>>(
                graphic::ids::SERVICE_GZGRAPHICSYSTEM,
            ) {
                gs.set_canvas(Some(canvas.clone() as Rc<dyn graphic::simgl::graphic_system::CanvasInterface>));
            }
            // Registered as the canvas face for the lookup that the command system support's init makes.
            av_iface::prelude::ctx().add_service_face_any(
                SERVICE_GZCANVAS,
                crate::ids::IID_IGZCANVAS,
                canvas.clone() as Rc<dyn graphic::simgl::graphic_system::CanvasInterface>,
            );
            add(
                fw,
                Hosted::new("cGZCanvas", SERVICE_GZCANVAS, PRIORITY_GZCANVAS)
                    // Canvas init sets the driver's mode and the window, at the canvas rect the graphic system's init chose.
                    .on_init(move |_| crate::canvas_mode::canvas_init(&canvas_for_init))
                    .on_shutdown(move |_| {
                        canvas.shutdown();
                        true
                    })
                    .build(),
            );
        }

        // FontSysImpl: cFontCOMDirector's object, or `new`. Once the framework
        // took it, it is FO() (`graphic::services::font_system`, the
        // registration cFontCOMDirector::OnStart also makes).
        {
            use graphic::font::fontsys::FontSysImpl;
            let fs = class_object::<FontSysImpl>(fw, CLSID_GZFONTSYS, IID_IGZFONTSYS).unwrap_or_else(FontSysImpl::new);
            let (id, prio) = (SystemServiceInterface::service_id(&*fs), SystemServiceInterface::service_priority(&*fs));
            let (a, b) = (fs.clone(), fs.clone());
            let added = add(
                fw,
                Hosted::new("cGZFontSys", id, prio)
                    .on_init(move |_| a.init())
                    .on_shutdown(move |_| b.shutdown())
                    .build(),
            );
            if added && graphic::services::font_system().is_none() {
                graphic::services::register(fs.get_service_id(), fs);
            }
        }

        // Window manager (no fallback). When the Window director registered one
        // in its OnStart, the framework refuses this SID, as the original's.
        if !get_class_object(fw, CLSID_GZWINMGR, IID_IGZWINMGR) {
            let wm = av_win::WindowManager::new();
            if add(fw, wm.clone()) {
                av_win::services::set_wm(Some(wm));
            }
        }
        // GetSystemService(0xa417445e, 0x5a4) typed: the manager the framework holds, whichever
        // of the two paths added it, as the WinMgrInterface the game's modal dialogs ask for.
        if let Some(wm) = av_win::services::wm() {
            ::av_iface::services::ctx()
                .add_service_face::<dyn av_win::mgr::WinMgrInterface>(av_win::ids::SERVICE_GZWIN_MGR, wm);
        }

        // WinCtrlMgr (same note).
        block(fw, CLSID_GZWINCTRLMGR, IID_IGZWINCTRLMGR, || {
            let wcm = av_win::ctrl_mgr::WinCtrlMgr::new();
            if av_win::services::wcm().is_none() {
                av_win::services::set_wcm(Some(wcm.clone()));
            }
            wcm
        });

        // ClipboardManager (0x27ebfffd, 1250100).
        block(fw, CLSID_GZCLIPBOARDMANAGER, IID_IGZCLIPBOARDMANAGER, || {
            let clip = Rc::new(RefCell::new(framework::clipboard::ClipboardManager::new()));
            // The text edits read the same manager through GetSystemService(669777917, 132907024).
            av_win::controls::text_edit::set_clipboard_manager_service(Some(Rc::new(
                av_win::controls::text_edit::SharedClipboardManager(clip.clone()),
            )));
            let (a, b) = (clip.clone(), clip);
            Hosted::new("cGZClipboardManager", SID_CLIPBOARD, 1_250_100)
                .on_init(move |_| a.borrow_mut().init())
                .on_shutdown(move |_| b.borrow_mut().shutdown())
                .build()
        });

        // The IME server and proxy are added only when the IME preference byte is nonzero. The check is repeated a second time later.
        let ime = || self.get_preferences().borrow().u8_at(super::prefs::off::IME_ENABLED) != 0;
        if ime() {
            block(fw, CLSID_GZWINIMESERVER, IID_IGZWINIMESERVER, || {
                let s = av_win::controls::ime::server::WinIMEServer::new();
                // The proxy reaches it through GetSystemService(717509703, 717507303).
                av_win::controls::ime::set_ime_server_service(Some(s.clone()));
                Hosted::new("cGZWinIMEServer", SID_IME_SERVER, -999_999)
                    .on_shutdown(move |_| {
                        let _ = &s;
                        true
                    })
                    .build()
            });
            if ime() {
                // The window library's director answers this class with its own proxy object, which is no `ComService`. The service must still be added, so the hosted proxy stands in for it (`block_or_make`).
                block_or_make(fw, CLSID_GZWINIMEPROXY, IID_IGZWINIMEPROXY, || {
                    use av_win::controls::ime::proxy::WinIMEProxyInterface;
                    let p = av_win::controls::ime::proxy::WinIMEProxy::new();
                    let q = p.clone();
                    // The IME proxy, at priority -1000000. The framework's init band runs the proxy's init, which subscribes it to the four IME messages on the message server and adds it to the tick. Shutdown undoes both.
                    Hosted::new("cGZWinIMEProxy", SID_IME_PROXY, -1_000_000)
                        .on_init(move |_| WinIMEProxyInterface::init(&*p))
                        .on_shutdown(move |_| WinIMEProxyInterface::shutdown(&*q))
                        .build()
                });
            }
        }

        // PersistResourceManagerImpl (0x056b906e, 1000000).
        block(fw, CLSID_GZPERSISTRESOURCEMANAGER, IID_IGZPERSISTRESOURCEMANAGER, || {
            crate::res::register_service_faces(&crate::res::ResourceManager::new());
            Hosted::new("cGZPersistResourceManager", SID_RESOURCE_MANAGER, 1_000_000).build()
        });

        // Registry: always `new` (0x25076b9e, 10000010).
        let reg = Rc::new(RefCell::new(framework::registry::Registry::new()));
        av_iface::prelude::ctx().add_service_face_any(SID_REGISTRY, IID_IGZREGISTRY, reg);
        add(fw, Hosted::new("cGZRegistry", SID_REGISTRY, 10_000_010).build());

        // TextureBindingFactory (0x1ac0e11a, 1249000): COM's (COMDirector,
        // `com/classes_misc.rs`), else `new`.
        block(
            fw,
            CLSID_S3DTEXTUREBINDINGFACTORY,
            crate::ids::IID_IS3DTEXTUREBINDINGFACTORY,
            new_texture_binding_factory,
        );

        // MaterialManager: no fallback; nothing when COM gives nothing.
        note(format!("COM.GetClassObject 0x{CLSID_S3DMATERIALMANAGER:08x} 0x{IID_IS3DMATERIALMANAGER:08x}"));
        if let Some(obj) = fw.com_ref().get_class_object_rc(CLSID_S3DMATERIALMANAGER, IID_IS3DMATERIALMANAGER)
            && let Some(s) = crate::com::com_service(&obj).and_then(|c| c.take_service())
        {
            add(fw, s);
        }

        // The UI script service is added by the UI script director's start (`new_ui_script_service`), so this only logs the lookup.
        note(format!("FW.GetSystemService 0x{SID_UI_SCRIPT_SERVICE:08x} 0x{IID_IGZUISCRIPTSERVICE:08x}"));
        let _ui = av_iface::prelude::ctx().try_ui_script_service();

        // The class factory has no WWW system (only the HTML window is registered there), so it is constructed directly and held in an `Rc`.
        // Setup: init, registration with the framework as a system service, HTTP cache directory, cache usage 1, cookie usage 1, post-init, and the UI HTML URL handler. The temporary reference is then released.
        let www_slot: Rc<RefCell<Option<Rc<av_win::www::WWWSystem>>>> = Rc::default();
        let slot = www_slot.clone();
        block(fw, CLSID_GZWWWSYSTEM, IID_IGZWWWSYSTEM, move || {
            let sys = av_win::www::WWWSystem::new();
            sys.init();
            let (a, b) = (sys.clone(), sys.clone());
            *slot.borrow_mut() = Some(sys);
            Hosted::new("cGZWWWSystem", SID_WWW, 0)
                .on_init(move |_| a.init())
                .on_shutdown(move |_| b.shutdown())
                .build()
        });
        let www = www_slot.borrow().clone();
        if let Some(sys) = www {
            sys.set_cache_directory(&self.get_http_cache_directory());
            sys.set_cache_usage(true);
            sys.set_cookie_usage(true);
            sys.post_init();
            let hook = av_ui::uihtml_hook::UIHTMLHook::new();
            sys.add_url_handler(Rc::new(UIHookHandler(hook.clone())));
            WWW_SYSTEM.with(|w| *w.borrow_mut() = Some(sys));
            av_win::html::set_sys_service_hook(Some(www_system_service));
            av_win::html_doc::env::set_image_loader(Some(html_image_loader));
        }

        // Always constructed directly. The framework runs its init in the post-app-init band and its shutdown in pre-app-shutdown.
        // The sound engine is booted earlier, by the audio director's pre-app-init hook (`sound::boot_engine`), so it is up by then. Services it reads outside the SND sound library go through `AemsServicesFace`, which looks up the sound system on each call.
        add(fw, new_aems_event_system());
        true
    }
}

/// Audio event system, held by the framework at the lowest priority (`INT_MIN`), registered under service id 0xac1fae31. Init and shutdown are forwarded to it.
/// Its event face (IID 0x8c1faeb7) is registered for lookups of that service id, used by the audio accessor (`av_lib::sl_accessor::aems`).
fn new_aems_event_system() -> ServiceRef {
    use av_audio::audio_aems_event_system::{AudioAEMSEventSystem, IID_AEMS_EVENTS_LOCAL, set_aems_services};
    set_aems_services(Some(Rc::new(super::sound_env::AemsServicesFace::from_framework())));
    let aems = AudioAEMSEventSystem::new();
    av_iface::prelude::ctx().add_service_face_any::<dyn av_iface::AEMSEvents>(
        SID_AUDIO_AEMS,
        IID_AEMS_EVENTS_LOCAL,
        aems.clone(),
    );
    let (a, b) = (aems.clone(), aems);
    Hosted::new("cSC4AudioAEMSEventSystem", SID_AUDIO_AEMS, i32::MIN)
        .on_init(move |_| a.init())
        .on_shutdown(move |_| b.shutdown())
        .build()
}

/// Adapters for the log service, used by `CreateLog`. av_lib does not depend on the tools crate, so the service, stream and back end are reached through these adapters.
pub(crate) mod log {

    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};

    use av_lib::command_support::{LogBackEndInj, LogServiceInj, LogStreamInj};
    use framework::EngineString;
    use framework::stream::OutputFileStream;
    use tools::log::service::LogService;
    use tools::log::{LogStream, OutputBackEnd};

    /// The OutputFileStream `CreateLog` opens; the back end writes to the same stream
    /// (the original passes the one `AddRef`'d pointer to `AddOutputStream`).
    pub(crate) struct OFStream(pub(crate) Arc<Mutex<OutputFileStream>>);

    impl LogStreamInj for OFStream {
        /// Whether the output stream is in an error state.
        fn get_error(&self) -> bool {
            self.0.lock().unwrap().get_error()
        }
    }

    /// The stream the default back end writes to; it writes text and flushes it.
    struct SharedStream(Arc<Mutex<OutputFileStream>>);

    impl LogStream for SharedStream {
        fn write_text(&mut self, bytes: &[u8]) {
            self.0.lock().unwrap().set_rz_char_str(bytes);
        }
        fn flush(&mut self) {
            self.0.lock().unwrap().flush();
        }
    }

    struct BackEnd(Arc<dyn OutputBackEnd>);

    impl LogBackEndInj for BackEnd {
        /// Sets the output level of the output back end.
        fn set_output_level(&self, group: Option<&str>, level: i32) {
            self.0.set_output_level(group, level);
        }
    }

    /// A stream `open_stream` made, with the address it is known by.
    type OpenedStream = (*const (), Arc<Mutex<OutputFileStream>>);

    /// The service, and the streams its `open_stream` made (by address), so `AddOutputStream`
    /// can hand the back end the very stream (`CreateLog` uses one Service for both calls).
    pub(crate) struct Service {
        pub(crate) svc: Rc<RefCell<LogService>>,
        opened: RefCell<Vec<OpenedStream>>,
    }

    impl LogServiceInj for Service {
        /// Removes the file at the given path.
        fn remove_file(&self, path: &EngineString) {
            framework::file::remove(path);
        }
        /// Opens a new output stream on the path, with binary, swap, flush-each and append flags. A relative name lands in the app folder, as with other stream users here.
        fn open_stream(&self, path: &EngineString, a: bool, b: bool, c: bool, d: bool) -> Rc<dyn LogStreamInj> {
            let s = Arc::new(Mutex::new(OutputFileStream::new(
                path.as_str(),
                a,
                b,
                c,
                d,
                &av_base::framework::app_bundle_path,
            )));
            let r: Rc<dyn LogStreamInj> = Rc::new(OFStream(s.clone()));
            self.opened.borrow_mut().push((Rc::as_ptr(&r).cast::<()>(), s));
            r
        }
        /// Adds an output stream (name, stream, timestamp, back end): the default back end over the
        /// stream.
        /// A stream this service did not open has no output stream behind it in the port: no back
        /// end (false).
        fn add_output_stream(
            &self,
            name: &str,
            stream: &Rc<dyn LogStreamInj>,
            timestamp: bool,
        ) -> Option<Rc<dyn LogBackEndInj>> {
            let p = Rc::as_ptr(stream).cast::<()>();
            let s = self.opened.borrow().iter().find(|(q, _)| *q == p).map(|(_, s)| s.clone())?;
            let be = self.svc.borrow().add_output_stream(name, Box::new(SharedStream(s)), timestamp);
            Some(Rc::new(BackEnd(be)))
        }
    }

    /// Framework face of the log service, forwarded through a `Hosted` wrapper. Init ends by adding it to the framework tick, and Shutdown starts by removing it, but only once it has been initialised.
    /// The tools crate has no framework handle, so the tick registration lives here.
    pub(crate) fn host(svc: Rc<RefCell<LogService>>) -> av_base::ServiceRef {
        let (a, b, c) = (svc.clone(), svc.clone(), svc);
        super::Hosted::new("nGZLog::cService", tools::ids::SID_LOG_SERVICE, tools::ids::LOG_SERVICE_PRIORITY)
            .on_init(move |h| {
                let ok = a.borrow().init_service();
                if let (Some(fw), Some(me)) = (av_iface::prelude::ctx().try_fw(), h.service_ref()) {
                    fw.add_to_tick(me);
                }
                ok
            })
            .on_shutdown(move |h| {
                if let (Some(fw), Some(me)) = (av_iface::prelude::ctx().try_fw(), h.service_ref()) {
                    fw.remove_from_tick(&me);
                }
                b.borrow().shutdown_service()
            })
            .on_tick(move |_, _| c.borrow().tick())
            .build()
    }

    pub(crate) fn service_source() -> Option<Rc<dyn LogServiceInj>> {
        let svc = av_iface::prelude::ctx()
            .service_face::<RefCell<LogService>>(tools::ids::SID_LOG_SERVICE, tools::ids::IID_LOG_SERVICE)?;
        Some(Rc::new(Service { svc, opened: RefCell::new(Vec::new()) }))
    }
}

/// The UIScriptService of the app (SID 0x5a356e15) with the face of av_lib.
pub struct AppUIScriptService;

impl av_lib::utility::UIScriptService for AppUIScriptService {
    /// Creates a window from a script key, with an optional parent. A null parent is passed through unchanged: the window is built with no legacy parent. Some callers (the snapshot album, budget and `MySim` dialogs) pass none and add the window themselves.
    fn create_window_from_script(
        &self,
        key: &av_iface::PersistResourceKey,
        parent: Option<&Rc<dyn av_iface::WinInterface>>,
        id: u32,
    ) -> Option<Rc<dyn av_iface::WinInterface>> {
        crate::sl::create_window_from_script_opt(key, parent, id)
    }

    /// Creates a window from a script key and reports whether it answers the given interface id. The interface pointer is not written out: the window is an `Rc` here and callers use only the bool. A null parent is passed through as above.
    fn create_window_from_script_iid(
        &self,
        key: &av_iface::PersistResourceKey,
        parent: Option<&Rc<dyn av_iface::WinInterface>>,
        id: u32,
        riid: u32,
        _ppv: *mut *mut std::ffi::c_void,
    ) -> bool {
        crate::sl::create_window_from_script_opt(key, parent, id).is_some_and(|w| w.query_interface(riid))
    }

    /// The script run with a recording host instead of real windows: see [`crate::sl::describe_window_from_script`].
    fn describe_window_from_script(
        &self,
        key: &av_iface::PersistResourceKey,
        id: u32,
    ) -> Option<av_win::question::Layout> {
        crate::sl::describe_window_from_script(key, id)
    }
}

/// The language manager and the second message server of the system services, for the IME
/// (av_win sits below the services table, so the app hands them over: the system service lookup with
/// IDs 1142837360 and 5552085, and `MS2()` of the IME server).
pub(crate) fn install_ime_services() {
    let lm = av_iface::prelude::ctx().try_language_manager();
    av_win::controls::ime::set_language_manager_service(
        lm.map(|l| l as Rc<dyn av_win::controls::ime::LanguageManagerInterface>),
    );
    let ms2 = av_iface::prelude::ctx().try_ms2_service();
    av_win::controls::ime::set_ms2_service(ms2);
}

/// The log service is on the framework tick list: Init adds it and Shutdown removes it.
#[cfg(test)]
mod log_tick_tests {
    use super::*;

    #[test]
    fn log_service_init_adds_to_tick_and_shutdown_removes() {
        let fw = av_base::Framework::new();
        let host = log::host(Rc::new(RefCell::new(tools::log::service::LogService::new())));
        assert!(fw.add_system_service(host.clone()));
        let ids = |fw: &av_base::Framework| fw.census_tick_list().iter().map(|s| s.service_id()).collect::<Vec<_>>();
        assert!(!ids(&fw).contains(&tools::ids::SID_LOG_SERVICE));
        assert!(av_base::Service::init(&*host));
        assert_eq!(ids(&fw).iter().filter(|&&i| i == tools::ids::SID_LOG_SERVICE).count(), 1);
        assert_eq!(host.service_priority(), 8_999_999);
        assert!(av_base::Service::shutdown(&*host));
        assert!(!ids(&fw).contains(&tools::ids::SID_LOG_SERVICE));
    }
}

/// Init adds the message server to the framework tick and Shutdown removes it. Without this registration the framework tick never delivers the queued messages, even though the server has a tick hook.
#[cfg(test)]
mod message_server_tick_tests {
    use super::*;

    #[test]
    fn message_server_init_adds_to_tick_and_shutdown_removes() {
        let fw = av_base::Framework::new();
        let host = new_message_server();
        assert!(fw.add_system_service(host.clone()));
        let ids = |fw: &av_base::Framework| fw.census_tick_list().iter().map(|s| s.service_id()).collect::<Vec<_>>();
        assert!(!ids(&fw).contains(&SID_MESSAGE_SERVER));
        assert!(av_base::Service::init(&*host));
        assert_eq!(ids(&fw).iter().filter(|&&i| i == SID_MESSAGE_SERVER).count(), 1);
        assert_eq!(host.service_priority(), 5_000_000);
        assert!(av_base::Service::shutdown(&*host));
        assert!(!ids(&fw).contains(&SID_MESSAGE_SERVER));
    }
}

/// The class ID of the OpenGL graphics driver.
const CLSID_OPENGL_GDRIVER: u32 = 0xC455_4841;

/// The graphics driver to load for the class ID `clsid`: the one registered under it, else, for
/// any of the three `SimGL` drivers (DirectX, OpenGL, software), the one registered as the default.
/// The front end draws all three with one driver, so a driver ini or switch naming any of them
/// works.
fn driver_for_class<T: Clone>(drivers: &[T], clsid: u32, id_of: impl Fn(&T) -> u32) -> Option<T> {
    use graphic::simgl::graphic_system::{CLSID_DEFAULT_GDRIVER, CLSID_FALLBACK_GDRIVER};
    let find = |id: u32| drivers.iter().find(|d| id_of(d) == id).cloned();
    find(clsid).or_else(|| {
        let simgl = [CLSID_DEFAULT_GDRIVER, CLSID_OPENGL_GDRIVER, CLSID_FALLBACK_GDRIVER];
        simgl.contains(&clsid).then(|| find(CLSID_DEFAULT_GDRIVER)).flatten()
    })
}

#[cfg(test)]
mod driver_tests {
    use super::driver_for_class;

    /// All three `SimGL` class IDs load the default driver; an unknown ID loads nothing.
    #[test]
    fn every_simgl_driver_id_resolves_to_the_default_driver() {
        let drivers = [(0xBADB_6906_u32, "wgpu")];
        for id in [0xBADB_6906, 0xC455_4841, 0x7ACA_35C6] {
            assert_eq!(driver_for_class(&drivers, id, |d| d.0), Some(drivers[0]), "{id:08X}");
        }
        assert_eq!(driver_for_class(&drivers, 0x1234, |d| d.0), None);
        // A driver registered under the asked ID wins over the default.
        let two = [(0xBADB_6906_u32, "wgpu"), (0x7ACA_35C6, "software")];
        assert_eq!(driver_for_class(&two, 0x7ACA_35C6, |d| d.0), Some(two[1]));
    }
}
