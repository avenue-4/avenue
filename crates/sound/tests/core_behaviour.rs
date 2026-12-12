//! Behaviour of the sound system, sound manager and Mac sounds that the
//! original code (and the binary) dictate, on a booted engine with a
//! manual clock.

use framework::object::RoleLookup as _;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use framework::cast::*;
use sound::com::{self, Object};
use sound::gzsound::event::SndEvent;
use sound::interfaces::*;
use sound::mac::sample_cache;
use sound::mac::snd::Snd;
use sound::{backend, clock, engine, ids};

/// The mixer is process-wide (the audio thread renders it): tests that
/// render it run one at a time.
static MIXER_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn boot() -> engine::SoundEngine {
    com::reset_thread_registries();
    sound::resources::reset();
    clock::set_manual(1_000);
    engine::boot(&[]).unwrap()
}

/// Advances the manual clock by `ms` in 1 ms steps, pumping the timers.
fn run(eng: &engine::SoundEngine, ms: u64) {
    for _ in 0..ms {
        clock::advance(1);
        eng.pump();
    }
}

struct Target {
    calls: Cell<u32>,
    on_update: RefCell<Option<Box<dyn Fn()>>>,
}

impl Target {
    fn new() -> Rc<Self> {
        Rc::new(Target { calls: Cell::new(0), on_update: RefCell::new(None) })
    }
}

impl Object for Target {
    framework::interfaces! { Target {
        dyn SndUpdateTarget,
    } }
}

impl SndUpdateTarget for Target {
    fn update(&self, _dt: i32) -> bool {
        self.calls.set(self.calls.get() + 1);
        if let Some(f) = self.on_update.borrow().as_ref() {
            f();
        }
        true
    }
}

#[test]
fn update_lists_run_every_20_and_250_ms() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let eng = boot();
    let fast = Target::new();
    let slow = Target::new();
    eng.sys.register_target(fast.clone(), 20);
    eng.sys.register_target(slow.clone(), 250);
    run(&eng, 1000);
    // 20 ms timer: 50 ticks; the slow list fires when its timer passed 250.
    assert_eq!(fast.calls.get(), 50);
    assert_eq!(slow.calls.get(), 3, "fires at the first tick after 250 ms elapsed (260, 520, 780)");
}

#[test]
fn registration_during_a_walk_is_deferred() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let eng = boot();
    let a = Target::new();
    let b = Target::new();
    let sys = eng.sys.clone();
    let bb = b.clone();
    *a.on_update.borrow_mut() = Some(Box::new(move || {
        sys.register_target(bb.clone(), 20);
    }));
    eng.sys.register_target(a.clone(), 20);
    eng.sys.update(20);
    assert_eq!(b.calls.get(), 0, "added after the walk");
    eng.sys.update(20);
    assert_eq!(b.calls.get(), 1);
}

#[test]
fn master_volume_is_never_stored() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let eng = boot();
    assert_eq!(eng.sys.get_master_volume(), 1024);
    eng.sys.set_master_volume(100);
    assert_eq!(eng.sys.get_master_volume(), 1024, "cGZSndSys::SetMasterVolume drops its argument");
}

struct Handler {
    seen: RefCell<Vec<u32>>,
}
impl Object for Handler {
    framework::interfaces! { Handler {
        dyn SndEventHandler,
    } }
}
impl SndEventHandler for Handler {
    fn do_event(&self, evt: &Rc<SndEvent>) -> bool {
        self.seen.borrow_mut().push(evt.event_id());
        false
    }
}

#[test]
fn queued_events_need_a_renderer() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let eng = boot();
    let h = Rc::new(Handler { seen: RefCell::new(Vec::new()) });
    eng.sys.register_event_handler(h.clone());
    eng.renderer.shutdown(); // no renderer
    eng.sys.post_event_data(77, 1, 2, 3, 4);
    eng.sys.update(20);
    assert!(h.seen.borrow().is_empty(), "DoMessage drops events without renderer");
    eng.renderer.init();
    eng.sys.post_event_data(78, 0, 0, 0, 0);
    eng.sys.update(20);
    assert_eq!(*h.seen.borrow(), vec![78]);
}

#[test]
fn get_sound_fails_without_renderer() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let eng = boot();
    eng.renderer.shutdown();
    assert!(eng.mgr.get_sound(123, 0, None, ids::IID_IGZSND).is_none());
}

fn pcm_snd(eng: &engine::SoundEngine, frames: usize, three_d: bool) -> Rc<Snd> {
    let _ = eng;
    let snd = if three_d { Snd::new_3d() } else { Snd::new() };
    // A WAV-like data source made of a ramp.
    let ds = TestSource::new(frames);
    snd.set_data_source(Some(ds), 2);
    snd
}

struct TestSource {
    frames: usize,
    open: Cell<bool>,
    pos: Cell<u32>,
    /// All zero: not a DB resource, never cached.
    key: persist::ResourceKey,
    /// `ReadPart` calls (decodes), shared between sources of one test.
    reads: Rc<Cell<u32>>,
    /// Decodes of this instance: like the XA predictor (kept across
    /// Close/Open), it shifts every later decode.
    history: Cell<i16>,
}
impl TestSource {
    fn new(frames: usize) -> Rc<Self> {
        Self::keyed(frames, 0, Rc::new(Cell::new(0)))
    }
    /// A source standing for the DB sample `{0x2026960B, 1, instance}` (0: no key).
    fn keyed(frames: usize, instance: u32, reads: Rc<Cell<u32>>) -> Rc<Self> {
        let key = if instance == 0 {
            persist::ResourceKey { type_id: 0, group_id: 0, instance_id: 0 }
        } else {
            persist::ResourceKey { type_id: ids::TYPE_SOUND, group_id: 1, instance_id: instance }
        };
        Rc::new(TestSource { frames, open: Cell::new(false), pos: Cell::new(0), key, reads, history: Cell::new(0) })
    }
}
impl Object for TestSource {
    framework::interfaces! { TestSource {
        dyn SndDataSource,
    } }
}
impl SndDataSource for TestSource {
    fn set_path(&self, _: &str) -> bool {
        false
    }
    fn get_path(&self) -> Option<String> {
        None
    }
    fn set_key(&self, _: persist::ResourceKey) -> bool {
        true
    }
    fn get_key(&self) -> persist::ResourceKey {
        self.key
    }
    fn open(&self) -> bool {
        self.open.set(true);
        self.pos.set(0);
        true
    }
    fn close(&self) -> bool {
        self.open.set(false);
        true
    }
    fn is_open(&self) -> bool {
        self.open.get()
    }
    fn get_data_size(&self) -> u32 {
        self.frames.trunc::<u32>() * 2
    }
    fn lock(&self) -> Option<Rc<[u8]>> {
        None
    }
    fn unlock(&self) -> bool {
        true
    }
    fn is_locked(&self) -> bool {
        false
    }
    fn read_part(&self, dst: &mut [u8]) -> i32 {
        self.reads.set(self.reads.get() + 1);
        let h = self.history.get();
        self.history.set(h.wrapping_add(3));
        for (i, c) in dst.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            c.copy_from_slice(&i.wrap::<i16>().wrapping_mul(10).wrapping_add(h).to_le_bytes());
        }
        dst.len().trunc::<i32>()
    }
    fn read_reset(&self) -> bool {
        true
    }
    fn get_wave_format(&self) -> WaveFormat {
        WaveFormat {
            format_tag: 1,
            channels: 1,
            samples_per_sec: 1000,
            avg_bytes_per_sec: 2000,
            block_align: 2,
            bits_per_sample: 16,
            cb_size: 0,
        }
    }
    fn data_is_valid(&self) -> bool {
        true
    }
    fn set_data_is_valid(&self, _: bool) -> bool {
        true
    }
    fn get_position(&self) -> u32 {
        self.pos.get()
    }
    fn set_position(&self, p: u32) -> bool {
        self.pos.set(p);
        true
    }
}

#[test]
fn volume_is_scaled_by_1024_twice_and_pan_is_not_applied_in_2d() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let eng = boot();
    let snd = pcm_snd(&eng, 100, false);
    assert!(snd.play(512, false, 1));
    assert_eq!(snd.pcm_levels().0, 0.5);
    snd.set_volume(2000);
    assert_eq!(snd.get_volume(), 1024);
    assert_eq!(snd.pcm_levels().0, 1.0);
    snd.set_volume(-3);
    assert_eq!(snd.pcm_levels().0, 0.0);
    snd.set_pan(0);
    assert_eq!(snd.pcm_levels().3, -1.0, "balance stored");
    assert_eq!(snd.get_pan(), 0, "GetPan returns 0");
    snd.set_frequency(5);
    assert_eq!(snd.get_frequency(), 1000);
    snd.set_frequency(0);
    assert_eq!(snd.get_frequency(), 0);
    snd.set_frequency(200000);
    assert_eq!(snd.get_frequency(), 100000);
}

/// Checking whether a PCM sound is playing also asks the audio player (its mixer voice), not only a flag that nothing clears. This deliberate difference is noted on the is-playing method: without it, the script opcode that waits for a note never finishes, and regaining focus replays every one-shot.
#[test]
fn pcm_sounds_stop_reporting_playing_when_the_player_finishes() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let eng = boot();
    let snd = pcm_snd(&eng, 50, false);
    assert!(!snd.is_playing());
    snd.play(1024, false, 1);
    assert!(snd.is_playing(), "playing until the voice ends");
    let voice = snd.voice().unwrap();
    let mut out = vec![0.0f32; 2 * 1000];
    backend::mixer().render(&mut out, 2, 1000);
    assert!(!backend::mixer().is_playing(voice), "the player finished");
    assert!(!snd.is_playing(), "a finished one-shot is not playing");
    assert!(snd.is_paused());
    snd.play(1024, false, 1);
    assert!(snd.is_playing());
    snd.stop();
    assert!(!snd.is_playing(), "stop ends it like AVAudioPlayer");
}

#[test]
fn pause_is_stop_and_unpause_resumes_like_avaudioplayer() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let eng = boot();
    let snd = pcm_snd(&eng, 1000, false);
    snd.play(1024, false, 1);
    let voice = snd.voice().unwrap();
    let mut out = vec![0.0f32; 2 * 300];
    backend::mixer().render(&mut out, 2, 1000);
    assert_eq!(backend::mixer().position(voice), 300.0);
    snd.pause(true);
    assert!(!backend::mixer().is_playing(voice));
    snd.unpause();
    assert!(backend::mixer().is_playing(voice));
    assert_eq!(backend::mixer().position(voice), 300.0, "AVAudioPlayer stop keeps currentTime");
}

/// The samples the mixer voice of `snd` plays.
fn voice_data(snd: &Snd) -> Arc<backend::PcmData> {
    let v = snd.voice().expect("loaded");
    backend::mixer().voices().into_iter().find(|x| x.0 == v).expect("voice").1
}

fn samples_of(d: &backend::PcmData) -> Vec<i16> {
    d.samples.read().unwrap().clone()
}

/// Each new sound decodes its whole sample, and a sound is built for every note, so small decoded database samples are cached in `mac::sample_cache`. Repeated plays of one sample id decode once, share one buffer, and play exactly the samples the uncached read path produces.
#[test]
fn repeated_plays_of_one_db_sample_decode_once_and_play_identically() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let _eng = boot();
    sample_cache::clear();
    let reads = Rc::new(Cell::new(0));
    let mut snds = Vec::new();
    for _ in 0..5 {
        let snd = Snd::new();
        snd.set_data_source(Some(TestSource::keyed(400, 0xCAC0_0001, reads.clone())), 2);
        assert!(snd.play(1024, false, 1));
        assert!(snd.is_playing());
        snds.push(snd);
    }
    assert_eq!(reads.get(), 1, "one decode for five plays");
    let first = voice_data(&snds[0]);
    for s in &snds[1..] {
        assert!(Arc::ptr_eq(&first, &voice_data(s)), "zero copy: the same samples");
    }
    // The uncached path (zero key) gives the same frames.
    let plain = Snd::new();
    plain.set_data_source(Some(TestSource::new(400)), 2);
    assert!(plain.play(1024, false, 1));
    let reference = voice_data(&plain);
    assert!(!Arc::ptr_eq(&first, &reference));
    assert_eq!((first.channels, first.rate), (reference.channels, reference.rate));
    assert_eq!(samples_of(&first), samples_of(&reference));
    // Every voice of the shared buffer advances on its own.
    let mut out = vec![0.0f32; 2 * 100];
    backend::mixer().render(&mut out, 2, 1000);
    for s in &snds {
        assert_eq!(backend::mixer().position(s.voice().unwrap()), 100.0);
    }
}

/// The `CPCMPlayer::IsPlaying` divergence (see `pcm_player.rs`) still holds for
/// a cached sample: the one-shot reports not playing once its voice ends.
#[test]
fn a_cached_one_shot_still_stops_reporting_playing_when_it_ends() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let _eng = boot();
    sample_cache::clear();
    let reads = Rc::new(Cell::new(0));
    let warm = Snd::new();
    warm.set_data_source(Some(TestSource::keyed(50, 0xCAC0_0002, reads.clone())), 2);
    assert!(warm.play(1024, false, 1));
    let snd = Snd::new();
    snd.set_data_source(Some(TestSource::keyed(50, 0xCAC0_0002, reads.clone())), 2);
    assert!(snd.play(1024, false, 1));
    assert_eq!(reads.get(), 1, "the second play is a cache hit");
    assert!(snd.is_playing());
    let mut out = vec![0.0f32; 2 * 1000];
    backend::mixer().render(&mut out, 2, 1000);
    assert!(!snd.is_playing(), "a finished cached one-shot is not playing");
    assert!(!warm.is_playing());
    assert!(snd.play(1024, false, 1));
    assert!(snd.is_playing(), "and replays");
}

/// Samples above the per-entry cap (music beds) bypass the cache: every
/// play decodes as in the original and nothing is held.
#[test]
fn oversized_samples_bypass_the_decoded_sample_cache() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let _eng = boot();
    sample_cache::clear();
    let reads = Rc::new(Cell::new(0));
    let frames = sample_cache::MAX_ENTRY_BYTES / 2 + 1; // mono 16-bit: one sample past the cap
    for _ in 0..2 {
        let snd = Snd::new();
        snd.set_data_source(Some(TestSource::keyed(frames, 0xCAC0_0003, reads.clone())), 2);
        assert!(snd.play(1024, false, 1));
        assert_eq!(voice_data(&snd).frames(), frames);
    }
    assert_eq!(reads.get(), 2, "decoded on every play");
    assert_eq!(sample_cache::stats().entries, 0, "nothing held");
}

/// `HitMan`'s pattern: `cHitChannel::Load`, then `SetDataSource` + `Play`
/// reloads, so one data source decodes twice and the second decode starts
/// from the first one's decoder history (the XA predictor is never reset).
/// Loads one sound that way; returns its samples.
fn load_then_reload(src: &Rc<TestSource>) -> (Rc<Snd>, Vec<i16>) {
    let snd = Snd::new();
    let ds: Rc<dyn SndDataSource> = src.clone();
    snd.set_data_source(Some(ds.clone()), 2);
    assert!(snd.load());
    snd.set_data_source(Some(ds), 2);
    assert!(snd.play(1024, false, 1));
    let s = samples_of(&voice_data(&snd));
    (snd, s)
}

/// The cache keys samples by decode ordinal, so the reload plays the
/// second decode's samples (with the first one's history), cached or not.
#[test]
fn reloads_play_the_samples_of_the_same_decode_ordinal() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let _eng = boot();
    sample_cache::clear();
    let (_plain, expected) = load_then_reload(&TestSource::new(100));
    assert_eq!(expected[1], 10 + 3, "second decode of the uncached source");
    let reads = Rc::new(Cell::new(0));
    let (_a, first) = load_then_reload(&TestSource::keyed(100, 0xCAC0_0004, reads.clone()));
    assert_eq!(reads.get(), 2, "both decodes run and are cached");
    let (_b, second) = load_then_reload(&TestSource::keyed(100, 0xCAC0_0004, reads.clone()));
    assert_eq!(reads.get(), 2, "the second sound decodes nothing");
    assert_eq!(first, expected);
    assert_eq!(second, expected);
}

/// An eviction between the two loads of one data source: the miss first
/// runs the decode the hit skipped, so the samples are still the original's.
#[test]
fn a_miss_after_a_hit_catches_up_the_decoder_history() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let _eng = boot();
    sample_cache::clear();
    let (_plain, expected) = load_then_reload(&TestSource::new(100));
    let reads = Rc::new(Cell::new(0));
    let _warm = load_then_reload(&TestSource::keyed(100, 0xCAC0_0005, reads.clone()));
    let src = TestSource::keyed(100, 0xCAC0_0005, reads.clone());
    let snd = Snd::new();
    let ds: Rc<dyn SndDataSource> = src.clone();
    snd.set_data_source(Some(ds.clone()), 2);
    assert!(snd.load());
    assert_eq!(reads.get(), 2, "first load is a hit");
    sample_cache::clear();
    snd.set_data_source(Some(ds), 2);
    assert!(snd.play(1024, false, 1));
    assert_eq!(reads.get(), 4, "the skipped decode, then the real one");
    assert_eq!(samples_of(&voice_data(&snd)), expected);
}

#[test]
fn fades_step_every_20_ms_and_only_stop_on_exact_zero() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let eng = boot();
    let snd = pcm_snd(&eng, 100, false);
    snd.play(1024, false, 1);
    assert!(snd.fade_volume(0, 1024, 1000, true));
    assert_eq!(snd.get_volume(), 0);
    assert!(snd.is_fading());
    assert!(!snd.fade_volume(0, 10, 100, true), "already fading");
    run(&eng, 20 * 51);
    assert_eq!(snd.get_volume(), 1020);
    run(&eng, 20);
    assert_eq!(snd.get_volume(), 1024);
    assert!(!snd.is_fading());
    // 1024 → 0 in 5 steps of -204: ends at -200, which is not 0: no Stop.
    snd.fade_volume(1024, 0, 100, true);
    run(&eng, 20 * 6);
    assert_eq!(snd.get_volume(), 0);
    let voice = snd.voice().unwrap();
    assert!(backend::mixer().is_playing(voice), "not stopped: the stepped value was -200");
    // 1000 → 0 in 5 steps of -200 lands on 0: Stop.
    snd.fade_volume(1000, 0, 100, true);
    run(&eng, 20 * 5);
    assert!(!backend::mixer().is_playing(voice));
    // Step 0 jumps to the target; under 20 ms the original divides by zero.
    snd.fade_volume(100, 101, 1000, true);
    assert_eq!(snd.get_volume(), 101);
    snd.fade_volume(101, 500, 10, true);
    assert_eq!(snd.get_volume(), 500);
}

/// Panning uses `0.625 ± 0.375·side`. Gains are also scaled by DirectSound3D-style inverse-distance rolloff, and `CPCMPlayer` turns L + R into the voice volume. The rolloff defaults to 1, the reference distance is 1, and the minimum distance is 0.
#[test]
fn three_d_gains_steer_the_pan_and_attenuate_with_distance() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let eng = boot();
    let snd = pcm_snd(&eng, 100, true);
    snd.play(1024, false, 1);
    let listener = sound::mac::sys_mac::listener().unwrap();
    listener.set_orientation(0.0, 0.0, 1.0, 0.0, 1.0, 0.0);
    listener.set_position(0.0, 0.0, 0.0);
    // At the listener: the centred, unattenuated pair (not 0.8125 · 1024).
    let (_, l, r, _) = snd.pcm_levels();
    assert_eq!((l, r), (0.625, 0.625));
    assert_eq!(snd.pcm_mixer_volume_pan(), Some((1.0, 0.0)));
    snd.set_position(10.0, 0.0, 0.0);
    let (vol, l, r, _) = snd.pcm_levels();
    assert_eq!(vol, 1.0, "the stored 2D volume is untouched");
    // 1 / (1 + 1 · (10 − 1)) = 0.1
    assert_eq!(l, 0.1f32 * (-0.375f32 + 0.375 + 0.25));
    assert_eq!(r, (0.375f32 * 1.0 + 0.375 + 0.25) * 0.1f32);
    let (gain, pan) = snd.pcm_mixer_volume_pan().unwrap();
    assert!((pan - 0.6).abs() < 1e-6);
    assert!((gain - 0.1).abs() < 1e-6, "distance attenuates the voice: {gain}");
}

/// The game sets the listener rolloff to 4 (`AudioListener`); with the
/// `DirectSound3D` law `ref / (ref + 4 · (d − ref))` a sound at twice the
/// reference distance plays at 0.2 and at four times at 1/13.
#[test]
fn listener_rolloff_factor_shapes_the_distance_attenuation() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let eng = boot();
    let snd = pcm_snd(&eng, 100, true);
    snd.play(1024, false, 1);
    let listener = sound::mac::sys_mac::listener().unwrap();
    assert_eq!(listener.rolloff_factor(), 1.0, "DirectSound default");
    assert!(listener.set_rolloff_factor(4.0));
    let mut f = 0.0;
    listener.get_rolloff_factor(&mut f);
    assert_eq!(f, 4.0);
    listener.set_orientation(0.0, 0.0, 1.0, 0.0, 1.0, 0.0);
    listener.set_position(0.0, 0.0, 0.0);
    snd.set_minimum_distance(5.0);
    // Straight ahead (side 0): L = R = 0.625 · att, voice gain = att.
    for (d, want) in [(0.05f32, 1.0f32), (5.0, 1.0), (10.0, 0.2), (20.0, 1.0 / 13.0)] {
        snd.set_position(0.0, 0.0, d);
        let (gain, pan) = snd.pcm_mixer_volume_pan().unwrap();
        assert!((gain - want).abs() < 1e-6, "d = {d}: {gain} != {want}");
        assert!(pan.abs() < 1e-6, "d = {d}: pan {pan}");
    }
    // A negative factor is stored as 0: no rolloff at all.
    listener.set_rolloff_factor(-3.0);
    assert_eq!(listener.rolloff_factor(), 0.0);
    listener.set_position(0.0, 0.0, 0.0);
    snd.set_position(0.0, 0.0, 20.0);
    assert_eq!(snd.pcm_mixer_volume_pan().unwrap().0, 1.0);
    assert!((sound::mac::snd::rolloff_attenuation(20.0, 5.0, 4.0) - 1.0 / 13.0).abs() < 1e-7);
    assert_eq!(sound::mac::snd::rolloff_attenuation(20.0, 0.0, 4.0), 1.0);
}

/// Zero gains would give the original `2·R/(L+R) − 1` a NaN pan; this port
/// mutes and centres the voice instead.
#[test]
fn zero_three_d_gains_mute_without_a_nan_pan() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut p = sound::mac::pcm_player::CPCMPlayer::new();
    p.set_is_3d(true);
    assert!(p.open(1, 16, 22050, vec![0; 64]));
    p.set_volumes(0.0, 0.0);
    assert_eq!(p.mixer_volume_pan(), Some((0.0, 0.0)));
    p.set_volumes(0.625, 0.625);
    assert_eq!(p.mixer_volume_pan(), Some((1.0, 0.0)));
}

/// The volume reaches the mixer through a quadratic taper (intentional
/// divergence close to `DirectSound`'s dB volume); the stored volume stays the
/// original's linear `v / 1024`.
#[test]
fn two_d_volume_reaches_the_mixer_through_a_perceptual_taper() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let eng = boot();
    let snd = pcm_snd(&eng, 100, false);
    snd.play(1024, false, 1);
    for (v, want) in [(1024, 1.0f32), (512, 0.25), (256, 0.0625), (0, 0.0)] {
        snd.set_volume(v);
        assert_eq!(snd.pcm_levels().0, v.to_f32_lossy() / 1024.0);
        assert_eq!(snd.pcm_mixer_volume_pan().unwrap().0, want, "volume {v}");
    }
    use sound::mac::pcm_player::perceptual_gain;
    assert_eq!(perceptual_gain(f32::NAN), 0.0);
    assert_eq!(perceptual_gain(2.0), 1.0);
}

#[test]
fn fades_keep_their_length_at_a_30_hz_host() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let eng = boot();
    let snd = pcm_snd(&eng, 100, false);
    snd.play(1024, false, 1);
    snd.fade_volume(0, 1024, 1000, true);
    // 52 SDL callbacks of 20 ms (1040 ms), whatever the host frame rate.
    let mut t = 0;
    while snd.is_fading() && t < 3000 {
        clock::advance(33);
        t += 33;
        eng.pump();
    }
    assert_eq!(snd.get_volume(), 1024);
    assert!((1040..1040 + 33).contains(&t), "fade took {t} ms");
}

#[test]
fn shutdown_kills_the_sounds_on_the_update_lists() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let eng = boot();
    struct KillSnd {
        killed: Cell<bool>,
    }
    impl Object for KillSnd {
        framework::interfaces! { KillSnd {
            dyn SndInterface,
        } }
    }
    impl SndUpdateTarget for KillSnd {
        fn query_snd(self: Rc<Self>) -> Option<Rc<dyn SndInterface>> {
            Some(self)
        }
        fn update(&self, _dt: i32) -> bool {
            true
        }
    }
    impl SndInterface for KillSnd {
        fn init(&self) -> bool {
            true
        }
        fn shutdown(&self) -> bool {
            true
        }
        fn play(&self, _: i32, _: bool, _: SndDup) -> bool {
            true
        }
        fn play_args(&self, _: i32, _: i32, _: i32, _: i32) -> bool {
            false
        }
        fn is_playing(&self) -> bool {
            false
        }
        fn stop(&self) -> bool {
            true
        }
        fn kill(&self) -> bool {
            self.killed.set(true);
            true
        }
        fn stop_all_instances(&self) -> bool {
            false
        }
        fn get_use_count(&self) -> i32 {
            0
        }
        fn get_id(&self) -> u32 {
            7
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
            true
        }
        fn unpause(&self) -> bool {
            true
        }
        fn is_paused(&self) -> bool {
            false
        }
        fn get_volume(&self) -> i32 {
            1024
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
            false
        }
        fn set_effects_level(&self, _: i32, _: u32) -> bool {
            false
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
        fn set_sound_file(&self, _: &str, _: SndStreamingType) -> bool {
            false
        }
    }
    let s = Rc::new(KillSnd { killed: Cell::new(false) });
    eng.sys.register_target(s.clone(), 250);
    assert!(eng.sys.is_snd_playing(7));
    eng.sys.shutdown();
    assert!(s.killed.get(), "cGZSndSys::Shutdown Kill()s the targets that are sounds");
    assert!(!eng.sys.get_init_flag());
}

#[test]
fn register_resource_keeps_the_first_object() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let _eng = boot();
    let key = sound::resources::key(1, 2, 3);
    let a = sound::resources::Resource::HitList(sound::hitman::hit_list::HitList::new());
    let b = sound::resources::Resource::HitList(sound::hitman::hit_list::HitList::new());
    assert!(sound::resources::register_resource(&key, a.clone()));
    assert!(sound::resources::register_resource(&key, b));
    let got = sound::resources::get_resource(&key).unwrap();
    assert_eq!(got.addr(), a.addr());
}

#[test]
fn set_all_pushes_the_stored_state_and_commit_only_commits() {
    let _guard = MIXER_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let eng = boot();
    let l = sound::mac::sys_mac::listener().unwrap();
    // The sound system keeps its own copy: SetAll ignores its arguments.
    eng.sys.set_orientation(0.0, 0.0, 1.0, 0.0, 1.0, 0.0);
    eng.sys.set_position(4.0, 5.0, 6.0);
    assert!(!l.is_dirty(), "the Mac listener committed on SetPosition");
    eng.sys.set_all([9.0; 12]);
    let (pos, front, top) = l.vectors();
    assert_eq!(pos, [-5.0, 6.0, 4.0]);
    assert_eq!(front, [-0.0, 1.0, 0.0]);
    assert_eq!(top, [-1.0, 0.0, 0.0]);
    // CommitDeferredSettings forwards to the listener only.
    l.set_orientation(1.0, 0.0, 0.0, 0.0, 0.0, 1.0);
    assert!(l.is_dirty());
    eng.sys.commit_deferred_settings();
    assert!(!l.is_dirty());
    assert_eq!(l.vectors().1, [-0.0, 0.0, 1.0], "not overwritten by the sound system's copy");
    let iface = eng.sys.clone().by_id(ids::IID_IGZSND3DLISTENER);
    assert!(iface.and_then(|f| f.role::<dyn Snd3DListenerInterface>()).is_some());
}

/// `Init` registers the system as a target for sound event message 0xdb53383b on message server 2, once. `Shutdown` removes that registration.
#[test]
fn sound_system_subscribes_to_the_sound_event_message_on_message_server_2() {
    use framework::message2::{MessageServer2, MessageServer2Interface};
    let ms = MessageServer2::new();
    let ms_dyn: Rc<dyn MessageServer2Interface> = ms.clone();
    com::add_service(ids::SERVICE_MESSAGESERVER2, ms_dyn);
    let count =
        || ms.census_notifications().unwrap().0.iter().find(|(t, _)| *t == 0xdb53_383b).map_or(0, |(_, l)| l.len());
    let sys = sound::gzsound::sys::SndSys::new();
    assert!(sys.init());
    assert!(sys.init());
    assert_eq!(count(), 1);
    let targets = ms.census_notifications().unwrap().0.into_iter().find(|(t, _)| *t == 0xdb53_383b).unwrap().1;
    assert!(targets[0].census_type_name().ends_with("::SndSys"), "{}", targets[0].census_type_name());
    assert!(sys.shutdown());
    assert_eq!(count(), 0);
    com::reset_thread_registries();
}
