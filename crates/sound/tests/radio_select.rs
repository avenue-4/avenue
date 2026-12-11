//! Radio + DiskRadioStation selection logic on a synthetic station
//! tree, with a manual clock, fixed libc/libc++ random states and a fake
//! SndInterface that records what the radio asks of it (the radio's sound is a
//! file player: SetDataSource(NULL, 2), SetSoundFile(path, 1), Play(volume,
//! false, 1); `IsPlaying` is the player state).

use sound::com::RoleLookup as _;
use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use framework::cast::*;
use sound::com::{self, Object};
use sound::gzsound::mgr::SndMgrImpl;
use sound::gzsound::sys::SndSys;
use sound::interfaces::*;
use sound::radio::radio::{FadeOptions, Radio, RadioSettings};
use sound::radio::station::{PLAYLIST_MODE_EXCLUDE, PLAYLIST_MODE_INCLUDE};
use sound::radio::{self, CYCLE_COMMERCIAL, CYCLE_DJ, CYCLE_JINGLE, CYCLE_MUSIC, director, itunes, libc};
use sound::{clock, ids};

/// The libc `rand()` state and libc++'s `__rs_g` are process-wide (`framework::libc_rand`,
/// `framework::libcxx`), as in the game; cargo runs the tests of every file of this binary in parallel threads, so
/// every test that reseeds or draws from them holds this one lock (the other files use it too).
pub(crate) fn serial() -> std::sync::MutexGuard<'static, ()> {
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    SERIAL.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

const FAKE_CLSID: u32 = 0x7E57_0001;

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static SONG_MS: Cell<u64> = const { Cell::new(30_000) };
}

fn log(s: String) {
    LOG.with(|l| l.borrow_mut().push(s));
}

fn take_log() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

/// A file player: plays for `SONG_MS` of the manual clock.
struct FakeSnd {
    file: RefCell<String>,
    start: Cell<Option<u64>>,
    volume: Cell<i32>,
    fade_end: Cell<Option<u64>>,
}

impl FakeSnd {
    fn create() -> Rc<dyn SndInterface> {
        Rc::new(FakeSnd {
            file: RefCell::new(String::new()),
            start: Cell::new(None),
            volume: Cell::new(0),
            fade_end: Cell::new(None),
        }) as Rc<dyn SndInterface>
    }
}

impl Object for FakeSnd {
    framework::interfaces! { FakeSnd {
        dyn SndInterface,
        dyn SndDataSourceHolder,
    } }
}

impl SndDataSourceHolder for FakeSnd {
    fn set_data_source(&self, ds: Option<Rc<dyn SndDataSource>>, streaming: SndStreamingType) -> bool {
        log(format!("datasource {} {streaming}", ds.is_some()));
        true
    }
    fn get_data_source(&self) -> Option<Rc<dyn SndDataSource>> {
        None
    }
}

impl SndInterface for FakeSnd {
    fn query_data_source_holder(self: Rc<Self>) -> Option<Rc<dyn SndDataSourceHolder>> {
        Some(self)
    }
    fn init(&self) -> bool {
        log("init".into());
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn play(&self, volume: i32, looped: bool, dup: SndDup) -> bool {
        log(format!("play {} {volume} {looped} {dup}", self.file.borrow()));
        self.start.set(Some(clock::now_ms()));
        true
    }
    fn play_args(&self, _: i32, _: i32, _: i32, _: i32) -> bool {
        false
    }
    fn is_playing(&self) -> bool {
        self.start.get().is_some_and(|t| clock::now_ms() - t < SONG_MS.with(std::cell::Cell::get))
    }
    fn stop(&self) -> bool {
        log("stop".into());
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
        self.volume.get()
    }
    fn set_volume(&self, v: i32) -> bool {
        log(format!("volume {v}"));
        self.volume.set(v);
        true
    }
    fn fade_volume(&self, from: i32, to: i32, ms: u32, enable: bool) -> bool {
        log(format!("fade {from} {to} {ms} {enable}"));
        self.fade_end.set(Some(clock::now_ms() + u64::from(ms)));
        true
    }
    fn is_fading(&self) -> bool {
        self.fade_end.get().is_some_and(|t| clock::now_ms() < t)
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
    fn set_sound_file(&self, path: &str, streaming: SndStreamingType) -> bool {
        log(format!("file {path} {streaming}"));
        *self.file.borrow_mut() = path.to_string();
        true
    }
}

/// Fresh services: sound system, sound manager whose default 2D player is
/// the fake, manual clock, fixed random states.
fn setup(seed: u32) {
    com::reset_thread_registries();
    take_log();
    itunes::reset();
    clock::set_manual(1_000_000);
    libc::srand(seed);
    libc::rs_default_reset();
    com::add_service(ids::SERVICE_GZSNDSYS, SndSys::new());
    let mgr = SndMgrImpl::new();
    mgr.set_default_snd_data_source_player_2d_class_id(FAKE_CLSID);
    com::add_service(ids::SERVICE_GZSNDMGR, mgr);
    com::register::<dyn SndInterface>(FAKE_CLSID, FakeSnd::create);
    director::add_classes();
}

fn touch(p: &Path) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, b"").unwrap();
}

/// <tmp>/Radio/ with one station "Alpha" (call sign "alph"): 12 songs,
/// 4 DJ clips, 3 shared commercials, 2 jingles.
fn build_tree(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("radio_select_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let r = root.join("Radio");
    let st = r.join("Stations/Alpha");
    touch(&st.join("alph.id"));
    for i in 0..12 {
        touch(&st.join(format!("Music/song{i:02}.mp3")));
    }
    for i in 0..4 {
        touch(&st.join(format!("DJ/English/dj{i}.mp3")));
    }
    for i in 0..3 {
        touch(&r.join(format!("Commercials/English/ad{i}.wav")));
    }
    for i in 0..2 {
        touch(&st.join(format!("Jingle/English/j{i}.mp3")));
    }
    root
}

/// The game's sequence: the audio director creates and inits the radio
/// (`DataDirectory` = `root/`, so Init scans the empty `Res/Music/Radio/`),
/// then the audio event handler points it at `Radio/` and turns it on.
fn radio_on(root: &Path) -> Rc<Radio> {
    let radio = director::post_app_init(Some(&format!("{}/", root.display())), 1).expect("radio service");
    assert!(radio.is_ticking());
    assert!(radio.is_initialized());
    assert_eq!(radio.get_station_count(), 0);
    radio.set_radio_directory(&format!("{}/Radio/", root.display()));
    radio.turn_on(true);
    radio
}

fn tick(radio: &Radio, step: u64) {
    clock::advance(step);
    radio.on_tick(step.trunc::<u32>());
}

fn kind(path: &str) -> i32 {
    if path.contains("/Music/") {
        CYCLE_MUSIC
    } else if path.contains("/DJ/") {
        CYCLE_DJ
    } else if path.contains("/Commercials/") {
        CYCLE_COMMERCIAL
    } else if path.contains("/Jingle/") {
        CYCLE_JINGLE
    } else {
        -1
    }
}

fn played(log: &[String]) -> Vec<String> {
    log.iter().filter_map(|l| l.strip_prefix("play ")).map(|l| l.split(' ').next().unwrap().to_string()).collect()
}

#[test]
fn setup_play_sequence_and_sound_calls() {
    let _serial = serial();
    setup(1);
    let root = build_tree("seq");
    let radio = radio_on(&root);
    let st = radio.get_station(0).expect("station");
    assert_eq!(&st.get_station_call_sign(), b"alph");
    assert_eq!(st.get_station_description(), "alph");
    let rdir = format!("{}/Radio/", root.display());
    assert_eq!(st.selection(0).dir, format!("{rdir}Stations/Alpha/Music/"));
    assert_eq!(st.selection(1).dir, format!("{rdir}Stations/Alpha/DJ/English/"));
    assert_eq!(st.selection(2).dir, format!("{rdir}Commercials/English/"));
    assert_eq!(st.selection(3).dir, format!("{rdir}Stations/Alpha/Jingle/English/"));
    assert_eq!(st.selection(0).items.len(), 12);
    assert_eq!(st.selection(0).it, Some(0));
    // Jingles are present on disk but their option (2) is never stored.
    assert!(st.is_cycle_type_present(CYCLE_MUSIC));
    assert!(st.is_cycle_type_present(CYCLE_DJ));
    assert!(st.is_cycle_type_present(CYCLE_COMMERCIAL));
    assert!(!st.is_cycle_type_present(CYCLE_JINGLE));
    // Init created the sound, TurnOn set its volume.
    let first = take_log();
    assert_eq!(first, vec!["init".to_string(), "volume 1024".to_string()]);

    // Nothing for 4 s after the (immediate) arming of the gap timer.
    let music = st.selection(0).items.clone();
    let mut t = 0;
    while t < 3_900 {
        tick(&radio, 100);
        t += 100;
    }
    assert!(played(&take_log()).is_empty());
    // Then the first song: the shuffled list's SECOND entry (the iterator
    // is at begin and is advanced before playing).
    let mut log = Vec::new();
    for _ in 0..200 {
        tick(&radio, 100);
        log.extend(take_log());
        if !played(&log).is_empty() {
            break;
        }
    }
    let p = played(&log);
    assert_eq!(p.len(), 1);
    // The radio's exact calls for a song: stop, detach the data source,
    // file mode, play at the radio volume without loop.
    let i = log.iter().position(|l| l.starts_with("file ")).unwrap();
    assert_eq!(log[i - 2], "stop");
    assert_eq!(log[i - 1], "datasource false 2");
    assert!(log[i].ends_with(" 1"));
    assert!(log[i + 1].starts_with("play ") && log[i + 1].ends_with(" 1024 false 1"));
    if kind(&p[0]) == CYCLE_MUSIC {
        assert_eq!(p[0], format!("{}{}", st.selection(0).dir, music[1]));
    }
    assert_eq!(radio.current_song(), p[0]);
    // GetCurrentSong only answers while the refreshed flag says playing.
    tick(&radio, 100);
    let mut s = String::new();
    assert!(radio.get_current_song(&mut s));
    assert_eq!(s, p[0]);
}

/// Runs `hours` of radio with `SONG_MS` songs and 100 ms ticks; returns the
/// played paths, plus the outcome statistics of every decision tick.
struct Stats {
    songs: Vec<String>,
    music_slot_decisions: u32,
    extra_music_hits: u32,
    dj_decisions: u32,
    dj_played: u32,
    ad_decisions: u32,
    ad_played: u32,
    jingle_decisions: u32,
    jingle_played: u32,
    min_gap_ms: u64,
}

fn simulate(seed: u32, song_ms: u64, total_ms: u64) -> Stats {
    setup(seed);
    SONG_MS.with(|s| s.set(song_ms));
    let root = build_tree(&format!("sim{seed}"));
    let radio = radio_on(&root);
    let st = radio.get_station(0).unwrap();
    take_log();
    let mut s = Stats {
        songs: Vec::new(),
        music_slot_decisions: 0,
        extra_music_hits: 0,
        dj_decisions: 0,
        dj_played: 0,
        ad_decisions: 0,
        ad_played: 0,
        jingle_decisions: 0,
        jingle_played: 0,
        min_gap_ms: u64::MAX,
    };
    // The timer may have been armed during TurnOn (first AddStation).
    let mut arm_time = if st.is_waiting() { Some(clock::now_ms()) } else { None };
    let mut last_end: Option<u64> = None;
    let mut t = 0;
    while t < total_ms {
        clock::advance(100);
        t += 100;
        let now = clock::now_ms();
        let pre_wait = st.is_waiting();
        let pre_idx = st.cycle_index();
        let pre_cycle = st.cycle();
        let pre_extra = st.extra_music_count();
        let decision = pre_wait && arm_time.is_some_and(|a| now - a >= 4_000);
        radio.on_tick(100);
        if !pre_wait && st.is_waiting() {
            arm_time = Some(now);
        }
        let p = played(&take_log());
        for x in &p {
            if let Some(e) = last_end {
                s.min_gap_ms = s.min_gap_ms.min(now - e);
            }
            last_end = Some(now + song_ms);
            s.songs.push(x.clone());
        }
        if !decision {
            assert!(p.is_empty(), "a song started outside a decision tick");
            continue;
        }
        if pre_cycle[pre_idx.wrap::<usize>()] == CYCLE_MUSIC {
            s.music_slot_decisions += 1;
            if st.extra_music_count() > pre_extra {
                s.extra_music_hits += 1;
                assert_eq!(p.len(), 1);
                assert_eq!(kind(&p[0]), CYCLE_MUSIC);
                continue;
            }
        }
        let ty = st.cycle()[st.cycle_index().wrap::<usize>()];
        let hit = p.len() == 1;
        if hit {
            assert_eq!(kind(&p[0]), ty);
        }
        match ty {
            CYCLE_DJ => {
                s.dj_decisions += 1;
                s.dj_played += u32::from(hit);
            }
            CYCLE_COMMERCIAL => {
                s.ad_decisions += 1;
                s.ad_played += u32::from(hit);
            }
            CYCLE_JINGLE => {
                s.jingle_decisions += 1;
                s.jingle_played += u32::from(hit);
            }
            _ => assert!(hit, "a music slot always plays"),
        }
    }
    s
}

#[test]
fn probabilities_over_many_draws() {
    let _serial = serial();
    // ~16 simulated hours of 2 s songs.
    let s = simulate(20_241_113, 2_000, 16 * 3_600_000);
    let r = |a: u32, b: u32| f64::from(a) / f64::from(b);
    eprintln!(
        "songs {} | extra music {}/{} | dj {}/{} | ads {}/{} | jingles {}/{}",
        s.songs.len(),
        s.extra_music_hits,
        s.music_slot_decisions,
        s.dj_played,
        s.dj_decisions,
        s.ad_played,
        s.ad_decisions,
        s.jingle_played,
        s.jingle_decisions
    );
    assert!(s.music_slot_decisions > 3_000 && s.dj_decisions > 1_000 && s.ad_decisions > 1_000);
    assert!((r(s.extra_music_hits, s.music_slot_decisions) - 0.75).abs() < 0.03);
    assert!((r(s.dj_played, s.dj_decisions) - 0.50).abs() < 0.04);
    assert!((r(s.ad_played, s.ad_decisions) - 0.10).abs() < 0.03);
    assert!(s.jingle_decisions > 1_000);
    assert_eq!(s.jingle_played, 0, "option 2 is never set: no jingle ever plays");
    // At least the 4 s gap between the end of a song and the next one.
    assert!(s.min_gap_ms >= 4_000, "min gap {}", s.min_gap_ms);
    // Mode 0 never reshuffles while playing: the music list is walked
    // round robin, so every file plays as often as the others (±1).
    let music: Vec<_> = s.songs.iter().filter(|p| kind(p) == CYCLE_MUSIC).collect();
    let mut counts = std::collections::BTreeMap::new();
    for m in &music {
        *counts.entry((*m).clone()).or_insert(0u32) += 1;
    }
    let (lo, hi) = (counts.values().min().unwrap(), counts.values().max().unwrap());
    assert_eq!(counts.len(), 12);
    assert!(hi - lo <= 1, "round robin over the shuffled list: {lo}..{hi}");
}

#[test]
fn deterministic_sequence() {
    let _serial = serial();
    let a = simulate(7, 30_000, 3 * 3_600_000).songs;
    let b = simulate(7, 30_000, 3 * 3_600_000).songs;
    assert!(a.len() > 250);
    assert_eq!(a, b);
    // Another seed of libc rand changes the interleaving, not the lists.
    let c = simulate(8, 30_000, 3 * 3_600_000).songs;
    assert_ne!(a, c);
}

#[test]
fn shuffle_strategies() {
    let _serial = serial();
    // Strategy 0 (also 2, 3, anything but 1): random_shuffle on the shared
    // libc++ engine, after the station constructor's cycle shuffle.
    for strategy in [0, 2, 3] {
        setup(1);
        let root = build_tree(&format!("strat{strategy}"));
        let st = radio::DiskRadioStation::new();
        let rdir = format!("{}/Radio/Stations/Alpha/", root.display());
        st.set_station_directory(&rdir);
        st.set_selection_directory(0, &format!("{rdir}Music/"));
        for t in 1..4 {
            st.set_selection_directory(t, &format!("{rdir}none/"));
        }
        st.set_shuffle_strategy(strategy);
        st.read_call_sign_from_disk();
        st.load_all_playlists();
        let readdir_order = st.selection(0).items.clone();
        st.shuffle_playlist(strategy);
        // Recompute with the primitives: ctor shuffle of {0,1,2,3}, then the
        // music list shuffle and the first/last swap rule.
        libc::rs_default_reset();
        let mut cyc = vec![0, 1, 2, 3];
        libc::random_shuffle(&mut cyc);
        assert_eq!(st.cycle(), cyc);
        let mut want = readdir_order.clone();
        let old_last = want.last().cloned().unwrap();
        libc::random_shuffle(&mut want);
        if want[0] == old_last {
            let n = want.len();
            want.swap(0, n - 1);
        }
        assert_eq!(st.selection(0).items, want, "strategy {strategy}");
    }
    // Strategy 1: newest modification time first (FileTimeSort).
    setup(1);
    let root = build_tree("strat1");
    let rdir = format!("{}/Radio/Stations/Alpha/", root.display());
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    for i in 0..12 {
        let f = fs::File::options().write(true).open(format!("{rdir}Music/song{i:02}.mp3")).unwrap();
        // song07 newest, then song06... (i * 37 % 12 gives distinct ages).
        f.set_modified(base + Duration::from_secs(((i * 37) % 12).wrap::<u64>() * 60)).unwrap();
    }
    let st = radio::DiskRadioStation::new();
    st.set_station_directory(&rdir);
    st.set_selection_directory(0, &format!("{rdir}Music/"));
    for t in 1..4 {
        st.set_selection_directory(t, &format!("{rdir}none/"));
    }
    st.load_all_playlists();
    let readdir_order = st.selection(0).items.clone();
    st.shuffle_playlist(1);
    let mut want = readdir_order.clone();
    want.sort_by_key(|n| std::cmp::Reverse((n[4..6].parse::<u64>().unwrap() * 37) % 12));
    if want[0] == *readdir_order.last().unwrap() {
        let n = want.len();
        want.swap(0, n - 1);
    }
    assert_eq!(st.selection(0).items, want);
    // ShuffleCycle: a non-music old last type never stays first.
    for _ in 0..200 {
        // `cycle()` returns a `Vec`, not the endless `Iterator::cycle`.
        #[allow(clippy::infinite_iter)]
        let last = *st.cycle().last().unwrap();
        st.shuffle_cycle();
        if last != CYCLE_MUSIC {
            assert_ne!(st.cycle()[0], last);
        }
    }
}

#[test]
fn modifier_list_modes() {
    let _serial = serial();
    for (mode, banned) in [(PLAYLIST_MODE_EXCLUDE, true), (PLAYLIST_MODE_INCLUDE, false)] {
        setup(3);
        SONG_MS.with(|s| s.set(5_000));
        let root = build_tree(&format!("mode{mode}"));
        let radio = radio_on(&root);
        let list: Vec<String> = (0..6).map(|i| format!("song{i:02}.mp3")).collect();
        director::apply_modifier_list(&radio, "alph", &list, mode);
        let st = radio.get_station(0).unwrap();
        assert_eq!(st.playlist_mode(), mode);
        take_log();
        let mut songs = Vec::new();
        for _ in 0..(3_600_000 / 100) {
            tick(&radio, 100);
            songs.extend(played(&take_log()));
        }
        let music: Vec<_> = songs.iter().filter(|p| kind(p) == CYCLE_MUSIC).collect();
        assert!(music.len() > 100);
        for m in music {
            let name = m.rsplit('/').next().unwrap().to_string();
            assert_eq!(list.contains(&name), !banned, "mode {mode}: {name}");
        }
    }
}

#[test]
fn volume_mute_fade_and_station_switch() {
    let _serial = serial();
    setup(5);
    SONG_MS.with(|s| s.set(60_000));
    let root = build_tree("vol");
    // A second station.
    let st2 = root.join("Radio/Stations/Beta");
    touch(&st2.join("beta.id"));
    touch(&st2.join("Music/b.mp3"));
    let radio = radio_on(&root);
    assert_eq!(radio.get_station_count(), 2);
    take_log();
    // SetVolume clamps with an unsigned compare and goes through the event.
    radio.set_volume(5_000);
    assert_eq!(radio.get_volume(), 1024);
    radio.set_volume(-1);
    assert_eq!(radio.get_volume(), 1024);
    radio.set_volume(600);
    assert_eq!(take_log(), vec!["volume 1024", "volume 1024", "volume 600"]);
    // Mute is counted.
    radio.mute(true);
    radio.mute(true);
    radio.mute(false);
    assert_eq!(radio.mute_count(), 1);
    radio.set_volume(700); // muted: stored, not sent
    radio.mute(false);
    assert_eq!(take_log(), vec!["volume 0", "volume 700"]);
    // Let a song start, then switch by call sign with a fade.
    for _ in 0..100 {
        tick(&radio, 100);
    }
    assert_eq!(played(&take_log()).len(), 1);
    let other = if &radio.get_station(0).unwrap().get_station_call_sign() == b"alph" { "beta" } else { "alph" };
    assert!(!director::set_radio_station(&radio, other, 2_000, true));
    let l = take_log();
    assert_eq!(l[0], "fade 700 0 2000 true");
    assert!(radio.is_fading());
    // No StopPlayback while fading; the new station is set (SetStation).
    assert!(!l.contains(&"stop".to_string()));
    assert_eq!(&radio.get_current_station_call_sign().unwrap(), other.as_bytes());
    // When the fade is over, the next idle stops the old song.
    for _ in 0..25 {
        tick(&radio, 100);
    }
    assert!(take_log().contains(&"stop".to_string()));
    assert!(!radio.is_fading());
    assert!(!radio.stop_after_fade());
}

#[test]
fn settings_and_options() {
    let _serial = serial();
    setup(9);
    let root = build_tree("settings");
    let radio = radio_on(&root);
    let mut s = RadioSettings { unused_jingles: 77, ..Default::default() };
    radio.write_settings(&mut s);
    assert_eq!(
        s,
        RadioSettings {
            volume: 1024,
            on: 1,
            station: 0,
            option_dj: 1,
            option_commercials: 1,
            unused_jingles: 77,
            option_language_fallback: 1,
            shuffle: 0
        }
    );
    // Option 2 cannot be stored.
    radio.set_option(true, radio::radio::OPTION_JINGLES);
    assert!(!radio.get_option(radio::radio::OPTION_JINGLES));
    radio.set_option(false, radio::radio::OPTION_DJ);
    assert!(!radio.get_station(0).unwrap().is_cycle_type_present(CYCLE_DJ));
    // ReadSettings: options, volume, station, TurnOn.
    let s2 = RadioSettings {
        volume: 300,
        on: 0,
        station: 0,
        option_dj: 1,
        option_commercials: 0,
        unused_jingles: 0,
        option_language_fallback: 0,
        shuffle: 1,
    };
    radio.read_settings(&s2);
    assert!(!radio.is_on());
    assert_eq!(radio.get_volume(), 300);
    assert!(radio.get_option(radio::radio::OPTION_DJ) && !radio.get_option(radio::radio::OPTION_COMMERCIALS));
    assert_eq!(radio.shuffle_setting(), 1);
    // The struct file round trip (port glue).
    let p = s2.save(&root).unwrap();
    assert_eq!(fs::read(&p).unwrap().len(), 32);
    assert_eq!(RadioSettings::load(&root).unwrap(), s2);
    // Shutdown removes the stations and leaves the tick lists.
    assert!(radio.shutdown());
    assert!(!radio.is_ticking());
    assert!(!radio.is_initialized());
    assert_eq!(radio.get_station_count(), 0);
}

#[test]
fn itunes_path() {
    let _serial = serial();
    setup(11);
    let root = build_tree("itunes");
    let radio = radio_on(&root);
    itunes::take_log();
    // Not using iTunes: IsPlaying is asked every idle (false: no Stop).
    tick(&radio, 100);
    assert_eq!(itunes::take_log(), vec![itunes::ITunesCall::IsPlaying]);
    // Using iTunes: the disk station is not driven.
    itunes::set_using_itunes(true);
    tick(&radio, 100);
    assert!(itunes::take_log().is_empty());
    itunes::set_ready_to_hear_music(true);
    tick(&radio, 100);
    assert_eq!(
        itunes::take_log(),
        vec![itunes::ITunesCall::IsPlaying, itunes::ITunesCall::PlayPlaylist { shuffle: true, repeat: true }]
    );
    take_log();
    for _ in 0..100 {
        tick(&radio, 100);
    }
    assert!(played(&take_log()).is_empty());
}

#[test]
fn init_without_sound_manager_fails_and_query_interface() {
    let _serial = serial();
    com::reset_thread_registries();
    com::add_service(ids::SERVICE_GZSNDSYS, SndSys::new());
    director::add_classes();
    let radio =
        com::get_class_object(radio::CLSID_RZRADIO, ids::IID_IGZSYSTEMSERVICE).unwrap().role::<Radio>().unwrap();
    assert!(!radio.init());
    assert!(!radio.is_ticking());
    assert!(radio.clone().by_id(radio::IID_IGZRADIO).is_some());
    assert!(radio.clone().by_id(ids::IID_IGZUNKNOWN).is_some());
    assert!(radio.clone().by_id(ids::IID_IGZSNDEVENTHANDLER).is_none());
    let st = com::get_class_object(radio::CLSID_RZDISKRADIOSTATION, radio::IID_IGZRADIOSTATION).unwrap();
    assert!(st.role::<radio::DiskRadioStation>().is_some());
    // No sound system at all: Init fails before anything else.
    com::reset_thread_registries();
    let r2 = Radio::new();
    assert!(!r2.init());
    let _ = FadeOptions::default();
    // No file system service (no data directory): Init succeeds but leaves
    // the radio uninitialized, so Shutdown does nothing at all.
    setup(13);
    let r3 = director::post_app_init(None, 1).unwrap();
    assert!(r3.is_ticking() && !r3.is_initialized());
    assert!(r3.shutdown());
    assert!(r3.is_ticking());
}

#[test]
fn language_directories_and_call_sign_quirks() {
    let _serial = serial();
    // French (3) with a real French DJ directory: the "does it have sounds"
    // probe hands "*.mp3,*.wav,..." to fnmatch as one pattern and never
    // matches, so the English fallback (option 3, on) is used anyway; with
    // the option off the language part is dropped.
    for (fallback, want) in [(true, "DJ/English/"), (false, "DJ/")] {
        setup(17);
        let root = build_tree(&format!("lang{fallback}"));
        touch(&root.join("Radio/Stations/Alpha/DJ/French/fr0.mp3"));
        let radio = director::post_app_init(Some(&format!("{}/", root.display())), 3).unwrap();
        radio.set_option(fallback, radio::radio::OPTION_LANGUAGE_FALLBACK);
        radio.set_radio_directory(&format!("{}/Radio/", root.display()));
        radio.turn_on(true);
        let st = radio.get_station(0).unwrap();
        assert!(st.selection(1).dir.ends_with(want), "{}", st.selection(1).dir);
        assert!(!radio.does_at_least_one_sound_entry_exist_for_the_given_directory(&format!(
            "{}/Radio/Stations/Alpha/DJ/French/",
            root.display()
        )));
        let mut name = String::new();
        assert!(radio.get_language_directory_name(0, &mut name));
        assert_eq!(name, "French/");
        assert!(radio.get_language_directory_name(2, &mut name));
        assert_eq!(name, "UKEnglsh/");
    }
    // Call signs are compared on 4 raw bytes: the first four of the name,
    // the first four of the call sign string's buffer (a short one keeps
    // the "????" left-overs after its terminator).
    setup(19);
    let root = build_tree("callsign");
    touch(&root.join("Radio/Stations/Beta/ab.id"));
    touch(&root.join("Radio/Stations/Beta/The Beta Station.txt"));
    touch(&root.join("Radio/Stations/Beta/Music/b.mp3"));
    let radio = radio_on(&root);
    assert!(radio.get_station_by_name("alphXYZ").is_some());
    let beta = radio.stations().into_iter().find(|s| s.call_sign_string() == "ab").unwrap();
    assert_eq!(beta.get_station_call_sign(), [b'a', b'b', 0, b'?']);
    assert!(radio.get_station_by_name("ab").is_none());
    assert_eq!(beta.get_station_description(), "The Beta Station");
}

#[test]
fn welcome_is_played_once() {
    let _serial = serial();
    setup(23);
    SONG_MS.with(|s| s.set(3_000));
    let root = build_tree("welcome");
    touch(&root.join("Radio/Stations/Alpha/Welcome.wav"));
    let radio = radio_on(&root);
    let st = radio.get_station(0).unwrap();
    let log = take_log();
    let p = played(&log);
    assert_eq!(p, vec![format!("{}Welcome.wav", st.station_directory())]);
    assert!(st.welcome_played());
    // SetStation again (switching back): no second welcome.
    assert!(!st.set_station());
    assert!(played(&take_log()).is_empty());
}
