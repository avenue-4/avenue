//! Glue the boot reaches in `Lib`: the `SL` service globals and their lifecycle (app create, init stages), the string loader, and the script window-creation wrappers.
//! The globals are thread-local (the UI thread is the only one that touches them). Getters clone the `Rc`; `None` marks an absent (null) service.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_win::WinRef;
use framework::message2::MessageServer2Interface;

use crate::app::Application;
use crate::app::prefs::Preferences;
use crate::feature_manager::FeatureManager;
use crate::iface::{PersistResourceManagerInterface, ResourceKey};
use crate::render_properties::RenderProperties;
use crate::win_app::WinApp;
use framework::cast::*;

/// The service globals. Types are the Rust faces the boot uses.
#[derive(Default)]
pub struct Globals {
    /// spSC4 (`OnAppCreate`).
    pub sc4: Option<Rc<Application>>,
    /// The cheat code manager, from `spSC4->GetCheatCodeManager()`.
    pub ccm: Option<Rc<crate::cheat_code_manager::CheatCodeManager>>,
    /// spCommandServer = `GetSystemService(SID_COMMAND_SERVER`, `IID_IGZCOMMANDSERVER`).
    pub command_server: Option<Rc<dyn av_iface::sl::CommandServerInterface>>,
    /// The render properties, from `spSC4->GetRenderProperties()`.
    pub render_properties: Option<Rc<RenderProperties>>,
    /// The av_image factory, from `spSC4->GetImageFactory()`.
    pub gf: Option<Rc<dyn av_iface::gz::GimexFactoryInterface>>,
    /// The preferences, from `spSC4->GetPreferences()`.
    pub preferences: Option<Rc<RefCell<Preferences>>>,
    /// The string detokenizer, the window location saver, the glyph texture manager,
    /// and the Lua interpreter.
    pub string_detokenizer: Option<Rc<dyn av_iface::StringDetokenizerInterface>>,
    pub win_location_saver: Option<Rc<dyn av_iface::ISLWinLocationSaver>>,
    pub glyph_texture_manager: Option<Rc<dyn av_iface::GlyphTextureManagerInterface>>,
    pub lua: Option<Rc<dyn av_iface::LuaInterface>>,
    /// The graphic system, from `GetSystemService(SID_GRAPHIC_SYSTEM, IID_IGZGRAPHICSYSTEM)`.
    /// Its version 2 face, and the graphic driver taken from that face's `GetGDriver()`.
    pub gs: Option<Rc<dyn av_win::draw::GraphicSystemInterface>>,
    pub gs2: Option<Rc<dyn av_iface::GraphicSystem2Interface>>,
    pub gdriver: Option<Rc<dyn av_iface::GDriverInterface>>,
    /// spRM (only overwritten when the lookup succeeds).
    pub rm: Option<Rc<dyn PersistResourceManagerInterface>>,
    /// The feature manager, from `spSC4->GetFeatureManager()`.
    pub feature_manager: Option<Rc<FeatureManager>>,
    /// spRDD, spSS (only overwritten when the lookup succeeds).
    pub rdd: Option<Rc<dyn av_iface::sl::RealtimeDebugDisplay>>,
    pub ss: Option<Rc<dyn av_iface::sl::SndSysInterface>>,
    /// spMS (v1) and spMS2.
    pub ms: Option<Rc<av_win::rz::MessageServer>>,
    pub ms2: Option<Rc<dyn MessageServer2Interface>>,
    pub texture_binding_factory: Option<Rc<dyn av_iface::TextureBindingFactoryInterface>>,
    /// The the game app window, as set in `on_app_init2`, and the same object viewed as a window.
    pub win_app: Option<Rc<WinApp>>,
    pub win_app_win: Option<WinRef>,
}

thread_local! {
    static SL: RefCell<Globals> = RefCell::new(Globals::default());
}

/// Reads the globals.
pub fn with<R>(f: impl FnOnce(&Globals) -> R) -> R {
    SL.with(|g| f(&g.borrow()))
}

/// Changes the globals (never call back into game code from `f`).
///
/// Since the split (step 3a) the crates carved out of avenue read these globals through
/// `ctx().app_statics()`, a stateless forwarder to this module: every write makes sure it is
/// there (boot stores it first, in `install_static_slots`), so a reader finds the same globals as
/// when it was inside avenue, also in a test that sets them by hand.
pub fn update(f: impl FnOnce(&mut Globals)) {
    SL.with(|g| f(&mut g.borrow_mut()));
    if ctx().try_app_statics().is_none() {
        crate::app::statics::install_app_statics();
    }
}

/// Resets every global (tests, shutdown).
pub fn clear() {
    let old = SL.try_with(|g| std::mem::take(&mut *g.borrow_mut())).ok();
    drop(old);
}

pub fn sc4() -> Option<Rc<Application>> {
    with(|g| g.sc4.clone())
}
pub fn rm() -> Option<Rc<dyn PersistResourceManagerInterface>> {
    with(|g| g.rm.clone())
}
pub fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    with(|g| g.ms2.clone())
}
pub fn ms() -> Option<Rc<av_win::rz::MessageServer>> {
    with(|g| g.ms.clone())
}
pub fn win_app() -> Option<Rc<WinApp>> {
    with(|g| g.win_app.clone())
}
pub fn preferences() -> Option<Rc<RefCell<Preferences>>> {
    with(|g| g.preferences.clone())
}
pub fn feature_manager() -> Option<Rc<FeatureManager>> {
    with(|g| g.feature_manager.clone())
}
pub fn ccm() -> Option<Rc<crate::cheat_code_manager::CheatCodeManager>> {
    with(|g| g.ccm.clone())
}
pub fn command_server() -> Option<Rc<dyn av_iface::sl::CommandServerInterface>> {
    with(|g| g.command_server.clone())
}
pub fn gs() -> Option<Rc<dyn av_win::draw::GraphicSystemInterface>> {
    with(|g| g.gs.clone())
}

/// `on_app_create` stores the app as the `spSC4` global.
/// The port keeps two faces of the globals: these (the boot's concrete types) and `av_iface::sl` (the interfaces the other crates read); both are set here.
pub fn on_app_create(app: &Rc<Application>) -> bool {
    update(|g| g.sc4 = Some(app.clone()));
    let cx = av_iface::services::ctx();
    cx.during(av_iface::services::SlFn::AppCreate, || {
        cx.set_app(Some(app.clone() as Rc<dyn av_iface::ApplicationInterface>))
    });
    crate::region::region::install_regional_city_class();
    // The packed-file base that av_lib's DB segment type builds lives here (`crate::db_segment`), above av_lib.
    ::av_lib::db_segment_packed_file::set_new_packed_file_base(Some(std::rc::Rc::new(|| {
        crate::db_segment::DBSegmentPackedFile::new() as std::rc::Rc<dyn av_iface::PersistDBSegment>
    })));
    true
}

/// The preferences face (`av_iface::PreferencesBytesInterface`) of the app's block, returned by the preferences getter and the `spPreferences` global. The accessors come from the bytes.
pub(crate) struct PrefsBytes(pub(crate) Rc<RefCell<Preferences>>);

impl av_iface::app::PreferencesBytesInterface for PrefsBytes {
    fn bytes_mut(&self) -> std::cell::RefMut<'_, [u8]> {
        std::cell::RefMut::map(self.0.borrow_mut(), |p| &mut p.raw[..])
    }
    fn bytes(&self) -> std::cell::Ref<'_, [u8]> {
        std::cell::Ref::map(self.0.borrow(), |p| &p.raw[..])
    }
}

/// Which of `OnAppInit1`'s "only when found" lookups found their service in this call.
#[derive(Clone, Copy)]
struct Found {
    rm: bool,
    rdd: bool,
    ss: bool,
    ms: bool,
    ms2: bool,
    tbf: bool,
}

/// Assignments made at app init stage 1 to the `av_iface::sl` globals (the game context's app scope), for the faces that have an interface (or a seam another crate reads), in the order the stores are made: spCCM, spCommandServer, spRenderProperties, spGF, spPreferences, spStringDetokenizer, spWinLocationSaver, spGlyphTextureManager, spLua, spGS, spGS2 (the interface lookup on a non-null spGS), spGDriver (when spGS2 is not null), spRM (when found), spFeatureManager, spRDD, spSS, spMS, spMS2, spTextureBindingFactory (each when found).
fn mirror_to_iface(app: &Rc<Application>, found: Found) {
    use av_iface::ApplicationInterface;
    ctx().set_ccm(ApplicationInterface::get_cheat_code_manager(&**app));
    // spCommandServer = the SysServPtr<CommandServerInterface> lookup of OnAppInit1.
    ctx().set_command_server(command_server());
    // Render properties, from `spSC4->GetRenderProperties()`.
    ctx().set_render_properties(
        with(|g| g.render_properties.clone()).map(|r| r as Rc<dyn av_iface::RenderPropertiesInterface>),
    );
    ctx().set_gf(ApplicationInterface::get_gimex_factory(&**app));
    ctx().set_preferences(Some(ApplicationInterface::get_preferences(&**app)));
    ctx().set_string_detokenizer(ApplicationInterface::get_string_detokenizer(&**app));
    // `spWinLocationSaver` is the app's win-location saver: the one made by app init (`app::init`, `install_win_location_saver`).
    ctx().set_win_location_saver(with(|g| g.win_location_saver.clone()));
    // The glyph texture manager, from `spSC4->GetGlyphTextureManager()`.
    ctx().set_glyph_texture_manager(ApplicationInterface::get_glyph_texture_manager(&**app));
    ctx().set_lua(ApplicationInterface::get_lua_interpreter(&**app));
    // The graphic system. It is always stored under its `av_iface::sl::GraphicSystemInterface` face, null
    // included; its version 2 face is stored only when the graphic system is there (the interface
    // lookup); the graphic driver is taken from the version 2 face only when that face is not null,
    // whether from this call or an older one.
    let gs = graphic::services::get::<Rc<graphic::simgl::graphic_system::GraphicSystemImpl>>(
        graphic::ids::SERVICE_GZGRAPHICSYSTEM,
    );
    ctx().set_gs(gs.clone().map(|g| g as Rc<dyn av_iface::sl::GraphicSystemInterface>));
    if let Some(g) = gs {
        ctx().set_gs2(Some(g as Rc<dyn av_iface::GraphicSystem2Interface>));
    }
    if let Some(gs2) = ctx().try_gs2() {
        ctx().set_g_driver(gs2.get_gdriver());
    }
    // spRM = GetSystemService(0x56b906e, 0x656b8efc) (only when found): the persist
    // PersistResourceManagerImpl behind the app's face (`res::ResourceManager`), as its
    // PersistResourceManagerInterface (`persist::iface`), the one trait of the slot.
    if found.rm
        && let Some(prm) = with(|g| g.rm.clone()).and_then(|r| crate::res::persist_rm_of(&r))
    {
        ctx().set_rm(Some(prm as Rc<dyn av_iface::PersistResourceManagerInterface>));
    }
    ctx().set_feature_manager(ApplicationInterface::get_feature_manager(&**app));
    // spRDD (only when found; no realtime debug display in the port: stays null).
    if found.rdd {
        ctx().set_rdd(with(|g| g.rdd.clone()));
    }
    // spMS (message server, v1), only when found.
    // spSS is looked up as a system service by its id, only when found.
    if found.ss {
        ctx().set_ss(with(|g| g.ss.clone()));
    }
    if found.ms {
        ctx().set_ms(ms());
    }
    if found.ms2 {
        ctx().set_ms2(ms2());
    }
    // spTextureBindingFactory = GetSystemService(0x1ac0e11a, 0xfac0e219) (only when found), the
    // last store of OnAppInit1.
    if found.tbf {
        ctx().set_texture_binding_factory(with(|g| g.texture_binding_factory.clone()));
    }
}

/// `SysServPtr<T>` for a face: the face registered for (SID, IID).
fn svc<T: ?Sized + 'static>(sid: u32, iid: u32) -> Option<Rc<T>> {
    av_iface::prelude::ctx().service_face::<T>(sid, iid)
}

/// Stage-1 app init. Lookups run in this order: command server, graphic system, resource manager,
/// realtime debug display, sound system, message server, message server 2, texture binding factory.
/// Services that are only overwritten when found (resource manager, realtime debug display, sound system,
/// message server, message server 2, texture binding factory) keep their old value otherwise.
/// The `Window` resource hooks are installed here too; they read through the resource manager, set just before.
/// Unlike the original game, a null app makes this return false.
/// The graphic system's version 2 face and graphic driver stay as they were, because the port's graphic system face
/// has no version 2 interface query (see `av_win::draw`).
/// Services with no port yet are looked up as `dyn Any`.
pub fn on_app_init1() -> bool {
    use crate::ids::*;
    let Some(app) = sc4() else { return false };
    let ccm = app.get_cheat_code_manager();
    let command_server = svc::<dyn av_iface::sl::CommandServerInterface>(SID_COMMAND_SERVER, IID_IGZCOMMANDSERVER);
    let render_properties = app.get_render_properties();
    let gf = av_iface::ApplicationInterface::get_gimex_factory(&*app);
    let preferences = app.get_preferences();
    let string_detokenizer = app.get_string_detokenizer();
    let win_location_saver = app.get_win_location_saver();
    let glyph_texture_manager = app.get_glyph_texture_manager();
    let lua = app.get_lua_interpreter();
    let gs = svc::<dyn av_win::draw::GraphicSystemInterface>(SID_GRAPHIC_SYSTEM, IID_IGZGRAPHICSYSTEM);
    let rm = svc::<dyn PersistResourceManagerInterface>(SID_RESOURCE_MANAGER, IID_IGZPERSISTRESOURCEMANAGER);
    let feature_manager = app.get_feature_manager();
    let rdd = svc::<dyn av_iface::sl::RealtimeDebugDisplay>(SID_REALTIME_DEBUG_DISPLAY, IID_IGZREALTIMEDEBUGDISPLAY);
    let ss = svc::<dyn av_iface::sl::SndSysInterface>(SID_SOUND_SYSTEM, IID_IGZSNDSYS);
    let ms = svc::<av_win::rz::MessageServer>(SID_MESSAGE_SERVER, IID_IGZMESSAGESERVER);
    let ms2 = svc::<dyn MessageServer2Interface>(SID_MESSAGE_SERVER2, IID_IGZMESSAGESERVER2);
    let tbf =
        svc::<dyn av_iface::TextureBindingFactoryInterface>(SID_TEXTURE_BINDING_FACTORY, IID_IS3DTEXTUREBINDINGFACTORY);
    let found = Found {
        rm: rm.is_some(),
        rdd: rdd.is_some(),
        ss: ss.is_some(),
        ms: ms.is_some(),
        ms2: ms2.is_some(),
        tbf: tbf.is_some(),
    };
    update(|g| {
        g.ccm = ccm;
        g.command_server = command_server;
        g.render_properties = render_properties;
        g.gf = gf;
        g.preferences = Some(preferences);
        g.string_detokenizer = string_detokenizer;
        // The saver the app init makes lives here when the app member is empty (`engine.rs`).
        if win_location_saver.is_some() {
            g.win_location_saver = win_location_saver;
        }
        g.glyph_texture_manager = glyph_texture_manager;
        g.lua = lua;
        g.gs = gs;
        if rm.is_some() {
            g.rm = rm;
        }
        g.feature_manager = feature_manager;
        if rdd.is_some() {
            g.rdd = rdd;
        }
        if ss.is_some() {
            g.ss = ss;
        }
        if ms.is_some() {
            g.ms = ms;
        }
        if ms2.is_some() {
            g.ms2 = ms2;
        }
        if tbf.is_some() {
            g.texture_binding_factory = tbf;
        }
    });
    // From here the controls can read their images and strings through
    // SL::spRM, which the original's controls do by themselves; Window asks
    // the hooks (module notes of `install_gzwin_resource_hooks`).
    install_gzwin_resource_hooks();
    let cx = av_iface::services::ctx();
    cx.during(av_iface::services::SlFn::AppInit1, || mirror_to_iface(&app, found));
    true
}

/// `on_app_init2`: both the game app window and `win_sc4_app_win` are set to the app's window object,
/// read from the application's `win_sc4_app` field (the game app window;
/// `win_sc4_app_win` is the same object as a window).
pub fn on_app_init2() -> bool {
    let w = sc4().and_then(|a| a.get_win_app());
    update(|g| {
        g.win_app_win = w.clone().map(|w| w as WinRef);
        g.win_app = w.clone();
    });
    let cx = av_iface::services::ctx();
    cx.during(av_iface::services::SlFn::AppInit2, || {
        cx.set_win_sc4_app(w.clone().map(|w| w as Rc<dyn av_iface::WinAppInterface>));
        cx.set_win_sc4_app_win(w.map(|w| w as WinRef));
    });
    true
}

/// `TypeID` of cSLString's resource (`LText`).
pub const TYPE_LTEXT: u32 = 0x2026_960b;

/// Loads a string built from (group, instance) with `load`: first the `LText` key {`TYPE_LTEXT`, group + language, instance}, else (language != 0) the same key with the plain group. `None` means the load failed (no resource manager, resource missing).
/// U+2022 becomes U+200B (zero-width space).
/// Token conversion hands the text to the string detokenizer, which is not ported (`Rc<dyn Any>`), so the text is left as loaded, the same as when no detokenizer is set.
pub fn sl_string_load(group: u32, instance: u32, convert_tokens: bool) -> Option<String> {
    let rm = rm()?;
    let lang = av_iface::prelude::ctx().try_language_manager().map_or(0, |l| l.borrow().get_current_language());
    let fetch = |g: u32| {
        let key = ResourceKey { type_id: TYPE_LTEXT, group_id: g, instance_id: instance };
        rm.get_resource_data(&key).and_then(|b| av_win::script_props::ltext_from_bytes(&b))
    };
    let mut text = fetch(group.wrapping_add(lang));
    if lang != 0 && text.is_none() {
        text = fetch(group);
    }
    let text = text?;
    let _ = convert_tokens;
    Some(text.replace('\u{2022}', "\u{200b}"))
}

/// Loads the string for (group, instance): the `LText` key {`TYPE_LTEXT`, group + language, instance}, else (language != 0) the plain group, read through `spRM` (`GetResource`).
/// With no detokenizer argument it uses `spStringDetokenizer`, which is not ported (null), so the text is returned as loaded.
/// Unlike the string loader above, there is no U+2022 replacement.
pub fn load_string(group: u32, instance: u32) -> Option<String> {
    let rm = rm()?;
    let lang = av_iface::prelude::ctx().try_language_manager().map_or(0, |l| l.borrow().get_current_language());
    let fetch = |g: u32| {
        let key = ResourceKey { type_id: TYPE_LTEXT, group_id: g, instance_id: instance };
        rm.get_resource_data(&key).and_then(|b| av_win::script_props::ltext_from_bytes(&b))
    };
    let text = fetch(group.wrapping_add(lang));
    if lang != 0 && text.is_none() {
        return fetch(group);
    }
    text
}

/// The image type `cSLBuffer::Load` uses when the key's type is 0 (PNG).
pub const TYPE_PNG: u32 = 0x856d_dbac;

/// Builds a buffer from a resource key: the key's type (`TYPE_PNG` when 0).
/// When the render property kPreferOpaque is set (bool 33 in the render properties), group 1 is tried first (`TestForKey`) and kept if the manager has it.
/// The resource is then fetched through `spRM` and its image becomes the buffer. The buffer is the PNG decoded by av_image into a buffer of the active graphic system ([`decode_png`]), standing in for the persist resource the image factory would produce (`Persist` is not ported).
/// `None` means the buffer stays empty.
pub fn sl_buffer_load(type_id: u32, group: u32, instance: u32) -> Option<Rc<dyn av_win::draw::BufferInterface>> {
    let rm = rm()?;
    let mut key =
        ResourceKey { type_id: if type_id == 0 { TYPE_PNG } else { type_id }, group_id: group, instance_id: instance };
    let prefer_opaque = with(|g| g.render_properties.clone())
        .is_some_and(|rp| rp.bool_value(crate::render_properties::BOOL_PREFER_OPAQUE));
    if prefer_opaque {
        key.group_id = 1;
        if !rm.test_for_key(&key) {
            key.group_id = group;
        }
    }
    decode_png(&rm.get_resource_data(&key)?)
}

/// cSLString(group, instance) + Load(true, true): see [`sl_string_load`].
pub fn sl_string(group: u32, instance: u32) -> Option<String> {
    sl_string_load(group, instance, true)
}

/// The script service's resource view over the persist resource manager
/// (exists = `TestForKey`, load = the record bytes).
struct RmResources(Rc<dyn PersistResourceManagerInterface>);

impl script::ui::service::ScriptResources for RmResources {
    fn exists(&self, key: &ResourceKey) -> bool {
        self.0.test_for_key(key)
    }
    fn load(&self, key: &ResourceKey) -> Option<Vec<u8>> {
        self.0.get_resource_data(key)
    }
}

thread_local! {
    static NATIVE_RESOLUTIONS: RefCell<Vec<(i32, i32)>> = const { RefCell::new(Vec::new()) };
}

/// `MacDisplay::GetNthNativeResolution`'s list, for the layouts' resolution
/// captions (the display layer sets it; empty means "0x0").
pub fn set_native_resolutions(v: Vec<(i32, i32)>) {
    let _ = NATIVE_RESOLUTIONS.try_with(|n| *n.borrow_mut() = v);
}

/// Creates a window from a script layout. Looks up the UI script service by its system id and interface id, then asks it to create the layout's windows under `parent` and return the child with `id`.
/// No service: `None`.
pub fn create_window_from_script_key(key: &ResourceKey, parent: &WinRef, id: u32) -> Option<WinRef> {
    create_window_from_script_opt(key, Some(parent), id)
}

/// Same as above with an optional parent: when `parent` is `None`, the windows are created with no parent (the query dialog passes none).
pub fn create_window_from_script_opt(key: &ResourceKey, parent: Option<&WinRef>, id: u32) -> Option<WinRef> {
    use crate::ids::{IID_IGZUISCRIPTSERVICE, SID_UI_SCRIPT_SERVICE};
    let service = svc::<RefCell<script::ui::UIScriptService>>(SID_UI_SCRIPT_SERVICE, IID_IGZUISCRIPTSERVICE)?;
    // The service reads the layouts through the resource manager it finds by system id.
    let rm = svc::<dyn PersistResourceManagerInterface>(
        crate::ids::SID_RESOURCE_MANAGER,
        crate::ids::IID_IGZPERSISTRESOURCEMANAGER,
    )
    .or_else(rm)?;
    let res = RmResources(rm.clone());
    let mut host = av_win::script_host::WinScriptHost::new();
    let parent_id = parent.map(|p| host.adopt(p.clone()));
    host.strings = Some(Box::new(move |g, i| {
        let key = ResourceKey { type_id: TYPE_LTEXT, group_id: g, instance_id: i };
        rm.get_resource_data(&key).and_then(|b| av_win::script_props::ltext_from_bytes(&b))
    }));
    host.native_resolutions = NATIVE_RESOLUTIONS.try_with(|n| n.borrow().clone()).unwrap_or_default();
    let w = service.borrow_mut().create_window_from_script(&mut host, &res, key, parent_id, id)?;
    host.window(w).cloned()
}

/// The dialog a script lays out for its window `id`, described without creating a single window: the script service
/// runs the script with a host that only records what it would create (captions from resources loaded as for real
/// windows), and the record of the window `id` becomes its layout. `None` without the service, the script or the
/// window.
pub fn describe_window_from_script(key: &ResourceKey, id: u32) -> Option<av_win::question::Layout> {
    use crate::ids::{IID_IGZUISCRIPTSERVICE, SID_UI_SCRIPT_SERVICE};
    let service = svc::<RefCell<script::ui::UIScriptService>>(SID_UI_SCRIPT_SERVICE, IID_IGZUISCRIPTSERVICE)?;
    let rm = svc::<dyn PersistResourceManagerInterface>(
        crate::ids::SID_RESOURCE_MANAGER,
        crate::ids::IID_IGZPERSISTRESOURCEMANAGER,
    )
    .or_else(rm)?;
    let res = RmResources(rm.clone());
    let mut host = av_win::question::described::DescribeHost::new(Box::new(move |g, i| {
        let key = ResourceKey { type_id: TYPE_LTEXT, group_id: g, instance_id: i };
        rm.get_resource_data(&key).and_then(|b| av_win::script_props::ltext_from_bytes(&b))
    }));
    let root = service.borrow_mut().create_window_from_script(&mut host, &res, key, None, id)?;
    Some(av_win::question::described::layout_of(&host.tree, root))
}

/// Builds the key {0, 0x96a006b0, instance} from the instance number, then uses the key overload below.
pub fn create_window_from_script_instance(instance: u32, parent: &WinRef, id: u32, iid: u32) -> Option<WinRef> {
    let key = ResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: instance };
    create_window_from_script_iid(&key, parent, id, iid)
}

/// Creates the window as the plain key variant does, then asks it for `iid`; the result is the window when that query succeeds (`is_some` corresponds to the success flag).
pub fn create_window_from_script_iid(key: &ResourceKey, parent: &WinRef, id: u32, iid: u32) -> Option<WinRef> {
    let w = create_window_from_script_key(key, parent, id)?;
    w.query_interface(iid).then_some(w)
}

/// A PNG as a buffer of the active graphic system (`GS()->CreateBuffer`,
/// Init ARGB8888, pixels through `SetPixel`), decoded by av_image. The game's UI
/// images use magenta (255, 0, 255) as their transparent colour.
fn decode_png(bytes: &[u8]) -> Option<Rc<dyn av_win::draw::BufferInterface>> {
    let b = image_to_buffer(&av_image::png::decode(bytes)?)?;
    b.set_transparency(b.convert_rgb_value_to_native(255, 0, 255));
    Some(b)
}

/// A av_image image as a buffer of the active graphic system (ARGB8888, pixels
/// through `SetPixel`). 32-bit (BGRA), 24-bit (BGR) and 8-bit palette images.
fn image_to_buffer(img: &av_image::info::GimexImage) -> Option<Rc<dyn av_win::draw::BufferInterface>> {
    let (w, h) = (img.info.width.cast_unsigned(), img.info.height.cast_unsigned());
    let alpha = img.info.alpha_bits > 0;
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    match img.info.bpp {
        32 => {
            for p in img.pixels.as_chunks::<4>().0.iter().take((w * h) as usize) {
                rgba.extend_from_slice(&[p[2], p[1], p[0], if alpha { p[3] } else { 255 }]);
            }
        }
        24 => {
            for p in img.pixels.as_chunks::<3>().0.iter().take((w * h) as usize) {
                rgba.extend_from_slice(&[p[2], p[1], p[0], 255]);
            }
        }
        8 => {
            for &i in img.pixels.iter().take((w * h) as usize) {
                let c = img.info.palette[i as usize];
                rgba.extend_from_slice(&[
                    (c >> 16).trunc::<u8>(),
                    (c >> 8).trunc::<u8>(),
                    c.trunc::<u8>(),
                    if alpha { (c >> 24) as u8 } else { 255 },
                ]);
            }
        }
        _ => return None,
    }
    let gs = av_win::services::gs()?;
    let b = gs.create_buffer()?;
    if !b.init(w, h, av_win::draw::color_type::ARGB8888) {
        return Some(av_win::testing::MemBuffer::from_rgba(w, h, &rgba));
    }
    b.lock(av_win::draw::lock_flags::WRITE_DISCARD);
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let v = b.convert_rgba_value_to_native(rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]);
            b.set_pixel(x, y, v);
        }
    }
    b.unlock(av_win::draw::lock_flags::WRITE_DISCARD);
    Some(b)
}

/// The Graphic buffer behind a `Window` buffer of the active graphic system
/// (`av_win::graphic_bind::GBuf`); `None` for any other kind (the test
/// rasteriser's buffers).
pub fn to_graphic_buffer(b: &dyn av_win::draw::BufferInterface) -> Option<Rc<dyn graphic::buffer::BufferInterface>> {
    b.graphic_buffer()
}

/// Loads a buffer built from a key (as `av_lib::sl_buffer::SLBuffer::from_ids` builds it), on the Graphic face.
/// av_lib's `load` is a `todo!` because it sits below the resource manager port, which lives here, so avenue callers use this instead.
/// Same behaviour as [`sl_buffer_load`] (type 0 -> PNG, the prefer-opaque group 1 retry); any av_image format is accepted, and no transparent colour is set.
pub fn sl_buffer_load_key(type_id: u32, group: u32, instance: u32) -> Option<Rc<dyn graphic::buffer::BufferInterface>> {
    let rm = rm()?;
    let mut key =
        ResourceKey { type_id: if type_id == 0 { TYPE_PNG } else { type_id }, group_id: group, instance_id: instance };
    let prefer_opaque = with(|g| g.render_properties.clone())
        .is_some_and(|rp| rp.bool_value(crate::render_properties::BOOL_PREFER_OPAQUE));
    if prefer_opaque {
        key.group_id = 1;
        if !rm.test_for_key(&key) {
            key.group_id = group;
        }
    }
    let img = av_image::decode(&rm.get_resource_data(&key)?, 50, None, 0)?;
    to_graphic_buffer(&*image_to_buffer(&img)?)
}

/// Loads a buffer built from a file path (`SLBuffer::from_path`): the file is read through av_image (format detected by content and extension), on the Graphic face.
pub fn sl_buffer_load_path(path: &str) -> Option<Rc<dyn graphic::buffer::BufferInterface>> {
    let bytes = std::fs::read(path).ok()?;
    let img = av_image::decode(&bytes, 50, Some(path), 0)?;
    to_graphic_buffer(&*image_to_buffer(&img)?)
}

/// Installs the `LoadBuffer` / `LoadStringA` hooks of the UI-script property code
/// (`av_win::script_props`), reading through the resource manager: PNGs {0x856DDBAC, group,
/// instance} as buffers of the active graphic system and `LTexts` {`TYPE_LTEXT`, group, instance}
/// as strings.
///
/// Unlike the original game, the controls here do not read their resources through the resource
/// manager themselves; av_win has no persist dependency, so it asks these hooks instead.
pub fn install_gzwin_resource_hooks() {
    av_win::script_props::set_script_resources(Some(Rc::new(SlScriptResources)));
}

/// The av_win `ScriptResources` implementation over the resource manager: `LoadBuffer` reads the PNG `key`
/// and `LoadStringA` the `LText` `key`. The UI-script service reads the same manager.
/// Unlike the original game, the port has no main bundle, so `bundle_localized_string` keeps the trait's
/// default (`None`: the caller keeps its built-in text).
struct SlScriptResources;

impl av_win::script_props::ScriptResources for SlScriptResources {
    fn load_buffer(&self, key: &av_win::script_props::ResKey) -> Option<Rc<dyn av_win::draw::BufferInterface>> {
        let bytes = rm()?.get_resource_data(&ResourceKey {
            type_id: key.type_id,
            group_id: key.group,
            instance_id: key.instance,
        })?;
        decode_png(&bytes)
    }
    fn load_string(&self, key: &av_win::script_props::ResKey) -> Option<String> {
        let bytes = rm()?.get_resource_data(&ResourceKey {
            type_id: TYPE_LTEXT,
            group_id: key.group,
            instance_id: key.instance,
        })?;
        av_win::script_props::ltext_from_bytes(&bytes)
    }
}
