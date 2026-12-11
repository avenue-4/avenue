//! cFreshPlayer / cFreshCellPlayer behaviour with a recording fake sound
//! manager (a sound creator, a renderer and sounds that log every call), on
//! a manual clock: the real scores run deterministically, and the decision
//! rules, probabilities, volume and pitch formulas are checked one by one.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use framework::cast::*;
use framework::random::Random;
use sound::com::{self, Object};
use sound::freshness::cell_player::resolve_sound_id;
use sound::freshness::{self, FreshPlayer, FreshScore, libc_rand, stats, tables};
use sound::gzsound::mgr::SndMgrImpl;
use sound::gzsound::sys::SndSys;
use sound::interfaces::*;
use sound::{clock, ids, resources, testdata};

// One lock for the process-wide libc rand and libc++ generator states, shared by the files of this binary.
use crate::radio_select::serial;

// ---------------------------------------------------------------------------
// The recording fakes
// ---------------------------------------------------------------------------

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static T0: Cell<u64> = const { Cell::new(0) };
    /// How long a non-looped fake sound plays (None: forever, like the Mac
    /// PCM sounds whose IsPlaying never goes back to false).
    static PLAY_MS: Cell<Option<u64>> = const { Cell::new(None) };
    static NEXT: Cell<u32> = const { Cell::new(1) };
    static KNOWN: RefCell<Option<BTreeSet<u32>>> = const { RefCell::new(None) };
    static FREQ: Cell<i32> = const { Cell::new(22050) };
}

fn now() -> u64 {
    clock::now_ms() - T0.with(std::cell::Cell::get)
}
fn log(s: &str) {
    LOG.with(|l| l.borrow_mut().push(format!("{:>6} {s}", now())));
}
fn take_log() -> Vec<String> {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

struct FakeSnd {
    n: u32,
    id: u32,
    volume: Cell<i32>,
    freq: Cell<i32>,
    started: Cell<Option<u64>>,
    looped: Cell<bool>,
    /// (from, to, start, ms)
    fade_state: Cell<Option<(i32, i32, u64, u32)>>,
}

impl FakeSnd {
    fn new(id: u32) -> Rc<Self> {
        let n = NEXT.with(|c| {
            let n = c.get();
            c.set(n + 1);
            n
        });
        Rc::new(FakeSnd {
            n,
            id,
            volume: Cell::new(1024),
            freq: Cell::new(FREQ.with(std::cell::Cell::get)),
            started: Cell::new(None),
            looped: Cell::new(false),
            fade_state: Cell::new(None),
        })
    }
    fn tag(&self) -> String {
        format!("snd{}<{:08x}>", self.n, self.id)
    }
}

impl Object for FakeSnd {
    framework::interfaces! { FakeSnd {
        dyn SndInterface,
        dyn Snd3D,
        dyn SndRegisterSet,
        dyn SndUpdateTarget,
        dyn Object,
    } }
}

impl SndInterface for FakeSnd {
    fn query_snd3d(self: Rc<Self>) -> Option<Rc<dyn Snd3D>> {
        Some(self)
    }
    fn query_register_set(self: Rc<Self>) -> Option<Rc<dyn SndRegisterSet>> {
        Some(self)
    }
    fn query_update_target(self: Rc<Self>) -> Option<Rc<dyn SndUpdateTarget>> {
        Some(self)
    }
    fn init(&self) -> bool {
        true
    }
    fn shutdown(&self) -> bool {
        true
    }
    fn play(&self, volume: i32, looped: bool, dup: SndDup) -> bool {
        log(&format!("{} Play(vol={volume}, loop={looped}, dup={dup})", self.tag()));
        self.volume.set(volume);
        self.looped.set(looped);
        self.started.set(Some(clock::now_ms()));
        true
    }
    fn play_args(&self, _a: i32, _b: i32, _c: i32, _d: i32) -> bool {
        true
    }
    fn is_playing(&self) -> bool {
        match (self.started.get(), PLAY_MS.with(std::cell::Cell::get)) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(s), Some(d)) => self.looped.get() || clock::now_ms() < s + d,
        }
    }
    fn stop(&self) -> bool {
        log(&format!("{} Stop", self.tag()));
        true
    }
    fn kill(&self) -> bool {
        log(&format!("{} Kill", self.tag()));
        true
    }
    fn stop_all_instances(&self) -> bool {
        true
    }
    fn get_use_count(&self) -> i32 {
        0
    }
    fn get_id(&self) -> u32 {
        self.id
    }
    fn set_id(&self, _id: u32) {}
    fn load(&self) -> bool {
        true
    }
    fn unload(&self) -> bool {
        true
    }
    fn is_loaded(&self) -> bool {
        true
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
    fn get_volume(&self) -> i32 {
        match self.fade_state.get() {
            Some((from, to, start, ms)) => {
                let e = clock::now_ms() - start;
                if ms == 0 || e >= u64::from(ms) {
                    to
                } else {
                    from + (i64::from(to - from) * e.cast_signed() / i64::from(ms)).trunc::<i32>()
                }
            }
            None => self.volume.get(),
        }
    }
    fn set_volume(&self, volume: i32) -> bool {
        log(&format!("{} SetVolume({volume})", self.tag()));
        self.fade_state.set(None);
        self.volume.set(volume);
        true
    }
    fn fade_volume(&self, from: i32, to: i32, ms: u32, enable: bool) -> bool {
        log(&format!("{} FadeVolume({from}, {to}, {ms} ms, {enable})", self.tag()));
        self.fade_state.set(Some((from, to, clock::now_ms(), ms)));
        true
    }
    fn is_fading(&self) -> bool {
        self.fade_state.get().is_some()
    }
    fn get_pan(&self) -> i32 {
        0
    }
    fn set_pan(&self, _pan: i32) -> bool {
        true
    }
    fn get_frequency(&self) -> i32 {
        self.freq.get()
    }
    fn set_frequency(&self, freq: i32) -> bool {
        log(&format!("{} SetFrequency({freq})", self.tag()));
        self.freq.set(freq);
        true
    }
    fn get_original_frequency(&self) -> i32 {
        22050
    }
    fn set_effects_type(&self, _t: i32, _x: u32) -> bool {
        true
    }
    fn set_effects_level(&self, _l: i32, _x: u32) -> bool {
        true
    }
    fn get_sound_priority(&self) -> i32 {
        0
    }
    fn set_sound_priority(&self, _p: i32) {}
    fn set_name(&self, _name: &str) -> bool {
        true
    }
    fn get_name(&self) -> Option<String> {
        None
    }
    fn set_sound_file(&self, _path: &str, _s: SndStreamingType) -> bool {
        true
    }
}

impl Snd3D for FakeSnd {
    fn as_igzsnd(self: Rc<Self>) -> Option<Rc<dyn SndInterface>> {
        Some(self)
    }
    fn get_position(&self, _x: &mut f32, _y: &mut f32, _z: &mut f32) {}
    fn set_position(&self, x: f32, y: f32, z: f32) -> bool {
        log(&format!("{} SetPosition({x}, {y}, {z})", self.tag()));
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
    fn set_minimum_distance(&self, d: f32) -> bool {
        log(&format!("{} SetMinimumDistance({d})", self.tag()));
        true
    }
    fn get_maximum_distance(&self, _d: &mut f32) {}
    fn set_maximum_distance(&self, d: f32) -> bool {
        log(&format!("{} SetMaximumDistance({d})", self.tag()));
        true
    }
    fn set_head_relative(&self, b: bool) -> bool {
        log(&format!("{} SetHeadRelative({b})", self.tag()));
        true
    }
    fn get_head_relative(&self) -> bool {
        false
    }
}

impl SndRegisterSet for FakeSnd {
    fn query_snd(self: Rc<Self>) -> Option<Rc<dyn SndInterface>> {
        Some(self)
    }
    fn set_register_val(&self, id: i32, value: i32, no_notify: bool) -> bool {
        log(&format!("{} SetRegisterVal({id}, {value}, {no_notify})", self.tag()));
        true
    }
    fn get_register_val(&self, _id: i32) -> i32 {
        0
    }
    fn clear_register_val(&self, _id: i32, _nn: bool) {}
    fn has_register_val(&self, _id: i32) -> bool {
        false
    }
    fn set_register_float(&self, _id: u32, _v: f32, _nn: bool) -> bool {
        true
    }
    fn get_register_float(&self, _id: u32) -> f32 {
        0.0
    }
}

impl SndUpdateTarget for FakeSnd {
    fn query_snd(self: Rc<Self>) -> Option<Rc<dyn SndInterface>> {
        Some(self)
    }
    fn update(&self, _dt: i32) -> bool {
        false
    }
}

struct Creator;

impl Object for Creator {
    framework::interfaces! { Creator {
        dyn SoundCreator,
    } }
}

impl SoundCreator for Creator {
    fn create(&self, id: u32, _a3: u32, _v: Option<&framework::VariantValue>) -> Option<Rc<dyn SndInterface>> {
        let known = KNOWN.with(|k| k.borrow().as_ref().is_none_or(|s| s.contains(&id)));
        if !known {
            log(&format!("GetSound({id:08x}) -> none"));
            return None;
        }
        let s = FakeSnd::new(id);
        log(&format!("GetSound({id:08x}) -> {}", s.tag()));
        Some(s)
    }
    fn register_sound_def(&self, _g: u32, _n: &str, _a: u32, _v: Option<&framework::VariantValue>) -> bool {
        false
    }
    fn register_track_def_parser(&self, _p: Option<Rc<dyn Object>>) -> bool {
        false
    }
}

struct Renderer;

impl Object for Renderer {
    framework::interfaces! { Renderer {
        dyn SndRenderer,
    } }
}

impl SndRenderer for Renderer {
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

/// A sound system + manager with the fake renderer and creator.
fn setup(known: Option<BTreeSet<u32>>, play_ms: Option<u64>) -> (Rc<SndSys>, Rc<SndMgrImpl>) {
    com::reset_thread_registries();
    resources::reset();
    stats::reset();
    libc_rand::set_state(1);
    clock::set_manual(100_000);
    T0.with(|t| t.set(100_000));
    NEXT.with(|n| n.set(1));
    PLAY_MS.with(|p| p.set(play_ms));
    KNOWN.with(|k| *k.borrow_mut() = known);
    take_log();
    freshness::director::add_classes();
    let sys = SndSys::new();
    com::add_service(ids::SERVICE_GZSNDSYS, sys.clone());
    let mgr = SndMgrImpl::new();
    com::add_service(ids::SERVICE_GZSNDMGR, mgr.clone());
    mgr.init();
    sys.register_renderer(Rc::new(Renderer));
    mgr.register_snd_creator(Rc::new(Creator));
    (sys, mgr)
}

fn new_player() -> Rc<FreshPlayer> {
    // the class answers cIFreshPlayer (its only face); the test drives the
    // concrete player, made the way the class factory makes it
    let i = com::get_class_object(ids::CLSID_FRESHPLAYER, freshness::IID_IFRESHPLAYER).expect("cFreshPlayer class");
    assert!(freshness::as_ifresh_player(i).is_some());
    FreshPlayer::new()
}

/// Drives the player the way SndSys's 250 ms list does, plus the SDL
/// timers (fades), for `n` ticks.
fn run(p: &FreshPlayer, n: u32) {
    for _ in 0..n {
        clock::advance(250);
        sound::mac::sdl_timer::pump();
        p.update(250);
    }
}

/// A version 7 score text from a header row and cell rows (tab separated).
fn score_text(header: &str, cells: &[&str]) -> Vec<u8> {
    let mut s = String::from("version 7\r\n#\theader\r\n");
    s.push('\t');
    s.push_str(&header.split_whitespace().collect::<Vec<_>>().join("\t"));
    s.push_str("\r\n#\tcells\r\n");
    for c in cells {
        s.push('\t');
        s.push_str(&c.split_whitespace().collect::<Vec<_>>().join("\t"));
        s.push_str("\r\n");
    }
    s.into_bytes()
}

/// A cell row: vol volRand LR FB panRand fin fout dly dlyRand loop loop? quant
/// prob pitchL pitchH fast group stereo name.
fn cell(vol: i32, prob: i32, group: i32, name: &str) -> String {
    format!("{vol} 0 512 512 0 0 0 0 0 8 0 0 {prob} 0 0 0 {group} 0 {name}")
}

fn player_with(text: &[u8]) -> Rc<FreshPlayer> {
    let s = FreshScore::new();
    assert!(s.load_score_data(text));
    let p = new_player();
    p.init_score(s, "");
    p
}

// ---------------------------------------------------------------------------
// Real scores
// ---------------------------------------------------------------------------

struct Real {
    scores: Vec<(persist::ResourceKey, Vec<u8>)>,
    ids: BTreeSet<u32>,
}

fn real() -> Option<Real> {
    let dat = testdata::game_file("Sound.dat").or_else(|| testdata::skip("Sound.dat"))?;
    let mut mgr = persist::PersistResourceManager::new();
    mgr.load_archive_from_path(&dat).unwrap();
    let keys: Vec<_> = mgr.keys_by_type(ids::TYPE_SOUND).copied().collect();
    let mut scores = Vec::new();
    let mut ids_ = BTreeSet::new();
    for k in keys {
        ids_.insert(k.instance_id);
        let d = mgr.get_resource(&k).unwrap();
        if d.starts_with(b"version") {
            scores.push((k, d));
        }
    }
    scores.sort_by_key(|(k, _)| (k.group_id, k.instance_id));
    Some(Real { scores, ids: ids_ })
}

/// Init(key) through the resource manager, Reseed(seed), Play, `ticks` x
/// 250 ms, Stop, Shutdown; returns the call log.
fn run_real(
    key: &persist::ResourceKey,
    ids_: &BTreeSet<u32>,
    seed: u32,
    ticks: u32,
    play_ms: Option<u64>,
) -> Vec<String> {
    setup(Some(ids_.clone()), play_ms);
    resources::add_dat_file(&testdata::game_file("Sound.dat").unwrap()).unwrap();
    let p = new_player();
    assert!(p.init_key(key), "Init({key:?})");
    p.reseed(seed);
    p.play();
    run(&p, ticks);
    log(&format!(
        "busy={} playing={} loaded={} starts={}",
        p.num_cells_busy(),
        p.num_cells_playing(),
        stats::num_snds_loaded(),
        stats::num_starts()
    ));
    p.stop();
    p.shutdown();
    take_log()
}

#[test]
fn real_scores_run_deterministically() {
    let _serial = serial();
    let Some(r) = real() else { return };
    let mut total_starts = 0;
    for (k, _) in &r.scores {
        for play_ms in [None, Some(1800)] {
            let a = run_real(k, &r.ids, 0x5eed, 240, play_ms);
            let b = run_real(k, &r.ids, 0x5eed, 240, play_ms);
            assert_eq!(a, b, "same seed, same calls ({:08x})", k.instance_id);
            total_starts += a.iter().filter(|l| l.contains("Play(")).count();
        }
    }
    println!("{} scores x 2 renderer modes, 60 s each: {total_starts} Play calls", r.scores.len());
    assert!(total_starts > 0);
}

/// The real libc `rand()` spans 0..2^31-1 while alCellProbMultiplier was made
/// for a 15-bit rand (index 10 is 32767), so on the Mac a cell of
/// probability p starts with chance `table[p] / cellsInArea / 2^31` per
/// evaluation: the shipped scores (no probability 20 anywhere) are close to
/// silent. With the libc state of a fresh process the very first `rand()` is
/// 16807, which is below the thresholds of a few scores.
#[test]
fn documented_sequence_highway_score() {
    let _serial = serial();
    let Some(r) = real() else { return };
    // EA60CE77:3ECD27B1: highway traffic, 2 x 3, tempo 237, BPB 2, min 3,
    // max 4, five cells of probability 15 (threshold 90000 / 5 = 18000).
    let key = r.scores.iter().find(|(k, _)| k.instance_id == 0x3ECD_27B1).unwrap().0;
    let log_ = run_real(&key, &r.ids, 0x5eed, 12 * 60 * 4, None);
    println!("--- ea60ce77:3ecd27b1, seed 0x5eed, libc rand from state 1, Mac-like sounds, 12 min ---");
    for l in &log_ {
        println!("{l}");
    }
    let plays: Vec<&String> = log_.iter().filter(|l| l.contains("Play(")).collect();
    let times: Vec<u64> = plays.iter().map(|l| l.split_whitespace().next().unwrap().parse().unwrap()).collect();
    assert_eq!(times, [500, 221_750, 715_750], "starts (ms after Play)");
    // The call order of one start.
    let first = log_.iter().position(|l| l.contains("GetSound(")).unwrap();
    let tag = log_[first].rsplit(' ').next().unwrap().to_string();
    let calls: Vec<String> = log_
        .iter()
        .filter(|l| l.contains(&tag))
        .map(|l| l.split_whitespace().skip(1).collect::<Vec<_>>().join(" "))
        .collect();
    println!("{calls:#?}");
    assert!(calls[0].starts_with("GetSound(9ecd27aa)"));
    assert!(calls[1].ends_with("SetRegisterVal(28, 1, false)"));
    assert!(calls[2].ends_with("SetHeadRelative(true)"));
    assert!(calls[3].ends_with("SetMinimumDistance(100)"));
    assert!(calls[4].ends_with("SetMaximumDistance(1000)"));
    assert!(calls[5].contains("SetPosition("));
    assert!(calls[6].ends_with("Play(vol=0, loop=false, dup=1)"), "the first Play uses the not-yet-computed volume");
    assert!(calls[7].contains("SetVolume("));
    assert!(calls[8].contains("SetFrequency("), "pitch -1..1");
    assert!(log_.last().unwrap().contains("busy=3 playing=3"), "Mac PCM sounds never end");
}

#[test]
fn construction_score_is_silent_for_ten_seconds() {
    let _serial = serial();
    let Some(r) = real() else { return };
    // 0A5BCDA5:2B993991: thresholds 4461 (p 13), 2520 (p 10), 23076 (p 18)...
    // against rand() values around 1e9: nothing starts in 10 s (the first
    // start of this run comes after 5856 s).
    let key = r.scores.iter().find(|(k, _)| k.instance_id == 0x2B99_3991).unwrap().0;
    let log_ = run_real(&key, &r.ids, 0x5eed, 40, None);
    assert!(!log_.iter().any(|l| l.contains("GetSound(")), "{log_:?}");
}

#[test]
fn beat_counter_overflow_stalls_the_engine() {
    let _serial = serial();
    setup(None, None);
    // Tempo 6000: a beat every 10 ms. `(n - base) * 60000` overflows at
    // n - base = 35792 and the unsigned compare then never fires again.
    let p = player_with(&score_text("1024 0 0 4 1 1 6000 8 0 0 1 1 0 0", &[&cell(1024, 0, 0, "a_00000001.xa")]));
    p.play();
    run(&p, 1600);
    assert_eq!(p.beat_state().1, 7 + 35792);
    run(&p, 400);
    assert_eq!(p.beat_state().1, 7 + 35792, "stalled");
    // SetTempo restarts the timer and sets beat = base + beat-in-bar.
    p.set_tempo(5999);
    run(&p, 1);
    assert!(p.beat_state().1 < 7 + 35792);
}

// ---------------------------------------------------------------------------
// Rules, one by one
// ---------------------------------------------------------------------------

#[test]
fn prob_of_cell_starting_rules() {
    let _serial = serial();
    setup(None, None);
    // 1 row x 6 cols, sel 5/5 so everything is in the area.
    let text = score_text(
        "1024 0 0 6 1 6 60 8 5 5 1 1 0 0",
        &[
            &cell(1024, 0, 0, "a_00000001.xa"),
            &cell(1024, -3, 0, "b_00000002.xa"),
            &cell(1024, 25, 2, "c_00000003.xa"),
            &cell(1024, 20, 0, "d_00000004.xa"),
            &cell(1024, 1, 2, "e_00000005.xa"),
            &cell(1024, 19, 0, "f_00000006.xa"),
        ],
    );
    let p = player_with(&text);
    p.play();
    let (n, _) = p.area_counts();
    assert_eq!(n, 6, "UpdatePlayerInfo counted the present cells");
    assert_eq!(p.prob_of_cell_starting(0, 0, 0), 0, "probability 0");
    assert_eq!(p.prob_of_cell_starting(0, 1, 0), 0, "negative probability");
    assert_eq!(p.get_score(0).unwrap().get_cell(0, 1, 0).unwrap().get_probability(), 0, "clamped to 0");
    assert_eq!(p.prob_of_cell_starting(0, 2, 0), 100, ">= 21 is certain");
    assert_eq!(p.get_score(0).unwrap().get_cell(0, 2, 0).unwrap().get_probability(), 20, "clamped to 20");
    assert_eq!(p.prob_of_cell_starting(0, 2, 2), 101, "certain and of the hint's group");
    assert_eq!(p.prob_of_cell_starting(0, 3, 0), 100);
    assert_eq!(p.prob_of_cell_starting(0, 4, 2), 2, "group of the hint, no rand()");
    // rand() < alCellProbMultiplier[p] / 6: the first values of the Mac
    // libc are 16807, 282475249.
    libc_rand::set_state(1);
    assert_eq!(p.prob_of_cell_starting(0, 4, 0), i32::from(16807 < 600 / 6));
    assert_eq!(p.prob_of_cell_starting(0, 5, 0), i32::from(282475249 < 40_000_000 / 6));
    assert_eq!(libc_rand::state(), 282475249, "one rand() per probabilistic cell");
    assert_eq!(p.prob_of_cell_starting(0, 6, 0), 0, "empty slot");

    // Busy, dead, group member busy, exclusion busy, last subtracted.
    let cp = p.get_cell_player(0, 3, 0).unwrap();
    assert!(cp.start());
    assert_eq!(p.prob_of_cell_starting(0, 3, 0), 0, "busy");
    let c2 = p.get_cell_player(0, 2, 0).unwrap();
    c2.set_dead(true);
    assert_eq!(p.prob_of_cell_starting(0, 2, 0), 0, "dead");
    c2.set_dead(false);
    let c4 = p.get_cell_player(0, 4, 0).unwrap();
    assert!(c4.start());
    assert_eq!(p.prob_of_cell_starting(0, 2, 0), 0, "another cell of group 2 is busy");
    c4.set_dying(true);
    assert_eq!(p.prob_of_cell_starting(0, 2, 0), 100, "a dying group member does not block");
    p.subtract_cell(0, 2);
    assert_eq!(p.prob_of_cell_starting(0, 2, 0), 0, "the last subtracted cell");
}

#[test]
fn reseed_blocks_cell_0_0() {
    let _serial = serial();
    // Reseed zeroes the last subtracted and started cells, so
    // ProbOfCellStarting(0, 0) is 0 afterwards; Init sets them to -1.
    setup(None, None);
    let p = player_with(&score_text(
        "1024 0 0 4 1 2 60 8 5 5 1 1 0 0",
        &[&cell(1024, 20, 0, "a_00000001.xa"), &cell(1024, 20, 0, "b_00000002.xa")],
    ));
    assert_eq!(p.prob_of_cell_starting(0, 0, 0), 100);
    p.reseed(1);
    assert_eq!(p.prob_of_cell_starting(0, 0, 0), 0);
    assert_eq!(p.prob_of_cell_starting(0, 1, 0), 100);
}

#[test]
fn subtract_path_when_pri_is_set() {
    let _serial = serial();
    setup(None, None);
    // pri 1, SelX 0: Play's SetXPos(0) leaves only column 0 in the area.
    // Looped cells (loop? = 1) keep playing until killed.
    let looped = |prob: i32, name: &str| format!("1024 0 512 512 0 0 0 0 0 8 1 0 {prob} 0 0 0 0 0 {name}");
    let p = player_with(&score_text(
        "1024 1 0 6 1 4 60 8 0 0 1 1 0 0",
        &[
            &looped(10, "a_00000001.xa"),
            &looped(20, "b_00000002.xa"),
            &looped(20, "c_00000003.xa"),
            &looped(20, "d_00000004.xa"),
        ],
    ));
    p.play();
    assert_eq!(p.get_x_pos(), 0);
    for c in 1..4 {
        assert!(p.get_cell_player(0, c, 0).unwrap().start());
    }
    let (r, c) = p.cell_to_subtract().expect("a cell to stop");
    assert!(r == 0 && (1..4).contains(&c), "an outside playing cell: {r},{c}");
    // Inside only: a playing cell of probability != 20.
    for c in 1..4 {
        p.get_cell_player(0, c, 0).unwrap().kill();
    }
    assert!(p.cell_to_subtract().is_none(), "nothing playing");
    assert!(p.get_cell_player(0, 0, 0).unwrap().start());
    assert_eq!(p.cell_to_subtract(), Some((0, 0)));
    // Through Update: the decision beat marks one dying and the same beat's
    // cell player Update kills it (looped + dying + counter != 0).
    p.get_cell_player(0, 0, 0).unwrap().kill();
    for c in 1..4 {
        assert!(p.get_cell_player(0, c, 0).unwrap().start());
    }
    // The same beat may add a cell: (0,0) has probability 10 and is the
    // only cell of the area, threshold 32767 / 1, and the first rand() of
    // the libc state 1 is 16807.
    libc_rand::set_state(1);
    p.update(0);
    let outside = (1..4).filter(|&c| p.get_cell_player(0, c, 0).unwrap().is_playing()).count();
    assert_eq!(outside, 2, "one of the three outside cells was retired");
    assert!(p.get_cell_player(0, 0, 0).unwrap().is_playing(), "rand() 16807 < 32767");
    assert_eq!(p.num_cells_dying(), 0, "Kill clears the dying flag");
    // ToggleCell subtracts a busy cell and starts an idle one.
    p.toggle_cell(0, 0);
    assert!(!p.get_cell_player(0, 0, 0).unwrap().is_busy());
    p.toggle_cell(0, 0);
    assert!(p.get_cell_player(0, 0, 0).unwrap().is_playing());
}

#[test]
fn exclusion_cells_block_while_busy() {
    let _serial = serial();
    setup(None, None);
    // Cell (0,0) excludes (x=1, y=0).
    let text = score_text(
        "1024 0 0 6 1 2 60 8 5 5 1 1 0 0",
        &[&format!("{} (1,0)", cell(1024, 20, 0, "a_00000001.xa")), &cell(1024, 20, 0, "b_00000002.xa")],
    );
    let p = player_with(&text);
    p.play();
    assert_eq!(p.prob_of_cell_starting(0, 0, 0), 100);
    assert!(p.get_cell_player(0, 1, 0).unwrap().start());
    assert_eq!(p.prob_of_cell_starting(0, 0, 0), 0, "the excluded cell is busy");
    assert_eq!(p.prob_of_cell_starting(0, 1, 0), 0, "busy itself");
}

#[test]
fn selection_area() {
    let _serial = serial();
    setup(None, None);
    let mut cells = Vec::new();
    for i in 0..(5 * 7) {
        cells.push(cell(1024, 5, 0, &format!("c_{:08x}.xa", i + 1)));
    }
    let refs: Vec<&str> = cells.iter().map(std::string::String::as_str).collect();
    let p = player_with(&score_text("1024 0 0 6 5 7 60 8 2 1 1 1 0 0", &refs));
    // Init: x = y = 1, SelX = 2 (cols), SelY = 1 (rows).
    assert!(p.cell_is_in_selection_area(0, 3));
    assert!(p.cell_is_in_selection_area(2, 0));
    assert!(!p.cell_is_in_selection_area(3, 1), "|3 - 1| > SelY");
    assert!(!p.cell_is_in_selection_area(1, 4), "|4 - 1| > SelX");
    assert_eq!(p.area_counts().0, 3 * 4, "Init counts the slots of the area");
    // SetXPos(v): v * cols / 1000 clamped to [SelX, cols - SelX - 1].
    p.set_x_pos(1000);
    assert_eq!(p.get_x_pos(), 4);
    p.set_x_pos(0);
    assert_eq!(p.get_x_pos(), 2);
    p.set_y_pos(500);
    assert_eq!(p.get_y_pos(), 2);
    assert_eq!((p.get_first_selectable_row(), p.get_last_selectable_row()), (1, 3));
    assert_eq!((p.get_first_selectable_column(), p.get_last_selectable_column()), (0, 4));
    p.set_selection_area_max_distances(9, 9);
    assert_eq!((p.get_first_selectable_row(), p.get_last_selectable_row()), (0, 4));
    assert_eq!((p.get_first_selectable_column(), p.get_last_selectable_column()), (0, 6));
    // row - y == INT_MIN: |INT_MIN| stays negative, so it passes.
    assert!(p.cell_is_in_selection_area(i32::MIN + 2, 0));
}

#[test]
fn decision_beats() {
    let _serial = serial();
    // Cells that never start (probability 0): every decision beat calls
    // GetCellToAdd once.
    for (bpb, expect) in [(8, vec![7, 2, 7, 2]), (4, vec![3, 3, 3, 3]), (2, vec![1, 1, 1, 1])] {
        setup(None, None);
        let text = score_text(&format!("1024 0 0 4 1 1 60 {bpb} 0 0 1 1 0 0"), &[&cell(1024, 0, 0, "a_00000001.xa")]);
        let p = player_with(&text);
        p.play();
        let mut seen = Vec::new();
        // 60 bpm: one beat per second; the first beat is due at once. The
        // counter is zeroed by the every-10-s report reset at the start of
        // an Update, so a smaller value means "reset, then counted".
        for _ in 0..(bpb * 4 + 2) {
            let (b, _, _) = p.beat_state();
            let before = stats::num_get_cell_to_adds();
            p.update(0);
            let after = stats::num_get_cell_to_adds();
            let delta = if after < before { after } else { after - before };
            if delta > 0 {
                seen.push(b);
            }
            clock::advance(1000);
        }
        assert_eq!(&seen[..4], &expect[..], "BPB {bpb}");
    }
    // Catch-up: one Update after 10 s processes every due beat.
    setup(None, None);
    let p = player_with(&score_text("1024 0 0 4 1 1 60 8 0 0 1 1 0 0", &[&cell(1024, 0, 0, "a_00000001.xa")]));
    p.play();
    clock::advance(10_000);
    p.update(0);
    assert_eq!(p.beat_state(), (2, 18, 7), "beats 7..=17 processed, beat-in-bar wrapped 8 -> 1");
    assert_eq!(stats::num_beat_updates(), 11);
    // SetTempo: beat = base + beat-in-bar, timer restarted.
    p.set_tempo(120);
    assert_eq!(p.beat_state(), (2, 9, 7));
}

#[test]
fn cell_to_add_scans_from_a_random_start() {
    let _serial = serial();
    setup(None, None);
    let mut cells = Vec::new();
    for i in 0..9 {
        cells.push(cell(1024, 20, 0, &format!("c_{:08x}.xa", i + 1)));
    }
    let refs: Vec<&str> = cells.iter().map(std::string::String::as_str).collect();
    let p = player_with(&score_text("1024 0 0 9 3 3 60 8 1 1 1 1 0 0", &refs));
    // Not playing: Reseed does not Stop/Play.
    assert_eq!((p.get_x_pos(), p.get_y_pos()), (1, 1));
    p.reseed(77);
    let mut rng = Random::new(77);
    let (r, c) = p.cell_to_add(0).expect("a cell to start");
    let v = rng.random_uint32_uniform_raw();
    let start = ((((v >> 8) & 0xff) % 3).cast_signed(), ((v & 0xff) % 3).cast_signed());
    assert_eq!((r, c), start, "all cells certain: the random start wins");
    // With the start busy the next cell of the scan wins: the same row,
    // the next column, wrapping to column 0.
    assert!(p.get_cell_player(r.cast_unsigned(), c.cast_unsigned(), 0).unwrap().start());
    p.reseed(77);
    let (r2, c2) = p.cell_to_add(0).expect("a cell to start");
    assert_eq!((r2, c2), (start.0, (start.1 + 1) % 3));
}

#[test]
fn start_volume_pitch_and_3d() {
    let _serial = serial();
    setup(None, None);
    // vol 714, vol random, fade in 0, pitch -1..3, looped, loop 6.
    let text =
        score_text("900 0 0 4 1 1 60 8 0 0 1 1 0 0", &["714 1 512 512 0 0 0 0 0 6 1 0 10 -1 3 0 0 0 a_bec82bdc.xa"]);
    let p = player_with(&text);
    p.play();
    p.reseed(4242);
    let cp = p.get_cell_player(0, 0, 0).unwrap();
    assert!(p.calculate_cellplayer_3d_position(&cp));
    take_log();
    assert!(cp.start());
    let mut rng = Random::new(4242);
    let _division = rng.random_uint32_uniform(4 * 1000);
    let rv = rng.random_uint32_uniform_raw().cast_signed();
    let base = 1024 - tables::abs_i32(rv) % 256;
    // cell vol * base * player vol (900 = score vol after Init) / 2^20 *
    // score vol (900) * SetVol factor (1024) / 2^20.
    let cell_vol = base.wrapping_mul(714).wrapping_mul(900) / 1_048_576;
    let vol = cell_vol.wrapping_mul(900).wrapping_mul(1024) / 1_048_576;
    let rp = rng.random_uint32_uniform_raw().cast_signed();
    let idx = rp % (3 + 1 - (-1)) + -1;
    let f = if idx < 0 {
        22050.0 / tables::freq_mult((-idx).wrap::<usize>())
    } else {
        22050.0 * tables::freq_mult(idx.wrap::<usize>())
    };
    let l = take_log();
    for x in &l {
        println!("{x}");
    }
    assert!(l[0].contains("GetSound(bec82bdc)"));
    assert!(l.iter().any(|x| x.contains("Play(vol=0, loop=true, dup=1)")));
    assert!(l.iter().any(|x| x.contains(&format!("SetVolume({vol})"))), "volume {vol}");
    assert!(l.iter().any(|x| x.contains(&format!("SetFrequency({})", tables::cvttsd2si(f)))), "pitch index {idx}");
    assert_eq!(cp.loop_count(), 6);
    assert_eq!(cp.current_volume(), vol);
    // The division is one of the four enabled sides.
    let pos = (cp.get_3d_pos_x(), cp.get_3d_pos_y(), cp.get_3d_pos_z());
    assert!([(-100, 0, 0), (0, 0, 100), (0, 0, -100), (100, 0, 0)].contains(&pos), "{pos:?}");
    assert_eq!(cp.get_cell().unwrap().get_snd_id(), 0xbec82bdc);
    assert_eq!(resolve_sound_id(b"a_bec82bdc.xa"), 0xbec82bdc);

    // Looping: the counter runs down from 6 and is reloaded.
    for k in (0..6).rev() {
        cp.update();
        assert_eq!(cp.loop_count(), if k == 0 { 6 } else { k });
    }
    // SetVolume squares the player volume: player vol 512 -> SetVol(512).
    take_log();
    p.set_volume(512);
    let cell_vol = base.wrapping_mul(714).wrapping_mul(512) / 1_048_576;
    let vol2 = cell_vol.wrapping_mul(512).wrapping_mul(900) / 1_048_576;
    assert!(take_log().iter().any(|x| x.contains(&format!("SetVolume({vol2})"))));
}

#[test]
fn fade_in_uses_the_fade_out_time_and_the_previous_volume() {
    let _serial = serial();
    setup(None, None);
    let text = score_text(
        "1024 0 0 4 1 1 60 8 0 0 1 1 0 0",
        &["1024 0 512 512 0 100 700 0 0 8 0 0 20 0 0 0 0 0 a_00000011.xa"],
    );
    let p = player_with(&text);
    p.play();
    let cp = p.get_cell_player(0, 0, 0).unwrap();
    take_log();
    assert!(cp.start());
    let l = take_log();
    assert!(l.iter().any(|x| x.contains("Play(vol=0, loop=false")));
    assert!(
        l.iter().any(|x| x.contains("FadeVolume(0, 0, 700 ms, true)")),
        "fade to the old volume over the fade-OUT time"
    );
    assert!(l.iter().any(|x| x.contains("SetVolume(1024)")));
    // Stop with a fade-out time: FadeVolume(cur, 0, 700) and state 3, then
    // Update kills the cell once the sound's volume is 0.
    assert!(cp.stop());
    assert_eq!(cp.state(), 3);
    assert!(take_log().iter().any(|x| x.contains("FadeVolume(1024, 0, 700 ms, true)")));
    cp.update();
    assert_eq!(cp.state(), 3);
    clock::advance(700);
    cp.update();
    assert_eq!(cp.state(), 0);
    assert!(cp.sound().is_none(), "Kill released the sound");
    // The next Start plays at the volume computed by the previous one.
    take_log();
    assert!(cp.start());
    assert!(take_log().iter().any(|x| x.contains("FadeVolume(0, 1024, 700 ms, true)")));
}

#[test]
fn player_fade_out_steps_and_stops() {
    let _serial = serial();
    setup(None, None);
    let text = score_text("1024 0 0 4 1 1 60 8 0 0 1 1 0 0", &[&cell(1024, 20, 0, "a_00000001.xa")]);
    let p = player_with(&text);
    p.play();
    run(&p, 1);
    assert_eq!(p.num_cells_playing(), 1);
    // The game's FADE_OUT event: FadeVolume(3000, 0, true): 20 steps of -51
    // every 150 ms, then Stop.
    p.fade_volume(3000, 0, true);
    assert!(p.is_fading());
    let mut volumes = Vec::new();
    for _ in 0..(3000 / 150 + 2) {
        clock::advance(150);
        sound::mac::sdl_timer::pump();
        volumes.push(p.master_volume());
    }
    assert_eq!(volumes[0], 1024 - 51);
    assert_eq!(volumes[19], 4);
    assert_eq!(volumes[20], 0);
    assert!(!p.is_fading());
    assert!(!p.is_playing(), "stopped at the end of the fade");
    // A difference under 20 sets the volume at once.
    let p2 = player_with(&text);
    p2.play();
    p2.fade_volume(3000, 1010, false);
    assert!(!p2.is_fading());
    assert_eq!(p2.master_volume(), 1010);
}

#[test]
fn auto_pan_quadrants() {
    let _serial = serial();
    setup(None, None);
    let text =
        score_text("1024 0 0 4 1 1 60 8 0 0 1 1 0 0", &["1024 0 512 512 1 0 0 0 0 8 0 0 20 0 0 0 0 0 a_00000001.xa"]);
    let p = player_with(&text);
    p.reseed(9);
    let cp = p.get_cell_player(0, 0, 0).unwrap();
    // No random volume or pitch: Start takes nothing from the Random.
    assert!(cp.start());
    let mut rng = Random::new(9);
    take_log();
    cp.auto_pan();
    let q = (rng.random_uint32_uniform_raw() & 3) as usize;
    let (x, z) = (tables::AUTOPAN_X_TABLE[q] * 100.0, tables::AUTOPAN_Z_TABLE[q] * 100.0);
    let l = take_log();
    assert!(
        l[0].contains(&format!("SetPosition({}, 0, {})", x.to_f32_lossy(), z.to_f32_lossy())),
        "{l:?} quadrant {q}"
    );
}

#[test]
fn com_classes_and_interfaces() {
    let _serial = serial();
    setup(None, None);
    for clsid in [
        ids::CLSID_FRESHPLAYER,
        ids::CLSID_FRESHSCORE,
        ids::CLSID_FRESHDIMENSIONPLAYER,
        ids::CLSID_FRESHCELL,
        ids::CLSID_FRESHCELLPLAYER,
    ] {
        assert!(com::has_class(clsid));
    }
    // cFreshPlayer answers only cIFreshPlayer, not even IID 1.
    assert!(com::get_class_object(ids::CLSID_FRESHPLAYER, 1).is_none());
    assert!(com::get_class_object(ids::CLSID_FRESHSCORE, 1).is_some());
    assert!(com::get_class_object(ids::CLSID_FRESHCELL, freshness::IID_IFRESHCELL).is_some());
    assert!(com::get_class_object(ids::CLSID_FRESHCELLPLAYER, freshness::IID_IFRESHCELLPLAYER).is_some());
    let d = com::get_class_object(ids::CLSID_FRESHDIMENSIONPLAYER, freshness::IID_IFRESHPLAYER)
        .and_then(freshness::as_ifresh_player);
    let d = d.expect("the dimension player's cIFreshPlayer");
    assert!(!d.set_tempo(100), "cFreshDimensionPlayer::SetTempo returns 0");
    assert_eq!(freshness::director::DIRECTOR_ID, 0xFD53_FF17);
}

#[test]
fn dimension_player_picks_by_probability() {
    let _serial = serial();
    setup(None, None);
    let dir = std::env::temp_dir().join(format!("freshness_dim_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s.txt");
    std::fs::write(
        &path,
        score_text(
            "1024 0 0 4 1 2 60 8 1 1 1 1 0 0",
            &[&cell(1024, 5, 0, "a_00000001.xa"), &cell(1024, 15, 0, "b_00000002.xa")],
        ),
    )
    .unwrap();
    let d = sound::freshness::FreshDimensionPlayer::new();
    assert!(d.init());
    assert!(d.load_score(path.to_str().unwrap(), 1));
    assert!(d.get_score(1).is_some());
    assert_eq!(d.map_state(), (0, 0, 0), "loaded disabled");
    d.set_score_enabled(1, true);
    assert_eq!(d.map_state(), (2, 20, 1), "two cells, probability sum 20, one enabled score");
    // Index 0 is never mapped.
    assert!(d.load_score(path.to_str().unwrap(), 0));
    d.set_score_enabled(0, true);
    assert_eq!(d.map_state(), (2, 20, 1));
    d.set_volume(1024);
    d.play();
    // First pick once more than max(7 - 1, 2) = 6 s passed.
    clock::advance(6000);
    d.update(0);
    assert_eq!(d.active_count(), 0);
    clock::advance(1);
    take_log();
    d.update(0);
    assert_eq!(d.active_count(), 1);
    assert!(take_log().iter().any(|l| l.contains("Play(")));
    std::fs::remove_dir_all(&dir).ok();
}

/// Minimized window (owner report: loud random ambient one-shots on every return): the host stops pumping the sound system for 30 s. A 20 ms timer on its own thread and a 250 ms beat list keep the freshness player's update running on time, so beats never pile up.
/// This pump skips the stall on the sound clock (`clock::skip_stall`) instead of feeding the whole gap to a single update. That update would process every due beat at once and start a random cell at each decision beat in the gap.
#[test]
fn host_stall_does_not_burst_beats() {
    let _serial = serial();
    let (sys, _mgr) = setup(None, None);
    assert!(sys.init());
    // 60 bpm: one beat per second.
    let p = player_with(&score_text("1024 0 0 4 1 1 60 8 0 0 1 1 0 0", &[&cell(1024, 0, 0, "a_00000001.xa")]));
    p.play();
    let pump_for = |ms: u64| {
        for _ in 0..ms / 10 {
            clock::advance(10);
            sys.pump();
        }
    };
    pump_for(3_000);
    let before = p.beat_state().1;
    assert!(before > p.beat_state().2, "the beat engine runs while pumped");
    clock::advance(30_000);
    sys.pump();
    let after = p.beat_state().1;
    assert!(after - before <= 1, "30 s stall processed {} beats in one pump", after - before);
    // Normal pacing resumes: 3 s more, about 3 beats.
    pump_for(3_000);
    let resumed = p.beat_state().1 - after;
    assert!((2..=4).contains(&resumed), "{resumed} beats in 3 s after the stall");
}

/// Short host hitches (under `STALL_THRESHOLD_MS`) are still caught up beat by
/// beat, as the original's timer thread would have processed them.
#[test]
fn short_hitch_is_caught_up() {
    let _serial = serial();
    let (sys, _mgr) = setup(None, None);
    assert!(sys.init());
    let p = player_with(&score_text("1024 0 0 4 1 1 60 8 0 0 1 1 0 0", &[&cell(1024, 0, 0, "a_00000001.xa")]));
    p.play();
    for _ in 0..300 {
        clock::advance(10);
        sys.pump();
    }
    let before = p.beat_state().1;
    clock::advance(900);
    sys.pump();
    clock::advance(10);
    sys.pump();
    assert_eq!(p.beat_state().1 - before, 1, "a 0.9 s hitch keeps the beat that came due");
}
