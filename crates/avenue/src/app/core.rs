//! Application core (card "app-core"): ctor, COM plumbing, the ApplicationInterface getters,
//! `AddCOMDirectors`, `PostAppMessage`, both `DoMessage`, OnIdle/OnTick, the
//! pause functions and the shutdown-callback list.

use av_iface::msg::{self, MessageServer2Ext as _, match_msg};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::WinRef;
use av_win::controls::value_support::Timer;
use framework::message2::{Message2, MessageRef, StandardMessage, TargetRef};

use super::dirs::AppDirectories;
use super::prefs::Preferences;
use super::{AppState, Application};
use crate::feature_manager::FeatureManager;
use crate::render_properties::RenderProperties;
use crate::tutorial_registry::TutorialRegistry;
use framework::cast::*;

/// The five timers of the app and the intervals `OnIdle` compares them with (units 6/30, 6/5, 4, 5, 5; the 30 and 5 values are kept as fields). All five are started at the end of the constructor.
pub struct IdleTimers {
    /// A timer measured in minutes (units 6) and its interval (30).
    pub t3d0: Timer,
    pub i3e8: Cell<i32>,
    /// A timer measured in minutes (units 6) and a value of 5.
    pub t3f0: Timer,
    pub i408: Cell<i32>,
    /// A timer measured in milliseconds (units 4), a timer measured in seconds (units 5), and
    /// another timer measured in seconds (units 5).
    pub t410: Timer,
    pub t428: Timer,
    pub t440: Timer,
    /// The first value holds 30 and the second holds 5. The constructor initializes them from
    /// 21474836510 (`0x5_0000001e`).
    pub i458: Cell<u32>,
    pub i45c: Cell<u32>,
}

impl Default for IdleTimers {
    fn default() -> Self {
        Self::new()
    }
}

impl IdleTimers {
    /// The five timers, created stopped; the constructor starts them at its end.
    /// Units: `av_win::controls::value_support::timer_units`.
    pub fn new() -> Self {
        Self {
            t3d0: Timer::new(6),
            i3e8: Cell::new(30),
            t3f0: Timer::new(6),
            i408: Cell::new(5),
            t410: Timer::new(4),
            t428: Timer::new(5),
            t440: Timer::new(5),
            i458: Cell::new(30),
            i45c: Cell::new(5),
        }
    }
}

/// The shutdown callback: a function and its opaque data pointer. The port's callback is a closure over both.
pub struct ShutdownCallback {
    /// The function called with its data (Shutdown's loop).
    pub callback: Rc<dyn Fn()>,
    /// The (function, data) addresses of a callback registered through the ApplicationInterface face (slot
    /// 89), what `UnregisterShutdownCallbackFunction` compares; None for the port's own closures.
    pub key: Option<ShutdownCallbackKey>,
}

/// The (function, data) address pair of a `ShutdownCallbackData`, as the original compares it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShutdownCallbackKey(pub usize, pub usize);

impl Application {
    /// Creates the app named "`SimCity` 4", including the trailing application-creation hook call.
    /// Implemented in the skeleton (every card builds an app in its tests).
    /// The members follow the constructor's stores; the preference defaults are `Preferences::new` (card "app-prefs"). The NamedMutex "`SimCity` 4 Mutex" is only built here; `PreFrameWorkInit` locks it.
    pub fn new(module_name: &str) -> Rc<Application> {
        let app = Rc::new_cyclic(|this| Application {
            this: this.clone(),
            st: Cell::new(AppState::default()),
            module_name: RefCell::new(module_name.to_string()),
            main_window: RefCell::new(None),
            win_app: RefCell::new(None),
            nation: RefCell::new(None),
            regional_city: RefCell::new(None),
            city: RefCell::new(None),
            dirs: AppDirectories::default(),
            tutorial_registry: Rc::new(TutorialRegistry::new()),
            feature_manager: RefCell::new(None),
            cheat_code_manager: RefCell::new(None),
            tool_tip_manager: RefCell::new(None),
            idle_timers: IdleTimers::new(),
            preferences: Rc::new(RefCell::new(Preferences::new())),
            new_city_spec: Rc::new(av_iface::NewCitySpec::default()),
            debug_console: RefCell::new(None),
            gimex_factory: RefCell::new(None),
            string_detokenizer: RefCell::new(None),
            win_location_saver: RefCell::new(None),
            shutdown_callbacks: RefCell::new(Vec::new()),
            plugin_watches: RefCell::new([None, None]),
            render_properties: RefCell::new(None),
            config_rule_manager: RefCell::new(None),
            command_supports: RefCell::new([None, None, None, None]),
            single_instance_lock: RefCell::new(None),
            // Debug functionality is stored as a 16-bit value of 256: the first byte is 0 and the
            // second byte is 1.
            city_db_segment: RefCell::new(None),
            missing_plugin_reporter: RefCell::new(None),
            glyph_texture_manager: RefCell::new(None),
            lua_interpreter: RefCell::new(None),
        });
        let t = &app.idle_timers;
        for timer in [&t.t3d0, &t.t3f0, &t.t410, &t.t428, &t.t440] {
            timer.start();
        }
        crate::sl::on_app_create(&app);
        app
    }

    /// Reports whether `iid` is answered. The app is one object, so the answer is the subobject offset from [`QI_TABLE`].
    /// Reference counting on a hit and on the unknown is handled by the `Rc`. Nothing reads that counter, so the port keeps none.
    pub fn query_interface(&self, iid: u32) -> bool {
        qi_offset(iid).is_some()
    }

    /// The `this + 0x18` (ApplicationInterface face) the original stores with `SetVoid1` in
    /// `PostAppMessage`: in the port a stable handle, the address of the
    /// `Application` in its `Rc` plus 0x18 (only compared, never dereferenced).
    pub fn app_handle(&self) -> u64 {
        (std::ptr::from_ref::<Application>(self) as u64).wrapping_add(0x18)
    }

    /// Adds the game's director under the framework's root director, then the audio director (gated by a preference), the `Tools` director (shown when the show-FPS preference is set, default off) and the WWW director, returning the last director's `OnStart` result.
    /// The audio director's classes are added (its `OnStart` is `app::sound`); the `Tools` director is `app::tools_director`. WWW is not ported (reported).
    /// The result is the game director's `OnStart` (true), which is what WWW's `OnStart` would return.
    pub fn add_com_directors(&self) -> bool {
        let d = crate::com_director::get_com_director();
        let mut r = false;
        if let Some(fw) = ctx().try_fw() {
            fw.com().root_director_mut().add_director(d);
            r = crate::com_director::on_start();
        }
        if self.preferences.borrow().u8_at(super::prefs::off::AUDIO_ENABLED) != 0 {
            // Gets the av_audio director and adds it: its base (92 class registrations), then its `OnStart`, which adds the hook and the Sound, SndSysMac, HitMan and Freshness child directors, `app::sound`.
            if let Some(fw) = ctx().try_fw() {
                let audio = ::av_audio::audio_com_director::get_audio_com_director();
                fw.com().root_director_mut().add_shared_director(audio.base.clone());
                let mut data_directory = self.get_data_directory(-1);
                if !data_directory.ends_with('/') {
                    data_directory.push('/');
                }
                let p = self.preferences.borrow();
                let cfg = super::sound::AudioConfig {
                    data_directory,
                    language: 1,
                    music_on: p.u32_at(0x10) != 0,
                    music_volume: p.u32_at(0xc).cast_signed(),
                };
                drop(p);
                super::sound::on_start(&fw, cfg);
            }
        }
        if mac_preferences_get_boolean(K_SHOW_FPS, false) {
            // Gets the Tools director and adds it, then runs its `OnStart`.
            if let Some(fw) = ctx().try_fw() {
                fw.com().root_director_mut().add_shared_director(super::tools_director::get());
                super::tools_director::on_start(&fw);
            }
        }
        // The WWW director's WinHTML class goes in Window's class registry, and the director goes under the root (forwarding to it).
        // The WWW system is not a COM class: `AddSystemServices` creates it (`new`), see `services.rs`.
        av_win::html::register_director();
        if let Some(fw) = ctx().try_fw() {
            fw.com().root_director_mut().add_director(av_win::html::com_director());
        }
        r
    }

    /// Builds a standard message of the given type on message server 2, obtained from the system services. Its Void1 is the app's unknown interface (data 1 = the app's handle, unknown = this app).
    /// The message is posted with flag 0 when `post` is set, otherwise sent.
    pub fn post_app_message(&self, msg_type: u32, post: bool) {
        let Some(ms2) = av_iface::prelude::ctx().try_ms2_service() else {
            return;
        };
        let m = StandardMessage::with_type(msg_type);
        m.set_data(1, self.app_handle());
        m.set_unknown(Some(self.rc() as Rc<dyn framework::Object>));
        let m: MessageRef = m;
        if post {
            ms2.message_post(&m, false);
        } else {
            ms2.message_send(&m);
        }
    }

    /// Handles message server 1. `msg.f8` is `p1`. The cheat text is taken from the message payload and travels in `obj` as an `Rc<String>`.
    /// The watched-directory message carries the watch in `obj`, compared by pointer against the app's watch fields.
    pub fn do_message1(&self, msg: &mut av_win::Message) -> bool {
        match msg.msg_type {
            0xc7aa61c6 => {
                self.request_quit(false, false);
                true
            }
            0x230e27ac => match msg.p1.trunc::<u32>() {
                0x8b6d4f8d => {
                    if let Some(ms2) = crate::sl::ms2() {
                        ms2.post(&msg::AppIdle { elapsed_ms: 60 }, false);
                    }
                    true
                }
                0x2ab5c431 => {
                    // the cheat code manager's StringInterface* (p2)
                    let text = msg.text().map(|s| s.as_str().to_string());
                    let cmd = cmd_line(text.as_deref().unwrap_or(""));
                    let cur = self.st.get().pause_on_focus_loss;
                    let mut on = !cur;
                    if cmd.argc() >= 2 {
                        let a = cmd.argv(1).unwrap_or("").to_ascii_lowercase();
                        if a == "on" {
                            on = true;
                        } else if a == "off" {
                            on = false;
                        }
                    }
                    if on != cur {
                        self.enable_full_game_pause_on_app_focus_loss(on);
                    }
                    true
                }
                0x2b60e45b => {
                    // Builds a CmdLine of the cheat text and does nothing else.
                    true
                }
                _ => false,
            },
            0x87163754 => {
                // Compares `msg.f8` with the watch fields. The watch's directory is read into a fresh string, then code plugins are added and, when any were added, message 0xa42396c6 is posted on message server 2.
                let watch = {
                    let w = self.plugin_watches.borrow();
                    w.iter()
                        .flatten()
                        .find(|x| msg.obj.as_ref().is_some_and(|o| std::ptr::addr_eq(Rc::as_ptr(*x), o.as_ptr())))
                        .cloned()
                };
                let Some(watch) = watch else { return true };
                let mut dir = framework::EngineString::new();
                watch.get_watched_directory(&mut dir);
                if self.add_code_plugins(dir.as_str())
                    && let Some(ms2) = crate::sl::ms2()
                {
                    ms2.post(&msg::Msga42396c6::default(), false);
                }
                true
            }
            _ => true,
        }
    }
    /// Runs the first of the user plugin, plugin and app directories that contains "Exception Report Uploader.exe". The path is converted (a no-op on the Mac, which uses UTF-8) and run with spawn-and-wait; the low byte of its result is returned.
    /// With no uploader found: false. The Windows uploader is never in a Mac install, so this is false in practice.
    pub fn launch_exception_report_uploader(&self) -> bool {
        const EXE: &str = "Exception Report Uploader.exe";
        for dir in [self.get_user_plugin_directory(), self.get_plugin_directory(), self.get_app_directory()] {
            let path = format!("{dir}{EXE}");
            if super::file_exists(&path) {
                return spawn_wait(&path).trunc::<u8>() != 0;
            }
        }
        false
    }

    /// Message server 2's handler. Always true.
    pub fn do_message2(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::RegionScreenInit(_) => self.update(|s| s.app_state = 1),
            msg::RegionScreenShutdown(_) => self.update(|s| s.app_state = 0),
            msg::CityInitC(_) => self.update(|s| s.app_state = 2),
            msg::CityPreShutdown(_) => self.update(|s| s.app_state = 0),
            msg::AppIdle(_) => {
                if let Some(rm) = crate::sl::rm() {
                    rm.force_garbage_collection();
                }
            }
            msg::TypeMouse(_) | msg::TypeKey(_) => self.idle_timers.t428.restart(),
            msg::ObliterateEnd(_) => {
                self.do_city_obliteration();
            }
            msg::Msg0b627ad3(_) | msg::Msg49a780b2(_) => {
                self.launch_exception_report_uploader();
            }
            msg::PreferencesChanged(_) => self.do_preferences_changed(false),
            msg::QuitRequested(_) => {
                self.quit();
            }
            _ => {}
        });
        true
    }
    /// Runs on each idle call. Once a second (when at least 1001 ms have elapsed) it posts the idle message with data 1 = seconds: 60 when the 300 s timer is reached; otherwise, when the 30-unit timer passes its threshold, that threshold, after which the timer is set to the threshold minus the 5-unit interval.
    /// Saves preferences every configured number of minutes and forces garbage collection every other configured number of minutes.
    /// Then sleeps 250 ms while fully paused. Returns false.
    pub fn on_idle(&self, n: u32) -> bool {
        let _ = n;
        let t = &self.idle_timers;
        if t.t410.get_elapsed_time() >= 1001 {
            t.t410.restart();
            let mut post = None;
            if t.t440.get_elapsed_time() >= 300 {
                t.t428.restart();
                post = Some(60);
            } else {
                let v = t.t428.get_elapsed_time();
                if v > t.i458.get() {
                    t.t428.set_elapsed_time(u64::from(t.i458.get().wrapping_sub(t.i45c.get())));
                    post = Some(v);
                }
            }
            if let Some(v) = post {
                t.t440.restart();
                if let Some(ms2) = crate::sl::ms2() {
                    ms2.post(&msg::AppIdle { elapsed_ms: v }, false);
                }
            }
            if t.t3d0.get_elapsed_time() > t.i3e8.get().cast_unsigned() {
                t.t3d0.restart();
                self.save_preferences();
            }
            if t.t3f0.get_elapsed_time() > t.i408.get().cast_unsigned() {
                t.t3f0.restart();
                if let Some(rm) = crate::sl::rm() {
                    rm.force_garbage_collection();
                }
            }
        }
        if self.st.get().paused {
            // Sleeps for 250 ms (250000 microseconds).
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        false
    }
    /// Tick handler; always returns true.
    pub fn on_tick(&self, n: u32) -> bool {
        let _ = n;
        true
    }

    /// Stores `on` in the full-game-pause-on-focus-loss preference and in the app's matching flag.
    pub fn enable_full_game_pause_on_app_focus_loss(&self, on: bool) {
        self.preferences.borrow_mut().set_u8(super::prefs::off::PAUSE_ON_FOCUS_LOSS, u8::from(on));
        self.update(|s| s.pause_on_focus_loss = on);
    }
    /// Pauses the game on focus loss when that option is enabled.
    pub fn gain_lose_focus(&self, gain: bool) {
        if !self.st.get().pause_on_focus_loss {
            return;
        }
        let v = !gain;
        if self.st.get().paused == v {
            return;
        }
        self.full_game_pause(v);
    }
    /// Sets the full-game pause state. Does nothing if the state is unchanged; otherwise records it and applies the game pause with all four flags set to 1, over the app's graphics, animation, simulator and game services.
    pub fn full_game_pause(&self, pause: bool) {
        if self.st.get().paused == pause {
            return;
        }
        self.update(|s| s.paused = pause);
        super::game_pause(self, pause, true, true, true, true);
    }

    /// Obliterates the open city. Inside a busy-cursor scope (15), makes a temporary path and, if that succeeds, saves the city there for obliteration. Records the view's zoom and rotation (zero without a view utility).
    /// With a city: remembers its save path, marks it not established, then closes it; a non-empty save path is removed.
    /// Opens a new DB segment on the temp path (its init result unchecked). If it opens: the segment is kept, a new city is created and marked not established with the old save path, the segment is closed, and with a city it is saved to that path. The segment reference is then cleared.
    /// Restores the saved zoom and rotation on the 3D view, shuts down and releases the segment (also when open failed), and removes the temp file.
    /// The segment reference is written only here and nothing else reads it, so the port has no field for it.
    pub fn do_city_obliteration(&self) -> bool {
        let _cursor = super::auto_cursor(15);
        let mut temp = framework::EngineString::new();
        let mut save_path = framework::EngineString::new();
        let ok = super::pending_make_temp_path_name(&mut temp);
        if ok {
            self.save_city_for_obliteration(&temp);
        }
        let (mut zoom, mut rotation) = (0, 0);
        if let Some(vu) = ctx().try_view_utilities() {
            zoom = vu.zoom();
            rotation = vu.rotation();
        }
        if let Some(city) = self.city_iface() {
            city.get_city_save_file_path(&mut save_path);
            city.set_established(false);
        }
        self.partial_close_city();
        if save_path.strlen() != 0 {
            super::file_remove(save_path.as_str());
        }
        let db = super::new_db_segment();
        let seg = db.as_igz_persist_db_segment().expect("cSC4DBSegment::AsIGZPersistDBSegment");
        seg.init();
        seg.set_path(&temp);
        if seg.open(true, false) {
            self.new_city();
            if let Some(city) = self.city_iface() {
                city.set_established(false);
                city.set_city_save_file_path(&save_path);
            }
            seg.close();
            if self.city_iface().is_some() {
                self.save_city_with_name(&save_path, false);
            }
        }
        if let Some(v3d) = ctx().try_view3d() {
            v3d.set_zoom(zoom);
            v3d.set_rotation(rotation);
        }
        seg.shutdown();
        drop(seg);
        drop(db);
        super::file_remove(temp.as_str());
        ok
    }

    /// Runs inside an auto game pause. What to do comes from [`request_quit_action`], which checks whether saving is disabled and shows the scripted dialog.
    /// `SaveThenQuit` pumps both message servers (100, 500, 5000) and requests a city save with Alt held. Then, as `Quit`, it posts 0x29a89b05 to the app's message target and returns true. `Cancel` returns false.
    pub fn request_quit(&self, ask: bool, from_region: bool) -> bool {
        let _pause = super::pending_auto_game_pause(self, false, true, true, true);
        let save_disabled = self.city_iface().map(|c| c.is_save_disabled());
        let action = request_quit_action(save_disabled, ask, from_region, &mut |instance, id| {
            super::pending_do_scripted_modal_dialog(self, instance, id)
        });
        match action {
            QuitAction::Cancel => return false,
            QuitAction::SaveThenQuit => {
                self.pump_and_save_city();
            }
            QuitAction::Quit => {}
        }
        self.post_quit_to_self();
        true
    }
    /// [`Self::request_quit`] for a caller that has already asked the player whether to save. A
    /// failed save keeps the game open and returns false.
    pub fn quit_with_choice(&self, save: bool) -> bool {
        let _pause = super::pending_auto_game_pause(self, false, true, true, true);
        if !self.save_before_leaving(save) {
            return false;
        }
        self.post_quit_to_self();
        true
    }
    /// With `ask`, [`quit_from_region_confirmed`] decides (the dialog runs inside an auto game pause, guarded by a re-entry flag); if refused, returns false.
    /// Otherwise posts 0x29a89b05 to the app's message target and returns true.
    pub fn request_quit_from_region(&self, ask: bool) -> bool {
        if ask {
            let confirmed = quit_from_region_confirmed(
                || super::pending_auto_game_pause(self, false, true, true, true),
                || super::pending_do_scripted_modal_dialog(self, QUIT_FROM_REGION_DIALOG, QUIT_DIALOG_ID),
            );
            if !confirmed {
                return false;
            }
        }
        self.post_quit_to_self();
        true
    }
    /// Posts a quit-requested message to this app's own message target.
    fn post_quit_to_self(&self) {
        if let Some(ms2) = crate::sl::ms2() {
            let m: MessageRef = msg::make::<msg::QuitRequested>(&msg::QuitRequested::default());
            let target: TargetRef = self.rc();
            ms2.general_message_post_to_target(&m, &target);
        }
    }
    /// Quits once (guarded by a flag): draws the screen twice, closes the city, destroys the current screen, then quits the framework with code 0.
    pub fn quit(&self) -> bool {
        if self.st.get().quit_flag {
            return false;
        }
        self.update(|s| s.quit_flag = true);
        super::pending_graphic_system_88();
        super::pending_graphic_system_88();
        super::pending_close_city(self);
        if let Some(w) = self.get_win_app() {
            w.destroy_current_screen();
        }
        if let Some(fw) = ctx().try_fw() {
            fw.quit(0);
        }
        true
    }

    /// Pumps message server 1 for up to `max` ticks while its queue is not empty, stopping after `min` ticks once a millisecond timer has passed `ms`.
    pub fn run_message_server_pump(&self, min: u32, max: u32, ms: u32) {
        let Some(server) = crate::sl::ms() else { return };
        let timer = Timer::new(4);
        timer.start();
        for i in 0..max {
            if server.pending() == 0 {
                break;
            }
            server.on_tick();
            if i > min && timer.get_elapsed_time() > ms {
                break;
            }
        }
    }
    /// The same pump over message server 2, reading its queue size and ticking it with 0.
    pub fn run_message_server2_pump(&self, min: u32, max: u32, ms: u32) {
        let Some(server) = crate::sl::ms2() else { return };
        let timer = Timer::new(4);
        timer.start();
        for i in 0..max {
            if server.get_message_queue_size() == 0 {
                break;
            }
            server.on_tick(0);
            if i > min && timer.get_elapsed_time() > ms {
                break;
            }
        }
    }

    // Getters of the app interface. The plain member reads are implemented in the skeleton.

    pub fn get_debug_functionality_enabled(&self) -> bool {
        self.st.get().debug_functionality_enabled
    }
    pub fn set_debug_functionality_enabled(&self, on: bool) {
        self.update(|s| s.debug_functionality_enabled = on);
    }
    pub fn get_popup_dialogs_enabled(&self) -> bool {
        self.st.get().popup_dialogs_enabled
    }
    pub fn set_popup_dialogs_enabled(&self, on: bool) {
        self.update(|s| s.popup_dialogs_enabled = on);
    }
    pub fn get_app_state(&self) -> i32 {
        self.st.get().app_state
    }
    pub fn get_main_window(&self) -> Option<WinRef> {
        self.main_window.borrow().clone()
    }
    pub fn get_feature_manager(&self) -> Option<Rc<FeatureManager>> {
        self.feature_manager.borrow().clone()
    }
    pub fn get_cheat_code_manager(&self) -> Option<Rc<crate::cheat_code_manager::CheatCodeManager>> {
        self.cheat_code_manager.borrow().clone()
    }
    pub fn get_preferences(&self) -> Rc<RefCell<Preferences>> {
        self.preferences.clone()
    }
    pub fn get_render_properties(&self) -> Option<Rc<RenderProperties>> {
        self.render_properties.borrow().clone()
    }
    /// Returns the tutorial registry.
    pub fn get_tutorial_registry(&self) -> &Rc<TutorialRegistry> {
        &self.tutorial_registry
    }
    pub fn is_run_first_time_after_install(&self) -> bool {
        self.st.get().run_first_time_after_install
    }
    pub fn get_win_app(&self) -> Option<Rc<crate::win_app::WinApp>> {
        self.win_app.borrow().clone()
    }
    /// Appends the callback to the shutdown list and bumps the count. Returns true.
    pub fn register_shutdown_callback_function(&self, cb: ShutdownCallback) -> bool {
        self.shutdown_callbacks.borrow_mut().push(cb);
        true
    }
    /// Removes the first entry with the same function and data pointers. Returns false when none matches.
    pub fn unregister_shutdown_callback_function(&self, key: ShutdownCallbackKey) -> bool {
        let mut list = self.shutdown_callbacks.borrow_mut();
        match list.iter().position(|e| e.key == Some(key)) {
            Some(i) => {
                list.remove(i);
                true
            }
            None => false,
        }
    }
}

/// Maps each interface id to its subobject offset from the primary object: the app's own ids first, then the framework app base (0x66), the system service and the unknown (id 1), each with its offset.
/// Checked by the qi test in `tests/app_core.rs`.
pub const QI_TABLE: &[(u32, u32)] = &[
    (0xca263481, 0x00), // ApplicationInterface
    (0xe98b2f57, 0x00),
    (0x452294aa, 0x08), // MessageTarget2Interface
    (0x26ce01c0, 0x18),
    (0xc6ae7085, 0x10),
    (0x66, 0x48),       // App (FrameworkApp)
    (0x287fb697, 0x20), // SystemServiceInterface (SystemService)
    (0x01, 0x28),       // Object (Unknown)
];

/// The offset the interface lookup hands out for `iid`, if any.
pub fn qi_offset(iid: u32) -> Option<u32> {
    QI_TABLE.iter().find(|(i, _)| *i == iid).map(|(_, o)| *o)
}

/// Preference key for the frame-rate display.
pub const K_SHOW_FPS: &str = "show-fps";

/// The save-disabled quit dialog (its id pair) and the button that confirms it.
pub const QUIT_SAVE_DISABLED_DIALOG: (u32, u32) = (0x4a89_b3f2, 0x2a96_ed21);
pub const QUIT_SAVE_DISABLED_YES: u32 = 0xea57_da59;
/// `RequestQuit`'s "save before quitting?" dialog instance (173348381) and `RequestQuitFromRegion`'s
/// (1247091532); both windows have the ID 0xaa921f4f (-1433264305).
pub const QUIT_DIALOG: u32 = 0x0a55_161d;
pub const QUIT_FROM_REGION_DIALOG: u32 = 0x4a55_1b4c;
pub const QUIT_DIALOG_ID: u32 = 0xaa92_1f4f;
/// The buttons of the quit dialogs: save and quit (-1970135205), quit (-1970135195) and
/// `RequestQuitFromRegion`'s cancel (-1970135184).
pub const QUIT_BUTTON_SAVE: u32 = 0x8a92_1f5b;
pub const QUIT_BUTTON_QUIT: u32 = 0x8a92_1f65;
pub const QUIT_BUTTON_CANCEL: u32 = 0x8a92_1f70;

/// What request quit does after its dialogs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitAction {
    /// Pump both message servers, RequestSaveCity(false, Alt), post the quit.
    SaveThenQuit,
    /// Post the quit (0x29a89b05 to this+8).
    Quit,
    /// Return false.
    Cancel,
}

/// Decides the quit action. `save_disabled` is the open city's save-disabled state, `None` without a city.
/// A city whose save is disabled quits without asking, or, when `ask` is set, only if the scripted dialog returns 0xea57da59. Otherwise the button is `ask ? dialog(0x0a55161d, 0xaa921f4f) : (from_region ? 0x8a921f5b : 0x8a921f65)`: 0x8a921f5b saves and quits, 0x8a921f65 quits, anything else cancels.
pub fn request_quit_action(
    save_disabled: Option<bool>,
    ask: bool,
    from_region: bool,
    dialog: &mut dyn FnMut(u32, u32) -> u32,
) -> QuitAction {
    if save_disabled == Some(true) {
        if !ask {
            return QuitAction::Quit;
        }
        let (instance, id) = QUIT_SAVE_DISABLED_DIALOG;
        return if dialog(instance, id) == QUIT_SAVE_DISABLED_YES { QuitAction::Quit } else { QuitAction::Cancel };
    }
    let button = if ask {
        dialog(QUIT_DIALOG, QUIT_DIALOG_ID)
    } else if from_region {
        QUIT_BUTTON_SAVE
    } else {
        QUIT_BUTTON_QUIT
    };
    match button {
        QUIT_BUTTON_SAVE => QuitAction::SaveThenQuit,
        QUIT_BUTTON_QUIT => QuitAction::Quit,
        _ => QuitAction::Cancel,
    }
}

/// [`request_quit_action`] once the player has chosen whether to save: no dialog is ever shown, and
/// a city whose save is disabled is never saved.
pub fn leave_city_action(save_disabled: Option<bool>, save: bool) -> QuitAction {
    request_quit_action(save_disabled, false, save, &mut |_, _| QUIT_BUTTON_CANCEL)
}

thread_local! {
    /// Guard flag for the region quit dialog, set while it is showing (a function-local static).
    static MAC_QUIT_DIALOG_IS_SHOWING: Cell<bool> = const { Cell::new(false) };
}

/// The `ask` path of the region quit. A request while the dialog is already showing (the close box pressed again from inside the modal loop) is refused at once.
/// Otherwise the flag is set, the pause scope is made, the dialog (0x4a551b4c, 0xaa921f4f) runs, the flag is cleared and then the pause ends. Only the cancel button (0x8a921f70) refuses.
pub fn quit_from_region_confirmed<P>(pause: impl FnOnce() -> P, dialog: impl FnOnce() -> u32) -> bool {
    if MAC_QUIT_DIALOG_IS_SHOWING.with(Cell::get) {
        return false;
    }
    MAC_QUIT_DIALOG_IS_SHOWING.with(|f| f.set(true));
    let p = pause();
    let button = dialog();
    MAC_QUIT_DIALOG_IS_SHOWING.with(|f| f.set(false));
    drop(p);
    button != QUIT_BUTTON_CANCEL
}

/// Stand-in for the Mac preference read, which uses the platform defaults store. The port reads the environment variable `AVENUE_MACPREF_<key>` (`0` = false, `1` = true; anything else or unset = `default`).
pub fn mac_preferences_get_boolean(key: &str, default: bool) -> bool {
    match std::env::var(format!("AVENUE_MACPREF_{key}")).as_deref() {
        Ok("1") => true,
        Ok("0") => false,
        _ => default,
    }
}

/// CmdLine(const char*) over a cheat text: whitespace-separated tokens.
fn cmd_line(text: &str) -> framework::cmdline::CmdLine {
    framework::cmdline::CmdLine::new(text.split_whitespace().map(str::to_string).collect())
}

impl Application {
    /// The `OnIdle` timers (tests drive them with `SetElapsedTime`).
    pub fn idle_timers_for_tests(&self) -> &IdleTimers {
        &self.idle_timers
    }
    /// The nation (Init creates one; tests without Init set it here).
    pub fn set_nation_for_tests(&self, nation: Option<Rc<crate::region::nation::NationImpl>>) {
        *self.nation.borrow_mut() = nation;
    }
}

/// Runs the program at `path` and waits for it, returning its exit status when it exited, else -1.
/// Unlike the original game, this uses `std::process::Command` instead of fork and exec. The argv strings are not quoted;
/// argv[0] is the path.
fn spawn_wait(path: &str) -> i32 {
    match std::process::Command::new(path).status() {
        Ok(st) => st.code().unwrap_or(-1),
        Err(e) => e.raw_os_error().unwrap_or(-1),
    }
}

#[cfg(test)]
mod quit_tests;

#[cfg(test)]
mod leave_city_tests {
    use super::*;

    /// A choice already made saves only when the player chose to and the city allows it, and never
    /// turns into a cancel.
    #[test]
    fn leave_city_action_follows_the_choice() {
        assert_eq!(leave_city_action(Some(false), true), QuitAction::SaveThenQuit);
        assert_eq!(leave_city_action(Some(false), false), QuitAction::Quit);
        assert_eq!(leave_city_action(Some(true), true), QuitAction::Quit);
        assert_eq!(leave_city_action(Some(true), false), QuitAction::Quit);
    }
}
