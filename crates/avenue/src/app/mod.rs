//! `Application` (Application.cpp, AppReg.cpp, AppLoadSave.cpp): the application
//! object. Its bases are a message target, a second message target, a window message
//! filter, the game application interface, the base application and system service, a
//! base unknown interface, and the application interface.
//!
//! The struct (every member) and the trait impls live here; the methods are spread over
//! the card modules, one `impl Application` per file:
//! - `core`: ctor, the interface lookup/AddRef/Release, getters (application interface
//!   methods), `AddCOMDirectors`, `PostAppMessage`, both `DoMessage`, `OnIdle`, `OnTick`, pause.
//! - `dirs`: the directory/ini/prefs-file getters and their strings.
//! - `pre_init`: `PreFrameWorkInit` and what only it calls.
//! - `services`: `AddSystemServices`.
//! - `init`: Init, `PostFrameWorkInit`, WindowSetup/WindowShutdown.
//! - `prefs`: the preferences block, Read/SavePreferences, `ReadCommandLine`,
//!   `DoPreferencesChanged`, video preferences.
//! - `reg`: `SetupResources` and the DB segment callbacks, `LoadRegistry`.
//! - `ctrl_font`: `SetupWinCtrlMgr`, `SetupFontSet`, `SetFontStyle`*/`SetFontAlias`*.
//!
//! `Application` is reached re-entrantly (Init calls code that asks the application pointer for
//! things), so every member is a `Cell`/`RefCell` and the methods take `&self`.
//! The application interface has one implementer, so callers use these inherent
//! methods directly (`sl::sc4()` gives the `Rc<Application>`).

pub mod app;
mod atomic_save;
pub mod command_support;
pub mod core;
pub mod ctrl_font;
pub mod dirs;
pub mod height_field_filter;
pub mod init;
pub mod pre_init;
pub mod prefs;
pub mod reg;
pub mod services;
pub(crate) mod sl_statics;
pub mod sound;
pub mod sound_env;
pub mod sound_prefs_slots;
pub mod sound_slot_env;
pub mod statics;
pub mod tools_director;

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_win::WinRef;

use crate::feature_manager::FeatureManager;
use crate::ids;
use crate::missing_plugin::MissingPluginDataReporter;
use crate::render_properties::RenderProperties;
use crate::tutorial_registry::TutorialRegistry;
use crate::win_app::WinApp;

pub use self::core::{IdleTimers, ShutdownCallback, ShutdownCallbackKey};

/// One of the command-system support objects (`PostFrameWorkInit` makes them; the
/// Shutdown loop calls each one's Shutdown, then Releases it).
pub(crate) enum CommandSupport {
    /// The window command-system support object (`WinCommandSystemSupport`).
    Win(Rc<av_lib::command_support::WinCommandSystemSupport>),
    /// The tool command-system support object (`ToolCommandSystemSupport`).
    Tool(Rc<av_lib::command_support::ToolCommandSystemSupport>),
    /// The misc command-system support object (`MiscCommandSystemSupport`).
    Misc(Rc<av_lib::command_support::MiscCommandSystemSupport>),
}

impl CommandSupport {
    /// Shutdown of the command-system support (window, tool and misc command systems).
    pub(crate) fn shutdown(&self) {
        match self {
            CommandSupport::Win(s) => {
                s.shutdown();
            }
            CommandSupport::Tool(s) => {
                s.shutdown();
            }
            CommandSupport::Misc(s) => {
                s.shutdown();
            }
        }
    }
}
pub use self::dirs::AppDirectories;
pub use self::prefs::Preferences;

/// The plain-data (`Copy`) state of the application object; one `Cell` instead of many.
#[derive(Clone, Copy)]
pub(crate) struct AppState {
    /// Service id, service priority and tick priority of the system service (102, -2000000).
    pub(crate) service_id: u32,
    pub(crate) service_priority: i32,
    pub(crate) service_tick_priority: i32,
    pub(crate) service_running: bool,
    /// The app state (0 frontend, 1 region, 2 city), as set through `DoMessage`.
    pub(crate) app_state: i32,
    /// Set by Quit and `RequestQuit`.
    pub(crate) quit_flag: bool,
    /// The flag for `FindAndPossiblyFixIniFiles`.
    pub(crate) ini_files_checked: bool,
    pub(crate) pause_on_focus_loss: bool,
    pub(crate) paused: bool,
    pub(crate) debug_functionality_enabled: bool,
    pub(crate) popup_dialogs_enabled: bool,
    /// Written by `ReadCommandLine` and read by `DoPreferencesChanged`.
    pub(crate) command_line_value_7b8: i32,
    /// Set to true by the constructor; `ReadPreferences` clears it when a .cfg was read.
    pub(crate) run_first_time_after_install: bool,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            service_id: ids::SERVICE_ID_APP,
            service_priority: ids::SERVICE_PRIORITY_APP,
            service_tick_priority: ids::SERVICE_PRIORITY_APP,
            service_running: false,
            app_state: 0,
            quit_flag: false,
            ini_files_checked: false,
            pause_on_focus_loss: false,
            paused: false,
            debug_functionality_enabled: false,
            popup_dialogs_enabled: true,
            command_line_value_7b8: 0,
            run_first_time_after_install: true,
        }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<AppState>();
};

impl Application {
    /// Applies `f` to the plain-data state; no borrow is held afterwards.
    pub(crate) fn update(&self, f: impl FnOnce(&mut AppState)) {
        let mut s = self.st.get();
        f(&mut s);
        self.st.set(s);
    }
}

/// The application's members, one by one.
#[allow(dead_code, reason = "skeleton: the card modules read the members")]
pub struct Application {
    /// A weak reference back to the application object, passed on wherever the original
    /// passed `this` along.
    pub(crate) this: Weak<Application>,
    /// Plain-data state: service ids/priorities, flags and counters.
    pub(crate) st: Cell<AppState>,
    /// The application's module name ("`SimCity` 4", the constructor argument).
    pub(crate) module_name: RefCell<String>,
    /// The window manager's main window (set in Init).
    pub(crate) main_window: RefCell<Option<WinRef>>,
    /// The app window, set up in `WindowSetup`.
    pub(crate) win_app: RefCell<Option<Rc<WinApp>>>,
    /// The nation (set in Init), the current regional city and the city.
    pub(crate) nation: RefCell<Option<Rc<crate::region::nation::NationImpl>>>,
    /// A handle to the regional city owned by the caller's auto-ref, not a copy of the city;
    /// see [`Self::regional_city_slot`].
    pub(crate) regional_city: RefCell<Option<crate::region::region::RegionalCityRef>>,
    pub(crate) city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// The 18 strings of names and directories.
    pub(crate) dirs: AppDirectories,
    /// The tutorial registry, stored inline.
    pub(crate) tutorial_registry: Rc<TutorialRegistry>,
    /// The feature manager (set in Init).
    pub(crate) feature_manager: RefCell<Option<Rc<FeatureManager>>>,
    /// The cheat code manager (set in Init).
    pub(crate) cheat_code_manager: RefCell<Option<Rc<crate::cheat_code_manager::CheatCodeManager>>>,
    /// The tool-tip manager (created in Init, reference-counted, and initialised with the
    /// system font 0xa2cae9df, 3, 1).
    pub(crate) tool_tip_manager: RefCell<Option<Rc<crate::view3_d_win::ToolTipManager>>>,
    /// The five timers of `OnIdle` and their intervals.
    pub(crate) idle_timers: IdleTimers,
    /// The preferences block, allocated in the constructor. The constructor's zeroing covers
    /// the members that follow, below.
    pub(crate) preferences: Rc<RefCell<Preferences>>,
    /// The new city specification (zeroed by the constructor), handed out by
    /// `GetNewCitySpecification`.
    pub(crate) new_city_spec: Rc<av_iface::NewCitySpec>,
    /// The debug console, the string detokenizer, and the window location saver (set in Init).
    pub(crate) debug_console: RefCell<Option<Rc<av_iface::DebugConsole>>>,
    /// The av_image factory, looked up by class ID during Init; this is what `GetImageFactory` returns.
    pub(crate) gimex_factory: RefCell<Option<Rc<dyn av_iface::gz::GimexFactoryInterface>>>,
    pub(crate) string_detokenizer: RefCell<Option<Rc<dyn av_iface::StringDetokenizerInterface>>>,
    pub(crate) win_location_saver: RefCell<Option<Rc<dyn av_iface::ISLWinLocationSaver>>>,
    /// A list of shutdown callback records.
    pub(crate) shutdown_callbacks: RefCell<Vec<ShutdownCallback>>,
    /// Two plugin directory watches (`FileChangeNotification`).
    pub(crate) plugin_watches: RefCell<[Option<Rc<init::FileChangeNotification>>; 2]>,
    /// The render properties (set in `PreFrameWorkInit`).
    pub(crate) render_properties: RefCell<Option<Rc<RenderProperties>>>,
    /// The config rule manager (set in Init; not ported).
    pub(crate) config_rule_manager: RefCell<Option<Rc<dyn av_iface::ConfigRuleManagerInterface>>>,
    /// The command-system support objects (`PostFrameWorkInit`).
    pub(crate) command_supports: RefCell<[Option<CommandSupport>; 4]>,
    /// The single-instance mutex, "`SimCity` 4 Mutex" (set in `PreFrameWorkInit`).
    pub(crate) single_instance_lock: RefCell<Option<framework::threading::NamedMutex>>,
    /// Registered with `RegisterCityDBSegment` and removed by `UnregisterCityDBSegment`: the
    /// city segment's persist-DB face (av_iface), not the `res` stand-in of the plugin
    /// segments.
    pub(crate) city_db_segment: RefCell<Option<Rc<dyn av_iface::PersistDBSegment>>>,
    /// The missing plugin data reporter (set in Init).
    pub(crate) missing_plugin_reporter: RefCell<Option<Rc<MissingPluginDataReporter>>>,
    /// The glyph texture manager (`crate::glyph_texture_manager`), and the Lua interpreter
    /// (set in Init).
    pub(crate) glyph_texture_manager: RefCell<Option<Rc<crate::glyph_texture_manager::GlyphTextureManager>>>,
    pub(crate) lua_interpreter: RefCell<Option<Rc<dyn av_iface::LuaInterface>>>,
}

/// Counts the changes of the app's city. Never 0, so 0 can mean "no city read yet".
static CITY_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A number that differs for every city the app has held. What is cached for one city is dropped
/// when it changes; an address would not do, as a new city can reuse a freed one.
pub(crate) fn city_generation() -> u64 {
    CITY_GENERATION.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn next_city_generation() {
    CITY_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

impl Application {
    /// The `Rc` of this object (the original's `this`).
    pub fn rc(&self) -> Rc<Application> {
        self.this.upgrade().expect("SC4App is alive while its methods run")
    }
}

// ---- System service and application interface ----

impl av_base::Service for Application {
    fn service_id(&self) -> u32 {
        self.st.get().service_id
    }
    fn set_service_id(&self, id: u32) {
        self.update(|s| s.service_id = id);
    }
    fn service_priority(&self) -> i32 {
        self.st.get().service_priority
    }
    fn service_tick_priority(&self) -> i32 {
        self.st.get().service_tick_priority
    }
    fn is_service_running(&self) -> bool {
        self.st.get().service_running
    }
    fn set_service_running(&self, running: bool) {
        self.update(|s| s.service_running = running);
    }
    /// Entry point of the application's Init hook.
    fn init(&self) -> bool {
        Application::init(self)
    }
    /// Shutdown entry point of the application interface.
    fn shutdown(&self) -> bool {
        Application::shutdown(self)
    }
    /// Tick hook of the application interface.
    fn on_tick(&self, n: u32) -> bool {
        Application::on_tick(self, n)
    }
    /// Idle hook of the application interface.
    fn on_idle(&self, n: u32) -> bool {
        Application::on_idle(self, n)
    }
}

impl av_base::FrameworkApp for Application {
    /// Pre-framework-init hook of the application interface.
    fn pre_framework_init(&self) -> bool {
        Application::pre_framework_init(self)
    }
    /// Post-framework-init hook of the application interface.
    fn post_framework_init(&self) -> bool {
        Application::post_framework_init(self)
    }
    /// Pre-framework-shutdown hook of the application interface.
    fn pre_framework_shutdown(&self) -> bool {
        Application::pre_framework_shutdown(self)
    }
    /// Load-registry hook; the framework never calls it.
    fn load_registry(&self) -> bool {
        Application::load_registry(self)
    }
    /// `Run`, `AddDynamicLibrariesHere`, `AddCOMDirectorsHere` and
    /// `AddApplicationServicesHere` are FrameworkApp's (empty); Application calls
    /// `AddCOMDirectors` and `AddSystemServices` from `PreFrameWorkInit`.
    fn module_name(&self) -> String {
        self.module_name.borrow().clone()
    }
}

/// Message-target-2 face: `DoMessage` for `Message2` messages.
impl framework::message2::MessageTarget2Interface for Application {
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        Application::do_message2(self, msg)
    }
}

/// Message-target face for the v1 message server: `DoMessage` takes a v1 message.
impl av_win::rz::MessageTarget for Application {
    fn do_message(&self, msg: &mut av_win::Message) -> bool {
        Application::do_message1(self, msg)
    }
}

// Already implemented in the other card modules, with the same behaviour:
// - core.rs: GetDebugFunctionalityEnabled, SetDebugFunctionalityEnabled, GetPopupDialogsEnabled, SetPopupDialogsEnabled, GetAppState, GetMainWindow, GetFeatureManager, GetCheatCodeManager, GetRenderProperties, GetTutorialRegistry (returns the tutorial registry field), IsRunFirstTimeAfterInstall.
// - core.rs: UnregisterShutdownCallbackFunction unlinks the first registered node with the same function and data, decrements the count, and returns false when none is found.
// - pre_init.rs: FindAndPossiblyFixIniFiles and GetUserDataDirectory.
// The free functions the app calls:
// - font_style.rs: CreateFontStyleFromSpecification, called by SetFontStyle. Checked against the original logic: fields split on ',' (4) and '|' (12); the 21 names and aa values in fixed order; `color`/`bgcolor` converted by ConvertRGBValueToNative to fg/bg plus a "coloured" flag; gamma/sharpness/xscale/yscale/xadvancescale parsed as floats by AtofEnglishA, and linespacing/charspacing by atoi, only for a non-empty value; *id = AtoUint32HexA(field 3) before FontAcquire(faces, 0, size, style, 1); with WCM() the matching setters (colour, black 0x08000000 without colours, spacing, x-advance scale 1.0f) run under the same float tests (`== 0.0f` / `!= 1.0f`: NaN calls the setter in both). Colours are converted after FontAcquire here, not while parsing: ConvertRGBValueToNative is pure, so only the order of the calls to GS() differs, and a missing GS() yields 0 rather than being dereferenced.
// - com_director.rs: the COM director helper. It keeps the director in a function-local static and returns its address; here the director is built and returned by value. Its only caller is AddCOMDirectors, once per run, so the constructor (child directors added to the root, then the AddCls table) runs once either way.

use av_iface::{CityInterface, IStream, OStream, Object, PersistDBSegment, RegionalCityInterface};
use framework::message2::{Message2, MessageRef, StandardMessage};

use crate::city2::City;

/// Class ID under which the city is serialised when read (1723485621): the city class.
pub const CITY_SERIALIZABLE_CLSID: u32 = 0x66ba_4db5;
/// Message types posted by `NewCity`, in order: 651370176, 731296746, 651370177, -1416187809, -359996774.
pub const MSG_CITY_PRE_INIT: u32 = <msg::CityPreInit as MessageId>::ID;
pub const MSG_CITY_INIT_A: u32 = <msg::CityInitA as MessageId>::ID;
pub const MSG_CITY_POST_INIT: u32 = <msg::CityPostInit as MessageId>::ID;
pub const MSG_CITY_INIT_B: u32 = <msg::CityInitB as MessageId>::ID;
pub const MSG_CITY_INIT_C: u32 = <msg::CityInitC as MessageId>::ID;

thread_local! {
    /// What `COM()->AddLibrary(path)` got from AddDynamicLibraryByPath: the port does not
    /// load the x86 `.so` dylibs, the path is recorded (and logged), as AddCodePlugins does
    /// in pre_init.rs.
    static DYNAMIC_LIBRARIES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The libraries `AddDynamicLibraryByPath` handed to COM so far, in order.
pub fn dynamic_libraries() -> Vec<String> {
    DYNAMIC_LIBRARIES.with(|l| l.borrow().clone())
}

/// Stands in for a file-exists check: true for a regular file, the same as in dirs.rs.
fn file_exists(path: &str) -> bool {
    std::path::Path::new(path).is_file()
}

/// Splits a path into directory parts: room for 32 parts, `count` is clipped to what was found, and the first `count` parts are returned. A failed split gives 0.
fn split_directory_rz(path: &str, count: &mut i32) -> Vec<String> {
    let mut parts = Vec::new();
    let mut found = 32;
    if !av_win::controls::file_browser::fs::split_directory(path.as_bytes(), &mut parts, &mut found) {
        *count = 0;
        return Vec::new();
    }
    if *count > found {
        *count = found;
    }
    parts.iter().take((*count).max(0).wrap::<usize>()).map(|p| String::from_utf8_lossy(p).into_owned()).collect()
}

/// Returns the file name with its extension removed.
fn get_path_name_no_ext(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.rfind('.') {
        Some(d) => name[..d].to_string(),
        None => name.to_string(),
    }
}

/// Returns everything up to and including the last path separator (`/` or `\`).
fn get_path_directory(path: &str) -> String {
    match path.rfind(['/', '\\']) {
        Some(i) => path[..=i].to_string(),
        None => String::new(),
    }
}

/// Whether the Alt/Option key (`VK_MENU`, 18) is held, used for `RequestSaveCity`'s "save as" flag. Reads the window manager's keyboard, as the tree view does; false without one.
fn is_key_down_now_static(key: u32) -> bool {
    av_win::services::wm().is_some_and(|m| m.keyboard().is_key_down_now(key))
}

/// Does nothing on macOS.
pub fn setup_fpu() {
    #[cfg(test)]
    CALLS.with(|c| c.borrow_mut().push("fpu"));
}

/// Does nothing on macOS.
pub fn disable_os_message_box_alerts() {
    #[cfg(test)]
    CALLS.with(|c| c.borrow_mut().push("alerts"));
}

// Test-only record of the empty pre-init callees, to prove the callers make the calls.
#[cfg(test)]
thread_local! {
    pub(crate) static CALLS: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Returns false and leaves the string untouched.
pub fn get_system_fonts_directory(_dir: &mut String) -> bool {
    false
}

/// Sets both IDs to 0 and returns false.
pub fn get_installed_language_and_country_ids(language: &mut u32, country: &mut u32) -> bool {
    #[cfg(test)]
    CALLS.with(|c| c.borrow_mut().push("langids"));
    *language = 0;
    *country = 0;
    false
}

/// Shows `text` through the macOS message box ([`crate::platform::mac_tools_message_box_a`]); the title is not used.
pub fn show_os_message_box(text: &str, _title: &str) {
    crate::platform::mac_tools_message_box_a(text.as_bytes(), 0);
}

impl Application {
    /// Does nothing.
    pub fn shutdown_win_ctrl_mgr(&self) {}

    /// Returns the current city, if any.
    pub fn get_city(&self) -> Option<Rc<dyn CityInterface>> {
        self.city.borrow().clone()
    }

    /// Returns the new-city specification held by the app.
    pub fn get_new_city_specification(&self) -> Rc<av_iface::NewCitySpec> {
        self.new_city_spec.clone()
    }

    /// Returns the current nation, if any.
    pub fn get_nation(&self) -> Option<Rc<crate::region::nation::NationImpl>> {
        self.nation.borrow().clone()
    }

    /// Debug console step of shutdown: a set console is shut down, then dropped and its slot cleared.
    /// Unlike the original game, the console is taken out of its `RefCell` before the shutdown call and is not cleared afterwards,
    /// so a console whose shutdown reaches back into the app's getters finds no borrow held and sees the slot already empty.
    pub(crate) fn shutdown_debug_console(&self) {
        let console = self.debug_console.borrow_mut().take();
        if let Some(c) = console {
            c.shutdown();
        }
    }

    /// Returns the debug console, if any.
    pub fn get_debug_console(&self) -> Option<Rc<av_iface::DebugConsole>> {
        self.debug_console.borrow().clone()
    }

    /// Returns the string detokenizer, if any.
    pub fn get_string_detokenizer(&self) -> Option<Rc<dyn av_iface::StringDetokenizerInterface>> {
        self.string_detokenizer.borrow().clone()
    }

    /// Returns the window location saver, if any.
    pub fn get_win_location_saver(&self) -> Option<Rc<dyn av_iface::ISLWinLocationSaver>> {
        self.win_location_saver.borrow().clone()
    }

    /// Returns the glyph texture manager, if any.
    pub fn get_glyph_texture_manager(&self) -> Option<Rc<dyn av_iface::GlyphTextureManagerInterface>> {
        self.glyph_texture_manager.borrow().clone().map(|g| g as Rc<dyn av_iface::GlyphTextureManagerInterface>)
    }

    /// Returns the Lua interpreter, if any.
    pub fn get_lua_interpreter(&self) -> Option<Rc<dyn av_iface::LuaInterface>> {
        self.lua_interpreter.borrow().clone()
    }

    /// Returns the active region of the nation (via `GetActiveRegion`). The nation is dereferenced without a check.
    pub fn get_region(&self) -> Option<Rc<dyn av_iface::RegionInterface>> {
        av_iface::ApplicationInterface::get_region(self)
    }

    /// The `regional_city` member's city (`*regional_city`): the original keeps an auto ref-counted
    /// pointer to the regional city
    /// interface, owned by the caller of the new-city and load-city requests.
    pub fn regional_city_iface(&self) -> Option<Rc<dyn RegionalCityInterface>> {
        self.regional_city.borrow().as_ref().and_then(|slot| slot.borrow().clone())
    }

    /// The regional city slot itself: the autoref that callers of `RequestNewCity` / `LoadCity` pass in. Those callers pass the region's city autoref (returned by the region's city getter, and by `GetOrCreateRegionalCity` for the one `InsertCity` made), so whatever Read stores through it is the region's city from then on: neighbour connections, `GetAllCities` and `GetRegionalCity` all see the same object.
    pub fn regional_city_slot(&self) -> Option<crate::region::region::RegionalCityRef> {
        self.regional_city.borrow().clone()
    }

    /// Sets `regional_city` from a city the caller holds. The port's callers hand over the city,
    /// not their autoref, so the autoref is recovered by identity: the active region's cell autoref
    /// that holds this very city (what the original's city getter gave the caller), else a new one
    /// of the caller's own (a city outside the region, e.g. a tutorial city).
    pub fn set_regional_city_iface(&self, rc: Option<Rc<dyn RegionalCityInterface>>) {
        let slot = rc.map(|c| self.region_cell_ref_holding(&c).unwrap_or_else(|| Rc::new(RefCell::new(Some(c)))));
        *self.regional_city.borrow_mut() = slot;
    }

    /// The active RegionImpl's cell autoref holding `city` (see [`Self::set_regional_city_iface`]).
    fn region_cell_ref_holding(
        &self,
        city: &Rc<dyn RegionalCityInterface>,
    ) -> Option<crate::region::region::RegionalCityRef> {
        use av_iface::NationInterface;
        let nation = self.nation.borrow().clone()?;
        // The concrete region the nation keeps, taken from its own list rather than via a query: an AddRef/Release pair would run the region's shutdown on a zero reference count here.
        let region = crate::region::region::RegionImpl::concrete(&nation.get_active_region()?)?;
        region.cell_ref_holding(city)
    }

    /// Null when the regional-city slot is null or holds null; otherwise the city. The reference is taken and released again, so the count is unchanged.
    pub fn get_regional_city(&self) -> Option<Rc<dyn RegionalCityInterface>> {
        self.regional_city_iface()
    }

    /// The city as an `CityInterface` interface: a [`City`] (`NewCity`) or, after Read, whatever
    /// `ReadSerializable` produced.
    pub fn city_iface(&self) -> Option<Rc<dyn CityInterface>> {
        self.city.borrow().clone()
    }

    /// Callback form of setting a font style: `data` is the app, which gets `SetFontStyle(name, spec)`.
    pub fn set_font_style_static(name: &str, spec: &str, app: &Application) {
        app.set_font_style(name, spec);
    }

    /// True when `name` is a file as given. Otherwise tries the test-script directory joined with `name`. If that is not a file either, the test-script directory is split into two parts (the last component and the one before it) and the name becomes the second part plus the original name. Returns whether the last candidate is a file.
    pub fn find_test_script(&self, name: &mut String) -> bool {
        if file_exists(name) {
            return true;
        }
        let original = name.clone();
        let dir = self.get_test_script_directory();
        *name = format!("{dir}{original}");
        if file_exists(name) {
            return true;
        }
        let mut count = 2;
        let parts = split_directory_rz(&dir, &mut count);
        // l184.f60 = the std::string of the second EngineString (parts[1]); a
        // split with fewer parts leaves it empty.
        let parent = parts.get(1).cloned().unwrap_or_default();
        *name = format!("{parent}{original}");
        file_exists(name)
    }

    /// The directory is `dir` or the app directory. The lowered name is searched for its first `.so`: when that sits exactly at the end, the name is used as given; otherwise `.so` is appended. The resulting path goes to [`Self::add_dynamic_library_by_path`].
    pub fn add_dynamic_library_by_name(&self, name: &str, dir: Option<&str>, enabled: bool) -> bool {
        let dir = match dir {
            Some(d) => d.to_string(),
            None => super::app::pre_init::file_system().map(|fs| fs.app_directory()).unwrap_or_default(),
        };
        let file = dynamic_library_file_name(name);
        self.add_dynamic_library_by_path(&format!("{dir}{file}"), enabled)
    }

    /// False without the COM service or when the file does not exist. Without `force`, the library's ini file (same directory, name without extension, `.ini`) is read when it exists: `[Admin] Enabled` equal to `false` (case-insensitive) or exactly `0` disables the library and returns false. Otherwise the library is registered with COM's `AddLibrary`. Always returns false.
    pub fn add_dynamic_library_by_path(&self, path: &str, force: bool) -> bool {
        if !file_exists(path) {
            return false;
        }
        if !force && !dynamic_library_enabled(path) {
            return false;
        }
        framework::av_debug!("engine", "AddDynamicLibraryByPath: {path} not loaded (x86 dylib)");
        DYNAMIC_LIBRARIES.with(|l| l.borrow_mut().push(path.to_string()));
        false
    }

    /// Does nothing without the MS2 message service. Builds a standard message with the type, the city as Void1 (only compared, as an address), the city as an Object, and data2 and data3. Posts it when `post` is set, otherwise sends it immediately.
    pub fn post_city_message(
        &self,
        city: Option<&Rc<dyn CityInterface>>,
        msg_type: u32,
        arg2: u32,
        arg3: u32,
        post: bool,
    ) {
        let Some(ms2) = av_iface::prelude::ctx().try_ms2_service() else {
            return;
        };
        let m = StandardMessage::with_type(0);
        m.set_type(msg_type);
        m.set_data(1, city.map_or(0, |c| Rc::as_ptr(c).cast::<()>() as u64));
        m.set_unknown(city.map(|c| framework::concrete_slot::published(c.clone()) as Rc<dyn Object>));
        m.set_data(2, u64::from(arg2));
        m.set_data(3, u64::from(arg3));
        let m: MessageRef = m;
        if post {
            ms2.message_post(&m, false);
        } else {
            ms2.message_send(&m);
        }
    }

    /// Writes version 2, then the city through the serializable writer (false stops here), then the regional city into the segment when one is set. Returns true otherwise.
    pub fn write(&self, os: &dyn OStream, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        os.set_uint16(2);
        let city = self.city_iface();
        if !::av_lib::load_save::write_serializable_rc(os, city.as_ref()) {
            return false;
        }
        let Some(rc) = self.regional_city_iface() else { return true };
        let seg = seg.expect("Write: no segment (SC4WriteRegionalCity dereferences it)");
        ::av_lib::load_save_help_extra::write_regional_city_segment(seg, &rc)
    }

    /// Requires version 2. Reads the city through the serializable reader without taking an extra reference; false on either failure. Then reads the regional city from the segment: when it reads, it replaces the one in the slot. Returns true from here on, whatever the regional city read gave.
    pub fn read(&self, is: &dyn IStream, seg: Option<&Rc<dyn PersistDBSegment>>) -> bool {
        let mut version = 0u16;
        is.get_uint16(&mut version);
        if version != 2 {
            return false;
        }
        let city = ::av_lib::load_save::read_serializable_as(is, CITY_SERIALIZABLE_CLSID, false);
        let city = city.ok().flatten();
        let ok = city.is_some();
        self.store_city(city);
        if !ok {
            return false;
        }
        if let Some(rc) = ::av_lib::load_save_help_extra::read_regional_city(seg) {
            self.store_read_regional_city(Some(rc));
        }
        true
    }

    /// Stores the regional city read from the save. The city currently in the slot is shut down first when present, then the slot is overwritten through its pointer. The region cell's autoref therefore holds the loaded city from then on, and neighbour connections' city lookups return the same object. A null slot gets its own autoref rather than being dereferenced unchecked.
    pub fn store_read_regional_city(&self, rc: Option<Rc<dyn RegionalCityInterface>>) {
        let Some(slot) = self.regional_city_slot() else {
            *self.regional_city.borrow_mut() = Some(Rc::new(RefCell::new(rc)));
            return;
        };
        let old = slot.borrow().clone();
        if let Some(old) = old {
            old.shutdown();
        }
        *slot.borrow_mut() = rc;
    }

    /// Closes any open city first, asking whether to save; if one is still open, returns false. Otherwise sets the regional city and starts a new city.
    pub fn request_new_city(&self, regional: Option<Rc<dyn RegionalCityInterface>>) -> bool {
        // This exists only in Avenue: a city refused for want of a mod is not replaced by an empty one.
        if crate::mod_save::take_refused_open() {
            return false;
        }
        if self.city.borrow().is_some() {
            self.request_close_city(true);
            if self.city.borrow().is_some() {
                return false;
            }
        }
        self.set_regional_city_iface(regional);
        self.new_city()
    }

    /// Sets the path to `SavedCity.sc4` and returns true.
    pub fn do_load_city_ui(&self, path: &mut String) -> bool {
        *path = super::app::pre_init::file_system().map(|fs| fs.app_directory()).unwrap_or_default();
        *path = "SavedCity".to_string();
        path.push_str(".sc4");
        true
    }

    /// Closes any open city first, asking whether to save; if one is still open, returns false. Then asks for a path and loads the city with no regional city. On failure a notification dialog is shown.
    pub fn request_load_city(&self) -> bool {
        if self.city.borrow().is_some() {
            self.request_close_city(true);
            if self.city.borrow().is_some() {
                return false;
            }
        }
        let mut path = String::new();
        self.do_load_city_ui(&mut path);
        let ok = pending_load_city(self, &path);
        if !ok {
            // This exists only in Avenue: no region screen follows this failure with a new city.
            crate::mod_save::take_refused_open();
            pending_generic_notification_dialog(self, (0x6a23_1eaa, 0xca56_ce8c), (0x6a23_1eaa, 0x4a56_cea6));
        }
        ok
    }

    /// Runs with the game paused. With no city, returns false. Without `ask`, closes the city. With it, shows a confirmation dialog: yes saves (with the Alt key state) and closes only when the save succeeds, otherwise false; no closes without saving.
    pub fn request_close_city(&self, ask: bool) -> bool {
        let _pause = pending_auto_game_pause(self, false, true, true, true);
        if self.city.borrow().is_none() {
            return false;
        }
        if !ask {
            return pending_close_city(self);
        }
        let yes = pending_generic_confirmation_dialog(self, (0x6a23_1eaa, 0x2a56_cda8), (0x6a23_1eaa, 0x2a56_cd9b));
        if !yes {
            return pending_close_city(self);
        }
        let alt = is_key_down_now_static(18);
        if !pending_request_save_city(self, true, alt) {
            return false;
        }
        pending_close_city(self)
    }

    /// With `ask`, runs with the game paused. A city whose save is disabled asks a scripted dialog and continues only on one answer. Otherwise a second scripted dialog offers: one answer pumps both message servers (100, 500, 5000) and saves with the Alt key state; another continues without saving; anything else returns false. Then the game-state service is updated twice and the city is closed. If a city is still open, returns true; otherwise the current screen is replaced with the region screen and returns true.
    pub fn request_go_to_region_view(&self, ask: bool) -> bool {
        if ask {
            let _pause = pending_auto_game_pause(self, false, true, true, true);
            let save_disabled = self.city_iface().is_some_and(|c| c.is_save_disabled());
            if save_disabled {
                if pending_do_scripted_modal_dialog(self, 0x4a89_b3f2, 0x2a96_ed21) != 0xea57_da59 {
                    return false;
                }
            } else {
                match pending_do_scripted_modal_dialog(self, 0x6a55_3aa4, 0xaa92_1f4f) {
                    0x8a92_1f5b => {
                        // B0408 (divergence): the original drops RequestSaveCity's result and
                        // closes the city anyway, so a failed "Save and Exit" threw the session
                        // away and the region reloaded the old (or never written) file: a flat
                        // or "New City" tile. The failure dialog was already shown; stay in the city.
                        if !self.pump_and_save_city() {
                            return false;
                        }
                    }
                    0x8a92_1f65 => {}
                    _ => return false,
                }
            }
        }
        pending_graphic_system_88();
        pending_graphic_system_88();
        pending_close_city(self);
        if self.city.borrow().is_some() {
            return true;
        }
        let win = self.win_app.borrow().clone().expect("RequestGoToRegionView: the app window is not set");
        win.destroy_current_screen();
        win.create_region_screen();
        true
    }

    /// Pumps both message servers (100, 500, 5000), then saves the city with the Alt key state.
    pub(crate) fn pump_and_save_city(&self) -> bool {
        self.run_message_server_pump(100, 500, 5000);
        self.run_message_server2_pump(100, 500, 5000);
        let alt = is_key_down_now_static(18);
        pending_request_save_city(self, false, alt)
    }

    /// Carries out the player's save-or-not choice before the open city is left, without asking
    /// anything: saves when [`core::leave_city_action`] says so. False when that save fails (its
    /// failure dialog was shown); the caller then stays in the city.
    pub(crate) fn save_before_leaving(&self, save: bool) -> bool {
        let save_disabled = self.city_iface().map(|c| c.is_save_disabled());
        core::leave_city_action(save_disabled, save) != core::QuitAction::SaveThenQuit || self.pump_and_save_city()
    }

    /// [`Self::request_go_to_region_view`] for a caller that has already asked the player whether
    /// to save.
    pub fn go_to_region_view_with_choice(&self, save: bool) -> bool {
        {
            let _pause = pending_auto_game_pause(self, false, true, true, true);
            if !self.save_before_leaving(save) {
                return false;
            }
        }
        self.request_go_to_region_view(false)
    }

    /// Returns false if a city is open. Runs with the cursor busy and the input queue flushed, so input arriving during setup is dropped. Replaces the current screen with the city screen and creates a new city, held in the city slot. If a regional city is set, it is told to set up the city. Sends and posts several city messages, calls the city's Init, then pumps both message servers (100, 500, 5000) and runs the resource manager's garbage collection.
    pub fn new_city(&self) -> bool {
        // This exists only in Avenue: a new city holds no mod records (`av_mods::site`).
        self.new_city_with(Vec::new(), None, None)
    }

    /// [`Self::new_city`] for a city that opens with the mod records `mod_records` (`av_mods::site`) and, when
    /// `save_path` is given, keeps that save path in place of the one the regional city sets up.
    ///
    /// This exists only in Avenue: `terrain`, the segment of an unfounded giant tile, is the segment the new city's
    /// terrain loads from ([`open_new_city`]).
    fn new_city_with(
        &self,
        mod_records: Vec<av_mods::SavedRecord>,
        save_path: Option<&EngineString>,
        terrain: Option<&Rc<dyn PersistDBSegment>>,
    ) -> bool {
        if self.city.borrow().is_some() {
            return false;
        }
        // AutoCursor(15) then AutoFlushInputMessageQueue(1000); both end
        // with the function, the flush (Flush in its dtor) first.
        let _cursor = auto_cursor(15);
        let _flush = auto_flush_input_message_queue(1000);
        let win = self.win_app.borrow().clone().expect("NewCity: the app window is not set");
        let spec = self.get_new_city_specification();
        let city_face = open_new_city(
            &spec,
            terrain,
            || {
                win.destroy_current_screen();
                win.create_city_screen();
            },
            || {
                let city = City::new();
                let city_face: Rc<dyn CityInterface> = city.clone();
                self.store_city(Some(city_face.clone()));
                if let Some(rc) = self.regional_city_iface() {
                    rc.setup_city(Some(&(city.clone() as Rc<dyn CityInterface>)));
                }
                if let Some(path) = save_path {
                    city_face.set_city_save_file_path(path);
                }
                self.post_city_message(Some(&city_face), MSG_CITY_PRE_INIT, 1, 0, false);
                // This exists only in Avenue: the mod records the new city opens with (`av_mods::site`).
                av_mods::site::city_opened(mod_records);
                crate::mod_world::objects::register_walk();
                crate::region_backdrop::city_opened();
                city.init();
                city_face
            },
        );
        self.post_city_message(Some(&city_face), MSG_CITY_INIT_A, 0, 0, true);
        self.post_city_message(Some(&city_face), MSG_CITY_POST_INIT, 1, 0, true);
        self.post_city_message(Some(&city_face), MSG_CITY_INIT_B, 0, 0, true);
        self.post_city_message(Some(&city_face), MSG_CITY_INIT_C, 0, 0, true);
        // This exists only in Avenue: the new city is ready for the mods.
        crate::mod_boot::city_ready();
        if let Some(sc4) = ctx().try_sc4() {
            sc4.run_message_server_pump(100, 500, 5000);
            sc4.run_message_server2_pump(100, 500, 5000);
        }
        if let Some(rm) = crate::res::resource_manager_service() {
            rm.force_garbage_collection();
        }
        true
    }

    /// With a segment held: unregisters it from the resource manager, shuts it down, closes it, releases it, and clears the slot. The resource manager is assumed present, with no null check.
    pub fn unregister_city_db_segment(&self) {
        let Some(seg) = self.city_db_segment.borrow().clone() else { return };
        pending_rm_unregister_db_segment(&seg);
        seg.shutdown();
        seg.close();
        *self.city_db_segment.borrow_mut() = None;
    }

    /// The active region of the nation held in the app, as the region interface. The nation is the only type stored in that slot during init.
    fn active_region_iface(&self) -> Option<Rc<dyn av_iface::RegionInterface>> {
        use av_iface::NationInterface;
        let nation = self.nation.borrow().clone()?;
        nation.get_active_region()
    }

    /// Partially closes the city. If that closed one and a regional city is set, the regional city's save path decides: when it is empty, the region removes the city. Otherwise the city's position and size are read, and every region city whose area touches it (edges and corners included, plus the city itself) is reloaded: the city itself through the regional slot, the others by their position. Returns whether a city was closed. Garbage collection runs at the end in both cases.
    pub fn close_city(&self) -> bool {
        let closed = self.partial_close_city();
        if closed && let Some(rc) = self.regional_city_iface() {
            let mut path = EngineString::from_str("");
            rc.get_city_save_file_path(&mut path);
            let Some(region) = self.active_region_iface() else {
                Self::rm_force_garbage_collection();
                return false;
            };
            if path.as_str().is_empty() {
                let mut slot = Some(rc);
                region.remove_city(&mut slot);
                self.set_regional_city_iface(slot);
            } else {
                let mut all: Vec<Rc<dyn RegionalCityInterface>> = Vec::new();
                region.get_all_cities(&mut all);
                let (mut x1, mut z1, mut w1, mut h1) = (0i32, 0i32, 0i32, 0i32);
                rc.get_position(&mut x1, &mut z1);
                rc.get_city_size(&mut w1, &mut h1);
                for c in &all {
                    let (mut x2, mut z2, mut w2, mut h2) = (0i32, 0i32, 0i32, 0i32);
                    c.get_position(&mut x2, &mut z2);
                    c.get_city_size(&mut w2, &mut h2);
                    if city_rect_touches(x1, w1, x2, w2) && city_rect_touches(z1, h1, z2, h2) {
                        let own = self.regional_city_iface();
                        let is_own = own.as_ref().is_some_and(|o| std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(c)));
                        if is_own {
                            let mut slot = own;
                            region.reload_city(&mut slot);
                            self.set_regional_city_iface(slot);
                        } else {
                            let mut other = region.get_city(x2, z2);
                            region.reload_city(&mut other);
                        }
                    }
                }
                crate::region::nation::release_city_list(&mut all);
            }
        }
        Self::rm_force_garbage_collection();
        closed
    }

    /// Runs with the game paused. With no city, returns false. If saving is disabled, shows a notification and returns false. Otherwise uses the city's save path; an empty path returns false. Saves to that path with the given alt flag, then shows a confirmation with the file name in brackets: a failure message on failure, or a success message on success when `notify` is set. Returns the save result.
    pub fn request_save_city(&self, notify: bool, alt: bool) -> bool {
        let _pause = pending_auto_game_pause(self, false, true, true, true);
        let Some(city) = self.city_iface() else { return false };
        if city.is_save_disabled() {
            pending_generic_notification_dialog(self, (0x6a23_1eaa, 0xaa66_6afd), (0x6a23_1eaa, 0xca66_6b15));
            return false;
        }
        let mut path = EngineString::from_str("");
        city.get_city_save_file_path(&mut path);
        if path.as_str().is_empty() {
            return false;
        }
        let saved = self.save_city_with_name(&path, alt);
        let city = self.city_iface().expect("RequestSaveCity: the city disappeared during the save");
        city.get_city_save_file_path(&mut path);
        let name = get_path_name_with_ext(path.as_str());
        let suffix = format!(" ({name})");
        if !saved {
            pending_generic_notification_dialog_suffix(
                self,
                (0x6a23_1eaa, 0x2a56_cda8),
                (0x6a23_1eaa, 0x4a56_ce71),
                &suffix,
            );
        } else if notify {
            pending_generic_notification_dialog_suffix(
                self,
                (0x6a23_1eaa, 0x2a56_cda8),
                (0x6a23_1eaa, 0x2a56_ce36),
                &suffix,
            );
        }
        saved
    }
}

/// One-axis neighbour test in unsigned 32-bit arithmetic: the other rectangle starts within `[p1 - w2, p1 + w1]`, so touching edges and corners count as neighbours.
pub fn city_rect_touches(p1: i32, w1: i32, p2: i32, w2: i32) -> bool {
    (w2.cast_unsigned()).wrapping_add(p2.cast_unsigned()).wrapping_sub(p1.cast_unsigned())
        <= (w2.cast_unsigned()).wrapping_add(w1.cast_unsigned())
}

/// File name for a dynamic library. The lowered name is searched for its first `.so`; when that sits exactly at the end, the name is used as given, otherwise `.so` is appended.
pub fn dynamic_library_file_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let len = lower.len();
    let at = lower.find(".so");
    if len >= 3 && at == Some(len - 3) { name.to_string() } else { format!("{name}.so") }
}

/// Checks the library's ini file. With no ini file, or no `[Admin] Enabled` key, the library is enabled. `false` (case-insensitive) or a single `0` disables it.
pub fn dynamic_library_enabled(path: &str) -> bool {
    let ini = format!("{}{}.ini", get_path_directory(path), get_path_name_no_ext(path));
    if !file_exists(&ini) {
        return true;
    }
    let Ok(file) = framework::ini::IniFile::from_file(&ini) else { return true };
    let Some(value) = file.read_entry("Admin", "Enabled") else { return true };
    if value.eq_ignore_ascii_case("false") {
        return false;
    }
    !(value.len() == 1 && value == "0")
}

use av_iface::{DBSegmentInterface, EngineString, VariantInterface};
use framework::file::DiskFile;

/// Key under which the app load/save version record is stored.
pub use ::av_lib::load_save_help_extra::APP_LOAD_SAVE_VERSION_KEY;
/// Version number written for the app load/save record.
pub const APP_LOAD_SAVE_VERSION: u32 = 66;
/// Versions accepted when loading a city: 62 through 66 inclusive.
pub const LOAD_CITY_MIN_VERSION: u32 = 62;
/// Message types that `LoadCity` and `SaveCity` send through the message service: a consecutive range from 650523456 to 650523462.
pub const MSG_LOAD_CITY_BEGIN: u32 = 0x26c6_3340;
pub const MSG_LOAD_CITY_READ: u32 = <msg::LoadCityRead as MessageId>::ID;
pub const MSG_LOAD_CITY_END: u32 = <msg::LoadCityEnd as MessageId>::ID;
pub const MSG_SAVE_CITY_BEGIN: u32 = <msg::TutorialRestart as MessageId>::ID;
pub const MSG_SAVE_CITY_WRITTEN: u32 = <msg::SaveCityWritten as MessageId>::ID;
pub const MSG_SAVE_CITY_END: u32 = <msg::SaveCityEnd as MessageId>::ID;
pub const MSG_SAVE_CITY_OPENED: u32 = 0x26c6_3346;
/// The `PostCityMessage` types of `PartialCloseCity` (651370178, 651370179).
pub const MSG_CITY_PRE_SHUTDOWN: u32 = <msg::CityPreShutdown as MessageId>::ID;
pub const MSG_CITY_POST_SHUTDOWN: u32 = <msg::CityPostShutdown as MessageId>::ID;
/// The app record: AutoLoadStream/AutoSaveStream(1239248716, 1239248718, 1).
pub const APP_RECORD_KEY: (u32, u32, u32) = (0x49dd_6f4c, 0x49dd_6f4e, 1);
/// The module-version record `SaveCity` writes (192759264, +1, +2, stream version 3).
pub const MODULE_VERSION_RECORD_KEY: (u32, u32, u32) = (0x0b7d_45e0, 0x0b7d_45e1, 0x0b7d_45e2);
/// Begin and end group tags used when registering the Resources.ini groups: `BEGIN_GROUP` and `END_GROUP`, stored with length bytes 22 and 18.
pub const DB_SEGMENT_BEGIN_TAG: &str = "BEGIN_GROUP";
pub const DB_SEGMENT_END_TAG: &str = "END_GROUP";

/// Writes the app load/save version (66, as 4 bytes) as a record under the version key.
pub fn write_app_load_save_version(seg: &dyn av_iface::PersistDBSegment) {
    let (type_id, group_id, instance_id) = APP_LOAD_SAVE_VERSION_KEY;
    let key = av_iface::PersistResourceKey { type_id, group_id, instance_id };
    let mut version = APP_LOAD_SAVE_VERSION;
    seg.write_record(&key, (&raw mut version).cast::<std::ffi::c_void>(), 4);
}

/// Copies `src`, with its separators made the platform's
/// ([`framework::file::adjust_path_separators_for_platform`]: backslashes become forward slashes,
/// except on Windows), into the start of `dst`. `dst` keeps its size and is not resized, so a
/// shorter `dst` panics. An empty `src` leaves `dst` as it is.
pub fn adjust_path_separators_for_platform(src: &EngineString, dst: &mut EngineString) {
    if src.as_str().is_empty() {
        return;
    }
    let s = framework::file::adjust_path_separators_for_platform(src.as_str());
    let mut d = dst.as_str().as_bytes().to_vec();
    assert!(d.len() >= s.len(), "SC4AdjustPathSeparatorsForPlatform: destination shorter than the source (overrun)");
    d[..s.len()].copy_from_slice(s.as_bytes());
    *dst = EngineString::from_str(&String::from_utf8_lossy(&d));
}

use framework::cast::*;
/// Sets up a packed-file segment. The class ID is chosen by `is_dir`. When `check_db` is set and the database check returns -1, init is skipped. The segment is shut down if setting the path, opening, or registering it fails.
pub use reg::setup_packed_file_segment;

/// Group filter: a key/value pair is registered unless group bit 0 is open without packed exemplars, bit 1 is open with them, bit 2 is open without packed textures, or bit 3 is open with them.
pub fn db_segment_group_skipped(flags: u32, packed_exemplars: bool, packed_textures: bool) -> bool {
    (flags & 1 != 0 && !packed_exemplars)
        || (flags & 2 != 0 && packed_exemplars)
        || (flags & 4 != 0 && !packed_textures)
        || (flags & 8 != 0 && packed_textures)
}

thread_local! {
    /// RegisterDBSegmentCallback's function statics: sGroupList (std::list<EngineString>)
    /// and groupflags.
    static DB_SEGMENT_GROUPS: RefCell<(Vec<String>, u32)> = const { RefCell::new((Vec::new(), 0)) };
    /// Whether packed exemplars and packed textures are in use. Both default to true and are set when the registry file is loaded.
    static USING_PACKED: Cell<(bool, bool)> = const { Cell::new((true, true)) };
}

/// Sets sbUsingPackedExemplars / sbUsingPackedTextures (what `LoadRegistry` does).
pub fn set_using_packed(exemplars: bool, textures: bool) {
    USING_PACKED.with(|c| c.set((exemplars, textures)));
}

/// sbUsingPackedExemplars / sbUsingPackedTextures as they are now.
pub fn using_packed() -> (bool, bool) {
    USING_PACKED.with(std::cell::Cell::get)
}

/// `RegisterDBSegmentCallback`'s groupflags (for tests and `LoadRegistry`).
pub fn db_segment_group_flags() -> u32 {
    DB_SEGMENT_GROUPS.with(|g| g.borrow().1)
}

impl Application {
    /// Callback for the Resources.ini entries. The key `BEGIN_GROUP` pushes the value onto the group stack and sets the bit of the first matching group tag. `END_GROUP` clears the bit of the first matching tag and pops the last group. Any other key, unless the group filter skips it, is passed to the registry's persist-DB-segment entry, which is called when it answers. Comparisons are byte-wise.
    pub fn register_db_segment_callback(key: &EngineString, value: &EngineString, _data: *mut std::ffi::c_void) {
        let key = key.as_str().as_bytes();
        let value_s = value.as_str();
        if key == DB_SEGMENT_BEGIN_TAG.as_bytes() {
            DB_SEGMENT_GROUPS.with(|g| {
                let mut g = g.borrow_mut();
                g.0.push(value_s.to_string());
                if let Some(i) = db_segment_group_tags().iter().position(|t| t.as_bytes() == value_s.as_bytes()) {
                    g.1 |= 1 << i;
                }
            });
            return;
        }
        if key == DB_SEGMENT_END_TAG.as_bytes() {
            DB_SEGMENT_GROUPS.with(|g| {
                let mut g = g.borrow_mut();
                // A stray END_GROUP with no open group is ignored.
                if g.0.pop().is_none() {
                    return;
                }
                if let Some(i) = db_segment_group_tags().iter().position(|t| t.as_bytes() == value_s.as_bytes()) {
                    g.1 &= ((-2i32).cast_unsigned()).rotate_left(i.trunc::<u32>());
                }
            });
            return;
        }
        let flags = db_segment_group_flags();
        let (exemplars, textures) = USING_PACKED.with(std::cell::Cell::get);
        if db_segment_group_skipped(flags, exemplars, textures) {
            return;
        }
        pending_registry_add(
            CATNAME_PERSIST_DB_SEGMENT,
            &EngineString::from_str(std::str::from_utf8(key).unwrap_or("")),
            value,
        );
    }

    /// Passes the key and value to the registry under the directory-files persist-segment name, calling the registry's entry when it answers. With no framework there is no registry, and it is used unchecked.
    pub fn register_db_segment_directory_files_callback(
        key: &EngineString,
        value: &EngineString,
        _data: *mut std::ffi::c_void,
    ) {
        pending_registry_add(CATNAME_PERSIST_DB_SEGMENT_DIRECTORY_FILES, key, value);
    }

    /// Builds the LoadCity/SaveCity message: type, the segment as Void1 when given, Void2, Void3, and Data4. The voids are addresses. The segment, and the `LoadCity` variant, are registered with the view's message registration so that the message handler gets the object back.
    fn load_save_message(
        msg_type: u32,
        seg: Option<&Rc<dyn av_iface::PersistDBSegment>>,
        void2: Option<u64>,
        void3: Option<u64>,
        d4: Option<bool>,
    ) -> MessageRef {
        let m = StandardMessage::with_type(0);
        m.set_type(msg_type);
        if let Some(seg) = seg {
            m.set_data(1, crate::view3_d_win::register_message_segment(seg));
        }
        if let Some(v) = void2 {
            m.set_data(2, v);
        }
        if let Some(v) = void3 {
            m.set_data(3, v);
        }
        if let Some(d) = d4 {
            m.set_data(4, u64::from(d));
        }
        m
    }

    fn ms2_send(m: &MessageRef) {
        let ms2 = av_iface::prelude::ctx().try_ms2_service().expect("SL::spMS2 is null (the original dereferences it)");
        ms2.message_send(m);
    }

    fn rm_force_garbage_collection() {
        if let Some(rm) = crate::res::resource_manager_service() {
            rm.force_garbage_collection();
        }
    }

    /// Loads a city from `path` with the given regional city. Closes any open city first and sets the regional slot. Creates and opens a new segment for the path; on failure returns false. A version outside 62 through 66 unregisters the segment and returns false. Otherwise the segment is registered with the resource manager and class objects are loaded for that version. The app record is then read with the version as user data. On success the city takes the regional city's serial number, the path, and the name-changed flag cleared; the city screen replaces the current one and the city-creation messages are sent and posted around the city's Init. A failure after the begin message releases the city and unregisters the segment. Always pumps both message servers and runs garbage collection.
    pub fn load_city(&self, path: &EngineString, regional: Option<Rc<dyn RegionalCityInterface>>) -> bool {
        if self.city.borrow().is_some() {
            pending_close_city(self);
        }
        self.set_regional_city_iface(regional);
        // The auto cursor (15) and the auto input-message flush (1000) are dropped after the
        // resource manager reference at the end, flush first.
        let _cursor = auto_cursor(15);
        let _flush = auto_flush_input_message_queue(1000);
        let db = new_db_segment();
        let seg = db.as_igz_persist_db_segment().expect("cSC4DBSegment::AsIGZPersistDBSegment");
        seg.init();
        seg.set_path(path);
        let mut ok = false;
        if seg.open(true, false) {
            let version = ::av_lib::load_save_help_extra::read_app_load_save_version(seg.as_ref());
            // This exists only in Avenue: the mod records of the save, read once while the segment is open and before
            // anything of the city loads. A save that names a save-breaking mod which is not running is refused.
            let supported = version.wrapping_sub(LOAD_CITY_MIN_VERSION) <= 4;
            let mod_records = if supported { crate::mod_save::read_city_records(seg.as_ref()) } else { Vec::new() };
            let refusal = crate::mod_save::missing_required_mods(&mod_records);
            if let Some(message) = &refusal {
                framework::av_error!("engine", "{}: {message}", path.as_str());
                crate::mod_save::set_load_refusal(Some(message.clone()));
                crate::mod_world::push_hud_toast(crate::mod_world::HudToast {
                    owner: "Avenue".to_owned(),
                    text: message.clone(),
                    seconds: 12.0,
                });
            } else {
                crate::mod_save::set_load_refusal(None);
            }
            if !supported || refusal.is_some() {
                self.unregister_city_db_segment();
            } else {
                let path_copy = Rc::new(EngineString::from_str(path.as_str()));
                let path_addr = Rc::as_ptr(&path_copy) as u64;
                let begin = Self::load_save_message(MSG_LOAD_CITY_BEGIN, Some(&seg), Some(path_addr), None, None);
                Self::ms2_send(&begin);
                *self.city_db_segment.borrow_mut() = Some(seg.clone());
                pending_rm_register_db_segment_back(&seg);
                if db.load_class_objects(version) {
                    let (t, g, i) = APP_RECORD_KEY;
                    let stream = ::av_lib::load_save::AutoLoadStream::new(Some(&seg), t, g, i);
                    let variant = pending_new_rz_variant(version);
                    if stream.is_open() && stream.version == 1 {
                        let is = stream.stream.clone().expect("open stream");
                        is.set_user_data(Some(&variant));
                        let gz_is = is.clone().as_istream().expect("the segment stream is an input stream");
                        if self.read(gz_is.as_ref(), Some(&seg))
                            && let Some(city) = self.city_iface()
                        {
                            // This exists only in Avenue: the records read before the city loaded.
                            av_mods::site::city_opened(mod_records);
                            // This exists only in Avenue: the saved object identities go to the mods.
                            crate::mod_world::objects::city_read();
                            // This exists only in Avenue: the region scene of the city opens on the next frame.
                            crate::region_backdrop::city_opened();
                            if let Some(rc) = self.regional_city_iface() {
                                city.set_city_serial_number(rc.get_city_serial_number().cast_unsigned());
                            }
                            city.set_city_save_file_path(path);
                            city.set_city_name_changed(false);
                            let win = self.win_app.borrow().clone().expect("LoadCity: the app window is not set");
                            win.destroy_current_screen();
                            win.create_city_screen();
                            let variant_addr = crate::view3_d_win::register_message_variant(&variant);
                            let read = Self::load_save_message(
                                MSG_LOAD_CITY_READ,
                                Some(&seg),
                                Some(path_addr),
                                Some(variant_addr),
                                None,
                            );
                            Self::ms2_send(&read);
                            let end =
                                Self::load_save_message(MSG_LOAD_CITY_END, Some(&seg), Some(path_addr), None, None);
                            Self::ms2_send(&end);
                            let city_any = self.city.borrow().clone();
                            self.post_city_message(city_any.as_ref(), MSG_CITY_PRE_INIT, 0, 0, false);
                            city.init();
                            self.post_city_message(city_any.as_ref(), MSG_CITY_INIT_A, 0, 0, true);
                            self.post_city_message(city_any.as_ref(), MSG_CITY_POST_INIT, 0, 0, true);
                            self.post_city_message(city_any.as_ref(), MSG_CITY_INIT_B, 0, 0, true);
                            self.post_city_message(city_any.as_ref(), MSG_CITY_INIT_C, 0, 0, true);
                            // This exists only in Avenue: the saved object identities matched to the loaded lots
                            // (a lot finds its building through the occupant manager, which the init set).
                            crate::mod_world::objects::city_initialised(&city);
                            // This exists only in Avenue: the loaded city is ready for the mods.
                            crate::mod_boot::city_ready();
                            ok = true;
                        }
                    }
                    drop(variant);
                    drop(stream);
                }
                drop(path_copy);
                if !ok && self.city.borrow().is_some() {
                    self.release_city();
                }
                drop(begin);
                if !ok {
                    self.unregister_city_db_segment();
                }
            }
        }
        drop(seg);
        if let Some(sc4) = ctx().try_sc4() {
            sc4.run_message_server_pump(100, 500, 5000);
            sc4.run_message_server2_pump(100, 500, 5000);
        }
        Self::rm_force_garbage_collection();
        ok
    }

    /// Stores `city` as the app's city and takes the app's counted reference on it, so the
    /// simulators' releases during shutdown never drop the count to its last release (which would
    /// re-enter the city's shutdown). A city stored earlier is released.
    fn store_city(&self, city: Option<Rc<dyn CityInterface>>) {
        if let Some(c) = city.as_ref() {
            framework::refcount::add_ref(&**c);
        }
        let old = std::mem::replace(&mut *self.city.borrow_mut(), city);
        next_city_generation();
        if let Some(old) = old {
            framework::refcount::release(&*old);
        }
    }

    /// Releases the app's city and runs the city-destroyed hook, which empties the global city
    /// slot when it still holds this city.
    ///
    /// The original runs that hook from the city's destructor when the app's release frees it.
    /// Here the slot holds an `Rc` of its own, so the city cannot be freed while the slot holds
    /// it and the destructor never gets to run the hook: the app runs it as it lets the city go.
    /// A slot that already holds a newer city is left alone.
    fn release_city(&self) {
        let city = self.city.borrow_mut().take();
        next_city_generation();
        if let Some(c) = city.as_ref() {
            // The app's counted reference: with the city already shut down, this last release
            // has nothing left to run.
            framework::refcount::release(&**c);
        }
        ::av_lib::sl_accessor::on_city_destroy(city.as_ref());
    }

    /// Partially closes the city. With a city: pauses the game, pumps both message servers (100, 500, 5000), sends a message, shuts the city down, posts a message, releases the city (which empties the global city slot), unregisters the city segment, and returns true. Garbage collection runs whenever a resource manager is present.
    pub fn partial_close_city(&self) -> bool {
        let mut ok = false;
        if let Some(city) = self.city_iface() {
            pending_game_pause(self, true, false, true, true, true);
            self.run_message_server_pump(100, 500, 5000);
            self.run_message_server2_pump(100, 500, 5000);
            let city_any = self.city.borrow().clone();
            // This exists only in Avenue: the objects the shutdown takes down are not removed from the game, so
            // no object mod hears them removed (`av_mods::site_objects`).
            av_mods::site_objects::while_city_closes(|| {
                self.post_city_message(city_any.as_ref(), MSG_CITY_PRE_SHUTDOWN, 0, 0, false);
                city.shutdown();
                self.post_city_message(city_any.as_ref(), MSG_CITY_POST_SHUTDOWN, 0, 0, true);
            });
            self.release_city();
            // This exists only in Avenue: no mod keeps anything of the closed city
            // (`av_mods::site`).
            av_mods::site::city_closed();
            // This exists only in Avenue: the region scene's tiles leave the retained-scene pool.
            crate::region_backdrop::city_closed();
            self.unregister_city_db_segment();
            ok = true;
        }
        Self::rm_force_garbage_collection();
        ok
    }

    /// Saves the city: with no city returns false; an empty save path returns false; otherwise saves to that path with the flag.
    pub fn save_city(&self, notify: bool) -> bool {
        let Some(city) = self.city_iface() else { return false };
        let mut path = EngineString::new();
        city.get_city_save_file_path(&mut path);
        if path.strlen() == 0 {
            return false;
        }
        self.save_city_with_name(&path, notify)
    }

    /// Registers a city DB segment at `path`. Creates a new segment, initialises it, sets the path, and opens it. On success it replaces the held segment without releasing the previous one, then registers it with the resource manager. Otherwise it shuts the new segment down.
    pub fn register_city_db_segment(&self, path: &EngineString) {
        let db = new_db_segment();
        let seg = db.as_igz_persist_db_segment().expect("cSC4DBSegment::AsIGZPersistDBSegment");
        seg.init();
        seg.set_path(path);
        if seg.open(true, false) {
            *self.city_db_segment.borrow_mut() = Some(seg.clone());
            pending_rm_register_db_segment_back(&seg);
        } else {
            seg.shutdown();
        }
    }

    /// Saves the city under the given name while the game is paused. Input flushing and app-switching guards are not ported.
    /// The save path comes from the city name and serial. If the path passed in differs from it, that path is removed at the end.
    /// The city takes the save path. The data is written to a temp file through a new DB segment opened for writing: segment and temp-path messages,
    /// the version record, the four module versions (stream version 3), the app record (version 1), then the segment-end messages and class-object saves.
    /// The segment is then closed and shut down, and the segment is unregistered.
    /// On success the city is marked as unchanged. An existing save is moved to a backup named with a trailing underscore (any older backup is removed first),
    /// and the temp file is renamed over it. If the rename fails, the temp file is removed, the backup is renamed back, and false is returned. Otherwise the backup is removed.
    /// Unlike the original game, the temp file sits beside the save, Close's result is checked, and the commit is a single fsynced rename (`atomic_save`).
    /// See the comments in the body.
    /// The temp file is removed if it is still named. The city's path becomes the save path (or the old path on failure), and the city is registered again.
    /// Every adjacent city with a save path is also written as a regional city.
    pub fn save_city_with_name(&self, path: &EngineString, notify: bool) -> bool {
        // AutoCursor(15), AutoFlushInputMessageQueue(1000), AutoGamePause(0, 1,
        // 1, 1), AutoDisableAppSwitching (l64/l472/l136/l56), dropped in reverse.
        let _cursor = auto_cursor(15);
        let _flush = auto_flush_input_message_queue(1000);
        let _pause = pending_auto_game_pause(self, false, true, true, true);
        let _no_switch = ::av_lib::utility::AutoDisableAppSwitching::new();
        let Some(city) = self.city_iface() else { return false };
        let mut save_path = EngineString::new();
        let mut old_path = EngineString::new();
        let mut city_name = EngineString::new();
        let mut temp = EngineString::new();
        city.get_city_name(&mut city_name);
        let serial = city.get_city_serial_number();
        ::av_lib::load_save_help_extra::create_save_path_for_city(&city_name, serial.cast_unsigned(), &mut save_path);
        let path_changed = !same_file(path.as_str(), save_path.as_str());
        city.get_city_save_file_path(&mut old_path);
        city.set_city_save_file_path(&save_path);
        let mut ok = false;
        // B0408 (divergence): the temp goes beside the save so the commit is one same-volume
        // rename (`atomic_save`); the original's system-temp file only when that fails.
        let temp_made = match atomic_save::temp_path_beside(save_path.as_str()) {
            Some(t) => {
                temp = EngineString::from_str(&t);
                true
            }
            None => pending_make_temp_path_name(&mut temp),
        };
        if temp_made {
            let temp_copy = Rc::new(EngineString::from_str(temp.as_str()));
            let save_copy = Rc::new(EngineString::from_str(save_path.as_str()));
            let (va2, va3) = (
                crate::view3_d_win::register_message_string(&temp_copy),
                crate::view3_d_win::register_message_string(&save_copy),
            );
            let db = new_db_segment();
            let seg = db.as_igz_persist_db_segment().expect("cSC4DBSegment::AsIGZPersistDBSegment");
            if seg.init() {
                seg.set_path(&temp);
                if seg.open(false, true) {
                    let begin =
                        Self::load_save_message(MSG_SAVE_CITY_BEGIN, Some(&seg), Some(va2), Some(va3), Some(notify));
                    Self::ms2_send(&begin);
                    let opened =
                        Self::load_save_message(MSG_SAVE_CITY_OPENED, Some(&seg), Some(va2), Some(va3), Some(notify));
                    Self::ms2_send(&opened);
                    write_app_load_save_version(seg.as_ref());
                    {
                        let (t, g, i) = MODULE_VERSION_RECORD_KEY;
                        let s = ::av_lib::load_save::AutoSaveStream::new(Some(&seg), t, g, i, 3);
                        let versions = [0, 1, 2, 3].map(pending_module_version);
                        if let Some(os) = s.output_stream.clone() {
                            for v in versions {
                                os.set_uint32(v);
                            }
                        }
                    }
                    let written = {
                        let (t, g, i) = APP_RECORD_KEY;
                        let s = ::av_lib::load_save::AutoSaveStream::new(Some(&seg), t, g, i, 1);
                        let gz_os = s.output_stream.clone().and_then(|os| os.as_ostream());
                        if let Some(gz_os) = gz_os
                            && self.write(gz_os.as_ref(), Some(&seg))
                        {
                            let w = Self::load_save_message(
                                MSG_SAVE_CITY_WRITTEN,
                                Some(&seg),
                                Some(va2),
                                Some(va3),
                                Some(notify),
                            );
                            Self::ms2_send(&w);
                            let e =
                                Self::load_save_message(MSG_SAVE_CITY_END, None, Some(va2), Some(va3), Some(notify));
                            Self::ms2_send(&e);
                            true
                        } else {
                            false
                        }
                    };
                    if written {
                        // This exists only in Avenue: the mod records, written only when there are any (a
                        // vanilla save stays untouched).
                        crate::mod_save::write_city_records(seg.as_ref());
                    }
                    ok = written && db.save_class_objects();
                    // B0408 (divergence): the original drops Close's result, i.e. the final
                    // Flush that writes the index and header; a failed one left a temp with no
                    // index that then replaced the city (a flat tile at region load).
                    let closed = seg.close() != 0;
                    ok = ok && closed;
                }
                seg.shutdown();
            }
        }
        self.unregister_city_db_segment();
        if ok {
            city.set_city_name_changed(false);
        }
        // B0408 (divergence): the original's "<path>_" backup and two renames (save -> backup,
        // temp -> save) leave no `.sc4` between them; here one fsynced rename replaces the save
        // or, on any failure, leaves the previous save as it was (see `atomic_save`).
        ok = atomic_save::finish_save(ok, temp.as_str(), save_path.as_str());
        // This exists only in Avenue: the mods hear how the save went.
        crate::mod_boot::city_saved(ok);
        if ok && path_changed && DiskFile::exists(path.as_str()) {
            file_remove(path.as_str());
        }
        if temp.strlen() != 0 && DiskFile::exists(temp.as_str()) {
            file_remove(temp.as_str());
        }
        city.set_city_save_file_path(if ok { &save_path } else { &old_path });
        if !ok {
            // Unlike the original game, the regional city already switched to the new save path when the save began. If a renamed city fails to save,
            // that file does not exist, so reloading the city on close reads nothing and the tile comes back empty.
            // The regional city is therefore pointed back at the old path too.
            if let Some(rc) = self.regional_city_iface() {
                let mut rc_path = EngineString::new();
                rc.get_city_save_file_path(&mut rc_path);
                if rc_path.as_str() == save_path.as_str() && old_path.strlen() != 0 {
                    rc.set_city_save_file_path(&old_path);
                }
            }
        }
        let mut current = EngineString::new();
        city.get_city_save_file_path(&mut current);
        self.register_city_db_segment(&current);
        if !ok {
            return false;
        }
        let sim = ctx().neighbors_sim();
        let mut cities = Vec::new();
        sim.get_adjacent_cities(&mut cities, true);
        for rc in &cities {
            let mut p = EngineString::new();
            rc.get_city_save_file_path(&mut p);
            if p.strlen() != 0 {
                ::av_lib::load_save_help_extra::write_regional_city(&p, rc);
            }
        }
        true
    }

    /// Saves the city for obliteration while the game is paused. Creates a new DB segment and, if init succeeds, sets its path and opens it for writing. If the open succeeds, the city saves its obliteration data into the segment (the city's result is not checked) and the segment is closed. The segment is then shut down. Always returns true.
    pub fn save_city_for_obliteration(&self, path: &EngineString) -> bool {
        // AutoFlushInputMessageQueue(1000) (l72), then AutoGamePause (l40).
        let _flush = auto_flush_input_message_queue(1000);
        let _pause = pending_auto_game_pause(self, false, true, true, true);
        let db = new_db_segment();
        let seg = db.as_igz_persist_db_segment().expect("cSC4DBSegment::AsIGZPersistDBSegment");
        if seg.init() {
            seg.set_path(path);
            if seg.open(false, true) {
                let city = self.city_iface().expect("SaveCityForObliteration: no city is set");
                city.save_obliterated(Some(&seg));
                seg.close();
            }
            seg.shutdown();
        }
        true
    }
}

/// Deletes the file at the given path.
fn file_remove(path: &str) -> bool {
    DiskFile::delete(path).is_ok()
}

/// Category names for the persist DB segment ("`CN_PDBS`") and the segment directory files ("`CN_DBSDF`").
pub const CATNAME_PERSIST_DB_SEGMENT: &str = "CN_PDBS";
pub const CATNAME_PERSIST_DB_SEGMENT_DIRECTORY_FILES: &str = "CN_DBSDF";

// ---- R-O1-02b seams: callees in other modules without a port ----

/// Creates a new DB segment. The base is built from the `crate::db_segment` base class, then the segment is initialised with a new COM serializer and the MS2 service.
/// This exists only in Avenue: opens a new city in its two steps, in order. `open_screen` opens the city screen,
/// whose 3D view picks its load screen from the new-city specification (the white obliteration screen while the
/// specification holds an obliterated city's segment); `init_city` then sets the city up and runs its Init, and its
/// result is returned.
///
/// `terrain`, the segment of an unfounded giant tile, is the segment the new city's terrain loads its records from,
/// handed over the way the original hands over an obliterated city's. It is in the specification only while
/// `init_city` runs: the load screen is the ordinary one (the city's picture and the tips), as for any city that
/// loads. Without `terrain` the specification is left as it is.
fn open_new_city<T>(
    spec: &av_iface::NewCitySpec,
    terrain: Option<&Rc<dyn PersistDBSegment>>,
    open_screen: impl FnOnce(),
    init_city: impl FnOnce() -> T,
) -> T {
    open_screen();
    if let Some(terrain) = terrain {
        *spec.obliterated_segment.borrow_mut() = Some(terrain.clone());
    }
    let made = init_city();
    if terrain.is_some() {
        spec.obliterated_segment.borrow_mut().take();
    }
    made
}

fn new_db_segment() -> Rc<dyn DBSegmentInterface> {
    let base = crate::db_segment::DBSegmentPackedFile::new() as Rc<dyn av_iface::PersistDBSegment>;
    ::av_lib::db_segment_packed_file::DBSegment::new_with_base(base)
}
/// The resource manager's view of a city segment: the `DBSegmentPackedFile` under the DB segment
/// (`crate::db_segment`),
/// whose file side is the `res::PackedFileSegment` the app's resource manager holds. Unlike the
/// original game, the crate layering differs:
/// the original registers the DB segment's persist face itself; `FindDBSegment` reaches the same
/// records.
fn rm_segment_of(seg: &Rc<dyn av_iface::PersistDBSegment>) -> crate::iface::SegmentRef {
    // DBSegment's the interface lookup forwards what it does not answer to its base, so the
    // packed file's concrete face comes through the segment itself.
    let gz = framework::object::role::<crate::db_segment::DBSegmentPackedFile, _>(seg)
        .expect("cSC4DBSegment base is the packed file");
    gz.inner.clone()
}
/// The app's resource manager (`res`), registered as the RM system service by the boot.
fn sl_rm() -> Option<Rc<dyn crate::iface::PersistResourceManagerInterface>> {
    crate::res::resource_manager_service()
}
/// Registers the segment with the RM service's back-registration. When the av_iface persist resource manager is installed, the call goes there. Otherwise the boot registers the app's `res` manager as the RM service, and the segment goes to it. This code checks whether the persist manager is installed before calling it.
fn pending_rm_register_db_segment_back(seg: &Rc<dyn av_iface::PersistDBSegment>) {
    if let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() {
        rm.register_db_segment_back(seg);
        return;
    }
    sl_rm().expect("SL::spRM is null (the original does not check)").register_db_segment_back(rm_segment_of(seg));
}
/// Unregisters the segment from the RM service, using the same two managers as [`pending_rm_register_db_segment_back`].
fn pending_rm_unregister_db_segment(seg: &Rc<dyn av_iface::PersistDBSegment>) {
    if let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() {
        rm.unregister_db_segment(seg);
        return;
    }
    sl_rm().expect("SL::spRM is null (the original does not check)").unregister_db_segment(&rm_segment_of(seg));
}
/// Wraps a u32 in a reference-counted variant.
fn pending_new_rz_variant(v: u32) -> Rc<dyn VariantInterface> {
    (::av_lib::property::VariantCom::from_uint32(v).into_rc()) as _
}
/// Pauses or resumes the game and its subsystems according to the flags. See [`game_pause`].
fn pending_game_pause(app: &Application, pause: bool, graphics: bool, animation: bool, simulation: bool, clock: bool) {
    game_pause(app, pause, graphics, animation, simulation, clock);
}
/// Builds a temp path name with no extension, using [`framework::file::make_temp_path_name`].
fn pending_make_temp_path_name(out: &mut EngineString) -> bool {
    framework::file::make_temp_path_name(out, None)
}
/// Always returns `u32::MAX` regardless of the index. The only caller is the city save path.
fn pending_module_version(_i: u32) -> u32 {
    0xffff_ffff
}
/// Adds a registry entry. The name is built from the category, key and value, and registered if one is produced. If the framework or registry is missing, this panics.
fn pending_registry_add(category: &str, key: &EngineString, value: &EngineString) {
    let reg = av_iface::prelude::ctx()
        .try_registry_service()
        .expect("cRZSysServPtr<cIGZRegistry>: null registry (the original dereferences it)");
    let mut l88 = EngineString::new();
    let ok = reg.borrow().make_registry_name(Some(category), key.as_str(), value.as_str(), &mut l88);
    if ok {
        reg.borrow_mut().register(l88.as_str());
    }
}
/// Group tags passed when registering the DB segment callback.
fn db_segment_group_tags() -> [&'static str; 4] {
    ["PACKED_EXEMPLARS", "NON_PACKED_EXEMPLARS", "PACKED_TEXTURES", "NON_PACKED_TEXTURES"]
}

#[cfg(test)]
mod r_o1_02b_tests;

// ---- calls into other cards (R-O1-02b/02c) and unported UI ----

/// Loads the city at the given path.
fn pending_load_city(app: &Application, path: &str) -> bool {
    app.load_city(&EngineString::from_str(path), None)
}
/// Closes the current city. See [`Application::close_city`].
fn pending_close_city(app: &Application) -> bool {
    app.close_city()
}
/// Requests a city save. See [`Application::request_save_city`].
fn pending_request_save_city(app: &Application, notify: bool, alt: bool) -> bool {
    app.request_save_city(notify, alt)
}
/// Pause guard that pauses the game using the services described in [`game_pause`].
fn pending_auto_game_pause(app: &Application, a: bool, b: bool, c: bool, d: bool) -> AppAutoGamePause<'_> {
    AppAutoGamePause::new(app, a, b, c, d)
}
/// The UI dialogs (`av_advisors::n_sc4_ui`) with the services the original asks for inside them:
/// `WM()`, the UIScriptService (`CreateWindowFromScript`), the simulator and this app
/// (`GetPopupModalDialogsEnabled` and the AutoGamePause(0, 0, 1, 1) of the dialog).
fn with_dialog_services<R>(app: &Application, f: impl FnOnce(&::av_advisors::n_ui::DialogServices) -> R) -> R {
    with_dialog_services_of(&AppClock(app), f)
}
fn with_dialog_services_of<R>(
    app_face: &dyn ::av_lib::utility::AppUtil,
    f: impl FnOnce(&::av_advisors::n_ui::DialogServices) -> R,
) -> R {
    let wm = av_win::services::wm().expect("RZ::WM()");
    let ui = crate::app::services::AppUIScriptService;
    let sim = av_iface::prelude::ctx().try_simulator_service().map(SimPause);
    let util = ::av_lib::utility::UtilityServices {
        ui_script: Some(&ui as &dyn ::av_lib::utility::UIScriptService),
        sim: sim.as_ref().map(|s| s as &dyn ::av_lib::utility::SimulatorPause),
        app: Some(app_face),
        ..Default::default()
    };
    f(&::av_advisors::n_ui::DialogServices { util, wm: &wm })
}
/// Shows a generic notification dialog with the title and text given as group and id pairs. Always returns false.
fn pending_generic_notification_dialog(app: &Application, title: (u32, u32), text: (u32, u32)) -> bool {
    pending_generic_notification_dialog_suffix(app, title, text, "")
}
/// Shows a generic notification dialog whose text has " (<file name>)" appended, as the save request does.
fn pending_generic_notification_dialog_suffix(
    app: &Application,
    title: (u32, u32),
    text: (u32, u32),
    suffix: &str,
) -> bool {
    let t = ::av_lib::sl_string::SLString::from_ids(title.0, title.1, true);
    let mut x = ::av_lib::sl_string::SLString::from_ids(text.0, text.1, true);
    x.string.append(suffix);
    with_dialog_services(app, |svc| ::av_advisors::n_ui::generic_notification_dialog(svc, &t.string, &x.string))
}
/// Shows a generic confirmation dialog with the given title and text. The two trailing arguments are set to 0.
fn pending_generic_confirmation_dialog(app: &Application, title: (u32, u32), text: (u32, u32)) -> bool {
    let t = ::av_lib::sl_string::SLString::from_ids(title.0, title.1, true);
    let x = ::av_lib::sl_string::SLString::from_ids(text.0, text.1, true);
    with_dialog_services(app, |svc| {
        ::av_advisors::n_ui::generic_confirmation_dialog(svc, &t.string, &x.string, None, None)
    })
}
/// Runs a scripted modal dialog identified by group and id, and returns its result.
fn pending_do_scripted_modal_dialog(app: &Application, group: u32, id: u32) -> u32 {
    with_dialog_services(app, |svc| ::av_advisors::n_ui::do_scripted_modal_dialog(svc, group, id))
}

/// The ApplicationInterface service as `GetPopupModalDialogsEnabled` and AutoGamePause use it, over
/// `SL::spSC4` (same calls as [`AppClock`]).
struct SlAppClock(Rc<dyn av_iface::ApplicationInterface>);
impl ::av_lib::utility::AppUtil for SlAppClock {
    fn get_popup_dialogs_enabled(&self) -> bool {
        self.0.get_popup_dialogs_enabled()
    }
    fn hidden_pause_clock(&self, pause: bool) {
        if let Some(clock) = self.0.get_city().and_then(|c| c.get24_hour_clock()) {
            clock.hidden_pause(pause);
        }
    }
}
/// Runs a scripted modal dialog for callers that do not have the app at hand. The app comes from the global app service.
pub(crate) fn do_scripted_modal_dialog(instance: u32, id: u32) -> u32 {
    let app = SlAppClock(ctx().sc4());
    with_dialog_services_of(&app, |svc| ::av_advisors::n_ui::do_scripted_modal_dialog(svc, instance, id))
}

/// Returns the graphic system service, cached on first use. It reads the object from the SL graphic-system service because the face registered in the `rz` module lacks the draw and pause/unpause methods. Returns None when absent.
fn graphic_system() -> Option<Rc<dyn av_iface::sl::GraphicSystemInterface>> {
    ctx().try_gs()
}

/// Calls the graphic system's draw method. `RequestGoToRegionView` calls it twice. There is no guard for a missing graphic system.
fn pending_graphic_system_88() {
    graphic_system().expect("RZ::GS() is null (the original dereferences it)").draw();
}

/// The graphic system (`GraphicSystemInterface`) pause hooks for `GamePause`.
struct GsPause(Rc<dyn av_iface::sl::GraphicSystemInterface>);
impl ::av_lib::utility::GraphicSystemPause for GsPause {
    fn pause_draw(&self) {
        self.0.pause_draw();
    }
    fn unpause_draw(&self) {
        self.0.unpause_draw();
    }
}
/// The animation tick manager (`AnimationTickManagerInterface`) pause hook for `GamePause`.
struct AtmPause(Rc<dyn av_iface::AnimationTickManagerInterface>);
impl ::av_lib::utility::AnimationTickPause for AtmPause {
    fn pause_animation_system(&self, pause: bool) {
        self.0.pause_animation_system(pause);
    }
}
/// The simulator (`SimulatorInterface`) pause hooks for `GamePause`.
struct SimPause(Rc<dyn av_iface::SimulatorInterface>);
impl ::av_lib::utility::SimulatorPause for SimPause {
    fn hidden_pause(&self) {
        self.0.hidden_pause();
    }
    fn hidden_resume(&self) {
        self.0.hidden_resume();
    }
}
/// The app service (SID 102, IID 0x26ce01c0) `GamePause` asks for: this app (the only app
/// service).
/// The calls go from the city to the 24-hour clock to the hidden pause, stopping at the first null.
struct AppClock<'a>(&'a Application);
impl ::av_lib::utility::AppUtil for AppClock<'_> {
    fn get_popup_dialogs_enabled(&self) -> bool {
        self.0.get_popup_dialogs_enabled()
    }
    fn hidden_pause_clock(&self, pause: bool) {
        if let Some(city) = self.0.city_iface()
            && let Some(clock) = city.get24_hour_clock()
        {
            clock.hidden_pause(pause);
        }
    }
}

/// Pauses or resumes the game. A service is only looked up when its flag is set: the graphic system, the animation tick manager, the simulator, and the app.
fn game_pause(app: &Application, pause: bool, graphics: bool, animation: bool, simulation: bool, clock: bool) {
    let gs = if graphics { graphic_system().map(GsPause) } else { None };
    let atm = if animation { av_iface::prelude::ctx().try_animation_tick_manager().map(AtmPause) } else { None };
    let sim = if simulation { av_iface::prelude::ctx().try_simulator_service().map(SimPause) } else { None };
    let app_face = AppClock(app);
    let svc = ::av_lib::utility::UtilityServices {
        gs: gs.as_ref().map(|g| g as &dyn ::av_lib::utility::GraphicSystemPause),
        atm: atm.as_ref().map(|a| a as &dyn ::av_lib::utility::AnimationTickPause),
        sim: sim.as_ref().map(|s| s as &dyn ::av_lib::utility::SimulatorPause),
        app: if clock { Some(&app_face as &dyn ::av_lib::utility::AppUtil) } else { None },
        ..Default::default()
    };
    ::av_lib::utility::pause_game(pause, graphics, animation, simulation, clock, &svc);
}

/// Pause guard: pauses the game on creation and resumes it on drop. The app's services are looked up again at each call.
struct AppAutoGamePause<'a> {
    app: &'a Application,
    flags: [bool; 4],
}
impl<'a> AppAutoGamePause<'a> {
    fn new(app: &'a Application, graphics: bool, animation: bool, simulation: bool, clock: bool) -> Self {
        game_pause(app, true, graphics, animation, simulation, clock);
        Self { app, flags: [graphics, animation, simulation, clock] }
    }
}
impl Drop for AppAutoGamePause<'_> {
    fn drop(&mut self) {
        let f = self.flags;
        game_pause(self.app, false, f[0], f[1], f[2], f[3]);
    }
}

/// The timer (units 4, ms) of the auto input-message flush, as in `model_maker.rs`.
struct FlushTimer(crate::twenty_four_hour_clock::Timer);
impl ::av_lib::utility::TimerOps for FlushTimer {
    fn start(&mut self) {
        self.0.start();
    }
    fn get_elapsed_time(&self) -> u32 {
        self.0.get_elapsed_time()
    }
    /// Restarts the timer and returns the tick it stored.
    fn restart(&mut self) -> u32 {
        self.0.restart();
        self.0.start.trunc::<u32>()
    }
}
/// Placeholder for the live window manager used by the input flush.
struct LiveWinMgr;
impl ::av_lib::utility::WinMgrUtil for LiveWinMgr {
    fn flush_input_message_queue(&self) {
        if let Some(wm) = av_win::services::wm() {
            wm.flush_input_message_queue();
        }
    }
    fn is_modal(&self) -> bool {
        av_win::services::wm().is_some_and(|wm| wm.is_modal())
    }
}
static LIVE_WIN_MGR: LiveWinMgr = LiveWinMgr;

/// Creates an input-queue flush guard with the given interval. The queue is flushed when the guard is dropped.
fn auto_flush_input_message_queue(interval: u32) -> ::av_lib::utility::AutoFlushInputMessageQueue<'static> {
    ::av_lib::utility::AutoFlushInputMessageQueue::new(
        interval,
        Box::new(FlushTimer(crate::twenty_four_hour_clock::Timer::new(4))),
        Some(&LIVE_WIN_MGR),
    )
}

/// Cursor guard: pushes the given cursor id onto the window manager's cursor stack if the window manager and its cursor manager exist. On drop it pops the cursor again, if it was pushed and the manager is still present.
struct AutoCursor(bool);

impl Drop for AutoCursor {
    fn drop(&mut self) {
        if !self.0 {
            return;
        }
        if let Some(cm) = av_win::services::wm().and_then(|wm| wm.get_cursor_manager()) {
            cm.pop_auto_cursor();
        }
    }
}

fn auto_cursor(id: u32) -> AutoCursor {
    let Some(wm) = av_win::services::wm() else { return AutoCursor(false) };
    let Some(cm) = wm.get_cursor_manager() else { return AutoCursor(false) };
    AutoCursor(cm.push_auto_cursor(id))
}

/// Returns the file name with its extension from the path.
fn get_path_name_with_ext(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

/// Releases the app's manually held resources in a fixed order: unlocks the state mutex, releases Lua, destroys the mutex, releases several services, the config rule manager, the render properties, the two file change notifications, and the shutdown-callback list. Rust's field drop handles the rest.
impl Drop for Application {
    fn drop(&mut self) {
        drop(self.lua_interpreter.get_mut().take());
        drop(self.single_instance_lock.get_mut().take());
        let supports = self.command_supports.get_mut();
        for i in (0..4).rev() {
            drop(supports[i].take());
        }
        drop(self.config_rule_manager.get_mut().take());
        drop(self.render_properties.get_mut().take());
        let watches = self.plugin_watches.get_mut();
        drop(watches[1].take());
        drop(watches[0].take());
        self.shutdown_callbacks.get_mut().clear();
    }
}

#[cfg(test)]
mod r_o1_02a_tests;

/// True when both paths name the same file: either they canonicalize to the same location, or (when
/// one cannot be resolved, e.g. it does not exist yet) they are equal after normalizing `\` to `/`
/// and ignoring ASCII case, as on NTFS and default APFS volumes.
fn same_file(a: &str, b: &str) -> bool {
    if let (Ok(ca), Ok(cb)) = (std::fs::canonicalize(a), std::fs::canonicalize(b))
        && ca == cb
    {
        return true;
    }
    let norm = |p: &str| p.replace('\\', "/");
    norm(a).eq_ignore_ascii_case(&norm(b))
}

#[cfg(test)]
mod same_file_tests {
    use super::same_file;

    #[test]
    fn identical_paths_match() {
        assert!(same_file("Cities/City - A.sc4", "Cities/City - A.sc4"));
    }

    #[test]
    fn case_and_separator_differences_match() {
        assert!(same_file("Cities\\City - A.sc4", "cities/city - a.SC4"));
    }

    #[test]
    fn different_files_do_not_match() {
        assert!(!same_file("Cities/City - A.sc4", "Cities/City - B.sc4"));
    }
}

#[cfg(test)]
mod tests_unfounded_tile_load_screen {
    use super::*;

    /// Behaviour: opening the city of an unfounded giant tile opens the city screen while the new-city
    /// specification holds no obliterated city (its 3D view then shows the ordinary load screen), hands the tile's
    /// segment to the city's Init (its terrain loads from it), and leaves the specification empty again; a plain new
    /// city leaves the specification alone, and a real obliteration keeps its segment for the screen.
    /// Why: the 3D view picks the obliteration load screen (white, with one red line of text) whenever the
    /// specification holds a segment as its screen opens; the mega city's tile was handed over before the screen
    /// opened, so loading the mega city showed a white screen with red text instead of its picture and the tips.
    #[test]
    fn the_load_screen_opens_before_the_tiles_terrain_is_handed_over() {
        let spec = av_iface::NewCitySpec::default();
        let tile = new_db_segment().as_igz_persist_db_segment().expect("a segment");
        let seen = RefCell::new(Vec::new());
        let held = || spec.obliterated_segment.borrow().is_some();
        let made = open_new_city(
            &spec,
            Some(&tile),
            || seen.borrow_mut().push(("screen", held())),
            || {
                seen.borrow_mut().push(("init", held()));
                7
            },
        );
        assert_eq!(made, 7);
        assert_eq!(*seen.borrow(), [("screen", false), ("init", true)]);
        assert!(!held(), "the specification is empty again");

        seen.borrow_mut().clear();
        open_new_city(
            &spec,
            None,
            || seen.borrow_mut().push(("screen", held())),
            || seen.borrow_mut().push(("init", held())),
        );
        assert_eq!(*seen.borrow(), [("screen", false), ("init", false)], "a plain new city");

        let obliterated = new_db_segment().as_igz_persist_db_segment().expect("a segment");
        *spec.obliterated_segment.borrow_mut() = Some(obliterated);
        seen.borrow_mut().clear();
        open_new_city(
            &spec,
            None,
            || seen.borrow_mut().push(("screen", held())),
            || seen.borrow_mut().push(("init", held())),
        );
        assert_eq!(*seen.borrow(), [("screen", true), ("init", true)], "an obliteration keeps its screen");
    }
}
