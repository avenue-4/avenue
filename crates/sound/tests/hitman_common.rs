#![allow(dead_code, reason = "shared by several test binaries; each uses a subset")]
//! Shared test harness for the `HitMan` tests (included with `#[path]`).
//!
//! Boots `Sound` (sound system + manager), a fake renderer (`GetSound` needs
//! one), fake playable sounds registered as Snd / Snd3D (they log
//! what the VM does to them), and `HitMan` (director `AddCls`, `OnStart`, Init,
//! `PreAppInit`), with a manual clock and a logging flow-error handler that
//! then runs the original handler.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use sound::com::{self, Object};
use sound::gzsound::mgr::SndMgrImpl;
use sound::gzsound::sys::SndSys;
use sound::hitman::hitman::{HitMan, handle_track_flow_control_error};
use sound::hitman::track::HitTrackPlayer;
use sound::ids;
use sound::interfaces::*;
use sound::{clock, resources};

thread_local! {
    pub static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    pub static ERRORS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    pub static SOUNDS: RefCell<Vec<Rc<FakeSnd>>> = const { RefCell::new(Vec::new()) };
}

pub fn log(s: String) {
    LOG.with(|l| l.borrow_mut().push(s));
}
pub fn take_log() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}
pub fn take_errors() -> Vec<String> {
    ERRORS.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

/// Logs the error, then the original handler (Kill + `SetErrorCondition`).
pub fn logging_handler(track: &Rc<HitTrackPlayer>, msg: &str) {
    ERRORS.with(|e| e.borrow_mut().push(format!("track {:08x}: {}", track.get_id_value(), msg.trim_end())));
    handle_track_flow_control_error(track, msg);
}

trait TrackId {
    fn get_id_value(&self) -> u32;
}
impl TrackId for Rc<HitTrackPlayer> {
    fn get_id_value(&self) -> u32 {
        SndInterface::get_id(self.as_ref())
    }
}

/// A playable sound that logs its calls. `is_playing` stays true after
/// Play until Stop/Kill (the Mac Snd even never clears it).
pub struct FakeSnd {
    me: Weak<FakeSnd>,
    pub is3d: bool,
    pub playing: Cell<bool>,
    pub paused: Cell<bool>,
    pub loaded: Cell<bool>,
    pub volume: Cell<i32>,
    pub pan: Cell<i32>,
    pub freq: Cell<i32>,
    pub id: Cell<u32>,
    pub plays: Cell<u32>,
    pub data_source: RefCell<Option<Rc<dyn SndDataSource>>>,
}

impl FakeSnd {
    pub fn new(is3d: bool) -> Rc<Self> {
        let s = Rc::new_cyclic(|me| FakeSnd {
            me: me.clone(),
            is3d,
            playing: Cell::new(false),
            paused: Cell::new(false),
            loaded: Cell::new(false),
            volume: Cell::new(1024),
            pan: Cell::new(512),
            freq: Cell::new(22050),
            id: Cell::new(0),
            plays: Cell::new(0),
            data_source: RefCell::new(None),
        });
        SOUNDS.with(|v| v.borrow_mut().push(s.clone()));
        s
    }
    fn tag(&self) -> String {
        match self.data_source.borrow().as_ref() {
            Some(ds) => {
                let k = ds.get_key();
                format!("{:08x}", k.instance_id)
            }
            None => "--------".to_string(),
        }
    }
}

impl Object for FakeSnd {
    framework::interfaces! { FakeSnd {
        dyn SndInterface,
        dyn SndDataSourceHolder,
        id ids::IID_IGZSND3D => |s| s.is3d.then(|| framework::answer!(dyn Snd3D, s.clone())),
    } }
}

impl SndDataSourceHolder for FakeSnd {
    fn set_data_source(&self, ds: Option<Rc<dyn SndDataSource>>, _s: SndStreamingType) -> bool {
        *self.data_source.borrow_mut() = ds;
        true
    }
    fn get_data_source(&self) -> Option<Rc<dyn SndDataSource>> {
        self.data_source.borrow().clone()
    }
}

impl SndInterface for FakeSnd {
    fn query_snd3d(self: Rc<Self>) -> Option<Rc<dyn Snd3D>> {
        if self.is3d { Some(self) } else { None }
    }
    fn query_data_source_holder(self: Rc<Self>) -> Option<Rc<dyn SndDataSourceHolder>> {
        Some(self)
    }
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn play(&self, volume: i32, looped: bool, _dup: SndDup) -> bool {
        self.playing.set(true);
        self.plays.set(self.plays.get() + 1);
        log(format!(
            "play {} vol {} loop {} freq {} pan {}",
            self.tag(),
            volume,
            looped,
            self.freq.get(),
            self.pan.get()
        ));
        true
    }
    fn play_args(&self, a: i32, _b: i32, _c: i32, _d: i32) -> bool {
        self.play(a, false, 1)
    }
    fn is_playing(&self) -> bool {
        self.playing.get()
    }
    fn stop(&self) -> bool {
        if self.playing.get() {
            log(format!("stop {}", self.tag()));
        }
        self.playing.set(false);
        true
    }
    fn kill(&self) -> bool {
        if self.playing.get() {
            log(format!("kill {}", self.tag()));
        }
        self.playing.set(false);
        true
    }
    fn stop_all_instances(&self) -> bool {
        false
    }
    fn get_use_count(&self) -> i32 {
        0
    }
    fn get_id(&self) -> u32 {
        self.id.get()
    }
    fn set_id(&self, id: u32) {
        self.id.set(id);
    }
    fn load(&self) -> bool {
        self.loaded.set(true);
        true
    }
    fn unload(&self) -> bool {
        self.loaded.set(false);
        true
    }
    fn is_loaded(&self) -> bool {
        self.loaded.get()
    }
    fn pause(&self, _b: bool) -> bool {
        self.paused.set(true);
        true
    }
    fn unpause(&self) -> bool {
        self.paused.set(false);
        true
    }
    fn is_paused(&self) -> bool {
        self.paused.get()
    }
    fn get_volume(&self) -> i32 {
        self.volume.get()
    }
    fn set_volume(&self, v: i32) -> bool {
        self.volume.set(v);
        true
    }
    fn fade_volume(&self, _f: i32, _t: i32, _ms: u32, _e: bool) -> bool {
        false
    }
    fn is_fading(&self) -> bool {
        false
    }
    fn get_pan(&self) -> i32 {
        self.pan.get()
    }
    fn set_pan(&self, p: i32) -> bool {
        self.pan.set(p);
        true
    }
    fn get_frequency(&self) -> i32 {
        self.freq.get()
    }
    fn set_frequency(&self, f: i32) -> bool {
        self.freq.set(f);
        true
    }
    fn get_original_frequency(&self) -> i32 {
        22050
    }
    fn set_effects_type(&self, _t: i32, _x: u32) -> bool {
        false
    }
    fn set_effects_level(&self, _l: i32, _x: u32) -> bool {
        false
    }
    fn get_sound_priority(&self) -> i32 {
        0
    }
    fn set_sound_priority(&self, _p: i32) {}
    fn set_name(&self, _n: &str) -> bool {
        false
    }
    fn get_name(&self) -> Option<String> {
        None
    }
    fn set_sound_file(&self, _p: &str, _s: SndStreamingType) -> bool {
        false
    }
}

impl Snd3D for FakeSnd {
    fn as_igzsnd(self: Rc<Self>) -> Option<Rc<dyn SndInterface>> {
        Some(self)
    }
    fn get_position(&self, _x: &mut f32, _y: &mut f32, _z: &mut f32) {}
    fn set_position(&self, _x: f32, _y: f32, _z: f32) -> bool {
        true
    }
    fn get_velocity(&self, _x: &mut f32, _y: &mut f32, _z: &mut f32) {}
    fn set_velocity(&self, _x: f32, _y: f32, _z: f32) -> bool {
        true
    }
    fn get_all(&self, _a: &mut f32, _b: &mut f32, _c: &mut f32, _d: &mut f32, _e: &mut f32, _f: &mut f32) {}
    fn set_all(&self, _a: f32, _b: f32, _c: f32, _d: f32, _e: f32, _f: f32) -> bool {
        true
    }
    fn set_power(&self, _p: u32) {}
    fn get_minimum_distance(&self, _d: &mut f32) {}
    fn set_minimum_distance(&self, _d: f32) -> bool {
        true
    }
    fn get_maximum_distance(&self, _d: &mut f32) {}
    fn set_maximum_distance(&self, _d: f32) -> bool {
        true
    }
    fn set_head_relative(&self, _b: bool) -> bool {
        true
    }
    fn get_head_relative(&self) -> bool {
        false
    }
}

/// A renderer that does nothing; the sound manager's sound lookup requires one.
pub struct FakeRenderer {
    me: Weak<FakeRenderer>,
}
impl Object for FakeRenderer {
    framework::interfaces! { FakeRenderer {
        dyn SndRenderer,
    } }
}
impl SndRenderer for FakeRenderer {
    fn set_master_volume(&self, v: i32) -> i32 {
        v
    }
    fn get_master_volume(&self) -> i32 {
        1024
    }
    fn pause(&self, _b: bool) -> bool {
        true
    }
    fn unpause(&self) -> bool {
        true
    }
    fn is_paused(&self) -> bool {
        false
    }
}

pub struct Env {
    pub sys: Rc<SndSys>,
    pub mgr: Rc<SndMgrImpl>,
    pub hm: Rc<HitMan>,
}

/// Boots everything on this thread (manual clock at 0).
pub fn setup() -> Env {
    com::reset_thread_registries();
    resources::reset();
    sound::hitman::ini::reset_static_state();
    LOG.with(|l| l.borrow_mut().clear());
    ERRORS.with(|l| l.borrow_mut().clear());
    SOUNDS.with(|l| l.borrow_mut().clear());
    clock::set_manual(0);
    sound::hitres::install();
    sound::gzsound::director::add_classes();
    sound::gzsound::director::on_start();
    let sys = com::snd_sys().expect("sys");
    let mgr = com::snd_mgr().expect("mgr");
    sys.init();
    mgr.init();
    // Sets up the global property cache instance after app initialisation.
    sound::gzsound::director::post_app_init();
    let r: Rc<dyn SndRenderer> = Rc::new_cyclic(|me| FakeRenderer { me: me.clone() });
    sys.register_renderer(r);
    com::register::<dyn SndInterface>(ids::CLSID_GZSND, || FakeSnd::new(false) as Rc<dyn SndInterface>);
    com::register::<dyn SndInterface>(ids::CLSID_GZSND3D, || FakeSnd::new(true) as Rc<dyn SndInterface>);
    mgr.set_default_snd_data_source_player_2d_class_id(ids::CLSID_GZSND);
    mgr.set_default_snd_data_source_player_3d_class_id(ids::CLSID_GZSND3D);
    sound::hitman::director::add_classes();
    sound::hitman::director::on_start();
    sound::hitman::ini::register_persist_stand_ins();
    let hm = sound::hitman::hm().expect("hitman");
    hm.init();
    sound::hitman::director::pre_app_init();
    hm.seed_random(12345);
    hm.set_track_flow_error_handler(logging_handler);
    Env { sys, mgr, hm }
}

/// `n` sound-system ticks of `ms` each (the 20 ms callback).
pub fn run_ticks(env: &Env, n: u32, ms: u64) {
    for _ in 0..n {
        clock::advance(ms);
        env.sys.pump();
    }
}

/// Registers the game's .dat files; `None` when the game is absent.
pub fn load_game_data() -> Option<()> {
    let dir = sound::testdata::game_dir().or_else(|| sound::testdata::skip("GameData"))?;
    resources::add_dat_file(&dir.join("Sound.dat")).ok()?;
    resources::add_dat_file(&dir.join("SimCity_1.dat")).ok()?;
    Some(())
}
