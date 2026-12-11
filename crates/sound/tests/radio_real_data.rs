//! Runs the radio on the shipped data (`GameData/Radio/Stations/{Mayor,Region}`) the way the game's startup drives it: the post-app-init step creates and initialises the service with `DataDirectory` set to `GameData/`, the audio event handler init points it at `GameData/Radio/` and enables it in on-demand state, and selecting station "kmay" / "krgn" picks that station when a city / the region view opens.
//! A fake audio file player stands in for the real one.

use std::cell::{Cell, RefCell};
use std::fs;
use std::rc::Rc;

use sound::com::{self, Object};
use sound::gzsound::mgr::SndMgrImpl;
use sound::gzsound::sys::SndSys;
use sound::interfaces::*;
use sound::radio::{self, CYCLE_COMMERCIAL, CYCLE_DJ, CYCLE_JINGLE, CYCLE_MUSIC, director, itunes, libc};
use sound::{clock, ids, testdata};

const FAKE_CLSID: u32 = 0x7E57_0002;
const SONG_MS: u64 = 30_000;

thread_local! {
    static PLAYED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

struct FakeSnd {
    file: RefCell<String>,
    start: Cell<Option<u64>>,
}

fn fake() -> Rc<dyn SndInterface> {
    Rc::new(FakeSnd { file: RefCell::new(String::new()), start: Cell::new(None) }) as Rc<dyn SndInterface>
}

impl Object for FakeSnd {
    framework::interfaces! { FakeSnd {
        dyn SndInterface,
    } }
}

impl SndInterface for FakeSnd {
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn play(&self, _v: i32, _l: bool, _d: SndDup) -> bool {
        PLAYED.with(|p| p.borrow_mut().push(self.file.borrow().clone()));
        self.start.set(Some(clock::now_ms()));
        true
    }
    fn play_args(&self, _: i32, _: i32, _: i32, _: i32) -> bool {
        false
    }
    fn is_playing(&self) -> bool {
        self.start.get().is_some_and(|t| clock::now_ms() - t < SONG_MS)
    }
    fn stop(&self) -> bool {
        self.start.set(None);
        true
    }
    fn kill(&self) -> bool {
        self.stop()
    }
    fn stop_all_instances(&self) -> bool {
        false
    }
    fn get_use_count(&self) -> i32 {
        0
    }
    fn get_id(&self) -> u32 {
        0
    }
    fn set_id(&self, _: u32) {}
    fn load(&self) -> bool {
        true
    }
    fn unload(&self) -> bool {
        true
    }
    fn is_loaded(&self) -> bool {
        true
    }
    fn pause(&self, _: bool) -> bool {
        false
    }
    fn unpause(&self) -> bool {
        false
    }
    fn is_paused(&self) -> bool {
        false
    }
    fn get_volume(&self) -> i32 {
        0
    }
    fn set_volume(&self, _: i32) -> bool {
        true
    }
    fn fade_volume(&self, _: i32, _: i32, _: u32, _: bool) -> bool {
        true
    }
    fn is_fading(&self) -> bool {
        false
    }
    fn get_pan(&self) -> i32 {
        0
    }
    fn set_pan(&self, _: i32) -> bool {
        true
    }
    fn get_frequency(&self) -> i32 {
        0
    }
    fn set_frequency(&self, _: i32) -> bool {
        true
    }
    fn get_original_frequency(&self) -> i32 {
        0
    }
    fn set_effects_type(&self, _: i32, _: u32) -> bool {
        true
    }
    fn set_effects_level(&self, _: i32, _: u32) -> bool {
        true
    }
    fn get_sound_priority(&self) -> i32 {
        0
    }
    fn set_sound_priority(&self, _: i32) {}
    fn set_name(&self, _: &str) -> bool {
        true
    }
    fn get_name(&self) -> Option<String> {
        None
    }
    fn set_sound_file(&self, path: &str, _s: SndStreamingType) -> bool {
        *self.file.borrow_mut() = path.to_string();
        true
    }
}

fn take_played() -> Vec<String> {
    PLAYED.with(|p| std::mem::take(&mut *p.borrow_mut()))
}

/// Station directories under `GameData/Radio/Stations`, in readdir order, with their `*.id` call sign, as the radio's setup iterates them.
fn expected_stations(radio_dir: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for e in fs::read_dir(format!("{radio_dir}Stations/")).unwrap() {
        let e = e.unwrap();
        if !e.file_type().unwrap().is_dir() {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        let id = fs::read_dir(e.path())
            .unwrap()
            .filter_map(std::result::Result::ok)
            .map(|x| x.file_name().to_string_lossy().into_owned())
            .find(|n| n.to_ascii_lowercase().ends_with(".id"));
        if let Some(id) = id {
            out.push((name, id.trim_end_matches(".id").to_string()));
        }
    }
    out
}

fn mp3s_in_readdir_order(dir: &str) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(std::result::Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.to_ascii_lowercase().ends_with(".mp3"))
        .collect()
}

#[test]
fn shipped_stations_as_the_game_sees_them() {
    let Some(game) = testdata::game_dir() else {
        testdata::skip("GameData");
        return;
    };
    let data_dir = format!("{}/", game.display());
    let radio_dir = format!("{data_dir}Radio/");
    com::reset_thread_registries();
    itunes::reset();
    clock::set_manual(5_000_000);
    let _serial = crate::radio_select::serial();
    libc::srand(1);
    libc::rs_default_reset();
    com::add_service(ids::SERVICE_GZSNDSYS, SndSys::new());
    let mgr = SndMgrImpl::new();
    mgr.set_default_snd_data_source_player_2d_class_id(FAKE_CLSID);
    com::add_service(ids::SERVICE_GZSNDMGR, mgr);
    com::register::<dyn SndInterface>(FAKE_CLSID, fake);
    director::add_classes();

    // Under the data directory, `Res/Music/Radio/` contains no stations.
    let radio = director::post_app_init(Some(&data_dir), 1).expect("radio");
    assert_eq!(radio.radio_directory(), format!("{data_dir}Res/Music/Radio/"));
    assert_eq!(radio.get_station_count(), 0);
    assert!(radio.is_initialized());

    // Initialises the audio event handler with music enabled at volume 720.
    director::audio_event_handler_init(&radio, Some(data_dir.as_str()), true, 720);
    assert_eq!(radio.radio_directory(), radio_dir);
    let want = expected_stations(&radio_dir);
    let got: Vec<(String, String)> = radio
        .stations()
        .iter()
        .map(|s| {
            let d = s.station_directory();
            let name = d.trim_end_matches('/').rsplit('/').next().unwrap().to_string();
            (name, String::from_utf8_lossy(&s.get_station_call_sign()).into_owned())
        })
        .collect();
    eprintln!("stations (readdir order): {got:?}");
    assert_eq!(got, want);
    let mut signs: Vec<_> = got.iter().map(|x| x.1.clone()).collect();
    signs.sort();
    assert_eq!(signs, vec!["kmay".to_string(), "krgn".to_string()]);

    for st in radio.stations() {
        let sdir = st.station_directory();
        assert_eq!(st.selection(0).dir, format!("{sdir}Music/"));
        // English: no existence check, and the shipped tree has no DJ /
        // commercial / jingle directories at all.
        assert_eq!(st.selection(1).dir, format!("{sdir}DJ/English/"));
        assert_eq!(st.selection(2).dir, format!("{radio_dir}Commercials/English/"));
        assert_eq!(st.selection(3).dir, format!("{sdir}Jingle/English/"));
        assert_eq!(st.get_station_description(), st.call_sign_string(), "no .txt: description = call sign");
        assert_eq!(st.shuffle_strategy(), 0);
    }
    // Only the current station (index 0) got SetStation: its lists are loaded.
    let st0 = radio.get_station(0).unwrap();
    let music0 = st0.selection(0).items.clone();
    let mut sorted = music0.clone();
    sorted.sort();
    let mut on_disk = mp3s_in_readdir_order(&st0.selection(0).dir);
    on_disk.sort();
    assert_eq!(sorted, on_disk);
    assert!(st0.is_cycle_type_present(CYCLE_MUSIC));
    for t in [CYCLE_DJ, CYCLE_COMMERCIAL, CYCLE_JINGLE] {
        assert!(!st0.is_cycle_type_present(t));
    }
    assert!(radio.get_station(1).unwrap().selection(0).items.is_empty());
    eprintln!("{} music after SetStation (shuffled): {music0:?}", st0.call_sign_string());

    // The list before shuffling is the readdir order of "*.mp3".
    let probe = radio::DiskRadioStation::new();
    probe.set_selection_directory(0, &st0.selection(0).dir);
    for t in 1..4 {
        probe.set_selection_directory(t, &format!("{}none/", st0.station_directory()));
    }
    probe.load_all_playlists();
    assert_eq!(probe.selection(0).items, mp3s_in_readdir_order(&st0.selection(0).dir));

    // On-demand state: nothing plays until the game picks a station.
    take_played();
    for _ in 0..600 {
        clock::advance(100);
        radio.on_tick(100);
    }
    assert!(take_played().is_empty());

    // Entering a city: mayor station, then 15 minutes of radio.
    director::set_radio_station(&radio, "kmay", 2_000, true);
    let kmay = radio.get_station_by_name("kmay").unwrap();
    assert_eq!(&radio.get_current_station_call_sign().unwrap(), b"kmay");
    let list = kmay.selection(0).items.clone();
    assert_eq!(list.len(), mp3s_in_readdir_order(&kmay.selection(0).dir).len());
    for _ in 0..(15 * 60 * 10) {
        clock::advance(100);
        radio.on_tick(100);
    }
    let songs = take_played();
    let names: Vec<&str> = songs.iter().map(|s| s.rsplit('/').next().unwrap()).collect();
    eprintln!("kmay, 15 min: {names:?}");
    assert!(songs.len() >= 20);
    let mdir = kmay.selection(0).dir.clone();
    for (i, s) in songs.iter().enumerate() {
        assert!(s.starts_with(&mdir), "{s}");
        assert!(fs::metadata(s).is_ok());
        // Music only, round robin from the shuffled list's second entry.
        assert_eq!(*s, format!("{mdir}{}", list[(i + 1) % list.len()]));
    }

    // Region view: the region station.
    director::set_radio_station(&radio, "krgn", 2_000, false);
    let krgn = radio.get_station_by_name("krgn").unwrap();
    for _ in 0..(5 * 60 * 10) {
        clock::advance(100);
        radio.on_tick(100);
    }
    let songs = take_played();
    assert!(!songs.is_empty());
    for s in &songs {
        assert!(s.starts_with(&krgn.selection(0).dir), "{s}");
    }
}
