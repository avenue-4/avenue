//! The audio preferences dialog. This part covers the lifecycle, loading the playlists and the
//! tuner from the instances, building the dialog, and the static queries (volume, exclusion,
//! music enabled).
//! `DoWinProcMessage`, `HandleControlMessage`, `SetDefaultMusicListPreferences` and the static
//! init/dtor of the module are implemented separately.
//! The windows, window manager, resource manager and instances are passed as [`ComObj`], one call per
//! method, with the method's number as the parameter. This keeps the order and arguments of each call
//! fixed, which is what the behaviour comparison checks, because the av-win/av-lib crates do not yet
//! expose these interfaces. Global services come through [`AudioPrefsEnv`] ([`set_env`]).
//! The preferences block is raw bytes in avenue. Only the 0x68-byte `AudioPreferences` at prefs + 4
//! matters here, and the positions below are relative to it (prefs + 0x4a is audio + 0x46).

use av_api::msg::{self, MessageId};
use framework::cast::*;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::thread_state::THREAD_STATE;
use framework::message2::{Message2, StandardMessage};

// ---------------------------------------------------------------------------------------------
// IDs and constants (from the binary)
// ---------------------------------------------------------------------------------------------

/// The `Object` interface id, as matched by the interface lookup.
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;
/// The `WinProcInterface` interface id, as matched by the interface lookup.
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;

/// First button ID of each mode (region, mayor).
pub const BASE_CONTROL_ID: [u32; 2] = [0x2a5b_a8a7, 0x3a5b_a8a7];
/// Base directory for radio stations: "Radio" + '/' + "Stations" + '/'.
pub const RADIO_STATION_BASE_DIR: &str = "Radio/Stations/";
/// Radio music directory for region mode: "Region" + '/' + "Music" + '/'.
pub const RADIO_DIR_REGION_MODE: &str = "Region/Music/";
/// Radio music directory for mayor mode: "Mayor" + '/' + "Music" + '/'.
pub const RADIO_DIR_MAYOR_MODE: &str = "Mayor/Music/";

/// Group id of the music name strings, looked up per instance.
pub const SONG_STRING_GROUP: u32 = 0x8a63_5d24;
/// Type/group of the exemplars (l104.f0 = 0xca25875d6534284a: type 0x6534284a, group 0xca25875d).
pub const EXEMPLAR_TYPE: u32 = 0x6534_284a;
pub const EXEMPLAR_GROUP: u32 = 0xca25_875d;
/// IID requested from the RM (GetResource(key, 0xa52160f5, ...)).
pub const IID_EXEMPLAR: u32 = 0xa521_60f5;
/// Instance of the tuner's instance (`ReadTunerVariables`, 0x6a359c5d).
pub const TUNER_EXEMPLAR_INSTANCE: u32 = 0x6a35_9c5d;
/// Properties read by `ReadTunerVariables` (0x4a7cb3bb..0x4a7cb3bf).
pub const PROP_MIN_SOUND_VOLUME: u32 = 0x4a7c_b3bb;
pub const PROP_MAX_MUSIC_VOLUME: u32 = 0x4a7c_b3bc;
pub const PROP_MAX_SOUND_VOLUME: u32 = 0x4a7c_b3bd;
pub const PROP_FADE_OUT_TIME_MS: u32 = 0x4a7c_b3bf;
/// Number of per-song enabled flags in each mode's preferences block.
pub const SONG_FLAG_COUNT: usize = 30;

/// First playlist property (v6 - 1973519536 = 0x8a5e7b50 + v6, v6 < 30).
pub const PROP_PLAYLIST_BASE: u32 = 0x8a5e_7b50;
/// Messages the dialog posts (_`PostEventMessage`).
pub const MSG_AUDIO_PREFS_CLOSED: u32 = <msg::RadioOnDemand as MessageId>::ID;
pub const MSG_AUDIO_PREFS_CHANGED: u32 = <msg::AudioPrefsChanged as MessageId>::ID;
/// Message of the exclusion list (`UpdateExclusionList`, 0x0a611b34).
pub const MSG_EXCLUSION_LIST: u32 = <msg::ExclusionList as MessageId>::ID;

// ---------------------------------------------------------------------------------------------
// Per-slot calls
// ---------------------------------------------------------------------------------------------

/// An argument of a per-slot call.
#[derive(Clone)]
pub enum VArg {
    /// Integer or bool.
    I(u64),
    /// Interface pointer (may be null).
    Obj(Option<Rc<dyn ComObj>>),
    /// The win proc itself (`this`).
    Me,
    /// Text (the original's char*; the length goes in the next argument).
    Str(String),
    /// Mensagem (Message2*).
    Msg(Rc<StandardMessage>),
    /// Output parameter (address on the original's stack).
    Out,
}

/// What a slot returns: `i` is the return value, `obj` the returned interface pointer (either the return value or an output parameter), and `words` a vector of u32 words (the selected cell).
#[derive(Clone, Default)]
pub struct VRet {
    pub i: u64,
    pub obj: Option<Rc<dyn ComObj>>,
    pub words: Vec<u32>,
    /// Text returned in a string output parameter.
    pub text: Option<String>,
}

impl VRet {
    /// The `al` (bool return).
    pub fn b(&self) -> bool {
        self.i.trunc::<u8>() != 0
    }
}

/// A COM object of the original as seen through the vtable slots (see the module doc).
pub trait ComObj: Any {
    /// `(*this)->f<off>(this, args...)`.
    fn vcall(&self, off: u16, args: &[VArg]) -> VRet;
    /// The `Window` window behind a window slot object (the dialog's own controls); None for the
    /// other objects.
    fn window(&self) -> Option<av_win::win::WinRef> {
        None
    }
    /// The same window as its WinInterface face (`AsWin()`, slot object of IID 0x22ba0121); None
    /// for the objects that are not windows.
    fn as_igz_win_face(&self) -> Option<Rc<dyn ComObj>> {
        None
    }
}

/// `(*obj)->f10(obj)`: Release.
fn release(o: &Rc<dyn ComObj>) {
    o.vcall(0x10, &[]);
}

/// The global services these functions use (see the module doc).
pub trait AudioPrefsEnv {
    /// The window manager service the dialog runs its modal loop in; `None` when it is not registered.
    fn win_mgr(&self) -> Option<Rc<dyn ComObj>>;
    /// The sound system service; `None` when it is not registered (no sound engine).
    fn sound_system(&self) -> Option<Rc<dyn ComObj>>;
    /// The radio service; `None` when it is not registered (no sound engine, or one without a radio).
    fn radio_service(&self) -> Option<Rc<dyn ComObj>>;
    /// `SL::spMS2` (MessageServer2Interface).
    fn ms2(&self) -> Option<Rc<dyn ComObj>>;
    /// `SL::spRM` (PersistResourceManagerInterface).
    fn rm(&self) -> Option<Rc<dyn ComObj>>;
    /// `SL::spWinLocationSaver`.
    fn win_location_saver(&self) -> Option<Rc<dyn ComObj>>;
    /// `SL::spSC4->f198(&str, -1)`: the game's data directory.
    fn data_dir(&self) -> String;
    /// `SL::spPreferences`, the audio part (prefs+4).
    fn audio_prefs(&self) -> Rc<RefCell<AudioPreferences>>;
    /// `GS()` (GraphicSystemInterface).
    fn gs(&self) -> Rc<dyn ComObj>;
    /// `cSLString(group, instance, true)`: the localized string text.
    fn sl_string(&self, group: u32, instance: u32) -> String;
    /// Checks whether the file at `path` exists.
    fn file_exists(&self, path: &str) -> bool;
    /// `cSLBuffer(key, 1, 0)` and its field +8 (the image the buttons receive).
    fn sl_buffer_image(&self, ty: u32, group: u32, instance: u32) -> u64;
    /// `new WinBtn()` (640 bytes).
    fn new_win_btn(&self) -> Rc<dyn ComObj>;
    /// `cSCPropertyHelp::GetPropertyValue(holder, id, u32&)`.
    fn get_property_u32(&self, holder: &Rc<dyn ComObj>, id: u32, out: &mut u32) -> bool;
    /// Creates a window from the script entry `key`, under `parent`, with `id`, requesting interface `iid` into `ppv`.
    fn create_window_from_script(
        &self,
        ty: u32,
        group: u32,
        instance: u32,
        parent: Option<&Rc<dyn ComObj>>,
        id: u32,
        iid: u32,
    ) -> Option<Rc<dyn ComObj>>;
    /// Sets the pause state of graphics, animation, simulation and clock. The auto-pause guard uses it both when it is created and when it is dropped.
    fn game_pause(&self, on: bool, graphics: bool, animation: bool, simulation: bool, clock: bool);
    /// `SL::spSS` (the UI sound; `HandleControlMessage` 0x8a550c56). `None`: null global.
    fn ss(&self) -> Option<Rc<dyn ComObj>> {
        None
    }
    /// The main game service as seen by the slots (`SavePreferences`). `None`: null global.
    fn sc4(&self) -> Option<Rc<dyn ComObj>> {
        None
    }
    /// Writes the shared audio block back into the preferences record now. In the original game the
    /// audio block points straight into the record, so every edit is already there. Unlike that, an
    /// environment that hands out a copy ([`audio_prefs`](Self::audio_prefs)) flushes it here, so
    /// Cancel's restore and OK's `SavePreferences` see the record the original would.
    fn commit_audio_prefs(&self) {}
}

thread_local! {
    static ENV: RefCell<Option<Rc<dyn AudioPrefsEnv>>> = const { RefCell::new(None) };
}

/// Installs the services (what `SL::On`* and the framework do in the original).
pub fn set_env(env: Option<Rc<dyn AudioPrefsEnv>>) {
    ENV.with(|e| *e.borrow_mut() = env);
}

fn env() -> Rc<dyn AudioPrefsEnv> {
    ENV.with(|e| e.borrow().clone()).expect("AudioPrefsEnv not installed (set_env)")
}

/// The shared audio block of the preferences record, so that other audio classes reading the record see the same data.
pub fn audio_prefs() -> Rc<RefCell<AudioPreferences>> {
    env().audio_prefs()
}

// ---------------------------------------------------------------------------------------------
// AudioPreferences (0x68 bytes at prefs+4)
// ---------------------------------------------------------------------------------------------

/// `AudioPreferences`: the bytes as the original leaves them. Offsets relative to its start.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AudioPreferences {
    pub raw: [u8; 0x68],
}

impl Default for AudioPreferences {
    /// Default audio preferences: byte 0 is 1; the u32 fields after it are {1024, 800, 1, 0, 1, 1, 1, 1};
    /// the bytes after those up to the iTunes byte are 0; the two bytes after the iTunes byte are 1;
    /// 30 bytes from `MAYOR_ENABLED` are set to 1; 30 bytes from `REGION_ENABLED` are set to 1.
    fn default() -> Self {
        let mut a = [0u8; 0x68];
        a[0] = 1;
        for (i, v) in [1024u32, 800, 1, 0, 1, 1, 1, 1].into_iter().enumerate() {
            a[4 + 4 * i..8 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        a[0x65] = 1;
        a[0x66] = 1;
        a[0x28..0x28 + 30].fill(1);
        a[0x46..0x46 + 30].fill(1);
        Self { raw: a }
    }
}

impl AudioPreferences {
    pub fn u32_at(&self, off: usize) -> u32 {
        u32::from_le_bytes(self.raw[off..off + 4].try_into().unwrap())
    }
    pub fn set_u32(&mut self, off: usize, v: u32) {
        self.raw[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    /// The iTunes mode.
    pub fn itunes(&self) -> bool {
        self.raw[off::ITUNES] != 0
    }
}

/// Offsets in `AudioPreferences` that this task uses (original: prefs+4+off).
pub mod off {
    /// Sound on (`UpdateSoundSys` `f20->f4`).
    pub const SOUND_ON: usize = 0x0;
    /// The volumes that `UpdateSoundSys` reads (`f20->f8`, `fc`, `f10`).
    pub const VOLUME_A: usize = 0x4;
    pub const VOLUME_B: usize = 0x8;
    pub const VOLUME_C: usize = 0xc;
    /// Music enabled in mayor mode (30 bytes, starting at `MAYOR_ENABLED`).
    pub const MAYOR_ENABLED: usize = 0x28;
    /// Music enabled in region mode (30 bytes, starting at `REGION_ENABLED`).
    pub const REGION_ENABLED: usize = 0x46;
    /// The iTunes mode (`ITUNES`).
    pub const ITUNES: usize = 0x64;
}

// ---------------------------------------------------------------------------------------------
// Static state
// ---------------------------------------------------------------------------------------------

/// One playlist entry read from the exemplar, 16 bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct PlaylistEntry {
    /// +0 control ID (sBaseControlID[mode] + index).
    pub control_id: u32,
    /// +4 instance (group 0x8a635d24) of the file name: `AudioFileExists`, `UpdateExclusionList` and
    /// `IsSongEnabled` use it. It comes from the second u32 of the property.
    pub file_instance: u32,
    /// +8 instance of the list label (`InsertMusicList`). It comes from the first u32.
    pub label_instance: u32,
    /// The last u32 of the entry (stays 1 when the property has only 2).
    pub third: u32,
}

/// One element of sAudioModeData (0x68 bytes; 0 = region, 1 = mayor).
#[derive(Clone, Debug, Default)]
pub struct AudioModeData {
    /// Set by `StaticInit` to 0xaa5fc8d500000000 / 0x2a5fc8dd00000001.
    pub mode: u64,
    /// A list of playlist entries.
    pub playlist: Vec<PlaylistEntry>,
    /// The instance of the playlist's instance.
    pub exemplar_instance: u32,
    /// A list of strings: the entries that are excluded.
    pub exclusion: Rc<RefCell<Vec<String>>>,
    /// A string: the music directory.
    pub dir: String,
}

/// The tuning limits read from the tuner exemplar (the thread's copy of the original's statics).
#[derive(Clone, Copy)]
struct TunerVars {
    min_sound_volume: u32,
    max_music_volume: u32,
    max_sound_volume: u32,
    fade_out_time_ms: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<TunerVars>();
};

thread_local! {
    /// Defaults: sound volume from 0, music and sound volume up to 1024, 4000 ms fade-out.
    static TUNER: Cell<TunerVars> = const {
        Cell::new(TunerVars { min_sound_volume: 0, max_music_volume: 1024, max_sound_volume: 1024, fade_out_time_ms: 4000 })
    };
}

fn tuner() -> TunerVars {
    TUNER.get()
}

/// Os limites: (kMinSoundVolume, kMaxMusicVolume, kMaxSoundVolume, kFadeOutTimeMs, kMinMusicVolume).
pub fn tuner_vars() -> (u32, u32, u32, u32, u32) {
    let t = tuner();
    (
        t.min_sound_volume,
        t.max_music_volume,
        t.max_sound_volume,
        t.fade_out_time_ms,
        THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.min_music_volume)),
    )
}

/// Writes the limits (the order of [`tuner_vars`]).
pub fn set_tuner_vars(min_sound: u32, max_music: u32, max_sound: u32, fade: u32, min_music: u32) {
    TUNER.set(TunerVars {
        min_sound_volume: min_sound,
        max_music_volume: max_music,
        max_sound_volume: max_sound,
        fade_out_time_ms: fade,
    });
    THREAD_STATE.with(|tls| tls.min_music_volume.set(min_music));
}

pub fn displayed() -> bool {
    THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.displayed))
}
pub fn set_displayed(v: bool) {
    THREAD_STATE.with(|tls| tls.displayed.set(v));
}
pub fn static_initialized() -> bool {
    THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.static_initialized))
}
pub fn set_static_initialized(v: bool) {
    THREAD_STATE.with(|tls| tls.static_initialized.set(v));
}
/// Acesso a sAudioModeData.
pub fn with_audio_mode_data<R>(f: impl FnOnce(&mut [AudioModeData; 2]) -> R) -> R {
    THREAD_STATE.with(|tls| f(&mut tls.audio_mode_data.borrow_mut()))
}

/// Audio mode selector (index into the per-mode data).
pub type AudioMode = u32;
pub const AUDIO_MODE_REGION: AudioMode = 0;
pub const AUDIO_MODE_MAYOR: AudioMode = 1;

/// Audio type: 0 is effects, any other value is music.
pub type AudioType = u32;

// ---------------------------------------------------------------------------------------------
// A classe
// ---------------------------------------------------------------------------------------------

thread_local! {
    /// The dialog that `VArg::Me` stands for in ShowDialog's SetWinProc(this). Unlike the original
    /// game, `VArg::Me` carries no reference, so the slot object finds the win proc here.
    static ME_WIN_PROC: RefCell<Weak<AudioPreferencesWinProc>> = const { RefCell::new(Weak::new()) };
}

/// The win proc of the last `ShowDialog`'s SetWinProc(this) (see `ME_WIN_PROC`).
pub fn me_win_proc() -> Option<Rc<AudioPreferencesWinProc>> {
    ME_WIN_PROC.with(|m| m.borrow().upgrade())
}

/// AudioPreferencesWinProc (sizeof 0x98).
pub struct AudioPreferencesWinProc {
    me: Weak<AudioPreferencesWinProc>,
    /// A window interface with iid 0x5386d516.
    pub script_window: RefCell<Option<Rc<dyn ComObj>>>,
    /// A grid control with iid 0xdaa6b9be.
    pub music_list_grid: RefCell<Option<Rc<dyn ComObj>>>,
    /// Plain-data state; never borrowed across a call out of this object.
    st: RefCell<WinProcState>,
    /// The audio part of the preferences record.
    pub audio_prefs: RefCell<Option<Rc<RefCell<AudioPreferences>>>>,
    /// A working copy of the `AudioPreferences`.
    pub prefs: RefCell<AudioPreferences>,
}

/// The plain-data state of the preferences dialog's win proc.
#[derive(Clone, Copy, Default)]
struct WinProcState {
    /// Set when a change happened (`EndDialog` posts `MSG_AUDIO_PREFS_CLOSED`).
    changed: bool,
    /// The reference count of the original object.
    ref_count: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<WinProcState>();
};

impl AudioPreferencesWinProc {
    /// Creates the window-proc object with the flag at offset 0x20 cleared and 17 bytes from offset 8 zeroed. The audio preferences are default-constructed at offset 0x28, and the reference count starts at 0.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            script_window: RefCell::new(None),
            music_list_grid: RefCell::new(None),
            st: RefCell::new(WinProcState::default()),
            audio_prefs: RefCell::new(None),
            prefs: RefCell::new(AudioPreferences::default()),
        })
    }

    /// Answers interface id 1 and the window-proc id by returning this object with its reference count increased. Other ids are not supported.
    pub fn query_interface(&self, iid: u32) -> Option<Rc<Self>> {
        if iid == IID_IGZUNKNOWN || iid == IID_IGZWINPROC {
            self.add_ref();
            return self.me.upgrade();
        }
        None
    }

    /// Increments the reference count and returns the new value.
    pub fn add_ref(&self) -> u32 {
        let mut st = self.st.borrow_mut();
        st.ref_count = st.ref_count.wrapping_add(1);
        st.ref_count.cast_unsigned()
    }

    /// Decrements the reference count. If the count is below 2, runs final release and returns 0 without decrementing. Otherwise decrements and returns the new count.
    pub fn release(&self) -> u32 {
        let c = self.st.borrow().ref_count.cast_unsigned();
        if c < 2 {
            self.final_release();
            return 0;
        }
        self.st.borrow_mut().ref_count = (c - 1).cast_signed();
        c - 1
    }

    /// Final release: calls shutdown, then runs the destructor body. The memory is freed when the Rc is dropped.
    pub fn final_release(&self) {
        self.shutdown();
        self.destroy();
    }

    /// Destructor body: releases the reference held in field f10, then the one in f8.
    pub fn destroy(&self) {
        if let Some(o) = self.music_list_grid.borrow_mut().take() {
            release(&o);
        }
        if let Some(o) = self.script_window.borrow_mut().take() {
            release(&o);
        }
    }

    fn f8(&self) -> Rc<dyn ComObj> {
        self.script_window.borrow().clone().expect("this+8")
    }

    /// `(*f8)->f18(f8)`: `AsWin`.
    fn f8_win(&self) -> Option<Rc<dyn ComObj>> {
        self.f8().vcall(0x18, &[]).obj
    }

    /// Shows the dialog and returns a success flag.
    pub fn show_dialog(&self) -> bool {
        Self::static_init();
        if displayed() {
            return true;
        }
        Self::read_tuner_variables();
        if let Some(o) = self.script_window.borrow_mut().take() {
            release(&o);
        }
        let env = env();
        // key {0x00000000, 0x96a006b0, 0xca53f06e}, parent 0, id 0xea53f5db, iid 0x5386d516.
        let w = env.create_window_from_script(0, 0x96a0_06b0, 0xca53_f06e, None, 0xea53_f5db, 0x5386_d516);
        let ok = w.is_some();
        *self.script_window.borrow_mut() = w;
        if !ok {
            return false;
        }
        if self.audio_prefs.borrow().is_none() {
            *self.audio_prefs.borrow_mut() = Some(env.audio_prefs());
        }
        self.init_dialog();
        ME_WIN_PROC.with(|m| *m.borrow_mut() = self.me.clone());
        self.f8().vcall(0x38, &[VArg::Me]);
        true
    }

    /// Shutdown: clears the flag at offset 0x20 and releases field f10.
    pub fn shutdown(&self) -> bool {
        *self.audio_prefs.borrow_mut() = None;
        if let Some(o) = self.music_list_grid.borrow_mut().take() {
            release(&o);
        }
        true
    }

    /// Runs the dialog modally and returns a success flag.
    pub fn do_modal_win(&self) -> bool {
        let env = env();
        // AutoGamePause(0, 0, 1, 1)
        env.game_pause(true, false, false, true, true);
        let mgr = env.win_mgr().expect("cRZSysServPtr<cIGZWinMgr>");
        let mode_flag = mgr.vcall(0x120, &[]).i;
        let win = self.f8_win();
        if let Some(w) = &win {
            w.vcall(0x8, &[]);
        }
        let saver = env.win_location_saver().expect("SL::spWinLocationSaver");
        saver.vcall(0x48, &[VArg::Obj(win.clone()), VArg::I(1)]);
        mgr.vcall(0x148, &[VArg::Obj(win.clone())]);
        saver.vcall(0x28, &[VArg::Obj(win.clone())]);
        if mgr.vcall(0xc0, &[VArg::I(mode_flag)]).b() {
            mgr.vcall(0x128, &[VArg::I(mode_flag)]);
        }
        self.end_dialog();
        if let Some(w) = &win {
            release(w);
        }
        release(&mgr);
        env.game_pause(false, false, false, true, true);
        true
    }

    /// Ends the dialog and returns a result code.
    pub fn end_dialog(&self) -> u32 {
        self.add_ref();
        if self.st.borrow().changed {
            post_event_message(MSG_AUDIO_PREFS_CLOSED, 0, 0);
        }
        let f8 = self.script_window.borrow().clone();
        if let Some(f8) = f8 {
            let win_obj = f8.vcall(0x18, &[]).obj;
            let v2r = win_obj.clone().expect("AsIGZWin");
            let holder = v2r.vcall(0x30, &[]).obj;
            if let Some(holder) = holder {
                if v2r.vcall(0x218, &[VArg::I(0x1000)]).b() {
                    let win_id_obj = f8.vcall(0x18, &[]).obj;
                    holder.vcall(0x48, &[VArg::I(15), VArg::Obj(win_id_obj), VArg::I(1)]);
                }
                holder.vcall(0xb8, &[VArg::Obj(win_obj)]);
            }
            let old_win = self.script_window.borrow_mut().take();
            if let Some(old_win) = old_win {
                release(&old_win);
            }
        }
        set_displayed(false);
        self.release()
    }

    /// One-time static initialization of the class state.
    pub fn static_init() {
        if static_initialized() {
            return;
        }
        set_static_initialized(true);
        set_displayed(false);
        let data_dir = env().data_dir();
        with_audio_mode_data(|d| {
            d[1].mode = 0x2a5f_c8dd_0000_0001;
            d[1].exemplar_instance = 0x2a5e_5855;
            d[1].dir = format!("{data_dir}{RADIO_STATION_BASE_DIR}{RADIO_DIR_MAYOR_MODE}");
            d[0].mode = 0xaa5f_c8d5_0000_0000;
            d[0].exemplar_instance = 0x2a5e_5854;
            d[0].dir = format!("{data_dir}{RADIO_STATION_BASE_DIR}{RADIO_DIR_REGION_MODE}");
        });
        Self::read_playlist_info_from_exemplar(AUDIO_MODE_REGION);
        Self::read_playlist_info_from_exemplar(AUDIO_MODE_MAYOR);
    }

    /// Fetches the exemplar from the resource manager (`rm`) with
    /// GetResource({type, group, instance}, 0xa52160f5, &out, 0, 0).
    fn get_exemplar(instance: u32) -> VRet {
        let rm = env().rm().expect("SL::spRM");
        rm.vcall(
            0x18,
            &[
                VArg::I(u64::from(EXEMPLAR_TYPE) | u64::from(EXEMPLAR_GROUP) << 32),
                VArg::I(u64::from(instance)),
                VArg::I(u64::from(IID_EXEMPLAR)),
                VArg::Out,
                VArg::I(0),
                VArg::I(0),
            ],
        )
    }

    /// Loads the playlist info for `mode` from the exemplar.
    pub fn read_playlist_info_from_exemplar(mode: AudioMode) {
        if mode > 1 {
            return;
        }
        let mut l72 = PlaylistEntry { control_id: 0, file_instance: 0, label_instance: 0, third: 1 };
        let instance = with_audio_mode_data(|d| d[mode as usize].exemplar_instance);
        let r = Self::get_exemplar(instance);
        if !r.b() {
            if let Some(o) = r.obj {
                release(&o);
            }
            return;
        }
        let res = r.obj.expect("GetResource returned true without object");
        let holder = res.vcall(0x30, &[]).obj.expect("AsPropertyHolder");
        let base = BASE_CONTROL_ID[mode as usize];
        for idx in 0u32..30 {
            let Some(prop) = holder.vcall(0x28, &[VArg::I(u64::from(PROP_PLAYLIST_BASE.wrapping_add(idx)))]).obj else {
                continue;
            };
            let var = prop.vcall(0x30, &[]).obj.expect("GetPropertyValue");
            let words = var.vcall(0x358, &[]).words;
            let count = var.vcall(0x20, &[]).i.trunc::<u32>();
            if count >= 2 {
                l72.control_id = base.wrapping_add(idx);
                l72.label_instance = words[0];
                l72.file_instance = words[1];
                if count != 2 {
                    l72.third = words[2];
                }
                with_audio_mode_data(|d| d[mode as usize].playlist.push(l72));
            }
        }
        release(&res);
    }

    /// Reads the tuner variables and returns them as a u64.
    pub fn read_tuner_variables() -> u64 {
        let env = env();
        let r = Self::get_exemplar(TUNER_EXEMPLAR_INSTANCE);
        if r.i.trunc::<u8>() == 0 {
            return r.i;
        }
        let res = r.obj.expect("GetResource returned true without object");
        let holder = res.vcall(0x30, &[]).obj.expect("AsPropertyHolder");
        // Work on a copy: the environment is called for every property.
        let mut t = tuner();
        env.get_property_u32(&holder, PROP_MIN_SOUND_VOLUME, &mut t.min_sound_volume);
        env.get_property_u32(&holder, PROP_MAX_MUSIC_VOLUME, &mut t.max_music_volume);
        env.get_property_u32(&holder, PROP_MAX_SOUND_VOLUME, &mut t.max_sound_volume);
        env.get_property_u32(&holder, PROP_FADE_OUT_TIME_MS, &mut t.fade_out_time_ms);
        TUNER.set(t);
        release(&res);
        0
    }

    /// Builds the path from the mode's directory and the song name for `instance` (looked up in the music name group), then checks that the file exists.
    pub fn audio_file_exists(mode: AudioMode, instance: u32) -> bool {
        if mode > 1 {
            return false;
        }
        let env = env();
        let dir = with_audio_mode_data(|d| d[mode as usize].dir.clone());
        let name = env.sl_string(SONG_STRING_GROUP, instance);
        env.file_exists(&format!("{dir}{name}"))
    }

    /// The 30 bytes of "music enabled" of the mode (`InsertMusicList` and `UpdateExclusionList`:
    /// `REGION_ENABLED` in mode 0, `MAYOR_ENABLED` in mode 1).
    fn enabled_offset(mode: AudioMode) -> Option<usize> {
        match mode {
            0 => Some(off::REGION_ENABLED),
            1 => Some(off::MAYOR_ENABLED),
            _ => None,
        }
    }

    /// Inserts the music list for `mode` into the dialog's list, starting at `first_row`.
    pub fn insert_music_list(&self, mode: AudioMode, first_row: i32) {
        let Some(en_off) = Self::enabled_offset(mode) else { return };
        let env = env();
        let prefs = env.audio_prefs();
        // cSLBuffer({0x856ddbac, 0x46a006b0, 0x14416244}, 1, 0): the +8 is the image.
        let image = env.sl_buffer_image(0x856d_dbac, 0x46a0_06b0, 0x1441_6244);
        let list = with_audio_mode_data(|d| d[mode as usize].playlist.clone());
        if list.is_empty() {
            return;
        }
        let f10 = self.music_list_grid.borrow().clone().expect("this+0x10");
        let n = list.len();
        let mut row_idx = 0usize;
        while row_idx <= 29 {
            let e = list[row_idx];
            let exists = Self::audio_file_exists(mode, e.file_instance);
            let label = env.sl_string(SONG_STRING_GROUP, e.label_instance);
            let enabled = prefs.borrow().raw[en_off + row_idx] != 0;
            let btn = env.new_win_btn();
            btn.vcall(0x8, &[]);
            btn.vcall(0x8, &[]);
            btn.vcall(0x60, &[VArg::I(4), VArg::I(0), VArg::I(0)]);
            btn.vcall(
                0x178,
                &[VArg::I(u64::from(BASE_CONTROL_ID[mode as usize].wrapping_add(row_idx.trunc::<u32>())))],
            );
            btn.vcall(0x48, &[VArg::I(u64::from(enabled))]);
            btn.vcall(0x88, &[VArg::I(image)]);
            btn.vcall(0x28, &[VArg::I(4), VArg::I(0)]);
            let win_iface = btn.vcall(0x18, &[]).obj.expect("AsIGZWin");
            let parent_win = self.f8_win();
            win_iface.vcall(0x2b0, &[VArg::Obj(parent_win)]);
            let win_iface2 = btn.vcall(0x18, &[]).obj.expect("AsIGZWin");
            win_iface2.vcall(0x220, &[VArg::I(2), VArg::I(u64::from(exists))]);
            btn.vcall(0x168, &[VArg::I(2), VArg::I(0x8a5c_324a)]);
            let row = (row_idx as u64).wrapping_add(i64::from(first_row).cast_unsigned());
            let len = label.len() as u64;
            f10.vcall(0x380, &[VArg::I(0), VArg::I(row), VArg::Str(label), VArg::I(len), VArg::I(1), VArg::I(0)]);
            let item_win = btn.vcall(0x18, &[]).obj;
            f10.vcall(0x3a0, &[VArg::I(1), VArg::I(row), VArg::Obj(item_win), VArg::I(0), VArg::I(1), VArg::I(1)]);
            release(&btn);
            release(&btn);
            // `if (end == v13) break` with v13 = begin + v12 + 1.
            if n == row_idx + 1 {
                break;
            }
            row_idx += 1;
        }
    }

    /// Gets child `id` with interface `iid` from `win` into `slot`, first releasing what was
    /// already in the output parameter (the `if (l56) { l56 = 0; Release }` pattern of
    /// `InitDialog`).
    fn child_as(win: &dyn ComObj, slot: &mut Option<Rc<dyn ComObj>>, id: u32, iid: u32) -> bool {
        if let Some(o) = slot.take() {
            release(&o);
        }
        let r = win.vcall(0x128, &[VArg::I(u64::from(id)), VArg::I(u64::from(iid)), VArg::Out]);
        let ok = r.b();
        *slot = r.obj;
        ok
    }

    /// Initializes the dialog's controls and returns a success flag.
    pub fn init_dialog(&self) -> bool {
        set_displayed(true);
        let env = env();
        let ap = env.audio_prefs();
        {
            let src = ap.borrow();
            let mut dst = self.prefs.borrow_mut();
            for (o, n) in [(0x0, 4), (0x4, 4), (0xc, 4), (0x8, 4), (0x5c, 9), (0x3e, 32), (0x28, 24)] {
                dst.raw[o..o + n].copy_from_slice(&src.raw[o..o + n]);
            }
        }
        let dialog_win = self.f8_win().expect("AsIGZWin");
        let mut l56: Option<Rc<dyn ComObj>> = None;
        let mut l64: Option<Rc<dyn ComObj>> = None;
        enable_window(Some(&dialog_win), false);
        // Buttons 0x8a550c57, 0x8a550c58, 0x8a550c5a (iid 0x8810) with the dialog as target;
        // 0x8a550c5a turns on through its own byte in the record and gets SetFlag(2, 1).
        let toggle_5a = self.prefs.borrow().raw[0x64] != 0;
        for (id, toggle) in [(0x8a55_0c57u32, None), (0x8a55_0c58, None), (0x8a55_0c5a, Some(toggle_5a))] {
            if Self::child_as(&*dialog_win, &mut l56, id, 0x8810) {
                let b = l56.clone().unwrap();
                if let Some(t) = toggle {
                    b.vcall(0x48, &[VArg::I(u64::from(t))]);
                    let w = b.vcall(0x18, &[]).obj.expect("AsIGZWin");
                    w.vcall(0x220, &[VArg::I(2), VArg::I(1)]);
                }
                let w = b.vcall(0x18, &[]).obj.expect("AsIGZWin");
                w.vcall(0x2b0, &[VArg::Obj(self.f8_win())]);
                if let Some(o) = l56.take() {
                    release(&o);
                }
            }
        }
        let itunes = ap.borrow().itunes();
        for id in [0x8a55_0c58u32, 0x8a55_0c57] {
            if Self::child_as(&*dialog_win, &mut l56, id, 0x8810) {
                let w = l56.clone().unwrap().vcall(0x18, &[]).obj.expect("AsIGZWin");
                w.vcall(0x220, &[VArg::I(2), VArg::I(u64::from(!itunes))]);
            }
        }
        // 0x8a550c52 (f28 != 0) e 0x8a550c50 (f34 != 0).
        let on_52 = self.prefs.borrow().u32_at(0x0) != 0;
        let on_50 = self.prefs.borrow().u32_at(0xc) != 0;
        for (id, on) in [(0x8a55_0c52u32, on_52), (0x8a55_0c50, on_50)] {
            if Self::child_as(&*dialog_win, &mut l56, id, 0x8810) {
                let b = l56.clone().unwrap();
                b.vcall(0x48, &[VArg::I(u64::from(on))]);
                let w = b.vcall(0x18, &[]).obj.expect("AsIGZWin");
                w.vcall(0x2b0, &[VArg::Obj(self.f8_win())]);
                if let Some(o) = l56.take() {
                    release(&o);
                }
            }
        }
        // Sliders (iid 0x21325207): 0x8a550c51 music (f30 = +8) and 0x8a550c53 effects (f2c = +4).
        for (id, voff, music) in [(0x8a55_0c51u32, 0x8usize, true), (0x8a55_0c53, 0x4, false)] {
            if !Self::child_as(&*dialog_win, &mut l64, id, 0x2132_5207) {
                continue;
            }
            let s = l64.clone().unwrap();
            let mut v = self.prefs.borrow().u32_at(voff);
            s.vcall(0x30, &[VArg::I(0)]);
            s.vcall(0x40, &[VArg::I(1000)]);
            let w = s.vcall(0x18, &[]).obj.expect("AsIGZWin");
            w.vcall(0x2b0, &[VArg::Obj(self.f8_win())]);
            let (min, max) = if music {
                (THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.min_music_volume)), tuner().max_music_volume)
            } else {
                (tuner().min_sound_volume, tuner().max_sound_volume)
            };
            if v > max {
                v = max;
            } else if v < min {
                self.prefs.borrow_mut().set_u32(voff, 0);
            }
            let pos: i64 = if v > min {
                if v <= 999 {
                    // cvtsi2ss (v - min), mulss 1000.0, divss (float)(max - min), cvttss2si.
                    ((u64::from(v.wrapping_sub(min)).to_f32_lossy()) * 1000.0f32
                        / (u64::from(max.wrapping_sub(min)).to_f32_lossy()))
                    .trunc_sat::<i64>()
                } else {
                    1000
                }
            } else {
                0
            };
            s.vcall(0x28, &[VArg::I(pos.cast_unsigned())]);
            if let Some(o) = l64.take() {
                release(&o);
            }
        }
        // The music grid (0x8a550c56, iid 0xdaa6b9be) goes to f10.
        let old = self.music_list_grid.borrow_mut().take();
        if let Some(o) = old {
            release(&o);
        }
        let r = dialog_win.vcall(0x128, &[VArg::I(0x8a55_0c56), VArg::I(0xdaa6_b9be), VArg::Out]);
        *self.music_list_grid.borrow_mut() = r.obj.clone();
        if r.b() {
            let g = r.obj.clone().expect("GetChildAs returned true without object");
            g.vcall(0x170, &[]);
            g.vcall(0x310, &[]);
            g.vcall(0x60, &[VArg::I(2)]);
            g.vcall(0x60, &[VArg::I(0x8000)]);
            g.vcall(0x50, &[VArg::I(0x2000)]);
            g.vcall(0x50, &[VArg::I(0x80000)]);
            g.vcall(0x138, &[VArg::I(2), VArg::I(1)]);
            let (bg, c1, c2, c3) = if itunes {
                ((255, 255, 255), (255, 255, 255), (255, 255, 255), (255, 255, 255))
            } else {
                ((237, 243, 240), (237, 243, 240), (0, 0, 255), (255, 255, 255))
            };
            let w = g.vcall(0x28, &[]).obj.expect("AsIGZWin");
            w.vcall(0x338, &[VArg::I(bg.0), VArg::I(bg.1), VArg::I(bg.2)]);
            let gs = env.gs();
            let sound_slider = gs.vcall(0x118, &[VArg::I(c1.0), VArg::I(c1.1), VArg::I(c1.2)]).i;
            let gs = env.gs();
            let volume_val = gs.vcall(0x118, &[VArg::I(c2.0), VArg::I(c2.1), VArg::I(c2.2)]).i;
            let gs = env.gs();
            let sound_val = gs.vcall(0x118, &[VArg::I(c3.0), VArg::I(c3.1), VArg::I(c3.2)]).i;
            let w = g.vcall(0x28, &[]).obj.expect("AsIGZWin");
            w.vcall(0x220, &[VArg::I(0x20000), VArg::I(1)]);
            g.vcall(0x88, &[VArg::I(u64::from(sound_slider.trunc::<u32>())), VArg::I(1)]);
            g.vcall(0x88, &[VArg::I(u64::from(volume_val.trunc::<u32>())), VArg::I(5)]);
            g.vcall(0x88, &[VArg::I(u64::from(sound_val.trunc::<u32>())), VArg::I(4)]);
            g.vcall(0x208, &[VArg::I(0), VArg::I(1), VArg::I(255)]);
            if itunes {
                let s = "Not available when using iTunes".to_string();
                g.vcall(0x380, &[VArg::I(0), VArg::I(0), VArg::Str(s), VArg::I(31), VArg::I(1), VArg::I(0)]);
            } else {
                self.insert_music_list(AUDIO_MODE_REGION, 0);
                let n = with_audio_mode_data(|d| d[0].playlist.len()).trunc::<i32>();
                self.insert_music_list(AUDIO_MODE_MAYOR, n);
            }
            g.vcall(0x170, &[]);
            let w = g.vcall(0x28, &[]).obj.expect("AsIGZWin");
            w.vcall(0x2b0, &[VArg::Obj(self.f8_win())]);
            let w = g.vcall(0x28, &[]).obj.expect("AsIGZWin");
            w.vcall(0x220, &[VArg::I(2), VArg::I(u64::from(!itunes))]);
        }
        if let Some(o) = l64.take() {
            release(&o);
        }
        if let Some(o) = l56.take() {
            release(&o);
            return false;
        }
        r.b()
    }

    /// Pushes the current audio settings to the sound system.
    pub fn update_sound_sys(&self) {
        let env = env();
        // Looks up the sound system service from the environment.
        let snd = env.sound_system();
        let p = self.audio_prefs.borrow().clone().expect("this+0x20");
        if let Some(snd) = &snd {
            let pr = p.borrow();
            let v = if pr.raw[off::SOUND_ON] == 0 { 0 } else { pr.u32_at(off::VOLUME_A) };
            snd.vcall(0x30, &[VArg::I(0x2a5b_69c0), VArg::I(u64::from(v)), VArg::I(0), VArg::I(0), VArg::I(0)]);
        }
        if let Some(s) = snd {
            release(&s);
        }
        let (a, b) = {
            let pr = p.borrow();
            (pr.u32_at(off::VOLUME_C), pr.u32_at(off::VOLUME_B))
        };
        post_event_message(MSG_AUDIO_PREFS_CHANGED, a, b);
    }

    /// Index of the selected music entry, from the second u32 word of the selected cell; `None` when nothing is selected.
    pub fn music_selection_index(&self) -> Option<i32> {
        let g = self.music_list_grid.borrow().clone()?;
        if (g.vcall(0x140, &[]).i.trunc::<i32>()) <= 0 {
            return None;
        }
        // The slot returns in `i` the n it wrote (l44, 1 before the call) and in `words` the cell.
        let r = g.vcall(0x150, &[VArg::Out, VArg::Out]);
        if (r.i.trunc::<i32>()) <= 0 {
            return None;
        }
        Some(r.words[1].cast_signed())
    }

    /// Updates the exclusion list for the given audio mode.
    pub fn update_exclusion_list(mode: AudioMode) {
        if !static_initialized() {
            Self::static_init();
        }
        let Some(en_off) = Self::enabled_offset(mode) else { return };
        let env = env();
        let prefs = env.audio_prefs();
        let (entries, list) =
            with_audio_mode_data(|d| (d[mode as usize].playlist.clone(), d[mode as usize].exclusion.clone()));
        list.borrow_mut().clear();
        // Only the first `SONG_FLAG_COUNT` songs have an enabled flag; later ones never play.
        for (idx, e) in entries.iter().enumerate().take(SONG_FLAG_COUNT) {
            if prefs.borrow().raw[en_off + idx] != 0 {
                let s = env.sl_string(SONG_STRING_GROUP, e.file_instance);
                list.borrow_mut().push(s);
            }
        }
        let msg = StandardMessage::new();
        msg.set_type(MSG_EXCLUSION_LIST);
        msg.set_data(1, u64::from(mode == AUDIO_MODE_REGION));
        // Sets void object slot 2 of the message to the mode's list, which outlives the message;
        // the slot holds a view that shares it (av_api AudioExclusionList).
        let view: Rc<dyn framework::Object> = av_iface::AudioExclusionList::new(list.clone());
        msg.set_void_object(2, Some(view));
        msg.set_data(3, 0);
        let ms2 = env.ms2().expect("SL::spMS2");
        ms2.vcall(0x20, &[VArg::Msg(msg), VArg::I(0)]);
    }

    /// Looks for the path among the region's songs and, if none matched, among the mayor's. Returns the enabled flag of the last match, or true when nothing matches.
    pub fn is_song_enabled(path: &str) -> bool {
        let env = env();
        let data_dir = env.data_dir();
        let prefs = env.audio_prefs();
        let mut enabled = true;
        let mut found = false;
        let region = with_audio_mode_data(|d| d[0].playlist.clone());
        let dir = format!("{data_dir}{RADIO_STATION_BASE_DIR}{RADIO_DIR_REGION_MODE}");
        for (i, e) in region.iter().enumerate().take(SONG_FLAG_COUNT) {
            let full = format!("{dir}{}", env.sl_string(SONG_STRING_GROUP, e.file_instance));
            if string_is_equal_nocase(path, &full) {
                enabled = prefs.borrow().raw[off::REGION_ENABLED + i] != 0;
                found = true;
            }
        }
        if !found {
            let mayor = with_audio_mode_data(|d| d[1].playlist.clone());
            let dir = format!("{data_dir}{RADIO_STATION_BASE_DIR}{RADIO_DIR_MAYOR_MODE}");
            for (i, e) in mayor.iter().enumerate().take(SONG_FLAG_COUNT) {
                let full = format!("{dir}{}", env.sl_string(SONG_STRING_GROUP, e.file_instance));
                if string_is_equal_nocase(path, &full) {
                    enabled = prefs.borrow().raw[off::MAYOR_ENABLED + i] != 0;
                }
            }
        }
        enabled
    }

    /// Static. Type 0 uses the sound volume min and max bounds; all other types use the music bounds.
    pub fn get_volume_from_slider_value(value: u32, ty: AudioType) -> u32 {
        let (min, max) = if ty == 0 {
            (tuner().min_sound_volume, tuner().max_sound_volume)
        } else {
            (THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.min_music_volume)), tuner().max_music_volume)
        };
        if value == 1000 {
            return max;
        }
        if value == 0 {
            return min;
        }
        // Converts both operands to f32 (the u32 values are zero-extended), multiplies them, divides by 1000.0, and truncates back to an integer.
        let f = (u64::from(max.wrapping_sub(min)).to_f32_lossy()) * (u64::from(value).to_f32_lossy());
        let f = f / 1000.0f32;
        let v = (f.trunc_sat::<i64>().trunc::<u32>()).wrapping_add(min);
        if v > max {
            return max;
        }
        if v < min { min } else { v }
    }

    /// Copies each song's enabled flag from the playlist (at most 30 songs) into the preferences. The mayor's list is copied first, then the region's.
    pub fn set_default_music_list_preferences() {
        let prefs = env().audio_prefs();
        let mut p = prefs.borrow_mut();
        with_audio_mode_data(|d| {
            for (mode, base) in [(1usize, off::MAYOR_ENABLED), (0, off::REGION_ENABLED)] {
                for (i, e) in d[mode].playlist.iter().take(30).enumerate() {
                    p.raw[base + i] = e.third.trunc::<u8>();
                }
            }
        });
    }

    /// The grid selection maps to (mode, index), with region songs first and mayor songs after. The region range check uses signed 32-bit arithmetic, and the mayor range check is unsigned against the mayor list's size.
    fn selection_entry(idx: i32) -> Option<(usize, usize)> {
        let (n0, n1) = with_audio_mode_data(|d| (d[0].playlist.len().trunc::<i32>(), d[1].playlist.len() as u64));
        if idx < n0 {
            return Some((0, idx.wrap::<usize>()));
        }
        let i = idx.wrapping_sub(n0);
        if n1 <= i64::from(i).cast_unsigned() {
            return None;
        }
        Some((1, i.wrap::<usize>()))
    }

    /// Gets child `id` with interface `iid` from `win`, starting from an empty output;
    /// returns (ok, the child).
    fn get_child_as(win: &dyn ComObj, id: u32, iid: u32) -> (bool, Option<Rc<dyn ComObj>>) {
        let r = win.vcall(0x128, &[VArg::I(u64::from(id)), VArg::I(u64::from(iid)), VArg::Out]);
        (r.b(), r.obj)
    }

    /// Creates a new standard message, sets its type, and posts it to the message service (`ms2`)
    /// with 0 as the second argument.
    fn post_new_message(ty: u32) {
        let ms2 = env().ms2().expect("SL::spMS2");
        let msg = StandardMessage::new();
        msg.set_type(ty);
        ms2.vcall(0x20, &[VArg::Msg(msg), VArg::I(0)]);
    }

    /// `prefs` is the shared preferences record, so writes go straight to it. The backup taken when the dialog was initialised is what Cancel restores. Always returns true.
    pub fn handle_control_message(&self, id: u32, win: Option<&Rc<dyn ComObj>>, value: u32) -> bool {
        let env = env();
        let prefs = env.audio_prefs();
        let itunes = || prefs.borrow().raw[off::ITUNES] != 0;
        match id {
            // Effects on (the u32 `off::VOLUME_C`); turning it on turns off iTunes (the `ITUNES` byte)
            // and the button.
            0x8a55_0c50 => {
                prefs.borrow_mut().set_u32(off::VOLUME_C, value);
                if value != 0 {
                    prefs.borrow_mut().raw[off::ITUNES] = 0;
                    let (ok, l) = Self::get_child_as(&**win.expect("cIGZWin"), 0x8a55_0c5a, 0x8810);
                    if ok {
                        l.as_ref().expect("GetChildAs without object").vcall(0x48, &[VArg::I(0)]);
                    }
                    if let Some(o) = l {
                        release(&o);
                    }
                }
                self.update_sound_sys();
                Self::update_exclusion_list(AUDIO_MODE_REGION);
                Self::update_exclusion_list(AUDIO_MODE_MAYOR);
            }
            // Sliders (iid 0x21325207): music (0x51, a u32 in the record) and effects (0x53, another u32 in the
            // record).
            // At or below the minimum it writes 0 (`cmoval`). Without the child, returns without UpdateSoundSys.
            0x8a55_0c51 | 0x8a55_0c53 => {
                let music = id == 0x8a55_0c51;
                let (ok, l) = Self::get_child_as(&**win.expect("cIGZWin"), id, 0x2132_5207);
                if !ok {
                    return true;
                }
                let l = l.expect("GetChildAs without object");
                let v = l.vcall(0x20, &[]).i.trunc::<u32>();
                release(&l);
                let (ty, min, dst) = if music {
                    (1, THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.min_music_volume)), off::VOLUME_B)
                } else {
                    (0, tuner().min_sound_volume, off::VOLUME_A)
                };
                let vol = Self::get_volume_from_slider_value(v, ty);
                prefs.borrow_mut().set_u32(dst, if vol > min { vol } else { 0 });
                self.update_sound_sys();
            }
            // Sound on: byte prefs+4.
            0x8a55_0c52 => {
                prefs.borrow_mut().raw[off::SOUND_ON] = value.trunc::<u8>();
                self.update_sound_sys();
            }
            // Click on the grid: turns on button 0x8a550c57 if the selected song is enabled.
            0x8a55_0c56 => {
                enable_window(win, false);
                let ss = env.ss();
                if let Some(ss) = &ss {
                    ss.vcall(0x8, &[]);
                    ss.vcall(0x50, &[VArg::I(1), VArg::I(0x8a5c_324a), VArg::I(0), VArg::I(0), VArg::I(0)]);
                }
                if let Some(idx) = self.music_selection_index()
                    && idx >= 0
                    && let (Some((mode, i)), Some(w)) = (Self::selection_entry(idx), win)
                {
                    let child = (i.trunc::<u32>()).wrapping_add(BASE_CONTROL_ID[mode]);
                    let (ok, l) = Self::get_child_as(&**w, child, 0x22ba_0121);
                    let on = ok && l.as_ref().expect("GetChildAs without object").vcall(0x218, &[VArg::I(2)]).b();
                    if let Some(o) = l {
                        release(&o);
                    }
                    if on {
                        enable_window(win, true);
                    }
                }
                if let Some(ss) = ss {
                    release(&ss);
                }
            }
            // Play the selected music: posts 0xaa611b6e with the path (mode dir + file).
            0x8a55_0c57 => {
                if !self.st.borrow().changed {
                    self.st.borrow_mut().changed = true;
                    post_event_message(MSG_AUDIO_PREFS_CLOSED, 1, 0);
                }
                let Some(idx) = self.music_selection_index().filter(|&i| i >= 0) else {
                    return true;
                };
                let Some((mode, i)) = Self::selection_entry(idx) else { return true };
                let (inst, dir) = with_audio_mode_data(|d| (d[mode].playlist[i].file_instance, d[mode].dir.clone()));
                let name = env.sl_string(SONG_STRING_GROUP, inst);
                // A new string of `dir + name`, with a reference taken, handed to void object slot
                // 1 of the message:
                // the message keeps the string.
                let path: Rc<dyn framework::Object> = framework::string::SharedString::new(&format!("{dir}{name}"));
                let msg = StandardMessage::new();
                msg.set_type(MSG_PLAY_SONG);
                msg.set_void_object(1, Some(path));
                let ms2 = env.ms2().expect("SL::spMS2");
                ms2.vcall(0x20, &[VArg::Msg(msg), VArg::I(0)]);
            }
            // Stop the music.
            0x8a55_0c58 => {
                if !self.st.borrow().changed {
                    self.st.borrow_mut().changed = true;
                    post_event_message(MSG_AUDIO_PREFS_CLOSED, 1, 0);
                }
                post_event_message(MSG_STOP_MUSIC, 0, 0);
            }
            // iTunes (the `ITUNES` byte): turns the effects off, adjusts the buttons and redoes the
            // grid.
            0x8a55_0c5a => {
                prefs.borrow_mut().raw[off::ITUNES] = value.trunc::<u8>();
                if value.trunc::<u8>() != 0 {
                    prefs.borrow_mut().set_u32(off::VOLUME_C, 0);
                }
                let w = win.expect("cIGZWin");
                let mut l: Option<Rc<dyn ComObj>>;
                let (ok, o) = Self::get_child_as(&**w, 0x8a55_0c50, 0x8810);
                l = o;
                if ok {
                    let on = prefs.borrow().u32_at(off::VOLUME_C) != 0;
                    l.as_ref().expect("GetChildAs without object").vcall(0x48, &[VArg::I(u64::from(on))]);
                }
                for (cid, toggle) in [(0x8a55_0c5au32, true), (0x8a55_0c58, false), (0x8a55_0c57, false)] {
                    if let Some(o) = l.take() {
                        release(&o);
                    }
                    let (ok, o) = Self::get_child_as(&**w, cid, 0x8810);
                    l = o;
                    if !ok {
                        continue;
                    }
                    let b = l.clone().expect("GetChildAs without object");
                    if toggle {
                        b.vcall(0x48, &[VArg::I(u64::from(value != 0))]);
                    } else {
                        let bw = b.vcall(0x18, &[]).obj.expect("AsIGZWin");
                        bw.vcall(0x220, &[VArg::I(2), VArg::I(u64::from(!itunes()))]);
                    }
                }
                let g = self.music_list_grid.borrow().clone().expect("this+0x10");
                let gw = g.vcall(0x28, &[]).obj.expect("AsIGZWin");
                gw.vcall(0x220, &[VArg::I(2), VArg::I(u64::from(!itunes()))]);
                let (bg, c1, c2, c3) = if itunes() {
                    ((255, 255, 255), (255, 255, 255), (255, 255, 255), (255, 255, 255))
                } else {
                    ((237, 243, 240), (237, 243, 240), (0, 0, 255), (255, 255, 255))
                };
                let gw = g.vcall(0x28, &[]).obj.expect("AsIGZWin");
                gw.vcall(0x338, &[VArg::I(bg.0), VArg::I(bg.1), VArg::I(bg.2)]);
                let colors: Vec<u64> = [c1, c2, c3]
                    .into_iter()
                    .map(|c| {
                        u64::from(env.gs().vcall(0x118, &[VArg::I(c.0), VArg::I(c.1), VArg::I(c.2)]).i.trunc::<u32>())
                    })
                    .collect();
                let gw = g.vcall(0x28, &[]).obj.expect("AsIGZWin");
                gw.vcall(0x220, &[VArg::I(0x20000), VArg::I(1)]);
                g.vcall(0x88, &[VArg::I(colors[0]), VArg::I(1)]);
                g.vcall(0x88, &[VArg::I(colors[1]), VArg::I(5)]);
                g.vcall(0x88, &[VArg::I(colors[2]), VArg::I(4)]);
                g.vcall(0x208, &[VArg::I(0), VArg::I(1), VArg::I(255)]);
                if itunes() {
                    g.vcall(0x328, &[VArg::I(0), VArg::I(1000), VArg::I(3)]);
                    let s = "Not available when using iTunes".to_string();
                    g.vcall(0x380, &[VArg::I(0), VArg::I(0), VArg::Str(s), VArg::I(31), VArg::I(1), VArg::I(0)]);
                } else {
                    self.insert_music_list(AUDIO_MODE_REGION, 0);
                    let n = with_audio_mode_data(|d| d[0].playlist.len()).trunc::<i32>();
                    self.insert_music_list(AUDIO_MODE_MAYOR, n);
                }
                self.update_sound_sys();
                if let Some(o) = l {
                    release(&o);
                }
            }
            // Cancel restores the backed-up preferences over the live ones (byte 4, bytes 8 through 0x14, and bytes 0x2c through 0x69), posts the 0x231bbf91 event, and closes the dialog.
            0xea55_09e3 => {
                let p = self.audio_prefs.borrow().clone().expect("this+0x20");
                {
                    let s = self.prefs.borrow();
                    let mut d = p.borrow_mut();
                    d.raw[0] = s.raw[0];
                    d.raw[0x4..0x10].copy_from_slice(&s.raw[0x4..0x10]);
                    d.raw[0x28..0x65].copy_from_slice(&s.raw[0x28..0x65]);
                }
                // The restored bytes reach the record before anything can persist it (a later
                // `SavePreferences`, e.g. on quit, must not write the cancelled edits).
                env.commit_audio_prefs();
                self.update_sound_sys();
                Self::post_new_message(MSG_AUDIO_PREFS_DONE);
                self.end_dialog();
            }
            // OK: SavePreferences, exclusion lists, stops the radio's current song if it was disabled,
            // posts 0x231bbf91 and closes.
            0xea55_09e4 => {
                env.commit_audio_prefs();
                if let Some(sc4) = env.sc4() {
                    sc4.vcall(0x8, &[]);
                    sc4.vcall(0x88, &[]);
                    release(&sc4);
                }
                Self::update_exclusion_list(AUDIO_MODE_REGION);
                Self::update_exclusion_list(AUDIO_MODE_MAYOR);
                let radio = env.radio_service();
                if let Some(r) = &radio {
                    let out = r.vcall(0x100, &[VArg::Out]);
                    if out.b() && !Self::is_song_enabled(&out.text.unwrap_or_default()) {
                        post_event_message(MSG_STOP_MUSIC, 0, 0);
                    }
                }
                Self::post_new_message(MSG_AUDIO_PREFS_DONE);
                self.end_dialog();
                if let Some(r) = radio {
                    release(&r);
                }
            }
            // The song buttons: region (0x2a5ba8a7 + 0..30, the `REGION_ENABLED` bytes) and mayor
            // (0x3a5ba8a7 + 0..30, the `MAYOR_ENABLED` bytes). 31 positions:
            // the last one falls into the next byte.
            _ => {
                let r = id.wrapping_sub(BASE_CONTROL_ID[0]);
                let m = id.wrapping_sub(BASE_CONTROL_ID[1]);
                if r < 31 {
                    prefs.borrow_mut().raw[off::REGION_ENABLED + r as usize] = value.trunc::<u8>();
                } else if m <= 30 {
                    prefs.borrow_mut().raw[off::MAYOR_ENABLED + m as usize] = value.trunc::<u8>();
                }
            }
        }
        // Each edit is in the record at once, as in the original (see `commit_audio_prefs`).
        env.commit_audio_prefs();
        true
    }

    /// Only handles messages for visible windows that are the dialog or the grid. Other windows are ignored.
    pub fn do_win_proc_message(&self, win: &Rc<dyn ComObj>, msg: &av_win::message::Message) -> bool {
        fn same(a: Option<&Rc<dyn ComObj>>, b: &Rc<dyn ComObj>) -> bool {
            a.is_some_and(|a| std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)))
        }
        if !win.vcall(0x238, &[]).b() {
            return false;
        }
        if !same(self.f8().vcall(0x18, &[]).obj.as_ref(), win) {
            let Some(g) = self.music_list_grid.borrow().clone() else { return false };
            if !same(g.vcall(0x28, &[]).obj.as_ref(), win) {
                return false;
            }
        }
        let id = msg.p2.trunc::<u32>();
        let v = msg.p3.trunc::<u32>();
        match msg.msg_type {
            0x9a15_52d2 => {
                self.handle_control_message(0x8a55_0c56, Some(win), v);
                false
            }
            // Key: only ESC (27) cancels.
            5 => {
                if msg.p1.trunc::<u32>() != 27 {
                    return false;
                }
                self.handle_control_message(0xea55_09e3, Some(win), 0);
                false
            }
            3 => {
                let p1 = msg.p1.cast_signed();
                let call = match p1 {
                    0x2872_59f8 => {
                        if id != 0x8a55_0c52 || v != 0 {
                            return true;
                        }
                        let (ok, l) = Self::get_child_as(&**win, 0x8a55_0c52, 0x8810);
                        if ok {
                            let b = l.expect("GetChildAs without object");
                            let on = b.vcall(0x50, &[]).i.trunc::<u8>();
                            release(&b);
                            env().audio_prefs().borrow_mut().raw[off::SOUND_ON] = on;
                            self.update_sound_sys();
                        } else if let Some(o) = l {
                            release(&o);
                        }
                        return true;
                    }
                    0x8871_13a3 => id | 2 == 0x8a55_0c53,
                    0xe871_1255 => true,
                    0x2872_59f6 => id.wrapping_sub(0xea55_09e3) < 2 || id.wrapping_sub(0x8a55_0c57) <= 1,
                    0x2872_59f7 => {
                        let k = id.wrapping_sub(0x8a55_0c52);
                        !((k <= 6 && (0x61u32 >> k) & 1 != 0) || id.wrapping_sub(0xea55_09e3) < 2)
                    }
                    _ => false,
                };
                if call {
                    self.handle_control_message(id, Some(win), v);
                }
                true
            }
            _ => false,
        }
    }
}

/// `HandleControlMessage` messages: play the music (0xaa611b6e), stop the music (0x2a611b51) and
/// dialog closed (0x231bbf91).
pub const MSG_PLAY_SONG: u32 = <msg::PlaySong as MessageId>::ID;
pub const MSG_STOP_MUSIC: u32 = <msg::StopMusic as MessageId>::ID;
pub const MSG_AUDIO_PREFS_DONE: u32 = <msg::PreferencesChanged as MessageId>::ID;

/// Initialises the module's global state: the radio base directory and the region and mayor radio directories (defined here as `const` values), the percentage and 3D constants as Rust constants, and an empty two-entry audio mode table.
pub fn global_init() {
    with_audio_mode_data(|d| *d = Default::default());
}

/// Destroys the audio mode table from back to front, releasing each entry's string, list, and vector.
pub fn global_array_dtor() {
    with_audio_mode_data(|d| {
        for m in d.iter_mut().rev() {
            *m = AudioModeData::default();
        }
    });
}

/// Compares two strings case-insensitively.
fn string_is_equal_nocase(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Builds a standard message with the given type and two data words, posts it to the shared message service with a zero argument, then releases it.
pub fn post_event_message(ty: u32, d1: u32, d2: u32) {
    let msg = StandardMessage::new();
    msg.set_type(ty);
    msg.set_data(1, u64::from(d1));
    msg.set_data(2, u64::from(d2));
    let ms2 = env().ms2().expect("SL::spMS2");
    ms2.vcall(0x20, &[VArg::Msg(msg), VArg::I(0)]);
}

/// Enables or disables the child control with ID 0x8a550c57, looked up as type 0x22ba0121, by setting its flag 2 to `on`. Releases the child afterwards.
pub fn enable_window(win: Option<&Rc<dyn ComObj>>, on: bool) {
    let Some(win) = win else { return };
    let r = win.vcall(0x128, &[VArg::I(0x8a55_0c57), VArg::I(0x22ba_0121), VArg::Out]);
    if r.b()
        && let Some(c) = &r.obj
    {
        c.vcall(0x220, &[VArg::I(2), VArg::I(u64::from(on))]);
    }
    if let Some(c) = r.obj {
        release(&c);
    }
}

#[cfg(test)]
mod me_win_proc_tests {
    use super::*;

    #[test]
    fn me_win_proc_is_the_last_shown_dialog_while_alive() {
        assert!(me_win_proc().is_none());
        let wp = AudioPreferencesWinProc::new();
        ME_WIN_PROC.with(|m| *m.borrow_mut() = wp.me.clone());
        assert!(Rc::ptr_eq(&me_win_proc().unwrap(), &wp));
        drop(wp);
        assert!(me_win_proc().is_none());
    }
}

#[cfg(test)]
mod cancel_flush_tests {
    //! Cancel copies the backup taken at dialog init over the live preferences, so the restored bytes take effect in the shared record immediately. This environment hands out a copy of that block, so these tests check that every edit and the Cancel restore are flushed into the record via `commit_audio_prefs`, and that the record ends up holding the backup rather than the cancelled edit.
    use super::*;

    type Log = Rc<RefCell<Vec<String>>>;

    /// An environment like the game's: the shared block is a copy, `record` is
    /// `SL::spPreferences`+4, written only by `commit_audio_prefs`.
    struct CopyEnv {
        cell: Rc<RefCell<AudioPreferences>>,
        record: RefCell<AudioPreferences>,
        log: Log,
    }

    struct Ms2(Log);

    impl ComObj for Ms2 {
        fn vcall(&self, off: u16, args: &[VArg]) -> VRet {
            if let (0x20, Some(VArg::Msg(m))) = (off, args.first()) {
                self.0.borrow_mut().push(format!("post {:#010x}", m.get_type()));
            }
            VRet { i: 1, ..Default::default() }
        }
    }

    impl AudioPrefsEnv for CopyEnv {
        fn win_mgr(&self) -> Option<Rc<dyn ComObj>> {
            None
        }
        fn sound_system(&self) -> Option<Rc<dyn ComObj>> {
            None
        }
        fn radio_service(&self) -> Option<Rc<dyn ComObj>> {
            None
        }
        fn ms2(&self) -> Option<Rc<dyn ComObj>> {
            Some(Rc::new(Ms2(self.log.clone())))
        }
        fn rm(&self) -> Option<Rc<dyn ComObj>> {
            None
        }
        fn win_location_saver(&self) -> Option<Rc<dyn ComObj>> {
            None
        }
        fn data_dir(&self) -> String {
            String::new()
        }
        fn audio_prefs(&self) -> Rc<RefCell<AudioPreferences>> {
            self.cell.clone()
        }
        fn gs(&self) -> Rc<dyn ComObj> {
            unreachable!("Cancel and the song buttons do not use RZ::GS()")
        }
        fn sl_string(&self, _: u32, _: u32) -> String {
            String::new()
        }
        fn file_exists(&self, _: &str) -> bool {
            false
        }
        fn sl_buffer_image(&self, _: u32, _: u32, _: u32) -> u64 {
            0
        }
        fn new_win_btn(&self) -> Rc<dyn ComObj> {
            unreachable!("Cancel and the song buttons create no button")
        }
        fn get_property_u32(&self, _: &Rc<dyn ComObj>, _: u32, _: &mut u32) -> bool {
            false
        }
        fn create_window_from_script(
            &self,
            _: u32,
            _: u32,
            _: u32,
            _: Option<&Rc<dyn ComObj>>,
            _: u32,
            _: u32,
        ) -> Option<Rc<dyn ComObj>> {
            None
        }
        fn game_pause(&self, _: bool, _: bool, _: bool, _: bool, _: bool) {}
        fn commit_audio_prefs(&self) {
            *self.record.borrow_mut() = self.cell.borrow().clone();
            self.log.borrow_mut().push("commit".into());
        }
    }

    /// A song toggle edits the block and reaches the record at once; Cancel puts the backup back
    /// into the block AND the record, before `UpdateSoundSys` posts and before the dialog closes,
    /// so a later `SavePreferences` (quit) cannot persist the cancelled edit.
    #[test]
    fn cancel_restores_the_backup_and_flushes_it_into_the_record() {
        let song = off::REGION_ENABLED + 3;
        let mut backup = AudioPreferences::default();
        backup.raw[song] = 1;
        backup.raw[off::SOUND_ON] = 1;
        backup.set_u32(off::VOLUME_A, 77);
        let log: Log = Rc::default();
        let env = Rc::new(CopyEnv {
            cell: Rc::new(RefCell::new(backup.clone())),
            record: RefCell::new(backup.clone()),
            log: log.clone(),
        });
        set_env(Some(env.clone()));
        let wp = AudioPreferencesWinProc::new();
        *wp.audio_prefs.borrow_mut() = Some(env.cell.clone());
        *wp.prefs.borrow_mut() = backup.clone();

        // The region song button 3 turned off (0x2a5ba8a7 + 3, `REGION_ENABLED` + 3).
        assert!(wp.handle_control_message(BASE_CONTROL_ID[0] + 3, None, 0));
        assert_eq!(env.cell.borrow().raw[song], 0);
        assert_eq!(env.record.borrow().raw[song], 0, "the edit is in the record, as in the original");

        log.borrow_mut().clear();
        assert!(wp.handle_control_message(0xea55_09e3, None, 0));
        set_env(None);

        assert_eq!(env.cell.borrow().raw, backup.raw, "Cancel restored the block");
        assert_eq!(env.record.borrow().raw, backup.raw, "and flushed it into the record");
        let log = log.borrow();
        let first_commit = log.iter().position(|l| l == "commit").expect("Cancel committed");
        let changed = format!("post {MSG_AUDIO_PREFS_CHANGED:#010x}");
        let done = format!("post {MSG_AUDIO_PREFS_DONE:#010x}");
        let changed_at = log.iter().position(|l| *l == changed).expect("UpdateSoundSys posted");
        let done_at = log.iter().position(|l| *l == done).expect("Cancel posted 0x231bbf91");
        assert!(first_commit < changed_at && changed_at < done_at, "{log:?}");
    }
    /// A playlist longer than the 30 per-song flags must neither read nor write past the flag
    /// array of the preferences block.
    #[test]
    fn playlists_longer_than_the_flag_array_stay_in_bounds() {
        let env = Rc::new(CopyEnv {
            cell: Rc::new(RefCell::new(AudioPreferences::default())),
            record: RefCell::new(AudioPreferences::default()),
            log: Rc::default(),
        });
        set_env(Some(env.clone()));
        set_static_initialized(true);
        let long: Vec<PlaylistEntry> =
            (0..40).map(|i| PlaylistEntry { file_instance: i, ..Default::default() }).collect();
        with_audio_mode_data(|d| {
            d[0].playlist = long.clone();
            d[1].playlist = long;
        });
        AudioPreferencesWinProc::update_exclusion_list(AUDIO_MODE_REGION);
        AudioPreferencesWinProc::update_exclusion_list(AUDIO_MODE_MAYOR);
        let dir = format!("{RADIO_STATION_BASE_DIR}{RADIO_DIR_REGION_MODE}");
        assert!(AudioPreferencesWinProc::is_song_enabled(&dir));
        let dir = format!("{RADIO_STATION_BASE_DIR}{RADIO_DIR_MAYOR_MODE}");
        assert!(AudioPreferencesWinProc::is_song_enabled(&dir));
        with_audio_mode_data(|d| {
            d[0].playlist.clear();
            d[1].playlist.clear();
        });
        set_env(None);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn ok<T: Send + Sync>() {}

    #[test]
    fn plain_state_is_send_and_sync() {
        ok::<TunerVars>();
        ok::<WinProcState>();
    }

    #[test]
    fn tuner_defaults_and_round_trip() {
        let before = tuner_vars();
        set_tuner_vars(1, 2, 3, 4, 5);
        assert_eq!(tuner_vars(), (1, 2, 3, 4, 5));
        set_tuner_vars(before.0, before.1, before.2, before.3, before.4);
    }

    #[test]
    fn tuner_defaults_on_a_fresh_thread() {
        let t = std::thread::spawn(tuner_vars).join().unwrap();
        assert_eq!(t, (0, 1024, 1024, 4000, 0));
    }

    #[test]
    fn win_proc_state_starts_clean_and_counts_references() {
        let wp = AudioPreferencesWinProc::new();
        assert!(!wp.st.borrow().changed);
        assert_eq!(wp.add_ref(), 1);
        assert_eq!(wp.add_ref(), 2);
        assert_eq!(wp.release(), 1);
        assert!(wp.st.try_borrow_mut().is_ok());
    }
}
