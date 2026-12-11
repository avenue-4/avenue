//! Init, `PostFrameWorkInit`, window setup/shutdown and Shutdown are the app lifecycle entry points (card "app-init").
//! Classes that have no port yet are reported through `not_ported::report` where they would be created; each call site records what happens to the object.

use av_iface::msg::{self, MessageId, MessageServer2Ext as _, Subscriptions, subscriptions};
use av_iface::prelude::ctx;
use std::rc::Rc;

use framework::message2::{MessageServer2Interface, TargetRef};

use super::Application;
use crate::feature_manager::FeatureManager;
use crate::missing_plugin::MissingPluginDataReporter;
use crate::thread_state::THREAD_STATE;
use crate::win_app::WinApp;

/// Sent (`MessageSend`) by Init before it subscribes: the app is up.
pub const MSG_APP_INIT_BEGIN: u32 = <msg::AppInitBegin as MessageId>::ID;
/// Posted by Init (`PostAppMessage`(.., false)) as its last step.
pub const MSG_APP_INIT_DONE: u32 = <msg::AppInitDone as MessageId>::ID;
/// Shutdown: first (0x28e9397c) and after the feature manager (0x28e9397d).
pub const MSG_APP_SHUTDOWN_BEGIN: u32 = <msg::AppShutdownBegin as MessageId>::ID;
pub const MSG_APP_SHUTDOWN_DONE: u32 = <msg::AppShutdownDone as MessageId>::ID;
/// MS (v1) notification Init adds for `this` (MessageTarget).
pub const MS1_NOTIFICATION: u32 = <msg::Ms1Notification as MessageId>::ID;
/// The nine MS2 notifications, in the order init registers them.
pub const MS2_NOTIFICATIONS: Subscriptions = subscriptions![
    msg::TypeMouse,
    msg::TypeKey,
    msg::AppIdle,
    msg::Msg49a780b2,
    msg::ObliterateEnd,
    msg::RegionScreenInit,
    msg::RegionScreenShutdown,
    msg::CityInitC,
    msg::CityPreShutdown
];
/// The three cheat codes registered at init, each as an id with its text.
pub const CHEATS: [(u32, &str); 3] = [(0x2ab5c431, "GP"), (0x2b60e45b, "CreateException"), (0x8b6d4f8d, "ForceIdle")];

const HW_FALLBACK_TEXT: &str = "Could not initialize the hardware driver. Using the software driver instead.";
const SW_NEXT_LAUNCH_TEXT: &str = "SimCity 4 will run with the software driver when next launched.";
/// Preference bytes Init touches (`Preferences` block).
const PREF_VIDEO: usize = 0xf0c;
const PREF_HW_DRIVER_OK: usize = 0xf13;

/// `FileChangeNotification`: the plugin directory watch. Every method is a stub: nothing is watched and no change message is ever sent.
/// `SetWatchedDirectory` does not store the path, so `GetWatchedDirectory` returns an empty string.
#[derive(Default)]
pub struct FileChangeNotification {
    /// The watched directory string that `GetWatchedDirectory` copies. It is never written.
    watched: framework::EngineString,
}

impl FileChangeNotification {
    /// Creates the watch with all fields zeroed.
    pub fn new() -> Self {
        Self::default()
    }
    /// Does nothing and returns true.
    pub fn init(&self) -> bool {
        true
    }
    /// Does nothing and returns true.
    pub fn shutdown(&self) -> bool {
        true
    }
    /// Does nothing and returns true.
    pub fn start(&self) -> bool {
        true
    }
    /// Always reports not started (false).
    pub fn is_started(&self) -> bool {
        false
    }
    /// Does nothing and returns true.
    pub fn stop(&self) -> bool {
        true
    }
    /// Copies the stored path (always empty) into `out` and returns true.
    pub fn get_watched_directory(&self, out: &mut framework::EngineString) -> bool {
        *out = framework::EngineString::from_str(self.watched.as_str());
        true
    }
    /// Returns true without keeping the path.
    pub fn set_watched_directory(&self, _dir: &str) -> bool {
        true
    }
    /// Ignores the flags and returns true.
    pub fn set_change_type_flags(&self, _flags: u32) -> bool {
        true
    }
    /// Ignores the flags and returns true.
    pub fn set_option_flags(&self, _flags: u32) -> bool {
        true
    }
    /// Ignores the target.
    pub fn set_notification_target(&self, _target: &Rc<dyn av_win::rz::MessageTarget>) {}
}

/// Shows `text` in an OS message box titled "`SimCity` 4", via [`super::show_os_message_box`].
fn os_message_box_alert(text: &str) {
    super::show_os_message_box(text, "SimCity 4");
}

fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    av_iface::prelude::ctx().try_ms2_service()
}

fn ms1() -> Option<Rc<av_win::rz::MessageServer>> {
    av_iface::prelude::ctx().try_ms_service()
}

impl Application {
    fn target2(&self) -> TargetRef {
        self.rc()
    }
    fn target1(&self) -> Rc<dyn av_win::rz::MessageTarget> {
        self.rc()
    }

    /// Gets the config rule manager class object, initialises it with the render properties, and applies options from the configuration.
    /// System queries made by `GatherInformation` are answered by [`crate::platform::HostSystemInfo`] unless the front end installed others.
    pub fn init_config_rule_manager(&self) {
        use crate::ids::{CLSID_CONFIGRULEMANAGER, IID_CONFIGRULEMANAGER};
        use av_iface::{ConfigRuleManagerInterface, RenderPropertiesInterface};
        let crm = ctx()
            .create_any::<dyn ConfigRuleManagerInterface>(CLSID_CONFIGRULEMANAGER, IID_CONFIGRULEMANAGER)
            .expect("cSC4ConfigRuleManager: GZCOM has no object (the original crashes)");
        *self.config_rule_manager.borrow_mut() = Some(crm.clone());
        if !crate::config_rule_manager::has_config_system_info() {
            crate::config_rule_manager::set_config_system_info(Some(Rc::new(crate::platform::HostSystemInfo)));
        }
        let rp = self.render_properties.borrow().clone().map(|r| r as Rc<dyn RenderPropertiesInterface>);
        crm.init(rp.as_ref());
        crm.set_options_from_configuration();
    }

    /// Initialises the application's services.
    pub fn init(&self) -> bool {
        let fw = ctx().try_fw();
        // The graphic system's graphic driver. With no driver, or when the driver reports
        // failure, jumps to the failure tail.
        let gs2 = graphic::services::graphic_system();
        let gdrv = gs2.as_ref().and_then(|g| g.get_gdriver());
        if gdrv.is_none() {
            return self.init_driver_failure();
        }
        // Looks up the graphic system's driver info. An empty driver name means the software
        // driver: with the fallback preference set, the hardware fallback alert is shown and
        // the preference is cleared, and the software-driver flag is set. A hardware driver
        // sets the hardware flag instead. The port's drivers have no software/hardware split
        // (driver info is a string), so it always takes the hardware path.
        let _ = HW_FALLBACK_TEXT;
        super::statics::install_static_slots();
        ::av_lib::load_save::register_gz_serializable_io();
        // Installs the platform cursor show/hide/set handling. It is also installed before the window manager's init, and installing it twice is harmless.
        ::av_lib::view_input_control::install_cursor_platform();
        super::services::install_ime_services();
        self.preferences.borrow_mut().set_u8(PREF_HW_DRIVER_OK, 1);
        // Static-initialises the 3D renderer and sets its graphics driver from the graphic system.
        crate::render_3d::Render3D::static_init_render();
        crate::render_3d::Render3D::static_set_g_driver(gdrv.as_ref());
        // Fetches the config rule manager class object, then calls its init with the render properties and its set-options-from-configuration. The result is not null-checked.
        self.init_config_rule_manager();
        if self.preferences.borrow().u8_at(PREF_VIDEO) != 0 {
            self.get_auto_video_preferences(&self.video_preferences());
            // The screen width, height and depth would be copied into the preferences, but the graphic system has no screen-mode query here, so those values are kept as they are.
            // `prefs[0]` is set to whether the rule manager's option-group auto setting for group 13 is not 1.
            let auto13 = {
                let crm = self.config_rule_manager.borrow().clone().expect("+0x768");
                crm.get_option_group_auto_setting(av_iface::tVideoOptionGroup(13))
            };
            {
                let mut p = self.preferences.borrow_mut();
                p.set_u8(0, u8::from(auto13 != 1));
                p.set_u8(PREF_VIDEO, 0);
            }
            self.save_preferences();
        }
        // renderProperties bool[56]: switch to the first driver of gs2's list
        // whose info.f140 == 0 and hand it to TextureBindingFactoryInterface
        // (0x1ac0e11a, 0xfac0e219): there is one driver in the port.
        self.apply_video_preferences(&self.video_preferences());
        // Set by the render properties card when it ports the render setting; releases the
        // graphic system.
        drop(gs2);

        let ms2 = ms2();
        if let Some(ms2) = &ms2 {
            ms2.send(&msg::AppInitBegin {
                app_ptr: self.app_handle(),
                app: Some(self.rc() as Rc<dyn av_iface::ApplicationInterface>),
            });
        }
        if let Some(ms) = ms1() {
            ms.add_notification(&self.target1(), MS1_NOTIFICATION);
        }
        if let Some(ms2) = &ms2 {
            let t = self.target2();
            MS2_NOTIFICATIONS.add(&**ms2, &t);
        }

        // Creates a new cheat code manager and adds notifications for all cheats, then registers
        // the three cheat codes.
        let ccm = Rc::new(crate::cheat_code_manager::CheatCodeManager::new());
        {
            use av_iface::sl::CheatCodeManagerInterface;
            ccm.add_notification(&self.target1(), 0);
            for (id, text) in CHEATS {
                ccm.register_cheat_code(id, text);
            }
        }
        *self.cheat_code_manager.borrow_mut() = Some(ccm);

        self.init_glyph_texture_manager();
        self.init_gimex_factory();
        // If there is no string detokenizer yet, look one up as a class object (no director registers that class, so this fails) and otherwise create a default one; then initialise it.
        if self.string_detokenizer.borrow().is_none() {
            let from_com = ctx()
                .try_fw()
                .and_then(|fw| fw.com_ref().get_class_object_rc(crate::ids::CLSID_SCSTRINGDETOKENIZER, 0x8a2c_3240))
                .and_then(|o| framework::object::role::<dyn av_iface::StringDetokenizerInterface, _>(&o));
            let d: Rc<dyn av_iface::StringDetokenizerInterface> = match from_com {
                Some(d) => d,
                None => ::av_lib::string_detokenizer::StringDetokenizerDefault::new().into_rc(),
            };
            *self.string_detokenizer.borrow_mut() = Some(d);
        }
        av_iface::ApplicationInterface::get_string_detokenizer(self).expect("cSC4App::Init: string detokenizer").init();
        // If there is no Lua interpreter yet, fetch it from the class-object lookup, then open it with 126. The result is not checked for null.
        if self.lua_interpreter.borrow().is_none() {
            let lua = ctx()
                .try_fw()
                .and_then(|fw| fw.com_ref().get_class_object_rc(0xea10_c4a2, 0xea10_c4a2))
                .and_then(|o| framework::object::role::<dyn av_iface::LuaInterface, _>(&o));
            *self.lua_interpreter.borrow_mut() = lua;
        }
        let lua = av_iface::ApplicationInterface::get_lua_interpreter(self)
            .expect("cSC4App::Init: no cISCLua (the original crashes)");
        lua.open(126);
        // The plugin sandbox (B0432) is applied by `SCLua::Open` itself, so the automata Lua state gets it too.
        // Creates the window-location saver (from its class object, or directly if none) and initialises it, after the 3D renderer, config rule manager, cheats and Lua are set up.
        install_win_location_saver();
        // Stores the saver in the field that the win-location-saver getter returns.
        *self.win_location_saver.borrow_mut() = crate::sl::with(|g| g.win_location_saver.clone());

        if !self.setup_resources() {
            let language =
                av_iface::prelude::ctx().try_language_manager().map_or(0, |lm| lm.borrow().get_current_language());
            THREAD_STATE.with(|tls| tls.resource_error.set((true, language)));
            return false;
        }

        // Asks the resource manager for the resource factory of that type. The port's resource
        // manager does not
        // have an option of a resource factory that is needed here.
        let _rm = crate::res::resource_manager_service();

        let wm = av_win::services::wm();
        if let Some(wm) = &wm {
            let main = wm.get_main_window();
            *self.main_window.borrow_mut() = main.clone();
            if let Some(main) = main {
                main.set_caption("SimCity 4");
            }
        }
        // The port's drivers own no window; the main window carries the caption.

        let fm = FeatureManager::new();
        *self.feature_manager.borrow_mut() = Some(fm.clone());
        crate::sl::on_app_init1();
        fm.init();
        self.setup_win_ctrl_mgr();
        if let Some(wcm) = av_win::services::wcm() {
            wcm.set_system_font(0xa2cae9df_u32.cast_signed(), wcm.system_font(0x68963c4c));
        }
        self.init_tool_tip_manager();
        self.init_debug_display();
        let missing = MissingPluginDataReporter::new();
        *self.missing_plugin_reporter.borrow_mut() = Some(missing.clone());
        missing.init();
        self.window_setup();
        crate::tutorial_registry::init(&self.tutorial_registry);
        // Creates and initialises the nation if none exists yet. Other crates reach it through the app's nation getter.
        if self.nation.borrow().is_none() {
            let nation = crate::region::nation::NationImpl::new();
            *self.nation.borrow_mut() = Some(nation.clone());
            av_iface::NationInterface::init(&*nation);
        }
        crate::sl::on_app_init2();
        // Adds the app as an on-idle handler with the framework, so its idle callback runs on framework idle.
        if let Some(fw) = &fw {
            fw.add_to_on_idle(self.rc() as av_base::ServiceRef);
        }
        self.post_app_message(MSG_APP_INIT_DONE, false);
        true
    }

    /// Creates the glyph texture manager, takes a reference, and initialises it. This is unconditional: the field is not checked first.
    pub(crate) fn init_glyph_texture_manager(&self) {
        let gtm = crate::glyph_texture_manager::create_and_init();
        *self.glyph_texture_manager.borrow_mut() = Some(gtm);
    }

    /// If the image factory is not yet set, fetch it as a class object. There is no fallback; the class is registered by the `com::directors::av_image` director.
    pub(crate) fn init_gimex_factory(&self) {
        if self.gimex_factory.borrow().is_none() {
            let gf = ctx().create::<dyn av_iface::gz::GimexFactoryInterface>(av_iface::gz::CLSID_GZ_GIMEX_FACTORY);
            *self.gimex_factory.borrow_mut() = gf;
        }
    }

    /// If there is no tool-tip manager yet, create one, take a reference, and initialise it with the window manager's system font and the arguments 3 and 1.
    pub(crate) fn init_tool_tip_manager(&self) {
        if self.tool_tip_manager.borrow().is_none() {
            let ttm = crate::view3_d_win::ToolTipManager::new();
            *self.tool_tip_manager.borrow_mut() = Some(ttm.clone());
            let font = av_win::services::wcm().and_then(|wcm| wcm.system_font(0xa2cae9df_u32.cast_signed()));
            ttm.init(font, 3, 1);
        }
    }

    /// Shuts the tool-tip manager down and releases it if one exists.
    /// The field is cleared before the shutdown call, so nothing can borrow it during shutdown.
    pub(crate) fn shutdown_tool_tip_manager(&self) {
        let ttm = self.tool_tip_manager.borrow_mut().take();
        if let Some(ttm) = ttm {
            ttm.shutdown();
        }
    }

    /// Shutdown: if the glyph texture manager exists, shuts it down, releases it, and clears
    /// it.
    pub(crate) fn shutdown_glyph_texture_manager(&self) {
        let gtm = self.glyph_texture_manager.borrow_mut().take();
        if let Some(gtm) = gtm {
            gtm.shutdown();
        }
    }

    /// Sets up the debug overlay. The realtime debug display service (registered by the tools director) creates a debug-display window, but only if the class object lookup succeeds.
    /// When it does, the window gets area (4, 4, 8, 8), a maximum text width of the game metrics width minus 4, grow-upward off, and is added as a child of the main window, then released.
    /// The display is shown when the show-FPS preference is on (stored preference or the platform setting), otherwise hidden.
    pub(crate) fn init_debug_display(&self) {
        let Some(rdd) = av_iface::prelude::ctx().try_rdd_service() else {
            return;
        };
        let win = ctx()
            .try_fw()
            .and_then(|fw| {
                fw.com_ref().get_class_object_rc(tools::ids::CLSID_WIN_DEBUG_DISPLAY, av_win::ids::IID_IGZWIN)
            })
            .and_then(|o| framework::object::role::<dyn av_win::WinInterface, _>(&o));
        let Some(win) = win else { return };
        let width = graphic::services::get::<Rc<graphic::simgl::graphic_system::GraphicSystemImpl>>(
            graphic::ids::SERVICE_GZGRAPHICSYSTEM,
        )
        .map_or(0, |gs| gs.get_game_metrics().width);
        self.attach_debug_display(&*rdd, win, width);
    }

    /// The tail of [`Self::init_debug_display`] once `GetClassObject` gave the window (`width`: the
    /// game metrics' width).
    pub(crate) fn attach_debug_display(
        &self,
        rdd: &dyn av_iface::sl::RealtimeDebugDisplay,
        win: av_win::WinRef,
        width: u32,
    ) {
        win.set_area(4, 4, 8, 8);
        if let Some(dd) = av_win::tools_host::DebugDisplayWindow::concrete(&win) {
            // The width minus 4 wraps around (unsigned) if it is below 4.
            dd.set_max_text_width(width.wrapping_sub(4));
            dd.set_grow_upward(false);
        }
        // The main window is used directly; the port skips it when it is null.
        let main = self.main_window.borrow().clone();
        if let Some(main) = main {
            main.child_add(&win);
        }
        drop(win);
        let show = self.preferences.borrow().u8_at(0x498) != 0
            || super::core::mac_preferences_get_boolean(super::core::K_SHOW_FPS, false);
        if show {
            rdd.show();
        } else {
            rdd.hide();
        }
    }

    /// Init's failure tail: next launch uses the software driver.
    fn init_driver_failure(&self) -> bool {
        {
            let mut p = self.preferences.borrow_mut();
            p.set_u8(PREF_HW_DRIVER_OK, 0);
            p.set_u8(PREF_VIDEO, 1);
        }
        self.save_preferences();
        os_message_box_alert(SW_NEXT_LAUNCH_TEXT);
        false
    }

    /// Runs the initialisation that must happen after the framework is set up.
    pub fn post_framework_init(&self) -> bool {
        // If the window command-system support is empty, creates it, takes a reference, stores it and initialises it.
        if self.command_supports.borrow()[0].is_none() {
            let s = super::command_support::new_win_command_system_support();
            self.command_supports.borrow_mut()[0] = Some(super::CommandSupport::Win(s.clone()));
            s.init();
        }
        // If the tool command-system support is empty, creates it, keeps it and initialises it.
        if self.command_supports.borrow()[1].is_none() {
            let tool = av_lib::command_support::ToolCommandSystemSupport::new();
            self.command_supports.borrow_mut()[1] = Some(super::CommandSupport::Tool(tool.clone()));
            tool.init();
        }
        // If the misc command-system support is null, creates it, stores it with a reference and initialises it.
        if self.command_supports.borrow()[2].is_none() {
            let misc = super::command_support::new_misc_command_support();
            self.command_supports.borrow_mut()[2] = Some(super::CommandSupport::Misc(misc.clone()));
            misc.init();
        }
        // The net command generator (created when the NetCommandGenerator option is enabled) is off by default; the option is not read yet.
        // When the framework's debug level is 2, the graphic system's debug level is set to 1.
        // The Plugins and user Plugins directories are each watched: a missing directory is created, and if it exists the watch is set to report changes (change flags 1, option flags 0, this app as target), then initialised and started.
        for (i, dir) in [self.get_plugin_directory(), self.get_user_plugin_directory()].into_iter().enumerate() {
            if dir.is_empty() {
                continue;
            }
            if !framework::directory::DirectoryListing::does_directory_exist(&dir) {
                framework::directory::DirectoryListing::create_directory(&dir);
            }
            if framework::directory::DirectoryListing::does_directory_exist(&dir) {
                let w =
                    self.plugin_watches.borrow()[i].clone().unwrap_or_else(|| Rc::new(FileChangeNotification::new()));
                w.set_watched_directory(&dir);
                w.set_change_type_flags(1);
                w.set_option_flags(0);
                w.set_notification_target(&self.target1());
                w.init();
                w.start();
                self.plugin_watches.borrow_mut()[i] = Some(w);
            }
        }
        // Creates a buffer from the graphics service, initializes it at 32 by 32 with the given
        // parameters, initializes the alpha system from its color type, then releases the
        // buffer.
        if let Some(gs) = ctx().try_gs()
            && let Some(buf) = gs.create_buffer()
        {
            buf.init(32, 32, graphic::color_type::BufferColorType::new(3, 16));
            graphic::blt::tables::init_alpha_system(&buf.get_color_type());
        }
        self.run_command_line_lua_scripts();
        true
    }

    /// Runs the `-LuaScript:` command-line scripts through the framework's script server, using a copy of the framework command line.
    /// While `IsSwitchPresent("LuaScript", v, true)` yields a non-empty value: every `'` becomes `"`; a value starting with `"` (length >= 2) that has a closing `"` gives the name between the quotes, and the trimmed remainder is the argument line; otherwise the name runs up to the first space.
    /// `FindTestScript(name)` is consulted; when the file exists, the server's `RunScriptFile` is called with the name and arguments.
    /// Then the first argument starting with `-LuaScript:` (case-insensitive) is removed.
    /// With no script server, the run is skipped rather than dereferencing a null pointer.
    fn run_command_line_lua_scripts(&self) {
        let Some(fw) = ctx().try_fw() else { return };
        let mut cmd = framework::cmdline::CmdLine::new(fw.command_line());
        let server = av_iface::prelude::ctx().try_lua_script_server();
        let mut value = String::new();
        while cmd.is_switch_present_value("LuaScript", &mut value, true) && !value.is_empty() {
            let mut v = value.replace('\'', "\"");
            let mut name = String::new();
            if v.starts_with('"')
                && v.len() >= 2
                && let Some(q) = v[1..].find('"').map(|p| p + 1)
            {
                name = v[1..q].to_owned();
                v = v[q + 1..].trim().to_owned();
            }
            if name.is_empty() {
                let sp = v.find(' ').unwrap_or(v.len());
                name = v[..sp].to_owned();
                v = v[sp..].trim().to_owned();
            }
            self.find_test_script(&mut name);
            if std::path::Path::new(&name).is_file()
                && let Some(s) = &server
            {
                s.borrow_mut().run_script_file(&name, &v);
            }
            let i = (0..cmd.argc()).find(|&i| cmd.args()[i].to_ascii_lowercase().starts_with("-luascript:"));
            match i {
                Some(i) => {
                    cmd.erase_argument(i);
                }
                None => break,
            }
            value.clear();
        }
    }

    /// Creates the application window.
    pub fn window_setup(&self) -> bool {
        let main = self.main_window.borrow().clone();
        if self.win_app.borrow().is_none() {
            let w = WinApp::new(&self.rc());
            *self.win_app.borrow_mut() = Some(w.clone());
            if let Some(main) = &main {
                main.child_add(&(w as av_win::WinRef));
            }
        }
        if let Some(main) = &main {
            main.show_window();
        }
        true
    }

    /// Shuts down the application window.
    pub fn window_shutdown(&self) -> bool {
        let w = self.win_app.borrow_mut().take();
        let main = self.main_window.borrow_mut().take();
        if let (Some(w), Some(main)) = (w, main) {
            main.child_delete(&(w as av_win::WinRef));
        }
        true
    }

    /// Mirror of init: tears down what init set up.
    pub fn shutdown(&self) -> bool {
        self.post_app_message(MSG_APP_SHUTDOWN_BEGIN, false);
        self.shutdown_tool_tip_manager();
        // Removes this object from the framework's idle callbacks, when a framework is present.
        if let Some(fw) = ctx().try_fw() {
            fw.remove_from_on_idle(&(self.rc() as av_base::ServiceRef));
        }
        self.window_shutdown();
        self.missing_plugin_reporter.borrow_mut().take();
        // Shuts down and releases the nation; clears the regional city. The nation stays in its
        // slot while it shuts down, so code run by the shutdown still finds it.
        let nation = self.nation.borrow().clone();
        if let Some(nation) = nation {
            av_iface::NationInterface::shutdown(&*nation);
        }
        self.nation.borrow_mut().take();
        self.regional_city.borrow_mut().take();
        // The tutorial registry has no shutdown step, as it holds no resources.
        self.shutdown_glyph_texture_manager();
        if let Some(ccm) = self.cheat_code_manager.borrow_mut().take() {
            use av_iface::sl::CheatCodeManagerInterface;
            ccm.remove_notification(&self.target1(), 0);
            for (id, _) in CHEATS {
                ccm.unregister_cheat_code(id);
            }
        }
        // Runs each shutdown callback in turn, then clears the list.
        let callbacks = std::mem::take(&mut *self.shutdown_callbacks.borrow_mut());
        for cb in callbacks {
            (cb.callback)();
        }
        self.shutdown_debug_console();
        self.gimex_factory.borrow_mut().take();
        self.string_detokenizer.borrow_mut().take();
        self.lua_interpreter.borrow_mut().take();
        self.win_location_saver.borrow_mut().take();
        // `delete preferences`: the block is an Rc shared with the getters;
        // it stays until the app is dropped.
        if let Some(ms2) = ms2() {
            let t = self.target2();
            MS2_NOTIFICATIONS.remove(&*ms2, &t);
        }
        if let Some(ms) = ms1() {
            ms.remove_notification(&self.target1(), MS1_NOTIFICATION);
        }
        // Segments are walked via the resource manager, not the command supports; the command-support fields stay alive until PreFrameWorkShutdown or the destructor.
        if let Some(fm) = self.feature_manager.borrow_mut().take() {
            fm.shutdown();
        }
        self.post_app_message(MSG_APP_SHUTDOWN_DONE, false);
        self.render_properties.borrow_mut().take();
        self.config_rule_manager.borrow_mut().take();
        true
    }
}

/// Runs the plugin sandbox (`av_lua::lua::PLUGIN_LUA_SANDBOX`, normally applied by `SCLua::Open`) on a bare Lua state; used by the sandbox tests.
#[cfg(test)]
pub(crate) fn sandbox_plugin_lua(do_string: &dyn Fn(&str) -> i32, set_top: &dyn Fn(i32)) -> bool {
    let ok = do_string(av_lua::lua::PLUGIN_LUA_SANDBOX) == 0;
    set_top(0);
    ok
}

#[cfg(test)]
mod f07_tests;

/// Window location saver: taken from the COM class factory by class ID, or created new; then `Init()` is called.
const CLSID_SL_WIN_LOCATION_SAVER: u32 = 2_858_423_954;
const IID_ISL_WIN_LOCATION_SAVER: u32 = 2_858_423_985;

/// Init-time setup: when no saver is present, asks the COM and falls back to creating a new saver (reference-counted); then initializes it.
/// Unlike the original game, the saver is not stored in this app struct's field; it stays in SL's global, from which later code reads it through the app's
/// getter.
pub(crate) fn install_win_location_saver() {
    use av_iface::ISLWinLocationSaver;
    if crate::sl::with(|g| g.win_location_saver.is_some()) {
        return;
    }
    let saver: Rc<dyn ISLWinLocationSaver> =
        match ctx().create_any::<dyn ISLWinLocationSaver>(CLSID_SL_WIN_LOCATION_SAVER, IID_ISL_WIN_LOCATION_SAVER) {
            Some(s) => s,
            None => ::av_lib::sl_win_location_saver::SLWinLocationSaver::new().into_rc(),
        };
    saver.init();
    crate::sl::update(|g| g.win_location_saver = Some(saver.clone()));
}

#[cfg(test)]
mod b0432_tests {
    use super::sandbox_plugin_lua;
    use script::lua::core::Lua5;

    /// `Open(126)` leaves `io` and `os` global for every plugin script (file access, `os.execute`). The port deliberately removes them while keeping the base libraries, which scripts rely on.
    #[test]
    fn plugin_lua_has_no_io_or_os_after_sandbox() {
        // Opening the Lua libraries on a bare Lua5 state needs no game registry.
        let mut lua = Lua5::new();
        assert!(lua.open(126));
        let main = lua.main_thread();
        assert_eq!(main.do_string("assert(io ~= nil and os ~= nil)"), 0, "Open(126) exposes io/os like the original");
        assert!(sandbox_plugin_lua(&|s| main.do_string(s), &|n| main.set_top(n)));
        assert_eq!(main.do_string("assert(io == nil and os == nil and type(string.format) == 'function')"), 0);
    }

    /// The sandbox also removes the file loaders and the debug library, and refuses precompiled chunks while plain source still loads.
    #[test]
    fn plugin_lua_cannot_load_files_or_bytecode() {
        let mut lua = Lua5::new();
        assert!(lua.open(126));
        let main = lua.main_thread();
        assert!(sandbox_plugin_lua(&|s| main.do_string(s), &|n| main.set_top(n)));
        assert_eq!(main.do_string("assert(debug == nil and loadfile == nil and dofile == nil and require == nil)"), 0);
        assert_eq!(main.do_string("assert(loadstring('return 1 + 1')() == 2)"), 0);
        // A precompiled binary chunk is a string that starts with ESC (Lua 5.0 does have `string.dump`).
        assert_eq!(
            main.do_string(
                "local f, e = loadstring('\\27Lua'); assert(f == nil and e == 'binary chunks are not allowed')"
            ),
            0
        );
    }
}
