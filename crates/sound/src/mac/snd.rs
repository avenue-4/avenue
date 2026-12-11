//! Playable sound objects for the 2D and 3D sound sources.
//! The whole sound is decoded to PCM in Load: the data source is opened if needed, `GetDataSize()` bytes
//! are read in one `ReadPart` into a `size + 256` buffer, and the source is closed again if it was not
//! already open. The result goes to a PCM player. A sound given a file with `SetSoundFile` plays through
//! a remote player instead. In live play, a small DB sample is decoded once and reused
//! ([`super::sample_cache`]).
//! `query_interface` answers only the sound, data-source-holder and completion-notification
//! interfaces (not IID 1). The 3D sound object also answers the 3D sound interface.
//! Volume is clamped to 0..=1024. The gain is `(v * master_volume / 1024) / 1024.0`, with the integer
//! division done first. The master volume is always 1024, since it is never stored otherwise.
//! Pan is clamped to 0..=1024 and mapped to a balance of `2*(p/1024) - 1`. The balance is never
//! applied, and reading pan always returns 0.
//! Frequency: nonzero values below 1000 become 1000, and values above 100000 become 100000.
//! The value is stored only and not applied.
//! Pause is Stop. Unpause plays again at the current volume without restarting, because
//! `AVAudioPlayer`'s stop keeps the playback position. `is_paused` is the negation of `is_playing`.
//! Stop is Kill. `stop_all_instances`, `use_count` and the completion calls return 0.
//! `fade_volume(from, to, ms)`: the number of steps is `ms / 20` and each step is `(to - from) / steps`.
//! A step of 0 jumps straight to `to`. Otherwise the volume starts at `from`, and a 20 ms SDL timer calls
//! `update(0)`, which adds the step and stops at the target. If the stepped volume reaches 0,
//! `stop()` is called first. Unlike the original game, a fade with `ms < 20` does not divide by zero: that case jumps to `to` like a zero step.
//! 3D: there is no doppler and no cone. Positions are swizzled from `(x, y, z)` to `(-y, z, x)`.
//! Unlike the Windows `DirectSound3D` build, the gains here only set the pan, distance never changes
//! loudness. Distant vehicles and ambience therefore play much louder than in that build.
//! `update_3d_sound` instead uses `DirectSound3D`'s inverse-distance rolloff with the listener's rolloff
//! factor, and the PCM player applies L+R as a volume (see [`Snd::update_3d_sound`]).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::com::{self, Object};
use crate::gzsound::sys::SndSys;
use crate::ids;
use crate::interfaces::*;
use crate::mac::pcm_player::CPCMPlayer;
use crate::mac::remote_player::CQTRemotePlayer;
use crate::mac::sample_cache;
use crate::mac::sdl_timer::{self, SdlTimerCallback};
use crate::mac::sys_mac;
use framework::cast::*;

/// Each gain of an unattenuated, centred 3D sound: half of
/// [`CPCMPlayer::PAN_GAIN_SUM`] (`0.375 · 0 + 0.375 + 0.25`).
pub const PAN_CENTRE_GAIN: f32 = CPCMPlayer::PAN_GAIN_SUM / 2.0;

/// `DirectSound3D` inverse-distance rolloff (see [`Snd::update_3d_sound`]):
/// 1 at or inside the reference distance (or for a non-positive reference),
/// `ref / (ref + rolloff · (d − ref))` beyond it, clamped to 0..1.
pub fn rolloff_attenuation(d: f32, reference: f32, rolloff: f32) -> f32 {
    if reference <= 0.0 || d <= reference {
        return 1.0;
    }
    let att = reference / (reference + rolloff.max(0.0) * (d - reference));
    if att.is_nan() { 0.0 } else { att.clamp(0.0, 1.0) }
}

/// Vector3 helpers with the binary's operation order.
pub mod v3 {
    pub type V3 = [f32; 3];
    /// operator-
    pub fn sub(a: V3, b: V3) -> V3 {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }
    /// operator+
    pub fn add(a: V3, b: V3) -> V3 {
        [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
    }
    /// `GetLength`: sqrtss((x·x + y·y) + z·z)
    pub fn length(a: V3) -> f32 {
        (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
    }
    /// Cross product of `a` and `b`.
    pub fn cross(a: V3, b: V3) -> V3 {
        [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    }
    /// Dot product: `(a0*b0 + a1*b1) + a2*b2`.
    pub fn dot(a: V3, b: V3) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }
    /// operator*=(float)
    pub fn scale(a: V3, s: f32) -> V3 {
        [s * a[0], s * a[1], s * a[2]]
    }
}

struct SndState {
    /// f38: sound file path
    path: String,
    /// f60: a sound file is set
    has_file: bool,
    id: u32,
    /// f68
    name: String,
    /// f90: PCM (data source) mode
    pcm_mode: bool,
    /// f98
    pcm: CPCMPlayer,
    /// fc0
    remote: CQTRemotePlayer,
    volume: i32,
    /// fd0
    ds: Option<Rc<dyn SndDataSource>>,
    /// fd8: SDL timer running
    updates_on: bool,
    /// fd9
    fading: bool,
    /// fdc
    fade_step: i32,
    /// fe0
    fade_target: i32,
    /// fe4: reload before the next Play
    reload: bool,
    /// fe8: SDL timer id
    timer: i32,
}

/// Snd3D's extra fields.
#[derive(Clone, Copy, Debug)]
pub struct Snd3DState {
    /// ff8: needs `Update3DSound`
    pub dirty: bool,
    /// ffc: position (swizzled)
    pub pos: [f32; 3],
    /// f108
    pub min_distance: f32,
    /// f10c: 1203982336 = 100000.0f
    pub max_distance: f32,
    /// f110
    pub head_relative: bool,
}

pub struct Snd {
    /// Self handle (docs/ARCHITECTURE.md "COM in the port"): Stop and `FadeVolume`,
    /// SndInterface methods the game calls through `&dyn`, and the SDL timer
    /// callback register and unregister the sound with the sound system.
    me: Weak<Snd>,
    /// f20: the sound system, taken in the constructor.
    sys: Option<Rc<SndSys>>,
    st: RefCell<SndState>,
    /// Some for Snd3D.
    s3d: Option<RefCell<Snd3DState>>,
    /// Re-entrancy guard of the f28 critical section is not needed; kept
    /// to count `Update3DSound` calls in tests.
    updates3d: Cell<u32>,
}

thread_local! {
    /// sSnd3DList: every live Snd3D.
    static SND3D_LIST: RefCell<Vec<Weak<Snd>>> = const { RefCell::new(Vec::new()) };
}

impl Snd {
    fn build(s3d: bool) -> Rc<Self> {
        let sys = com::snd_sys();
        let rc = Rc::new_cyclic(|me| Snd {
            me: me.clone(),
            sys,
            st: RefCell::new(SndState {
                path: String::new(),
                has_file: false,
                id: 0,
                name: String::new(),
                pcm_mode: false,
                pcm: CPCMPlayer::new(),
                remote: CQTRemotePlayer::new(),
                volume: 1024,
                ds: None,
                updates_on: false,
                fading: false,
                fade_step: 0,
                fade_target: 0,
                reload: false,
                timer: 0,
            }),
            s3d: s3d.then(|| {
                RefCell::new(Snd3DState {
                    dirty: true,
                    pos: [0.0; 3],
                    min_distance: 0.0,
                    max_distance: f32::from_bits(1203982336),
                    head_relative: false,
                })
            }),
            updates3d: Cell::new(0),
        });
        if s3d {
            rc.st.borrow_mut().pcm.set_is_3d(true);
            SND3D_LIST.with(|l| l.borrow_mut().push(Rc::downgrade(&rc)));
        }
        rc
    }

    /// Creates a new 2D sound object.
    pub fn new() -> Rc<Self> {
        Self::build(false)
    }

    /// Creates a new 3D sound object.
    pub fn new_3d() -> Rc<Self> {
        Self::build(true)
    }

    fn me(&self) -> Rc<Snd> {
        self.me.upgrade().expect("GZSnd alive")
    }

    fn master_volume(&self) -> i32 {
        // Unlike the original game, this does not dereference f20 unconditionally.
        self.sys.as_ref().map_or(1024, |s| s.get_master_volume())
    }

    pub fn is_3d(&self) -> bool {
        self.s3d.is_some()
    }

    /// The 3D state (tests).
    pub fn snd3d_state(&self) -> Option<Snd3DState> {
        self.s3d.as_ref().map(|s| *s.borrow())
    }

    /// `CPCMPlayer` levels (volume, left, right, balance) (tests).
    pub fn pcm_levels(&self) -> (f32, f32, f32, f32) {
        self.st.borrow().pcm.levels()
    }

    /// The (volume, pan) the `CPCMPlayer`'s mixer voice got (tests).
    pub fn pcm_mixer_volume_pan(&self) -> Option<(f32, f32)> {
        self.st.borrow().pcm.mixer_volume_pan()
    }

    /// The mixer voice of the active player (tests/diagnostics).
    pub fn voice(&self) -> Option<u64> {
        let st = self.st.borrow();
        if st.pcm_mode { st.pcm.voice() } else { st.remote.voice() }
    }

    /// Number of `Update3DSound` calls (tests).
    pub fn update3d_count(&self) -> u32 {
        self.updates3d.get()
    }

    /// Performs one fade step.
    pub fn update_fade(&self, _dt: i32) {
        let (fading, step, volume, target) = {
            let st = self.st.borrow();
            (st.fading, st.fade_step, st.volume, st.fade_target)
        };
        if !fading {
            return;
        }
        let v = step.wrapping_add(volume);
        if (step < 0 && v <= target) || (step > 0 && v >= target) {
            if v == 0 {
                self.stop();
            }
            self.stop_fade_updates();
            self.set_volume(target);
            return;
        }
        self.set_volume(v);
    }

    fn start_fade_updates(&self) {
        self.st.borrow_mut().fading = true;
        self.update_updates();
    }

    fn stop_fade_updates(&self) {
        self.st.borrow_mut().fading = false;
        self.update_updates();
    }

    /// `UpdateUpdates`: starts/stops the 20 ms SDL timer with the fade flag.
    fn update_updates(&self) {
        let (on, fading, timer) = {
            let st = self.st.borrow();
            (st.updates_on, st.fading, st.timer)
        };
        if on {
            if fading {
                return;
            }
            if timer != 0 {
                sdl_timer::remove_timer(timer);
                self.st.borrow_mut().timer = 0;
            }
            self.st.borrow_mut().updates_on = false;
        } else {
            if !fading {
                return;
            }
            if timer == 0 {
                let me: Rc<dyn SdlTimerCallback> = self.me();
                let id = sdl_timer::add_timer(20, Rc::downgrade(&me));
                self.st.borrow_mut().timer = id;
            }
            self.st.borrow_mut().updates_on = true;
        }
    }

    /// Recomputes the stereo gains. The gains are the pan law `0.625 ± 0.375·side` (L + R = 1.25 when unattenuated), scaled by distance attenuation.
    /// Attenuation uses `DirectSound3D`'s inverse-distance rolloff, `ref / (ref + rolloff · (d − ref))`, beyond the reference distance (1 at or inside it). It uses the listener's rolloff factor (4 in the game, giving 0.2 at twice the reference distance and 0.077 at four times the reference distance).
    /// At the listener (d <= 0.1), the gains are the centred unattenuated pair (0.625, 0.625). A master-volume-scaled factor is not a stereo gain, so it is not used here.
    pub fn update_3d_sound(&self) {
        let Some(s3d) = &self.s3d else { return };
        let Some(listener) = sys_mac::listener() else { return };
        self.updates3d.set(self.updates3d.get() + 1);
        let (lpos, front, top) = listener.vectors();
        let mut st3 = s3d.borrow_mut();
        st3.dirty = false;
        let rel = if st3.head_relative { v3::add(lpos, st3.pos) } else { v3::sub(st3.pos, lpos) };
        let len = v3::length(rel);
        let mut d = len;
        if len != 0.0 {
            if st3.min_distance > d {
                d = st3.min_distance;
            } else if d > st3.max_distance {
                d = st3.max_distance;
            }
        }
        let (mut l, mut r);
        if d <= 0.1f32 {
            l = PAN_CENTRE_GAIN;
            r = PAN_CENTRE_GAIN;
        } else {
            let reference = if st3.min_distance >= 1.0 { st3.min_distance } else { 1.0 };
            let att = rolloff_attenuation(d, reference, listener.rolloff_factor());
            let inv = 1.0f32 / d;
            let n = v3::scale(rel, inv);
            let c = v3::cross(top, front);
            let side = v3::dot(c, n);
            let neg = -side;
            r = (0.375f32 * neg + 0.375f32 + 0.25f32) * att;
            l = att * (0.375f32 * side + 0.375f32 + 0.25f32);
        }
        if r > 1.0 {
            r = 1.0;
        } else if r < 0.0 {
            r = 0.0;
        }
        if l > 1.0 {
            l = 1.0;
        } else if l < 0.0 {
            l = 0.0;
        }
        drop(st3);
        let mut st = self.st.borrow_mut();
        if st.ds.is_some() {
            st.pcm.set_volumes(l, r);
        }
    }

    /// Returns every live 3D sound object.
    pub fn live_3d_sounds() -> Vec<Rc<Snd>> {
        SND3D_LIST.with(|l| l.borrow().iter().filter_map(std::rc::Weak::upgrade).collect())
    }

    /// Decodes the whole sound. Opens the data source unless `was_open`, reads `GetDataSize()` bytes in one `ReadPart` into a `size + 256` buffer, and closes the source unless `was_open`. Returns None if opening fails.
    /// The buffer is cut to the byte count that `ReadPart` reports, which may be past what it actually wrote.
    fn decode(ds: &dyn SndDataSource, was_open: bool) -> Option<(WaveFormat, Vec<u8>)> {
        if !was_open && !ds.open() {
            return None;
        }
        let fmt = ds.get_wave_format();
        let size = ds.get_data_size() as usize;
        let mut buf = vec![0u8; size + 256];
        let n = ds.read_part(&mut buf[..size]);
        if !was_open {
            ds.close();
        }
        let n = (n.max(0).wrap::<usize>()).min(buf.len());
        buf.truncate(n);
        Some((fmt, buf))
    }
}

impl Drop for Snd {
    fn drop(&mut self) {
        // ~Snd: Stop if playing, Unload if loaded (the players release
        // their voices); ~Snd3D removes itself from sSnd3DList.
        let st = self.st.get_mut();
        if st.timer != 0 {
            sdl_timer::remove_timer(st.timer);
        }
        st.pcm.close();
        st.remote.close();
        if self.s3d.is_some() {
            let me = std::ptr::from_ref::<Snd>(self);
            SND3D_LIST.with(|l| l.borrow_mut().retain(|w| w.as_ptr() != me && w.strong_count() > 0));
        }
    }
}

impl SdlTimerCallback for Snd {
    /// Timer callback: runs `update(0)` and returns the same interval so the timer repeats.
    fn on_timer(&self, interval: u32) -> u32 {
        self.update_fade(0);
        interval
    }
}

impl Object for Snd {
    // Snd3D only for a 3D sound.
    framework::interfaces! { Snd {
        id ids::IID_IGZSND3D => |s| s.s3d.is_some().then(|| framework::answer!(dyn Snd3D, s.clone())),
        dyn SndInterface,
        dyn SndDataSourceHolder,
        dyn SndCompletionNotification,
    } }
}

impl SndInterface for Snd {
    fn query_completion_notification(self: Rc<Self>) -> Option<Rc<dyn SndCompletionNotification>> {
        Some(self)
    }
    fn query_snd3d(self: Rc<Self>) -> Option<Rc<dyn Snd3D>> {
        if self.s3d.is_some() { Some(self) } else { None }
    }
    fn query_data_source_holder(self: Rc<Self>) -> Option<Rc<dyn SndDataSourceHolder>> {
        Some(self)
    }
    fn init(&self) -> bool {
        true
    }

    /// Shutdown: Stop, Unload, drop the data source, clear the file flag.
    fn shutdown(&self) -> bool {
        self.stop();
        self.unload();
        let ds = self.st.borrow_mut().ds.take();
        drop(ds);
        self.st.borrow_mut().has_file = false;
        true
    }

    fn play(&self, volume: i32, looped: bool, _dup: SndDup) -> bool {
        if self.st.borrow().reload {
            self.st.borrow_mut().reload = false;
            self.unload();
        }
        if !self.load() {
            return false;
        }
        self.set_volume(volume);
        let mut st = self.st.borrow_mut();
        if st.pcm_mode {
            st.pcm.play(looped);
            return true;
        }
        if !st.has_file {
            return false;
        }
        st.remote.play(looped);
        true
    }

    fn play_args(&self, _a: i32, _b: i32, _c: i32, _d: i32) -> bool {
        false
    }

    fn is_playing(&self) -> bool {
        let st = self.st.borrow();
        if st.pcm_mode { st.pcm.is_playing() } else { st.remote.is_playing() }
    }

    fn stop(&self) -> bool {
        if self.is_fading() {
            self.stop_fade_updates();
        }
        let mut st = self.st.borrow_mut();
        if st.pcm_mode {
            st.pcm.stop();
        } else {
            st.remote.stop();
        }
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
        self.st.borrow().id
    }

    fn set_id(&self, id: u32) {
        self.st.borrow_mut().id = id;
    }

    fn load(&self) -> bool {
        if self.is_loaded() {
            return true;
        }
        self.st.borrow_mut().reload = false;
        let (pcm_mode, has_file, path, ds) = {
            let st = self.st.borrow();
            (st.pcm_mode, st.has_file, st.path.clone(), st.ds.clone())
        };
        if !pcm_mode {
            if !has_file {
                return false;
            }
            return self.st.borrow_mut().remote.open(&path);
        }
        // Unlike the original game, a null data source is checked here rather than dereferenced.
        let Some(ds) = ds else { return false };
        let was_open = ds.is_open();
        // Port plumbing (sample_cache.rs): a DB data source reuses the samples
        // an earlier decode with the same decoder history produced; the
        // Open/ReadPart/Close below would give the same buffer.
        let key = ds.get_key();
        let tracked = sample_cache::enabled_for(&key);
        let mut progress = if tracked { sample_cache::progress(&ds) } else { sample_cache::Progress::default() };
        let skey = (key, progress.logical);
        let cacheable = tracked && !was_open && progress.logical < sample_cache::MAX_ORDINAL;
        if cacheable && let Some(hit) = sample_cache::get(&skey) {
            progress.logical += 1;
            sample_cache::set_progress(&ds, progress);
            return self.st.borrow_mut().pcm.open_shared(hit.data);
        }
        if tracked && !was_open {
            // Run the decodes earlier hits skipped, so this one starts from
            // the decoder history the original has here.
            while progress.real < progress.logical {
                if Self::decode(&*ds, false).is_none() {
                    break;
                }
                progress.real += 1;
            }
        }
        let Some((fmt, buf)) = Self::decode(&*ds, was_open) else { return false };
        if tracked {
            progress.real += 1;
            progress.logical = progress.real.max(progress.logical + 1);
            sample_cache::set_progress(&ds, progress);
        }
        let mut st = self.st.borrow_mut();
        let ok = st.pcm.open(fmt.channels, fmt.bits_per_sample, fmt.samples_per_sec, buf);
        if ok
            && cacheable
            && progress.real == progress.logical
            && let Some(data) = st.pcm.data()
        {
            let sample = sample_cache::CachedSample {
                channels: fmt.channels,
                bits: fmt.bits_per_sample,
                rate: fmt.samples_per_sec,
                data,
            };
            sample_cache::insert(skey, sample);
        }
        ok
    }

    fn unload(&self) -> bool {
        if self.is_playing() {
            self.stop();
        }
        let mut st = self.st.borrow_mut();
        if st.pcm_mode {
            st.pcm.close();
        } else {
            st.remote.close();
        }
        true
    }

    fn is_loaded(&self) -> bool {
        let st = self.st.borrow();
        if st.pcm_mode { st.pcm.is_open() } else { st.remote.is_open() }
    }

    fn pause(&self, _b: bool) -> bool {
        self.stop()
    }

    fn unpause(&self) -> bool {
        let v = self.get_volume();
        self.play(v, false, 1)
    }

    fn is_paused(&self) -> bool {
        !self.is_playing()
    }

    fn get_volume(&self) -> i32 {
        self.st.borrow().volume
    }

    fn set_volume(&self, volume: i32) -> bool {
        let v = volume.clamp(0, 1024);
        self.st.borrow_mut().volume = v;
        let master = self.master_volume();
        let gain = (v.wrapping_mul(master) / 1024).to_f32_lossy() / 1024.0f32;
        let mut st = self.st.borrow_mut();
        if st.pcm_mode {
            st.pcm.set_volume(gain);
        } else {
            st.remote.set_volume(gain);
        }
        true
    }

    fn fade_volume(&self, from: i32, to: i32, ms: u32, enable: bool) -> bool {
        if to == from || !enable {
            return true;
        }
        if self.is_fading() {
            return false;
        }
        let steps = (ms / 20).cast_signed();
        let step = if steps == 0 { 0 } else { to.wrapping_sub(from).wrapping_div(steps) };
        self.st.borrow_mut().fade_step = step;
        if step == 0 {
            self.set_volume(to);
            return true;
        }
        self.st.borrow_mut().fade_target = to;
        self.set_volume(from);
        self.start_fade_updates();
        true
    }

    fn is_fading(&self) -> bool {
        self.st.borrow().fading
    }

    fn get_pan(&self) -> i32 {
        0
    }

    fn set_pan(&self, pan: i32) -> bool {
        let p = pan.clamp(0, 1024);
        let b = 2.0f32 * (p.to_f32_lossy() / 1024.0f32) - 1.0f32;
        let mut st = self.st.borrow_mut();
        if !st.pcm_mode {
            return true;
        }
        st.pcm.set_balance(b);
        true
    }

    fn get_frequency(&self) -> i32 {
        let st = self.st.borrow();
        if st.pcm_mode { st.pcm.get_frequency().cast_signed() } else { 0 }
    }

    fn set_frequency(&self, freq: i32) -> bool {
        let mut f = freq;
        if f != 0 && f < 1000 {
            f = 1000;
        } else if f > 100000 {
            f = 100000;
        }
        let mut st = self.st.borrow_mut();
        if !st.pcm_mode {
            return true;
        }
        st.pcm.set_frequency(f.cast_unsigned());
        true
    }

    fn get_original_frequency(&self) -> i32 {
        let st = self.st.borrow();
        if st.pcm_mode { st.pcm.get_original_frequency().cast_signed() } else { 0 }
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

    fn set_name(&self, name: &str) -> bool {
        self.st.borrow_mut().name = name.to_string();
        true
    }

    fn get_name(&self) -> Option<String> {
        Some(self.st.borrow().name.clone())
    }

    /// SetSoundFile(path, len, type): file mode, reload on the next Play.
    fn set_sound_file(&self, path: &str, _streaming: SndStreamingType) -> bool {
        let mut st = self.st.borrow_mut();
        st.path = path.to_string();
        st.has_file = true;
        st.pcm_mode = false;
        st.reload = true;
        st.has_file
    }
}

impl SndDataSourceHolder for Snd {
    /// `SetDataSource`: PCM mode, reload on the next Play.
    fn set_data_source(&self, ds: Option<Rc<dyn SndDataSource>>, _streaming: SndStreamingType) -> bool {
        let mut st = self.st.borrow_mut();
        st.pcm_mode = true;
        st.ds = ds;
        st.reload = true;
        true
    }

    fn get_data_source(&self) -> Option<Rc<dyn SndDataSource>> {
        self.st.borrow().ds.clone()
    }
}

impl SndCompletionNotification for Snd {
    fn set_completion_notification(&self, _f: Option<Rc<dyn SndCompletionFunctionObject>>) -> bool {
        false
    }
    fn stop_completion_notification(&self) -> bool {
        false
    }
    fn estimate_remaining_play_time(&self) -> i32 {
        0
    }
}

impl Snd3D for Snd {
    fn as_igzsnd(self: Rc<Self>) -> Option<Rc<dyn SndInterface>> {
        Some(self)
    }
    /// The Mac getters write nothing.
    fn get_position(&self, _x: &mut f32, _y: &mut f32, _z: &mut f32) {}
    /// SetPosition(x, y, z): stored as (−y, z, x), then `Update3DSound`.
    fn set_position(&self, x: f32, y: f32, z: f32) -> bool {
        if let Some(s) = &self.s3d {
            let mut s = s.borrow_mut();
            s.pos = [-y, z, x];
            s.dirty = true;
        }
        self.update_3d_sound();
        true
    }
    fn get_velocity(&self, _x: &mut f32, _y: &mut f32, _z: &mut f32) {}
    fn set_velocity(&self, _x: f32, _y: f32, _z: f32) -> bool {
        true
    }
    fn get_all(&self, _px: &mut f32, _py: &mut f32, _pz: &mut f32, _vx: &mut f32, _vy: &mut f32, _vz: &mut f32) {}
    fn set_all(&self, _px: f32, _py: f32, _pz: f32, _vx: f32, _vy: f32, _vz: f32) -> bool {
        false
    }
    fn set_power(&self, _power: u32) {}
    fn get_minimum_distance(&self, _d: &mut f32) {}
    fn set_minimum_distance(&self, d: f32) -> bool {
        if let Some(s) = &self.s3d {
            let mut s = s.borrow_mut();
            s.min_distance = d;
            s.dirty = true;
        }
        self.update_3d_sound();
        true
    }
    fn get_maximum_distance(&self, _d: &mut f32) {}
    fn set_maximum_distance(&self, d: f32) -> bool {
        if let Some(s) = &self.s3d {
            let mut s = s.borrow_mut();
            s.max_distance = d;
            s.dirty = true;
        }
        self.update_3d_sound();
        true
    }
    /// `SetHeadRelative`: flag only (no `Update3DSound`).
    fn set_head_relative(&self, b: bool) -> bool {
        if let Some(s) = &self.s3d {
            let mut s = s.borrow_mut();
            s.head_relative = b;
            s.dirty = true;
        }
        true
    }
    /// Always 0 on the Mac.
    fn get_head_relative(&self) -> bool {
        false
    }
}
