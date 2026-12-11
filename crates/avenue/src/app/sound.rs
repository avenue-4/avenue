//! The audio of the app: the audio director's start and post-init steps, and the radio calls made during handler init and radio-message handling, run over the engine of the `sound` crate.
//! The `sound` crate keeps its own COM registry, resource segments and system-service list (`sound::engine`), so the four child directors (`Sound`, `SndSysMac`, `HitMan`, Freshness), their services' Init, `HitMan`'s `PreAppInit` hook and the radio part of `PostAppInit` run together in `sound::engine::boot_with`, from the audio director's `PreAppInit` hook ([`boot_engine`]: the child directors' starts and the service Inits run in the framework's pre-app-init band, before that hook). This way the sound system interface is up when the framework's post-app-init band runs the event system's Init (lowest priority).
//! The framework sees one service, [`SoundPump`], which drives the 20 ms sound timer and the radio's tick from `OnIdle`, in place of a dedicated timer thread.
//! The game-side services of `PostAppInit` (sem/scape/ambience/sound managers, listener, event handlers: av_audio) are created by [`create_game_services`].

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::sl;
use framework::cast::*;

/// SndSysInterface service ID / IID (SysServPtr<SndSysInterface, 274757586, 600755104>).
pub const SID_SND_SYS: u32 = 600755104;
pub const IID_IGZSNDSYS: u32 = 274757586;
/// SndMgrInterface service ID / IID.
pub const SID_SND_MGR: u32 = 452484091;
pub const IID_IGZSNDMGR: u32 = 989354935;
/// Message of the city view: the radio station (data1 0 = "kmay", 1 = "krgn").
pub const MSG_RADIO_STATION: u32 = <msg::RadioStation as MessageId>::ID;

thread_local! {
    static ENGINE: RefCell<Option<Rc<sound::engine::SoundEngine>>> = const { RefCell::new(None) };
}

/// The running engine, once the audio director's `PostAppInit` ran.
pub fn engine() -> Option<Rc<sound::engine::SoundEngine>> {
    ENGINE.with(|e| e.borrow().clone())
}

/// What the audio director reads from the app at `PostAppInit`.
pub struct AudioConfig {
    /// The game data directory path from the file system, with the trailing separator.
    pub data_directory: String,
    /// LanguageManagerInterface's current language.
    pub language: u32,
    /// Music on flag and music volume, as the event handler's Init reads them from the preferences.
    pub music_on: bool,
    pub music_volume: i32,
}

/// The audio director as a FrameWorkHooks (AddHook(this+8) in `OnStart`).
struct AudioHooks {
    cfg: AudioConfig,
}

impl av_base::FrameWorkHooks for AudioHooks {
    /// The boot of the sound engine (module notes; the director's own `PreAppInit` hook is empty).
    fn pre_app_init(&self) {
        boot_engine(&self.cfg);
    }
    /// Runs the audio director's post-app-init step.
    fn post_app_init(&self) {
        post_app_init(&self.cfg);
    }
}

/// Start step of the audio director: installs the pre-app-init hook, then starts the four child directors (see the module notes for where their start runs).
pub fn on_start(fw: &av_base::Framework, cfg: AudioConfig) -> bool {
    fw.add_hook(Rc::new(AudioHooks { cfg }));
    // GetCOMDllDirector()->AddDirector of each child director (their OnStart: module notes).
    for d in sound::engine::com_directors() {
        fw.com().root_director_mut().add_director(d);
    }
    true
}

/// The sound engine's boot (module notes): the child directors' `OnStart` and their services' Init
/// (`sound::engine::boot_with`), the output, and SndSys published as `SS()/SL::spSS` and
/// SndMgrImpl as the control manager's sound service, with the av_audio hooks over them.
pub fn boot_engine(cfg: &AudioConfig) -> bool {
    let mut dats = Vec::new();
    for name in ["Sound.dat", "SimCity_1.dat"] {
        let p = std::path::Path::new(&cfg.data_directory).join(name);
        if p.is_file() {
            dats.push(p);
        }
    }
    // Persist's director's AddCls(0xa079ce1b) in the game: the hit INI's [DBSegments] get the
    // port's DBSegmentDirectoryFiles, not the sound crate's stand-in.
    sound::hitman::ini::set_directory_files_class(Some(new_hit_directory_files));
    let boot = sound::engine::BootConfig {
        dat_files: dats,
        data_directory: Some(cfg.data_directory.clone()),
        // The application directory, read from the file system handle.
        app_directory: crate::app::pre_init::file_system().map(|fs| fs.app_directory()),
        language: cfg.language,
    };
    // Message server, looked up from the framework context because the engine's own service registry cannot resolve it, for the sound system's notification registration.
    if let Some(ms2) = av_iface::prelude::ctx().try_ms2_service() {
        sound::com::add_service(sound::ids::SERVICE_MESSAGESERVER2, ms2);
    }
    let eng = match sound::engine::boot_with(&boot) {
        Ok(e) => Rc::new(e),
        Err(e) => {
            framework::av_error!("audio", "sound engine boot failed: {e}");
            return false;
        }
    };
    // This exists only in Avenue: AVENUE_MUTE=1 (automated runs) skips the audio device; the mixer
    // still runs, as when the Mac has no output.
    if crate::platform::audio_output_muted() {
        framework::av_info!("audio", "AVENUE_MUTE: no audio output; the mixer still runs");
    } else {
        match sound::backend::start() {
            Ok(o) => framework::av_info!("audio", "output {} ({} ch, {} Hz)", o.device, o.channels, o.rate),
            Err(e) => framework::av_warn!("audio", "no audio output ({e}); the mixer still runs"),
        }
    }
    let ss: Rc<dyn sl::SndSysInterface> = Rc::new(sl::SndSysFace(eng.sys.clone()));
    av_iface::prelude::ctx().add_service_face_any::<dyn sl::SndSysInterface>(SID_SND_SYS, IID_IGZSNDSYS, ss.clone());
    av_win::services::set_ss(Some(ss.clone()));
    ctx().set_ss(Some(ss));
    install_sound_hooks(&eng, &cfg.data_directory);
    let mgr: Rc<dyn av_win::ctrl_mgr::SndMgrInterface> = Rc::new(SndMgrFace(eng.mgr.clone()));
    av_iface::prelude::ctx().add_service_face_any::<dyn av_win::ctrl_mgr::SndMgrInterface>(
        SID_SND_MGR,
        IID_IGZSNDMGR,
        mgr.clone(),
    );
    av_win::ctrl_mgr::set_snd_mgr_service(Some(mgr));
    ENGINE.with(|e| *e.borrow_mut() = Some(eng));
    true
}

/// Post-app-init: loads the sound INI, sets up the radio service, then (av_audio) the game's audio services, over the engine [`boot_engine`] started. Returns false when the engine did not boot.
pub fn post_app_init(cfg: &AudioConfig) -> bool {
    let Some(eng) = engine() else { return false };
    // The handler's first radio calls, made with the file system: set the radio directory to DataDirectory + "Radio/", turn radio off, and set volume 0.
    // The handler has no file-system slot, so these are made here before it exists. The rest of its radio setup (on-demand state, music on and volume after the song lists are posted) is done by the handler through its radio slot face ([`sound_slot_env::RadioSlots`]). `music_on` / `music_volume` are the same fields the handler reads.
    if let Some(r) = &eng.radio {
        r.set_radio_directory(&format!("{}{}", cfg.data_directory, sound::radio::RADIO_BASE_DIR));
        r.turn_on(false);
        r.set_volume(0);
    }
    let handler_ok = create_game_services();
    // Port guard: when the handler's Init failed (no scape manager), its radio calls did not run;
    // the radio still gets them so the music plays (the original would stay silent).
    if !handler_ok && let Some(r) = &eng.radio {
        r.set_on_demand_state(true);
        r.turn_on(cfg.music_on);
        r.set_volume(cfg.music_volume);
    }
    if let Some(fw) = ctx().try_fw() {
        // The other services the original's framework lists (census service e9d27715, 1b2ce671,
        // fbc9cd04, 1af85bfb, 1d07b39f; tick and idle 1d07b39f): passive entries, the engine
        // already ran their Init and the pump below drives them (`SoundEngine::framework_services`).
        for s in eng.framework_services() {
            let svc = super::services::hosted::Hosted::new(s.class_name, s.id, s.priority).build();
            fw.add_system_service(svc.clone());
            if s.ticks_and_idles {
                fw.add_to_tick(svc.clone());
                fw.add_to_on_idle(svc);
            }
        }
        let pump: av_base::ServiceRef =
            Rc::new(SoundPump { running: std::cell::Cell::new(false), voices: std::cell::Cell::new(0) });
        fw.add_system_service(pump.clone());
        fw.add_to_on_idle(pump);
    }
    true
}

/// Creates the game services in a fixed order: sem, scape, event handler, disaster fire, ambience, sound manager, listener. Then their Inits run: scape, ambience, sound manager, listener, sem, and the two handlers.
/// The event handler's two message targets and its sound event handler are installed in its env ([`super::sound_slot_env::HandlerTargets`]) before Init subscribes them.
/// The sem manager's Init swaps `HitMan`'s default 2D/3D sems for the game's emanation models and adds the 3D effects one. It needs the sound manager (the models' master volume), so it runs after it.
/// The results are logged; the event handler's Init result is returned.
fn create_game_services() -> bool {
    use av_audio::audio_com_director::get_audio_com_director;
    let d = get_audio_com_director();
    let sem = av_audio::audio_emanation_model::AudioSemManager::create();
    let scape = av_audio::audio_scape_manager::AudioScapeManager::create();
    let handler = av_audio::audio_event_handler::AudioEventHandler::create();
    super::sound_slot_env::AudioEventHandlerEnvFace::set_handler_targets(super::sound_slot_env::HandlerTargets {
        snd_event_handler: Some(handler.clone()),
        message_target2: Some(handler.clone()),
        message_target: Some(handler.clone()),
    });
    let handler_com = av_audio::audio_com_director::ComEventHandler::create(handler);
    let fire = av_audio::audio_event_handler_disaster_fire::AudioEventHandlerDisasterFire::create();
    let ambience = av_audio::audio_ambience_manager::AudioAmbienceManager::create();
    let sm = av_audio::audio_sound_manager::AudioSoundManager::create();
    let listener = av_audio::audio_listener::AudioListener::create();
    *d.sem_manager.borrow_mut() = Some(sem.clone());
    *d.scape_manager.borrow_mut() = Some(scape.clone());
    *d.event_handler.borrow_mut() = Some(handler_com.clone());
    *d.disaster_fire_handler.borrow_mut() = Some(fire.clone());
    *d.ambience_manager.borrow_mut() = Some(ambience.clone());
    *d.sound_manager.borrow_mut() = Some(sm.clone());
    *d.listener.borrow_mut() = Some(listener.clone());
    let scape_ok = av_iface::AudioScapeManagerInterface::init(&*scape);
    let ambience_ok = ambience.init();
    let sm_ok = sm.init();
    let listener_ok = listener.init();
    let sem_ok = sem.init();
    // The event handler, then the disaster fire handler: the interface lookup
    // and Init.
    let handler_ok = framework::init_shutdown::InitShutdown::init(&*handler_com);
    let fire_ok = framework::init_shutdown::InitShutdown::init(&*fire);
    framework::av_debug!(
        "audio",
        "PostAppInit services: scape {scape_ok}, ambience {ambience_ok}, sound manager {sm_ok}, listener {listener_ok}, sem {sem_ok}, event handler {handler_ok}, fire {fire_ok}"
    );
    handler_ok
}

/// The other crates' views of the sound system (the same underlying object) and of what the av_audio services read through the framework and SL: installed once the engine is up.
/// The `SND` library is linked here too (`av_audio::easnd_link::install`), since it is linked statically, before the event system's Init can run. Without audio the event system uses the same link, without the cpal output: `audio_aems_event_system::av_sndcodec`. The event system's other services are installed with it ([`super::sound_env::AemsServicesFace`]).
fn install_sound_hooks(eng: &sound::engine::SoundEngine, data_directory: &str) {
    let sys = eng.sys.clone();
    // `SL::spSS` (`_ZN2SL4spSSE`; the ports named it spSSE): slot 10 PostEvent. The sound
    // effects read ctx().try_ss() (set above); the emergency vehicles still take their own.
    av_automata::emergency_vehicle::set_sp_sse(Some(Rc::new(SseFace(sys.clone()))));
    av_advisors::my_sim_balloon_ui::set_snd_sys(Some(
        sys.clone() as Rc<dyn av_advisors::my_sim_balloon_ui::BalloonSndSys>
    ));
    // AudioSoundManager's SndSysInterface / SndMgrInterface (SEAM S6: the sound crate's types).
    {
        use av_audio::audio_sound_manager as sm;
        ctx().add_service_face::<dyn sm::SoundManagerSndSys>(sm::SID_SND_SYS, eng.sys.clone());
        ctx().add_service_face::<dyn sm::SoundManagerSndMgr>(sm::SID_SND_MGR, eng.mgr.clone());
    }
    super::sound_env::register_ambience_layer_snd_sys(sys.clone());
    super::sound_env::register_ambience_snd_sys(sys.clone());
    av_audio::easnd_link::install();
    av_audio::audio_event_handler::set_env(Some(Rc::new(super::sound_slot_env::AudioEventHandlerEnvFace::new(
        sys.clone(),
    ))));
    av_audio::audio_preferences::set_env(Some(Rc::new(super::sound_slot_env::AudioPrefsEnvFace::new(
        data_directory.to_string(),
    ))));
    av_audio::audio_emanation_model::set_view_utilities(Some(Rc::new(EmanationViewFace)));
}

/// `SL::spSS` as the emergency vehicle's slot 10 (`(event, a, b, c, d)`: the 64-bit arguments are
/// the registers the callee reads as 32 bits).
struct SseFace(Rc<sound::gzsound::sys::SndSys>);

impl av_automata::emergency_vehicle::SseSlots for SseFace {
    fn post(&self, event: u32, a: u32, b: i64, c: i64, d: i64) {
        self.0.post_event_data(event, a, b.trunc::<u32>(), c.trunc::<u32>(), d.trunc::<u32>());
    }
}

/// Viewport utilities as the 3D effects emanation model reads them, and the projection of points to 2D
/// viewport coordinates.
struct EmanationViewFace;

impl av_audio::audio_emanation_model::EmanationViewUtilities for EmanationViewFace {
    /// The viewport size; `[0, 0]` once `View3DShutdown` has emptied the view utilities slot.
    fn viewport_size(&self) -> [i32; 2] {
        let Some(v) = ctx().try_view_utilities() else { return [0, 0] };
        let (w, h) = v.view_size();
        [w, h]
    }
    /// Projects `p` to viewport coordinates; leaves it unchanged once the view has shut down.
    fn project_point_to_viewport_coordinates_2d(&self, p: &mut [f32; 3]) {
        let Some(v) = ctx().try_view_utilities() else { return };
        crate::view_utilities::with_view_utilities(&v, |u| u.project_point_to_viewport_coordinates_2d(p));
    }
}

/// Handles the radio message for a station change: data1 0 = "kmay", 1 = "krgn", other values do nothing. The fade is data2 when present, else the default fade-out time.
pub fn handle_radio_station(station_index: u32, fade_ms: u32) {
    let Some(r) = engine().and_then(|e| e.radio.clone()) else { return };
    match station_index {
        0 => {
            sound::radio::director::set_radio_station(&r, "kmay", fade_ms, true);
        }
        1 => {
            sound::radio::director::set_radio_station(&r, "krgn", fade_ms, true);
        }
        _ => {}
    }
}

/// Voices the mixer is playing (radio, `HitMan` channels): the boot test's evidence of sound.
pub fn playing_voices() -> usize {
    sound::backend::mixer().playing_count()
}

/// The sound manager as seen by the control manager's sound interface, wrapping `SndMgrImpl`.
struct SndMgrFace(Rc<sound::gzsound::mgr::SndMgrImpl>);

impl av_win::ctrl_mgr::SndMgrInterface for SndMgrFace {
    framework::delegate! { to self.0;
        fn set_system_snd_vol(&self, vol: i32);
        fn get_system_snd_vol(&self) -> i32;
        fn system_snd_id(&self, index: i32) -> u32;
        fn set_system_snd_id(&self, index: i32, id: u32);
    }
}

/// The framework's view of the sound engine (module notes): SndSys's ID and priority, `OnIdle`
/// pumps the engine.
struct SoundPump {
    running: std::cell::Cell<bool>,
    voices: std::cell::Cell<usize>,
}

impl av_base::Service for SoundPump {
    fn service_id(&self) -> u32 {
        SID_SND_SYS
    }
    fn set_service_id(&self, _id: u32) {}
    fn service_priority(&self) -> i32 {
        500000
    }
    fn service_tick_priority(&self) -> i32 {
        500000
    }
    fn is_service_running(&self) -> bool {
        self.running.get()
    }
    fn set_service_running(&self, running: bool) {
        self.running.set(running);
    }
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        if let Some(e) = ENGINE.with(|e| e.borrow_mut().take()) {
            e.shutdown();
        }
        true
    }
    fn on_tick(&self, _n: u32) -> bool {
        true
    }
    fn on_idle(&self, _n: u32) -> bool {
        if let Some(e) = engine() {
            e.pump();
            // This diagnostic exists only in Avenue: it logs the mixer's voice count when it
            // changes.
            let n = playing_voices();
            if n != self.voices.replace(n) {
                framework::av_debug!("audio", "playing voices: {n}");
            }
        }
        true
    }
}

/// DBSegmentDirectoryFiles (CLSID 0xa079ce1b, [`crate::db_sdf_segment`]) as the sound crate's
/// COM object: what cHitIniFile's [`DBSegments`] entries create (COM()->GetClassObject).
struct HitDirectoryFiles {
    seg: Rc<crate::db_sdf_segment::DBSegmentDirectoryFiles>,
}

/// The factory [`post_app_init`] installs for CLSID 0xa079ce1b in the sound crate's COM.
fn new_hit_directory_files() -> Rc<dyn framework::Object> {
    let seg = crate::db_sdf_segment::DBSegmentDirectoryFiles::new();
    Rc::new(HitDirectoryFiles { seg })
}

/// The segment face cHitIniFile asks for.
fn hit_directory_files_face(s: &Rc<HitDirectoryFiles>) -> framework::DynObj {
    sound::hitman::ini::directory_files_iface(s.clone() as Rc<dyn sound::hitman::ini::HitDirectoryFilesSegment>)
}

impl framework::Object for HitDirectoryFiles {
    // Segment directory the interface lookup: supports the persist-segment interface (both IIDs the hit-ini loader asks for) and the unknown interface.
    framework::interfaces! { HitDirectoryFiles {
        id sound::hitman::IID_IGZPERSISTDBSEGMENT => hit_directory_files_face,
        id sound::hitman::IID_IGZPERSISTDBSEGMENT_2 => hit_directory_files_face,
        id sound::ids::IID_IGZUNKNOWN => hit_directory_files_face,
    } }
}

impl sound::hitman::ini::HitDirectoryFilesSegment for HitDirectoryFiles {
    fn as_unknown(self: Rc<Self>) -> Rc<dyn framework::Object> {
        self
    }
    /// Sets the two allowed-ID-positions flags.
    fn set_allowed_id_positions(&self, a: bool, b: bool) {
        self.seg.set_allowed_id_positions_flags(a, b);
    }
    /// Sets whether text is allowed as a key.
    fn set_allow_text_as_key(&self, b: bool) {
        self.seg.set_allow_text_as_key(b);
    }
    /// Registers the extension association for a resource type in the extension map.
    fn add_extension_association(&self, t: u32, ext: &str) -> bool {
        self.seg.add_extension_association(t, ext)
    }
    /// Initialises the segment with the given id, path and create flag.
    fn init(&self, id: u32, path: &str, create: bool) -> bool {
        self.seg.init_with_path(id, Some(&av_iface::EngineString::from_str(path)), create)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sound::hitman::ini::directory_files_segment;

    #[test]
    fn hit_directory_files_wraps_the_port_segment() {
        let unk = new_hit_directory_files();
        assert!(unk.clone().by_id(0xdead_beef).is_none());
        let seg = unk.clone().by_id(sound::hitman::IID_IGZPERSISTDBSEGMENT).and_then(directory_files_segment).unwrap();
        let again =
            unk.clone().by_id(sound::hitman::IID_IGZPERSISTDBSEGMENT_2).and_then(directory_files_segment).unwrap();
        assert!(Rc::ptr_eq(&seg, &again));
        seg.set_allowed_id_positions(true, true);
        seg.set_allow_text_as_key(true);
        assert!(seg.add_extension_association(0x2026_960b, "xa"));
        // A missing directory makes init fail, since opening the segment needs it, and the segment is shut down.
        assert!(!seg.init(0x10, "/no/such/hit/dir", true));
        let dir = std::env::temp_dir().join(format!("sc4_hitdirfiles_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let unk2 = new_hit_directory_files();
        let seg2 = unk2.clone().by_id(1).and_then(directory_files_segment).unwrap();
        assert!(seg2.init(0x11, &dir.to_string_lossy(), true));
        assert!(seg2.clone().as_unknown().by_id(1).is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Behaviour: with no view utilities (the slot `View3DShutdown` empties when a city or the
    /// process closes), the emanation model's viewport is `[0, 0]` and projecting a point leaves it
    /// unchanged. Why: the audio emanation model still ticked after the view shut down, and reading
    /// the empty slot panicked at exit.
    #[test]
    fn emanation_view_without_view_utilities_is_empty() {
        use av_audio::audio_emanation_model::EmanationViewUtilities;
        use av_iface::prelude::{Ctx, enter};
        let _ctx = enter(Rc::new(Ctx::new()));
        assert!(ctx().try_view_utilities().is_none(), "the view is shut down");
        assert_eq!(EmanationViewFace.viewport_size(), [0, 0]);
        let mut p = [1.0, 2.0, 3.0];
        EmanationViewFace.project_point_to_viewport_coordinates_2d(&mut p);
        assert_eq!(p, [1.0, 2.0, 3.0], "left unchanged");
    }
}
