//! The radio system service (service ID 487043999, priority 499990). It owns the stations, the radio's sound (a file player), the volume, mute and options.
//! It talks to its sound by dispatching sound events to itself synchronously.
//! State kept: the station list, the current station, the volume (default 1024), a mute count, on/off, three options (default on), the shuffle setting, the radio directory, the language manager, the sound system, the radio sound, on-demand state, stop-after-fade, the current song, playing and fading flags, and the saved volume.
//! Replaced OS and framework glue, documented on each method:
//! - The data directory comes from [`Radio::set_data_directory`]. `None` acts as if the file system service were missing: no radio directory, no stations, not initialized.
//! - The current language comes from [`Radio::set_language`], default 1 (English). Directory names come from `framework::language::Language::directory_name`.
//! - Ticking goes through the framework: the owner must call [`Radio::on_tick`] every frame while [`Radio::is_ticking`].
//! - iTunes playback and the ready-to-hear-music flag are handled in [`crate::radio::itunes`].
//!   Unlike the original game, which had undefined behaviour in these cases, the following are guarded here:
//! - Indexing the station list out of range is skipped. This covers setting a station when there are no stations, removing a station without fixing the current index, and stale indices reached during turn-on and idle updates.
//! - Calls through a missing radio sound (stop, play-song events, and the internal play) are skipped.
//! - Shutdown releases the radio sound without clearing the pointer, so a later init would reuse a dangling sound. Here the sound is kept.

use std::cell::RefCell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::com::{self, Object};
use crate::gzsound::event::SndEvent;
use crate::gzsound::sys::SndSys;
use crate::ids;
use crate::interfaces::{SndEventHandler, SndInterface};
use crate::radio::itunes;
use crate::radio::rzfs::{self, DirectoryListing};
use crate::radio::station::DiskRadioStation;
use crate::radio::{
    EVT_RADIO_FADE, EVT_RADIO_PLAY_NEXT, EVT_RADIO_PLAY_SONG, EVT_RADIO_REFRESH, EVT_RADIO_SET_VOLUME, EVT_RADIO_STOP,
    IID_IGZRADIO, MAX_RADIO_VOLUME, PRIORITY_RADIO, RADIO_INIT_DIRECTORY_SUFFIX, SERVICE_RADIO, SZ_CALL_ID_FILTER,
    SZ_RADIO_COMMERCIAL_DIRECTORY_NAME, SZ_RADIO_STATIONS_DIRECTORY_NAME, SZ_RADIO_STATIONS_DJ_DIRECTORY_NAME,
    SZ_RADIO_STATIONS_JINGLE_DIRECTORY_NAME, SZ_RADIO_STATIONS_MUSIC_DIRECTORY_NAME, SZ_SOUND_FILE_FILTER,
};
use framework::cast::*;

/// Option identifiers the radio stores, used by `get_option` and `set_option`.
pub const OPTION_DJ: u32 = 0;
pub const OPTION_COMMERCIALS: u32 = 1;
/// Asked by IsCycleTypePresent(jingle) but never stored: always false.
pub const OPTION_JINGLES: u32 = 2;
/// Fall back to the English DJ / commercial / jingle directories when the
/// current language's directory has no sound (`SetupDiskStations`).
pub const OPTION_LANGUAGE_FALLBACK: u32 = 3;

/// Fade options for changing station by name: read as two integers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FadeOptions {
    /// +0: target volume of the fade.
    pub target_volume: i32,
    /// +4: duration in ms.
    pub duration_ms: i32,
}

/// Radio settings: eight integers, read and written as one block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RadioSettings {
    pub volume: i32,
    /// Whether the radio is on. Non-zero means on.
    pub on: i32,
    pub station: u32,
    /// Option 0.
    pub option_dj: i32,
    /// Option 1.
    pub option_commercials: i32,
    /// Neither read nor written by the radio (would be option 2).
    pub unused_jingles: i32,
    /// Option 3.
    pub option_language_fallback: i32,
    /// Shuffle setting (bit 0 means stations sort by date).
    pub shuffle: i32,
}

/// File name used by [`RadioSettings::save`] / [`RadioSettings::load`].
pub const RADIO_SETTINGS_FILE: &str = "RadioSettings.dat";

impl RadioSettings {
    /// The 32 bytes of the struct (little endian), as the game would hold it.
    pub fn to_bytes(&self) -> [u8; 32] {
        let v = [
            self.volume,
            self.on,
            self.station.cast_signed(),
            self.option_dj,
            self.option_commercials,
            self.unused_jingles,
            self.option_language_fallback,
            self.shuffle,
        ];
        let mut out = [0u8; 32];
        for (i, x) in v.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&x.to_le_bytes());
        }
        out
    }

    pub fn from_bytes(b: &[u8; 32]) -> Self {
        let g = |i: usize| i32::from_le_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]);
        RadioSettings {
            volume: g(0),
            on: g(1),
            station: g(2).cast_unsigned(),
            option_dj: g(3),
            option_commercials: g(4),
            unused_jingles: g(5),
            option_language_fallback: g(6),
            shuffle: g(7),
        }
    }

    /// Port glue: Radio only copies the struct; the game itself never calls
    /// Read/WriteSettings (its radio state lives in the game preferences).
    /// This stores the raw struct as `<dir>/RadioSettings.dat`.
    pub fn save(&self, dir: &Path) -> io::Result<PathBuf> {
        let p = dir.join(RADIO_SETTINGS_FILE);
        fs::write(&p, self.to_bytes())?;
        Ok(p)
    }

    pub fn load(dir: &Path) -> io::Result<Self> {
        let b = fs::read(dir.join(RADIO_SETTINGS_FILE))?;
        let arr: [u8; 32] = b
            .as_slice()
            .try_into()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "RadioSettings.dat is not 32 bytes"))?;
        Ok(Self::from_bytes(&arr))
    }
}

/// Plain-data state of [`Radio`] (settings, flags and paths; no `Rc` handles).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RadioState {
    pub(crate) service_id: u32,
    pub(crate) running: bool,
    pub(crate) initialized: bool,
    pub(crate) shuffle_setting: i32,
    pub(crate) volume: i32,
    pub(crate) mute_count: i32,
    pub(crate) is_on: bool,
    pub(crate) current_station: u32,
    pub(crate) option_dj: bool,
    pub(crate) option_commercials: bool,
    pub(crate) option_language_fallback: bool,
    pub(crate) language: u32,
    pub(crate) on_demand: bool,
    pub(crate) stop_after_fade: bool,
    pub(crate) is_playing: bool,
    pub(crate) is_fading: bool,
    pub(crate) saved_volume: i32,
    pub(crate) ticking: bool,
    pub(crate) radio_directory: String,
    pub(crate) current_song: String,
    pub(crate) data_directory: Option<String>,
}

impl Default for RadioState {
    fn default() -> Self {
        RadioState {
            service_id: SERVICE_RADIO,
            running: false,
            initialized: false,
            shuffle_setting: 0,
            volume: MAX_RADIO_VOLUME,
            mute_count: 0,
            is_on: false,
            current_station: 0,
            option_dj: true,
            option_commercials: true,
            option_language_fallback: true,
            language: 1,
            on_demand: false,
            stop_after_fade: false,
            is_playing: false,
            is_fading: false,
            saved_volume: MAX_RADIO_VOLUME,
            ticking: false,
            radio_directory: String::new(),
            current_song: String::new(),
            data_directory: None,
        }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<RadioState>();
};

/// Radio.
pub struct Radio {
    /// Plain-data state; never borrowed across calls out. Fields: service id,
    /// running/initialized flags, shuffle, volumes, options 0/1/3, language,
    /// directories and the current song.
    st: RefCell<RadioState>,
    stations: RefCell<Vec<Rc<DiskRadioStation>>>,
    snd_sys: RefCell<Option<Rc<SndSys>>>,
    radio_sound: RefCell<Option<Rc<dyn SndInterface>>>,
}

impl Radio {
    /// `Radio()` (`CreateRadio`, CLSID 1560009663).
    pub fn new() -> Rc<Self> {
        Rc::new(Radio {
            st: RefCell::new(RadioState::default()),
            stations: RefCell::new(Vec::new()),
            snd_sys: RefCell::new(None),
            radio_sound: RefCell::new(None),
        })
    }

    pub fn me(self: &Rc<Self>) -> Rc<Radio> {
        Rc::clone(self)
    }

    fn handler(self: &Rc<Self>) -> Rc<dyn SndEventHandler> {
        Rc::clone(self) as Rc<dyn SndEventHandler>
    }

    fn sys(&self) -> Option<Rc<SndSys>> {
        self.snd_sys.borrow().clone()
    }

    fn sound(&self) -> Option<Rc<dyn SndInterface>> {
        self.radio_sound.borrow().clone()
    }

    fn station_at(&self, i: u32) -> Option<Rc<DiskRadioStation>> {
        self.stations.borrow().get(i as usize).cloned()
    }

    fn current(&self) -> Option<Rc<DiskRadioStation>> {
        self.station_at(self.st.borrow().current_station)
    }

    // -- glue replacing framework services -------------------------------------

    /// The data directory as seen at init. `None` means the file system service is absent.
    pub fn set_data_directory(&self, dir: Option<&str>) {
        self.st.borrow_mut().data_directory = dir.map(str::to_string);
    }

    /// Sets the current language id. The default is 1 (English).
    pub fn set_language(&self, id: u32) {
        self.st.borrow_mut().language = id;
    }

    pub fn language(&self) -> u32 {
        self.st.borrow().language
    }

    /// Whether Init registered the radio with the framework's tick and idle
    /// lists (the owner then calls [`Radio::on_tick`] every frame).
    pub fn is_ticking(&self) -> bool {
        self.st.borrow().ticking
    }

    // -- SystemService --------------------------------------------------------

    pub fn get_service_id(&self) -> u32 {
        self.st.borrow().service_id
    }
    pub fn set_service_id(&self, id: u32) {
        self.st.borrow_mut().service_id = id;
    }
    pub fn get_service_priority(&self) -> i32 {
        PRIORITY_RADIO
    }
    pub fn is_service_running(&self) -> bool {
        self.st.borrow().running
    }
    pub fn set_service_running(&self, b: bool) {
        self.st.borrow_mut().running = b;
    }

    /// Initialises the radio.
    pub fn init(self: &Rc<Self>) -> bool {
        let Some(sys) = com::snd_sys() else { return false };
        self.set_sound_system(Some(sys));
        // SetLanguageManager(GetSystemService(1142837360)): see set_language.
        if !self.st.borrow().initialized {
            if self.radio_sound.borrow().is_none() && self.snd_sys.borrow().is_some() {
                let Some(mgr) = com::snd_mgr() else {
                    // No sound manager is available, so initialisation fails.
                    return false;
                };
                // GetDefaultSndDataSourcePlayer2DClassId always returns true.
                let clsid = mgr.get_default_snd_data_source_player_2d_class_id();
                if let Some(snd) = com::create::<dyn SndInterface>(clsid) {
                    snd.init();
                    *self.radio_sound.borrow_mut() = Some(snd);
                }
            }
            let data_dir = self.st.borrow().data_directory.clone();
            if let Some(d) = data_dir {
                self.set_radio_directory(&format!("{d}{RADIO_INIT_DIRECTORY_SUFFIX}"));
                self.setup_disk_stations();
                self.st.borrow_mut().initialized = true;
                if self.st.borrow().is_on {
                    self.st.borrow_mut().is_on = false;
                    self.turn_on(true);
                }
            }
            if let Some(s) = self.sys() {
                s.register_event_handler(self.handler());
            }
        }
        // GetFramework()->AddToTick(this); ->AddToOnIdle(this).
        self.st.borrow_mut().ticking = true;
        true
    }

    /// Shuts the radio down.
    pub fn shutdown(self: &Rc<Self>) -> bool {
        if !self.st.borrow().initialized {
            return true;
        }
        self.remove_all_stations(true);
        if let Some(s) = self.sound()
            && s.is_playing()
        {
            s.stop();
        }
        // Release(), pointer kept (see module docs).
        // RemoveFromTick / RemoveFromOnIdle.
        self.st.borrow_mut().ticking = false;
        if let Some(s) = self.sys() {
            s.unregister_event_handler(&self.handler());
        }
        self.st.borrow_mut().initialized = false;
        true
    }

    /// Per-frame update. It does the same work as `on_idle`.
    pub fn on_tick(&self, _dt: u32) -> bool {
        self.on_idle();
        true
    }

    pub fn is_initialized(&self) -> bool {
        self.st.borrow().initialized
    }

    // -- Radio (primary vtable order) -----------------------------------------

    /// `SetLanguageManager`: see [`Radio::set_language`].
    /// `SetSoundSystem`.
    pub fn set_sound_system(&self, sys: Option<Rc<SndSys>>) {
        *self.snd_sys.borrow_mut() = sys;
    }

    /// Idle-time update.
    pub fn on_idle(&self) -> bool {
        if itunes::using_itunes() {
            if itunes::ready_to_hear_music() && !itunes::is_playing() {
                itunes::play_playlist(None, true, true);
            }
            return false;
        }
        if itunes::is_playing() {
            itunes::stop();
        }
        if !self.st.borrow().is_on || self.stations.borrow().is_empty() {
            return false;
        }
        if let Some(s) = self.sys() {
            s.do_event_data(EVT_RADIO_REFRESH, 0, 0, 0, 0);
        }
        if self.st.borrow().on_demand {
            return false;
        }
        if self.is_fading() {
            return false;
        }
        if self.st.borrow().stop_after_fade {
            self.st.borrow_mut().stop_after_fade = false;
            self.stop_playback();
        }
        match self.current() {
            Some(st) => st.on_idle(),
            None => false,
        }
    }

    /// Handles a sound event sent to the radio.
    pub fn handle_event(&self, evt: &Rc<SndEvent>) -> bool {
        match evt.event_id() {
            EVT_RADIO_STOP => {
                if let Some(s) = self.sound() {
                    s.stop();
                }
                true
            }
            EVT_RADIO_PLAY_NEXT => {
                let Some(s) = self.sound() else { return false };
                if evt.data(0) == 0 && s.is_playing() {
                    return false;
                }
                s.stop();
                if let Some(st) = self.current() {
                    st.set_waiting(false);
                    st.start_playing_next_selection_of_given_type(crate::radio::CYCLE_MUSIC);
                }
                true
            }
            EVT_RADIO_PLAY_SONG => {
                if !evt.has_string() {
                    return true;
                }
                if let Some(s) = self.sound() {
                    s.stop();
                }
                let path = evt.string().unwrap_or_default();
                self.play_song_internal(&path);
                true
            }
            EVT_RADIO_SET_VOLUME => {
                let v = evt.data_u32(0).cast_signed();
                self.st.borrow_mut().volume = v;
                let fading = self.st.borrow().is_fading;
                if let Some(s) = self.sound()
                    && !fading
                {
                    s.set_volume(v);
                }
                true
            }
            EVT_RADIO_REFRESH => {
                if let Some(s) = self.sound() {
                    let (playing, fading) = (s.is_playing(), s.is_fading());
                    let mut st = self.st.borrow_mut();
                    st.is_playing = playing;
                    st.is_fading = fading;
                }
                true
            }
            EVT_RADIO_FADE => {
                if let Some(s) = self.sound()
                    && s.is_playing()
                {
                    let from = s.get_volume();
                    let to = evt.data_u32(0).cast_signed();
                    let ms = evt.data_u32(1);
                    s.fade_volume(from, to, ms, true);
                    self.st.borrow_mut().stop_after_fade = true;
                }
                true
            }
            _ => false,
        }
    }

    /// `GetRadioSound`.
    pub fn get_radio_sound(&self) -> Option<Rc<dyn SndInterface>> {
        self.sound()
    }

    /// Plays a song file. Only existing files are played.
    pub fn play_song(&self, path: &str) -> bool {
        if !rzfs::file_exists(path) {
            return false;
        }
        self.send_play_message(path);
        true
    }

    /// Sends a play event carrying the given path.
    pub fn send_play_message(&self, path: &str) {
        if let Some(s) = self.sys() {
            s.do_event_string(EVT_RADIO_PLAY_SONG, Some(path), 0, 0, 0, 0);
        }
    }

    /// Sends a stop event to the sound system.
    pub fn stop_playback(&self) {
        if let Some(s) = self.sys() {
            s.do_event_data(EVT_RADIO_STOP, 0, 0, 0, 0);
        }
    }

    /// Sends a play-next event. `force` is passed along with it.
    pub fn play_next_song(&self, force: bool) {
        if let Some(s) = self.sys() {
            s.do_event_data(EVT_RADIO_PLAY_NEXT, u32::from(force), 0, 0, 0);
        }
    }

    /// GetCurrentStation(unsigned&).
    pub fn get_current_station(&self, out: &mut u32) -> bool {
        if self.stations.borrow().is_empty() {
            return false;
        }
        *out = self.st.borrow().current_station;
        true
    }

    /// GetCurrentStation(char*): the current station's 4-byte call sign.
    pub fn get_current_station_call_sign(&self) -> Option<[u8; 4]> {
        if self.stations.borrow().is_empty() {
            return None;
        }
        self.current().map(|s| s.get_station_call_sign())
    }

    /// GetStation(unsigned).
    pub fn get_station(&self, i: u32) -> Option<Rc<DiskRadioStation>> {
        self.station_at(i)
    }

    /// Selects the station at index `i`. Out-of-range indices are ignored.
    pub fn set_station(&self, i: u32) -> bool {
        if self.st.borrow().current_station == i {
            return true;
        }
        if let Some(st) = self.current() {
            st.unset_station();
        }
        if !self.st.borrow().is_fading {
            self.stop_playback();
        }
        let n = self.stations.borrow().len().trunc::<u32>();
        if n == 0 {
            return true;
        }
        let cur = if n > i { i } else { n - 1 };
        self.st.borrow_mut().current_station = cur;
        if !self.st.borrow().is_on {
            return true;
        }
        if let Some(st) = self.station_at(cur) {
            st.set_station();
        }
        true
    }

    /// The first four bytes the original copies from the name
    /// (`assign(name, 4)`; bytes past a shorter name's terminator are taken
    /// as 0 here).
    fn name_key(name: &str) -> [u8; 4] {
        let b = name.as_bytes();
        let mut k = [0u8; 4];
        for (i, slot) in k.iter_mut().enumerate() {
            *slot = b.get(i).copied().unwrap_or(0);
        }
        k
    }

    fn find_station_index(&self, name: &str) -> Option<usize> {
        let key = Self::name_key(name);
        let stations: Vec<_> = self.stations.borrow().clone();
        stations.iter().position(|s| s.get_station_call_sign() == key)
    }

    /// Finds a station by its four-byte call sign.
    pub fn get_station_by_name(&self, name: &str) -> Option<Rc<DiskRadioStation>> {
        let i = self.find_station_index(name)?;
        self.station_at(i.trunc::<u32>())
    }

    /// Selects a station by call sign, with optional fade options.
    pub fn set_station_by_name(self: &Rc<Self>, name: &str, fade: Option<FadeOptions>) -> bool {
        if let Some(f) = fade {
            self.st.borrow_mut().is_fading = true;
            if let Some(s) = self.sys() {
                s.do_event_data(EVT_RADIO_FADE, f.target_volume.cast_unsigned(), f.duration_ms.cast_unsigned(), 0, 0);
            }
        }
        if self.stations.borrow().is_empty() {
            self.setup_disk_stations();
        }
        match self.find_station_index(name) {
            Some(i) => self.set_station(i.trunc::<u32>()),
            None => false,
        }
    }

    /// `GetVolume`.
    pub fn get_volume(&self) -> i32 {
        self.st.borrow().volume
    }

    /// Sets the volume. The value is treated as unsigned and clamped to 1024, so negative values become 1024. The result is stored as the volume and as the saved volume, and sent as a volume event unless the radio is muted.
    pub fn set_volume(&self, v: i32) -> bool {
        let v = if (v.cast_unsigned()) < MAX_RADIO_VOLUME as u32 { v } else { MAX_RADIO_VOLUME };
        self.st.borrow_mut().volume = v;
        self.st.borrow_mut().saved_volume = v;
        if self.sound().is_none() || self.st.borrow().mute_count != 0 {
            return true;
        }
        if let Some(s) = self.sys() {
            s.do_event_data(EVT_RADIO_SET_VOLUME, v.cast_unsigned(), 0, 0, 0);
        }
        true
    }

    /// `GetStationCount`.
    pub fn get_station_count(&self) -> u32 {
        self.stations.borrow().len().trunc::<u32>()
    }

    /// IsStationAvailable(name).
    pub fn is_station_available(&self, name: &str) -> bool {
        self.get_station_by_name(name).is_some()
    }

    /// Adds a station to the station list.
    pub fn add_station(self: &Rc<Self>, st: Rc<DiskRadioStation>) -> bool {
        if self.stations.borrow().iter().any(|s| Rc::ptr_eq(s, &st)) {
            return false;
        }
        st.set_radio(&Rc::clone(self));
        st.init();
        self.stations.borrow_mut().push(st);
        if self.stations.borrow().len() == 1 && self.is_on() {
            let _ = self.get_station(0);
            self.on_idle();
        }
        true
    }

    /// Removes a station. The current station index is not adjusted.
    pub fn remove_station(&self, st: &Rc<DiskRadioStation>, _release: bool) -> bool {
        let pos = self.stations.borrow().iter().position(|s| Rc::ptr_eq(s, st));
        match pos {
            Some(p) => {
                let removed = self.stations.borrow_mut().remove(p);
                drop(removed);
                true
            }
            None => false,
        }
    }

    /// RemoveStation(name, release).
    pub fn remove_station_by_name(&self, name: &str, release: bool) -> bool {
        match self.get_station_by_name(name) {
            Some(st) => self.remove_station(&st, release),
            None => false,
        }
    }

    /// RemoveAllStations(release): returns 0.
    pub fn remove_all_stations(&self, _release: bool) -> i32 {
        let old = std::mem::take(&mut *self.stations.borrow_mut());
        drop(old);
        0
    }

    /// Copies the current song name into `out`, but only while playing. Always returns true.
    pub fn get_current_song(&self, out: &mut String) -> bool {
        if self.st.borrow().is_playing {
            *out = self.st.borrow().current_song.clone();
        }
        true
    }

    /// `SetCurrentSong`.
    pub fn set_current_song(&self, s: &str) {
        self.st.borrow_mut().current_song = s.to_string();
    }

    /// `IsPlaying`: the flag refreshed by the -357456765 event.
    pub fn is_playing(&self) -> bool {
        self.st.borrow().is_playing
    }

    /// `IsFading`.
    pub fn is_fading(&self) -> bool {
        self.st.borrow().is_fading
    }

    /// Turns the radio on or off.
    pub fn turn_on(self: &Rc<Self>, on: bool) -> bool {
        let was_on = self.st.borrow().is_on;
        if !on {
            if !was_on {
                return true;
            }
            self.st.borrow_mut().is_on = false;
            if self.sound().is_some() {
                self.stop_playback();
            }
            return true;
        }
        if was_on {
            return true;
        }
        self.st.borrow_mut().is_on = true;
        if self.stations.borrow().is_empty() {
            self.setup_disk_stations();
        }
        if self.stations.borrow().is_empty() || self.sound().is_none() {
            return true;
        }
        if let Some(st) = self.current() {
            st.set_station();
        }
        if let Some(st) = self.current() {
            st.on_idle();
        }
        if let Some(s) = self.sound() {
            let volume = self.st.borrow().volume;
            s.set_volume(volume);
        }
        true
    }

    /// `IsOn`.
    pub fn is_on(&self) -> bool {
        self.st.borrow().is_on
    }

    /// Mutes or unmutes. Mute calls nest. The first mute sends volume 0. The last unmute restores the saved volume, unless that volume is 0.
    pub fn mute(&self, mute: bool) {
        let c = self.st.borrow().mute_count;
        if mute {
            self.st.borrow_mut().mute_count = c + 1;
            if c != 0 {
                return;
            }
            if self.st.borrow().volume != 0
                && self.sound().is_some()
                && let Some(s) = self.sys()
            {
                s.do_event_data(EVT_RADIO_SET_VOLUME, 0, 0, 0, 0);
            }
            return;
        }
        if c == 0 {
            return;
        }
        let c = c - 1;
        self.st.borrow_mut().mute_count = c;
        if c != 0 {
            return;
        }
        let v = self.st.borrow().saved_volume;
        if v == 0 || self.sound().is_none() {
            return;
        }
        if let Some(s) = self.sys() {
            s.do_event_data(EVT_RADIO_SET_VOLUME, v.cast_unsigned(), 0, 0, 0);
        }
    }

    /// Gets an option. Options 0, 1 and 3 are supported. Any other option returns false.
    pub fn get_option(&self, opt: u32) -> bool {
        match opt {
            OPTION_DJ => self.st.borrow().option_dj,
            OPTION_COMMERCIALS => self.st.borrow().option_commercials,
            OPTION_LANGUAGE_FALLBACK => self.st.borrow().option_language_fallback,
            _ => false,
        }
    }

    /// Sets an option. Option 2 is ignored.
    pub fn set_option(&self, value: bool, opt: u32) {
        match opt {
            OPTION_DJ => self.st.borrow_mut().option_dj = value,
            OPTION_COMMERCIALS => self.st.borrow_mut().option_commercials = value,
            OPTION_LANGUAGE_FALLBACK => self.st.borrow_mut().option_language_fallback = value,
            _ => {}
        }
    }

    pub fn radio_directory(&self) -> String {
        self.st.borrow().radio_directory.clone()
    }

    /// `SetRadioDirectory`: only stores it (stations are set up again by
    /// `TurnOn` / SetStation(name) when the list is empty).
    pub fn set_radio_directory(&self, dir: &str) {
        self.st.borrow_mut().radio_directory = dir.to_string();
    }

    /// `SetOnDemandState`: while set, `OnIdle` stops before the station logic.
    pub fn set_on_demand_state(&self, b: bool) {
        self.st.borrow_mut().on_demand = b;
    }

    pub fn on_demand_state(&self) -> bool {
        self.st.borrow().on_demand
    }

    /// Applies a settings block to the radio.
    pub fn read_settings(self: &Rc<Self>, s: &RadioSettings) -> bool {
        let on = s.on != 0;
        self.st.borrow_mut().option_dj = s.option_dj != 0;
        self.st.borrow_mut().option_commercials = s.option_commercials != 0;
        self.st.borrow_mut().option_language_fallback = s.option_language_fallback != 0;
        self.st.borrow_mut().shuffle_setting = s.shuffle;
        self.set_volume(s.volume);
        self.set_station(s.station);
        self.turn_on(on)
    }

    /// Fills in the settings block from the current state. The field at offset 0x14 is left untouched.
    pub fn write_settings(&self, s: &mut RadioSettings) {
        s.volume = self.st.borrow().volume;
        s.on = i32::from(self.st.borrow().is_on);
        s.station = self.st.borrow().current_station;
        s.option_dj = i32::from(self.st.borrow().option_dj);
        s.option_commercials = i32::from(self.st.borrow().option_commercials);
        s.option_language_fallback = i32::from(self.st.borrow().option_language_fallback);
        s.shuffle = self.st.borrow().shuffle_setting;
    }

    /// Builds one station for each subdirectory of the `Stations/` folder under the radio directory that contains a `*.id` file. Stations are added in directory-read order.
    pub fn setup_disk_stations(self: &Rc<Self>) -> bool {
        let mut dir = DirectoryListing::new("", false, false, false);
        let radio_dir = self.st.borrow().radio_directory.clone();
        let stations_dir = format!("{radio_dir}{SZ_RADIO_STATIONS_DIRECTORY_NAME}");
        // The binary also builds `<radio dir>Commercials/` here and never uses it.
        dir.change_directory(&stations_dir, false);
        let mut subdirs = Vec::new();
        dir.read_directory_directory_entries_into_string_list(&mut subdirs, 0);
        order_station_subdirs(&mut subdirs, framework::clock::deterministic());
        let mut count = 0;
        if !subdirs.is_empty() {
            self.remove_all_stations(true);
            // The language directory string is reused for every station.
            let mut lang = String::new();
            for name in &mut subdirs {
                let pattern = format!("{stations_dir}{name}/{SZ_CALL_ID_FILTER}");
                if !rzfs::does_any_entry_exist_that_matches_pattern(&pattern) {
                    continue;
                }
                let st = DiskRadioStation::new();
                self.add_station(st.clone());
                let strategy = i32::from(self.st.borrow().shuffle_setting & 1 != 0);
                st.set_shuffle_strategy(strategy);
                name.push('/');
                let sdir = format!("{stations_dir}{name}");
                st.set_station_directory(&sdir);
                st.set_selection_directory(0, &format!("{sdir}{SZ_RADIO_STATIONS_MUSIC_DIRECTORY_NAME}"));
                st.set_selection_directory(1, &format!("{sdir}{SZ_RADIO_STATIONS_DJ_DIRECTORY_NAME}"));
                self.localize(&st, 1, &mut lang);
                st.set_selection_directory(2, &format!("{radio_dir}{SZ_RADIO_COMMERCIAL_DIRECTORY_NAME}"));
                self.localize(&st, 2, &mut lang);
                st.set_selection_directory(3, &format!("{sdir}{SZ_RADIO_STATIONS_JINGLE_DIRECTORY_NAME}"));
                self.localize(&st, 3, &mut lang);
                st.read_call_sign_from_disk();
                count += 1;
            }
            if self.st.borrow().current_station >= self.stations.borrow().len().trunc::<u32>() {
                self.st.borrow_mut().current_station = 0;
            }
        }
        count != 0
    }

    /// The language part of `SetupDiskStations` for one directory.
    fn localize(&self, st: &DiskRadioStation, t: usize, lang: &mut String) {
        self.get_language_directory_name(0, lang);
        let probe = format!("{}{}", st.selection(t).dir, lang);
        if self.st.borrow().language != 1 && !self.does_at_least_one_sound_entry_exist_for_the_given_directory(&probe) {
            if self.get_option(OPTION_LANGUAGE_FALLBACK) {
                self.get_language_directory_name(1, lang);
            } else {
                lang.clear();
            }
        }
        st.append_selection_directory(t, lang);
    }

    /// Checks whether a directory holds at least one sound file. The directory path plus `*.mp3,*.wav,*.xa,*.m3u,*.pls` is passed as one glob pattern. It only matches a name that literally contains those commas, so in practice it never matches, because a localized directory is never used (see `setup_disk_stations`).
    pub fn does_at_least_one_sound_entry_exist_for_the_given_directory(&self, dir: &str) -> bool {
        rzfs::does_any_entry_exist_that_matches_pattern(&format!("{dir}{SZ_SOUND_FILE_FILTER}"))
    }

    /// Returns the directory name for a language, followed by '/'. Language 0 means the current language.
    pub fn get_language_directory_name(&self, lang: u32, out: &mut String) -> bool {
        let id = if lang == 0 { self.st.borrow().language } else { lang };
        // Maps a language id to its directory name. An id outside 1..44 gives an empty string.
        match framework::language::Language::from_id(id) {
            Some(l) => *out = l.directory_name().to_string(),
            None => out.clear(),
        }
        if out.is_empty() {
            return false;
        }
        out.push('/');
        true
    }

    /// Plays a song. It detaches the data source, sets the file, plays at the radio volume without looping, and remembers the song.
    pub fn play_song_internal(&self, path: &str) {
        let Some(snd) = self.sound() else { return };
        if let Some(h) = snd.clone().query_data_source_holder() {
            h.set_data_source(None, 2);
        }
        snd.set_sound_file(path, 1);
        let volume = self.st.borrow().volume;
        snd.play(volume, false, 1);
        self.set_current_song(path);
    }

    // -- inspection -------------------------------------------------------------

    pub fn stations(&self) -> Vec<Rc<DiskRadioStation>> {
        self.stations.borrow().clone()
    }

    pub fn current_station_index(&self) -> u32 {
        self.st.borrow().current_station
    }

    pub fn current_song(&self) -> String {
        self.st.borrow().current_song.clone()
    }

    pub fn mute_count(&self) -> i32 {
        self.st.borrow().mute_count
    }

    pub fn saved_volume(&self) -> i32 {
        self.st.borrow().saved_volume
    }

    pub fn stop_after_fade(&self) -> bool {
        self.st.borrow().stop_after_fade
    }

    pub fn shuffle_setting(&self) -> i32 {
        self.st.borrow().shuffle_setting
    }
}

crate::concrete_face!(Radio = IID_IGZRADIO);

impl Object for Radio {
    // Answers the radio interface and the system service interface queries. The event handler interface is not answered; init registers the event handler directly.
    framework::interfaces! { Radio {
        id IID_IGZRADIO => |s| s.clone() as framework::DynObj,
        dyn Object,
        id ids::IID_IGZSYSTEMSERVICE => |s| s.clone() as framework::DynObj,
    } }
}

impl SndEventHandler for Radio {
    fn do_event(&self, evt: &Rc<SndEvent>) -> bool {
        self.handle_event(evt)
    }
}

/// Puts the station subdirectories into a filesystem-independent order when running deterministically.
///
/// Raw directory-read order differs between filesystems (APFS yields `Region`, `Mayor`; NTFS yields `Mayor`, `Region`). Each station construction consumes a shuffle from the shared random generator, so deterministic runs need the same construction order on every platform. Reverse ASCII order is stable everywhere and puts `Region` before `Mayor`. Outside deterministic mode the raw order is kept.
fn order_station_subdirs(subdirs: &mut [String], deterministic: bool) {
    if deterministic {
        subdirs.sort_by(|a, b| b.cmp(a));
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn radio_state_is_send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<RadioState>();
    }

    #[test]
    fn defaults_and_options() {
        let r = Radio::new();
        assert_eq!(r.get_service_id(), SERVICE_RADIO);
        assert_eq!(r.language(), 1);
        assert!(!r.is_ticking() && !r.is_service_running());
        r.set_option(false, OPTION_DJ);
        assert!(!r.get_option(OPTION_DJ) && r.get_option(OPTION_COMMERCIALS));
        r.set_current_song("a.wav");
        assert_eq!(r.current_song(), "a.wav");
        r.set_radio_directory("x/");
        assert_eq!(r.radio_directory(), "x/");
    }
}

#[cfg(test)]
mod tests {
    use super::order_station_subdirs;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn deterministic_mode_orders_region_before_mayor_on_any_filesystem() {
        let mut ntfs = names(&["Mayor", "Region"]);
        let mut apfs = names(&["Region", "Mayor"]);
        order_station_subdirs(&mut ntfs, true);
        order_station_subdirs(&mut apfs, true);
        assert_eq!(ntfs, names(&["Region", "Mayor"]));
        assert_eq!(apfs, names(&["Region", "Mayor"]));
    }

    #[test]
    fn live_mode_keeps_raw_directory_order() {
        let mut v = names(&["Mayor", "Region"]);
        order_station_subdirs(&mut v, false);
        assert_eq!(v, names(&["Mayor", "Region"]));
    }
}
