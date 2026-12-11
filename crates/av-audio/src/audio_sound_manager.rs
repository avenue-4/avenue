//! `EaseSound`: eases a sound's position and volume toward a target. It is a plain value with no vtable, 57 bytes in size.

use framework::object::RoleLookup as _;

use av_iface::Vector3;

pub(crate) use framework::x86::cvttss2si;

/// cEaseSound (sizeof 57, `memset(this, 0, 57)` in the ctor).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EaseSound {
    /// The destination position.
    pub target: Vector3,
    /// Where the sound is right now.
    pub position: Vector3,
    /// The volume the sound is easing toward.
    pub target_volume: i32,
    /// The volume right now.
    pub volume: i32,
    /// Position change per millisecond (`SetDelta` x1 / 1000).
    pub position_delta: f32,
    /// Volume change per millisecond (`SetDelta` x2 / 1000).
    pub volume_delta: f32,
    /// Bytes the class never reads or writes.
    pub unused: [u8; 16],
    /// Set by the first update: from then on the Set* calls only move the target.
    pub updated: bool,
}

impl EaseSound {
    /// Creates an ease state with every field cleared to zero.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the target position. The current position is also set when `snap` is true or before the first update.
    pub fn set_position(&mut self, p: &Vector3, snap: bool) {
        self.target = *p;
        if !snap && self.updated {
            return;
        }
        self.position = *p;
    }

    /// Returns the current position.
    pub fn get_position(&self, p: &mut Vector3) {
        *p = self.position;
    }

    /// Sets the target volume, following the same rule as `set_position`: the current volume is also set when `snap` is true or before the first update.
    pub fn set_volume(&mut self, v: i32, snap: bool) {
        self.target_volume = v;
        if !snap && self.updated {
            return;
        }
        self.volume = v;
    }

    /// Returns the current volume.
    pub fn get_volume(&self) -> i32 {
        self.volume
    }

    /// Moves the position at most `delta * ms` toward the target along the line, and the volume at most `vdelta * ms` toward its target.
    /// Float evaluation order is kept identical to the shipped game's so results match exactly.
    pub fn update(&mut self, ms: f32) {
        let dx = self.target.x - self.position.x;
        let dz = self.target.z - self.position.z;
        let dy = self.target.y - self.position.y;
        let dx2 = dx * dx;
        let dz2 = dz * dz;
        let dist = (dz2 + (dx2 + dy * dy)).sqrt();
        if dist != 0.0 {
            let inv_dist = 1.0f32 / dist;
            let ux = dx * inv_dist;
            let uy = dy * inv_dist;
            let uz = dz * inv_dist;
            let max_step = self.position_delta * ms;
            let step_len = if dist < max_step { dist } else { max_step };
            self.position.x += ux * step_len;
            self.position.y += uy * step_len;
            self.position.z += step_len * uz;
        }
        if self.target_volume != self.volume {
            let vol_diff = self.target_volume.wrapping_sub(self.volume).to_f32_lossy();
            let abs_diff = vol_diff.abs();
            let vol_sign = vol_diff / abs_diff;
            let vol_max_step = ms * self.volume_delta;
            let step = if abs_diff < vol_max_step { abs_diff } else { vol_max_step };
            self.volume = self.volume.wrapping_add(cvttss2si(step * vol_sign));
        }
        self.updated = true;
    }

    /// Sets the position and volume ease rates. They are given per second and stored per millisecond.
    pub fn set_delta(&mut self, position: f32, volume: f32) {
        self.position_delta = position / 1000.0;
        self.volume_delta = volume / 1000.0;
    }
}

// Nothing needs releasing, so there is no `Drop` implementation.

// Sound manager and `TSound`
// The manager talks to the sound system only through `EventCreate` and `PostEvent`. `SoundManagerSndSys` is that part of the interface, implemented by `SndSys`.
// `TSound` is reference-counted through `Rc<TSound>`, so AddRef is a clone.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_api::msg::{self, Subscriptions, match_msg, subscriptions};
use av_iface::{GridPoint, Object, PersistResourceKey, PropertyHolderInterface, ResExemplarInterface, ResponseCurve};
use framework::EngineString;
use framework::libcxx::UnorderedMap;
use framework::message2::MessageRef;
use framework::message2::{MessageTarget2Interface, TargetRef};
use sound::gzsound::event::SndEvent;
use sound::gzsound::mgr::SndMgrImpl;
use sound::gzsound::sys::{SndSys, TargetEnumFn};
use sound::{SndCompletionFunctionObject, SndEventHandler, SndInterface, SndRegisterSet, SndUpdateTarget};

use crate::audio_ambience_manager::AudioAmbienceManager;
use crate::audio_com_director::get_audio_com_director;
use crate::audio_listener::{AudioListener, ListenerView};
use av_api::prelude::ctx;

/// Class identifier of the sound manager component.
pub const CLSID_AUDIO_SOUND_MANAGER: u32 = 0x4a47dc0d;
/// Object.
pub const IID_IGZ_UNKNOWN: u32 = 1;
/// Interface ID requested by every `EventCreate` call the manager makes (the standard sound event interface).
pub const IID_IGZ_SND_EVENT_STD: u32 = 0x5b523ba4;
/// Interface ID of the sound object, used by the volume-update enumerator.
pub const IID_IGZ_SND: u32 = 0x206077d2;
/// Interface ID for completion notifications, used by `enable_completion_notification`.
pub const IID_IGZ_SND_COMPLETION_NOTIFICATION: u32 = 0xe9d00a9a;
/// Interface ID of the callback that receives each sound during the 'enumerate sounds' event (see `handle_enumerate_sounds`).
pub const IID_SOUND_ENUMERATOR: u32 = 0xea4fc425;
/// Interface ID of standard messages, used by the focus-change handler.
pub const IID_IGZ_MESSAGE2_STANDARD: u32 = 0x65297976;

/// Event ids the manager posts to itself through the sound system.
pub const EV_STOP_ALL_SOUNDS: u32 = 0xcaa44ca7;
pub const EV_SET_MASTER_VOLUME: u32 = 0x2a5b69c0;
pub const EV_START_SOUND: u32 = 0xea451903;
pub const EV_SET_SOUND_POSITION: u32 = 0xca45190f;
pub const EV_UPDATE_ALL_SOUNDS: u32 = 0x4a8c52c8;
pub const EV_FOCUS_CHANGE: u32 = 0x6a95cba2;

/// Key of the tuning exemplar: type 0x6534284a, group 0xca25875d, instance 0x6a359c5c. The resource is fetched with interface ID 0xa52160f5.
pub const TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534284a, group_id: 0xca25875d, instance_id: 0x6a359c5c };
pub const IID_TUNING_RESOURCE: u32 = 0xa52160f5;
/// The response curve property (SetResponseCurveData(key, 0x6a946a50)).
pub const PROP_RESPONSE_CURVE: u32 = 0x6a946a50;
/// The three property ids defined below.
pub const PROP_FA8: u32 = 0xaabaa0d3;
pub const PROP_FAC: u32 = 0x0a946a57;
pub const PROP_FB0: u32 = 0x4a946a5d;

/// The part of SndSysInterface the manager calls (`SysServPtr<SndSysInterface, 274757586, 600755104>`,
/// the face `ctx()` answers for the service 600755104).
///
/// SEAM (S6, docs/ARCHITECTURE-TARGET.md): the events, handlers and update targets are the `sound`
/// crate's (its own COM base), so the app registers this face over its SndSys; av_win's
/// SndSysInterface has only the UI slots.
pub trait SoundManagerSndSys {
    /// Creates a sound event for `event_id`, taking the interface id `iid` and the four values d1
    /// to d4.
    /// None means false.
    fn event_create(&self, event_id: u32, iid: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> Option<Rc<SndEvent>>;
    /// Posts a sound event.
    fn post_event(&self, evt: Option<&Rc<SndEvent>>) -> bool;
    /// Registers an event handler.
    fn register_event_handler(&self, h: Rc<dyn SndEventHandler>) -> bool;
    /// Unregisters an event handler.
    fn unregister_event_handler(&self, h: &Rc<dyn SndEventHandler>) -> bool;
    /// Registers an update target to be called at the given callback interval.
    fn register_target(&self, t: Rc<dyn SndUpdateTarget>, interval: u32) -> bool;
    /// Unregisters an update target.
    fn unregister_target(&self, t: &Rc<dyn SndUpdateTarget>) -> bool;
    /// Calls the closure for each target, with the callback's context already bound.
    fn enumerate_targets(&self, f: &mut TargetEnumFn<'_>) -> bool;
    fn panic(&self);
}

/// The part of the sound manager interface this code calls: `get_sound(id, a3, iid)`,
/// asked for a sound, with the variant argument left null.
pub trait SoundManagerSndMgr {
    fn get_sound(&self, id: u32, group: u32, iid: u32) -> Option<Rc<dyn SndInterface>>;
}
framework::interface_id!(dyn SoundManagerSndSys = IID_SOUND_MANAGER_SND_SYS; dyn SoundManagerSndMgr = IID_SOUND_MANAGER_SND_MGR);

/// Sound-system service pointer, looked up by service ID 600755104 (with class ID 274757586).
pub const SID_SND_SYS: u32 = 600_755_104;
pub const IID_SOUND_MANAGER_SND_SYS: u32 = 274_757_586;
/// SysServPtr<SndMgrInterface, 989354935, 452484091>.
pub const SID_SND_MGR: u32 = 452_484_091;
pub const IID_SOUND_MANAGER_SND_MGR: u32 = 989_354_935;

/// Reads the game preferences: whether sound is on, and the volume.
fn sound_preferences() -> (u32, u32) {
    let prefs = ctx().preferences();
    parse_sound_preferences(&prefs.bytes())
}

/// Reads (sound on, volume) from a preferences blob. Each field that does not fit in the blob
/// reads as 0 instead of indexing past the end.
fn parse_sound_preferences(b: &[u8]) -> (u32, u32) {
    let at = |o: usize| -> u32 { b.get(o..o + 4).map_or(0, |w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])) };
    (at(4), at(8))
}

/// The preferences blob was too short to hold the sound fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefsError {
    /// The blob has `len` bytes; the sound fields end at byte 12.
    TooShort { len: usize },
}

/// Reads (sound on, volume) from a preferences blob, or says the blob is too short.
#[cfg(test)]
fn try_parse_sound_preferences(b: &[u8]) -> Result<(u32, u32), PrefsError> {
    let at = |o: usize| -> Option<u32> {
        let w = b.get(o..o.checked_add(4)?)?;
        Some(u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
    };
    match (at(4), at(8)) {
        (Some(on), Some(vol)) => Ok((on, vol)),
        _ => Err(PrefsError::TooShort { len: b.len() }),
    }
}

impl SoundManagerSndMgr for SndMgrImpl {
    fn get_sound(&self, id: u32, group: u32, iid: u32) -> Option<Rc<dyn SndInterface>> {
        SndMgrImpl::get_sound(self, id, group, None, iid).and_then(|f| f.role::<dyn SndInterface>())
    }
}

impl SoundManagerSndSys for SndSys {
    fn event_create(&self, event_id: u32, _iid: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> Option<Rc<SndEvent>> {
        Some(SndSys::event_create(self, event_id, d1, d2, d3, d4))
    }
    fn post_event(&self, evt: Option<&Rc<SndEvent>>) -> bool {
        match evt {
            Some(e) => SndSys::post_event(self, e.clone()),
            None => false,
        }
    }
    fn register_event_handler(&self, h: Rc<dyn SndEventHandler>) -> bool {
        SndSys::register_event_handler(self, h)
    }
    fn unregister_event_handler(&self, h: &Rc<dyn SndEventHandler>) -> bool {
        SndSys::unregister_event_handler(self, h)
    }
    fn register_target(&self, t: Rc<dyn SndUpdateTarget>, interval: u32) -> bool {
        SndSys::register_target(self, t, interval)
    }
    fn unregister_target(&self, t: &Rc<dyn SndUpdateTarget>) -> bool {
        SndSys::unregister_target(self, t)
    }
    fn enumerate_targets(&self, f: &mut TargetEnumFn<'_>) -> bool {
        SndSys::enumerate_targets(self, f)
    }
    fn panic(&self) {
        SndSys::panic(self);
    }
}

/// The interface with id 0xea4fc425 that the "enumerate sounds" event carries: its enumerate
/// method takes each `TSound` and answers whether to go on. Reached by the interface lookup of
/// the event's Object, as its typed face.
pub trait SoundEnumerator {
    fn enumerate(&self, sound: &Rc<TSound>) -> bool;
}
framework::interface_id!(dyn SoundEnumerator = IID_SOUND_ENUMERATOR);

/// What the resource manager's `get_resource` gives for `TUNING_KEY` and 0xa52160f5, plus
/// the resource's property holder: `None` means `get_resource` failed; `Some(None)` means the
/// resource has no holder.
pub type TuningLookup = Rc<dyn Fn(&PersistResourceKey) -> Option<Option<Rc<dyn PropertyHolderInterface>>>>;

/// Fetches the exemplar `key` from the global resource manager with `GetResource` and the exemplar interface ID 0xa52160f5, then takes its property holder via `AsISCPropertyHolder`. Returns `None` when `GetResource` fails. Otherwise returns the holder, which may itself be null.
/// The exemplar is released once the holder is taken. The holder keeps it alive here through `Rc`.
/// This is a structural difference: av_res sits above av_audio, so the lookup goes through the `av_iface::sl::get_resource` hook that av_res installs.
pub fn sp_rm_exemplar_holder(key: &PersistResourceKey) -> Option<Option<Rc<dyn PropertyHolderInterface>>> {
    exemplar_holder_from(av_iface::sl::get_resource::<dyn ResExemplarInterface>(key))
}

/// Same lookup, made on a stored copy of the global resource manager held by the ambience layer.
pub fn rm_exemplar_holder(
    rm: &dyn av_iface::PersistResourceManagerInterface,
    key: &PersistResourceKey,
) -> Option<Option<Rc<dyn PropertyHolderInterface>>> {
    exemplar_holder_from(av_iface::sl::rm_get::<dyn ResExemplarInterface>(rm, key))
}

/// The holder of the exemplar that `get_resource(0xa52160f5)` handed out, and the exemplar
/// released afterwards; `None` when `get_resource` failed.
// `None` (the lookup failed) and `Some(None)` (a null holder) are different outcomes.
#[allow(clippy::option_option)]
fn exemplar_holder_from(
    exemplar: Option<Rc<dyn ResExemplarInterface>>,
) -> Option<Option<Rc<dyn PropertyHolderInterface>>> {
    let ex = exemplar?;
    let holder = ex.as_isc_property_holder();
    framework::refcount::release(&*ex); // Releases the extra reference that `GetResource` added through the interface lookup.
    Some(holder)
}

thread_local! {
    static TUNING_LOOKUP: RefCell<Option<TuningLookup>> = const { RefCell::new(None) };
}

/// Installs a stand-in for the spRM lookup _`ReadTuningValues` uses (tests). Without it the real
/// `SL::spRM->GetResource` runs, through [`sp_rm_exemplar_holder`].
pub fn set_tuning_lookup(f: Option<TuningLookup>) {
    let old = TUNING_LOOKUP.with(|l| std::mem::replace(&mut *l.borrow_mut(), f));
    drop(old);
}

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
pub(crate) use framework::x86::cvttss2si64_low32 as cvttss2si64_lo;

/// The plain-data part of a [`TSound`]: everything that is neither a COM handle nor a link to
/// another sound. Kept `Copy` so a read is a short-lived copy and no borrow is ever held across a
/// call into the sound system.
#[derive(Clone, Copy, Default)]
struct TSoundState {
    /// The sound's identifier.
    id: u32,
    instance: i32,
    /// The sound's level.
    volume: i32,
    volume_scale: f32,
    /// Where the sound sits in space.
    position: Vector3,
    flags: u64,
    /// Play end time in ms, compared with the manager's clock.
    end_time: i32,
    /// The smallest distance.
    min_distance: f32,
    pause_distance: f32,
    counter: i32,
    volume_ease: [f32; 3],
    /// Mean position, recomputed by `update_average_position`.
    average_position: Vector3,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<TSoundState>();
};

/// A playing sound.
pub struct TSound {
    me: Weak<TSound>,
    /// Plain-data state; never borrowed across a call out of this object.
    st: RefCell<TSoundState>,
    /// The sound itself.
    pub snd: RefCell<Option<Rc<dyn SndInterface>>>,
    /// The sound's set of registrations.
    pub register_set: RefCell<Option<Rc<dyn SndRegisterSet>>>,
    /// The sound's completion function object.
    pub manager: RefCell<Option<Rc<dyn SndCompletionFunctionObject>>>,
    /// A list of slave sounds. Unlike the original game, the list holds `Rc`s rather than raw
    /// pointers without a reference count, so a slave lives at least as long as its master's
    /// list entry.
    pub slaves: RefCell<Vec<Rc<TSound>>>,
    /// The sound this one is slaved to, a raw pointer in the original.
    pub master: RefCell<Weak<TSound>>,
}

impl TSound {
    /// A zeroed sound.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| TSound {
            me: me.clone(),
            st: RefCell::new(TSoundState::default()),
            snd: RefCell::new(None),
            register_set: RefCell::new(None),
            manager: RefCell::new(None),
            slaves: RefCell::new(Vec::new()),
            master: RefCell::new(Weak::new()),
        })
    }

    /// A copy of the plain-data state; the borrow ends before this returns.
    fn snap(&self) -> TSoundState {
        *self.st.borrow()
    }

    /// Queries the sound object for the completion-notification interface, then calls its `SetCompletionNotification` with the manager's completion function object, or with null to disable. The function object is held for the duration of the call through a temporary AddRef/Release. Returns false when the query fails.
    pub fn enable_completion_notification(&self, enable: bool) -> bool {
        let snd = self.snd.borrow().clone().expect("tSound+0x10 (cIGZSnd) is null");
        let Some(n) = snd.query_completion_notification() else {
            return false;
        };
        let f = if enable { self.manager.borrow().clone() } else { None };
        n.set_completion_notification(f)
    }

    /// Adds `slave` to this sound's slave list and sets its master to this sound. A null slave returns false.
    pub fn add_slave(&self, slave: Option<&Rc<TSound>>) -> bool {
        let Some(slave) = slave else { return false };
        *slave.master.borrow_mut() = self.me.clone();
        self.slaves.borrow_mut().push(slave.clone());
        true
    }

    /// Normalizes `dir` in place. Over this sound and its slaves (this sound is temporarily placed at the front of the slave list and removed again afterwards), weights each position by `GetRegisterVal(21) / 1024 * (c / (1 - c))`, where c is the absolute cosine between `dir` and the direction from `listener` to the sound. Stores the weighted mean as the average position.
    /// When the mean is more aligned with `dir` than the nearest sound, it is pushed `max(min_distance, nearest) - min_distance` further along its own direction.
    /// Float evaluation order is kept identical to the shipped game's so results match exactly.
    pub fn update_average_position(&self, dir: &mut Vector3, listener: &Vector3) {
        let (x, y, z) = (dir.x, dir.y, dir.z);
        let r = div(1.0, sqrt(add(mul(z, z), add(mul(y, y), mul(x, x)))));
        dir.x = mul(x, r);
        dir.y = mul(y, r);
        dir.z = mul(z, r);
        let me = self.me.upgrade().expect("tSound alive");
        let mut all = vec![me];
        all.extend(self.slaves.borrow().iter().cloned());
        let (mut min, mut nx, mut ny, mut nz) = (f32::MAX, 0.0f32, 0.0f32, 0.0f32);
        let (mut w, mut sx, mut sy, mut sz) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for s in &all {
            let p = s.snap().position;
            let dx = sub(p.x, listener.x);
            let dy = sub(p.y, listener.y);
            let dz = sub(p.z, listener.z);
            let d = sqrt(add(mul(dz, dz), add(mul(dx, dx), mul(dy, dy))));
            if min > d {
                ny = p.y;
                nz = p.z;
                min = d;
                nx = p.x;
            }
            let inv = div(1.0, d);
            let ux = mul(dx, inv);
            let uy = mul(dy, inv);
            let uz = mul(dz, inv);
            let c = add(mul(uz, dir.z), add(mul(uy, dir.y), mul(ux, dir.x))).abs();
            let rs = s.register_set.borrow().clone().expect("tSound+0x18 (cIGZSndRegisterSet) is null");
            let v = rs.get_register_val(21);
            let k = mul(v.to_f32_lossy(), 0.0009765625f32);
            let wt = mul(mul(div(1.0, sub(1.0, c)), c), k);
            w = add(w, wt);
            sx = add(sx, mul(p.x, wt));
            sz = add(sz, mul(p.z, wt));
            sy = add(sy, mul(p.y, wt));
        }
        let inv = div(1.0, w);
        let ax = mul(sx, inv);
        let ay = mul(sy, inv);
        let az = mul(inv, sz);
        {
            let val = Vector3::new(ax, ay, az);
            self.st.borrow_mut().average_position = val;
        }
        let (ax_rel, nx_rel) = (sub(ax, listener.x), sub(nx, listener.x));
        let (ay_rel, ny_rel) = (sub(ay, listener.y), sub(ny, listener.y));
        let (az_rel, nz_rel) = (sub(az, listener.z), sub(nz, listener.z));
        let l0 = sqrt(add(mul(az_rel, az_rel), add(mul(ay_rel, ay_rel), mul(ax_rel, ax_rel))));
        let l1 = sqrt(add(mul(nz_rel, nz_rel), add(mul(ny_rel, ny_rel), mul(nx_rel, nx_rel))));
        let (i0, i1) = (div(1.0, l0), div(1.0, l1));
        let (ax_u, nx_u) = (mul(ax_rel, i0), mul(nx_rel, i1));
        let (ay_u, ny_u) = (mul(ay_rel, i0), mul(ny_rel, i1));
        let (az_u, nz_u) = (mul(az_rel, i0), mul(nz_rel, i1));
        let d0 = add(mul(dir.z, az_u), add(mul(dir.y, ay_u), mul(dir.x, ax_u)));
        let d1 = add(mul(dir.z, nz_u), add(mul(dir.y, ny_u), mul(dir.x, nx_u)));
        if sub(d0.abs(), d1.abs()) > 0.0 {
            let rr = div(1.0, sqrt(add(mul(az_u, az_u), add(mul(ay_u, ay_u), mul(ax_u, ax_u)))));
            let ex = mul(ax_u, rr);
            let ey = mul(ay_u, rr);
            let ez = mul(az_u, rr);
            let md = self.snap().min_distance;
            // maxss md, min: md when md > min, else min (min also on NaN).
            let push = sub(if md > min { md } else { min }, md);
            {
                let val = Vector3::new(add(ax, mul(ex, push)), add(ay, mul(ey, push)), add(az, mul(ez, push)));
                self.st.borrow_mut().average_position = val;
            }
        }
    }
}

/// x86 SSE NaN rules on arm64 (divergence avoided): a NaN operand comes back quieted (the first
/// one), and an invalid operation gives the x86 default NaN 0xffc00000 (arm64 gives 0x7fc00000).
fn x86_nan(r: f32, a: f32, b: f32) -> f32 {
    if !r.is_nan() {
        r
    } else if a.is_nan() {
        f32::from_bits(a.to_bits() | 0x0040_0000)
    } else if b.is_nan() {
        f32::from_bits(b.to_bits() | 0x0040_0000)
    } else {
        f32::from_bits(0xffc0_0000)
    }
}
fn add(a: f32, b: f32) -> f32 {
    x86_nan(a + b, a, b)
}
fn sub(a: f32, b: f32) -> f32 {
    x86_nan(a - b, a, b)
}
fn mul(a: f32, b: f32) -> f32 {
    x86_nan(a * b, a, b)
}
fn div(a: f32, b: f32) -> f32 {
    x86_nan(a / b, a, b)
}
fn sqrt(a: f32) -> f32 {
    x86_nan(a.sqrt(), a, a)
}

impl Drop for TSound {
    /// Clears the slave list, then releases the three held references in a fixed order.
    fn drop(&mut self) {
        self.slaves.get_mut().clear();
        drop(self.manager.get_mut().take());
        drop(self.register_set.get_mut().take());
        drop(self.snd.get_mut().take());
    }
}

/// Volume-update enumeration callback. A target that is a sound has its volume set to 0 and then back to its previous value, which forces the volume to be re-applied. Always returns true.
pub fn brute_force_volume_update_enum_func(target: Option<&Rc<dyn SndUpdateTarget>>, _id: u32, _ctx: usize) -> bool {
    let Some(t) = target else { return true };
    if let Some(s) = t.clone().query_snd() {
        let v = s.get_volume();
        s.set_volume(0);
        s.set_volume(v);
    }
    true
}

/// Reads the property's value as a uint32. Returns `None` when the holder is absent, the property is missing or it is not a uint32.
fn prop_u32(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32) -> Option<u32> {
    let p = h?.get_property(id)?;
    let mut v = 0;
    (p.get_property_value().get_val_uint32(&mut v) & 0xff != 0).then_some(v)
}

/// The plain-data part of the sound manager (clock, counters and tuning limits). `Copy`, so a
/// read is a short-lived copy and no borrow is held across a call into the sound system.
#[derive(Clone, Copy)]
struct SoundManagerState {
    /// The overall level, 0x400 after construction.
    master_volume: i32,
    /// The clock in ms.
    time: i32,
    update_depth: i32,
    volume_refresh_countdown: i32,
    sound_count: i32,
    use_count: i32,
    use_count_high: u32,
    /// Tuning values (3, 10, 30).
    soft_limit: u32,
    hard_limit: u32,
    instance_limit: u32,
}

impl Default for SoundManagerState {
    fn default() -> Self {
        Self {
            master_volume: 0x400,
            time: 0,
            update_depth: 0,
            volume_refresh_countdown: 0,
            sound_count: 0,
            use_count: 0,
            use_count_high: 0,
            soft_limit: 3,
            hard_limit: 10,
            instance_limit: 30,
        }
    }
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<SoundManagerState>();
    ok::<ResponseCurve>();
};

/// The sound manager service.
pub struct AudioSoundManager {
    /// Self handle: `&self` methods hand the object out (service registration, message
    /// targets, callbacks), where no `Rc` reaches them.
    me: Weak<Self>,
    /// Plain-data state; never borrowed across a call out of this object.
    st: RefCell<SoundManagerState>,
    /// A map from sound id to sound, with `max_load_factor` set to 1.0.
    pub sounds_by_id: RefCell<UnorderedMap<u32, Rc<TSound>>>,
    /// A list of sounds.
    pub sound_list: RefCell<Vec<Rc<TSound>>>,
    /// The sound system service.
    pub snd_sys: RefCell<Option<Rc<dyn SoundManagerSndSys>>>,
    /// The sound manager service that Init takes.
    pub snd_mgr: RefCell<Option<Rc<dyn SoundManagerSndMgr>>>,
    /// The response curve. Kept apart from `st` so the state stays `Copy`.
    pub response_curve: RefCell<ResponseCurve>,
}

impl AudioSoundManager {
    /// Starts with master volume 0x400, a zero clock and counters, empty map and list, no
    /// services, tunables 3 / 10 / 30 and an empty response curve.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            st: RefCell::new(SoundManagerState::default()),
            sounds_by_id: RefCell::new(UnorderedMap::new()),
            sound_list: RefCell::new(Vec::new()),
            snd_sys: RefCell::new(None),
            snd_mgr: RefCell::new(None),
            response_curve: RefCell::new(ResponseCurve::default()),
        })
    }

    /// A copy of the plain-data state; the borrow ends before this returns.
    fn snap(&self) -> SoundManagerState {
        *self.st.borrow()
    }

    /// Stores the master level without posting an event.
    pub(crate) fn set_master_volume_level(&self, v: i32) {
        self.st.borrow_mut().master_volume = v;
    }

    /// Returns the master volume.
    pub fn get_master_volume(&self) -> i32 {
        self.snap().master_volume
    }

    /// Sets defaults of 3 / 10 / 30 and the curve {(0, 1024)}, then reads the tuning exemplar: its response curve (property 0x6a946a50) and the three uint32 properties. Returns false when `GetResource` fails. An error message is built in that case but never reported.
    pub fn read_tuning_values(&self) -> bool {
        {
            let mut st = self.st.borrow_mut();
            st.soft_limit = 3;
            st.hard_limit = 10;
            st.instance_limit = 30;
        }
        self.response_curve.borrow_mut().set_response_curve_data(&[GridPoint::<f32> { x: 0.0, y: 1024.0 }]);
        let lookup = TUNING_LOOKUP.with(|l| l.borrow().clone());
        let res = match lookup {
            Some(lookup) => lookup(&TUNING_KEY),
            None => sp_rm_exemplar_holder(&TUNING_KEY),
        };
        let Some(holder) = res else {
            let _ =
                EngineString::from("Error cSC4AudioSoundManager::_ReadTuningValues : Failed to read tuning values\n");
            return false;
        };
        self.response_curve.borrow_mut().set_response_curve_data_from_key(&TUNING_KEY, PROP_RESPONSE_CURVE);
        let soft = prop_u32(holder.as_ref(), PROP_FA8);
        let hard = prop_u32(holder.as_ref(), PROP_FAC);
        let instance = prop_u32(holder.as_ref(), PROP_FB0);
        let mut st = self.st.borrow_mut();
        st.soft_limit = soft.unwrap_or(st.soft_limit);
        st.hard_limit = hard.unwrap_or(st.hard_limit);
        st.instance_limit = instance.unwrap_or(st.instance_limit);
        true
    }

    /// The common body of the event posters: no SndSysInterface gives false; `EventCreate` failing
    /// gives false; else `PostEvent` and true.
    fn post(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> bool {
        let Some(ss) = self.snd_sys.borrow().clone() else { return false };
        match ss.event_create(id, IID_IGZ_SND_EVENT_STD, d1, d2, d3, d4) {
            None => false,
            Some(e) => {
                ss.post_event(Some(&e));
                true
            }
        }
    }

    /// Posts the stop-all-sounds event (0xcaa44ca7) carrying the flag `b`.
    pub fn stop_all_sounds(&self, b: bool) -> bool {
        self.post(EV_STOP_ALL_SOUNDS, u32::from(b), 0, 0, 0)
    }

    /// Posts the set-master-volume event (0x2a5b69c0) carrying `v`.
    pub fn set_master_volume(&self, v: u32) -> bool {
        self.post(EV_SET_MASTER_VOLUME, v, 0, 0, 0)
    }

    /// Posts the start-sound event (0xea451903) carrying `id` and `instance`.
    pub fn start_sound(&self, id: u32, instance: u32) -> bool {
        self.post(EV_START_SOUND, id, instance, 0, 0)
    }

    /// Posts the set-position event (0xca45190f) carrying `instance` and the position. The coordinates are truncated toward zero to integers.
    pub fn set_sound_position(&self, instance: u32, x: f32, y: f32, z: f32) -> bool {
        self.post(EV_SET_SOUND_POSITION, instance, cvttss2si64_lo(x), cvttss2si64_lo(y), cvttss2si64_lo(z))
    }

    /// Posts the update-all-sounds event (0x4a8c52c8).
    pub fn update_all_sounds(&self) -> bool {
        self.post(EV_UPDATE_ALL_SOUNDS, 0, 0, 0, 0)
    }

    /// Handles the enumerate-sounds event. The event's unknown interface is asked for 0xea4fc425, and the callback it returns is given every sound in the list until it returns false. Returns whether that query succeeded.
    pub fn handle_enumerate_sounds(&self, evt: &SndEvent) -> bool {
        let unk = evt.unknown().expect("enumerate event without Object");
        let cb = framework::concrete_slot::role_of::<dyn SoundEnumerator, _>(&unk);
        let Some(cb) = cb else { return false };
        let mut i = 0;
        loop {
            let s = self.sound_list.borrow().get(i).cloned();
            let Some(s) = s else { break };
            if !cb.enumerate(&s) {
                break;
            }
            i += 1;
        }
        true
    }

    /// Without a sound system, returns false. Otherwise posts event 0x6a95cba2 with whether `Data1` is nonzero.
    /// The query for the standard message interface always succeeds here, because every message is a standard message.
    pub fn handle_focus_change_message(&self, msg: &MessageRef) -> bool {
        if self.snd_sys.borrow().is_none() {
            return false;
        }
        let focus = msg.get_data(1) != 0;
        self.post(EV_FOCUS_CHANGE, u32::from(focus), 0, 0, 0)
    }

    /// Returns the least remaining play time among the playing sounds with `id`. Remaining time is the sound's stored end time minus the current clock, capped by the running minimum.
    /// Returns the last matching sound (not the one with the minimum, kept deliberately) together with the minimum, or `None` when no sound matches.
    pub fn playing_sound_min_play_time(&self, id: u32) -> Option<(Rc<TSound>, i32)> {
        let mut last = None;
        let mut min = i32::MAX;
        let now = self.snap().time;
        for s in self.sound_list.borrow().iter() {
            if s.snap().id == id {
                let mut v = s.snap().end_time.wrapping_sub(now);
                if v > min {
                    v = min;
                }
                min = v;
                last = Some(s.clone());
            }
        }
        if min == i32::MAX { None } else { last.map(|s| (s, min)) }
    }

    /// Returns a fresh instance ID from the static counter, skipping zero.
    pub fn generate_new_instance_id() -> u32 {
        THREAD_STATE.with(|tls| {
            let c = &tls.instance_id;
            let mut v = c.get();
            if v == 0 {
                v = 1;
            }
            c.set(v.wrapping_add(1));
            v
        })
    }

    /// Erases the first entry that is `s`.
    pub fn remove_from_sound_list(&self, s: &Rc<TSound>) {
        let mut l = self.sound_list.borrow_mut();
        if let Some(i) = l.iter().position(|x| Rc::ptr_eq(x, s)) {
            l.remove(i);
        }
    }
}

impl Drop for AudioSoundManager {
    /// Frees the response curve, releases the sound manager's `snd_mgr` and `snd_sys` services,
    /// clears the list, then destroys the map (in that order).
    fn drop(&mut self) {
        *self.response_curve.get_mut() = ResponseCurve::default();
        drop(self.snd_mgr.get_mut().take());
        drop(self.snd_sys.get_mut().take());
        self.sound_list.get_mut().clear();
        *self.sounds_by_id.get_mut() = UnorderedMap::new();
    }
}

impl Object for AudioSoundManager {
    // Answers the CLSID and Object queries with the primary subobject, adding a reference.
    // The CLSID is not an interface type: it is the concrete face of the class (`concrete_face!` below).
    framework::interfaces! { AudioSoundManager {
        struct AudioSoundManager,
        dyn Object,
    } }
}

sound::concrete_face!(AudioSoundManager = CLSID_AUDIO_SOUND_MANAGER);

// Event side: tSound's intrusive count is the `Rc`: every increment is a clone and every release is a drop.

/// cIHitTrackPlayer (Resume / _`ResetSound` the interface lookup the SndInterface for it and call Reset).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const IID_IHIT_TRACK_PLAYER: u32 = -1155800217i32 as u32;
/// SndRegisterSet (`DoCompletionFunction`, _`StartSound`, _`ResetSound`).
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
pub const IID_IGZ_SND_REGISTER_SET: u32 = -44546969i32 as u32;

/// Sound registers the manager reads and writes (SndRegisterSet ids).
pub const REG_VOLUME: i32 = 21;
pub const REG_LOOPED: i32 = 51;
pub const REG_INSTANCE: i32 = 52;
pub const REG_MIN_DISTANCE: i32 = 56;
pub const REG_MODE: i32 = 57;
/// `REG_MODE` values: 3D (`UpdateVolPan3D`), effects (`UpdateVolPanEffects`), and the one that like
/// the effects mode never pauses for distance.
pub const MODE_3D: i32 = 2110647613;
pub const MODE_EFFECTS: i32 = 174302531;
pub const MODE_NO_DISTANCE: i32 = 2110647597;

/// Event ids that `DoEvent` dispatches.
pub const EV_START_SOUND_1: u32 = 1;
pub const EV_STOP_SOUND_2: u32 = 2;
pub const EV_STOP_SOUND: u32 = 1782913288;
pub const EV_SET_SOUND_VOLUME: u32 = 1246042389;
pub const EV_RESET_SOUND: u32 = 1246574048;
pub const EV_ENUMERATE_SOUNDS: u32 = 1246750454;

/// The message types that `init` subscribes to, in order (`shutdown` removes them in reverse).
pub const NOTIFICATIONS: Subscriptions = subscriptions![
    msg::AppInitDone,
    msg::AppShutdownBegin,
    msg::CityPreShutdown,
    msg::ListenerMoved,
    msg::AppFocus,
    msg::Pause,
    msg::SimSpeed,
];
/// [`NOTIFICATIONS`] in reverse order, as `shutdown` removes them.
pub const NOTIFICATIONS_REVERSED: Subscriptions = subscriptions![
    msg::SimSpeed,
    msg::Pause,
    msg::AppFocus,
    msg::ListenerMoved,
    msg::CityPreShutdown,
    msg::AppShutdownBegin,
    msg::AppInitDone,
];

/// Returns the response curve's output for input `x`.
fn response_curve_output(c: &ResponseCurve, x: f32) -> f32 {
    c.get_output_value(x)
}

/// The SFX namespace: the services the audio director (`GetAudioCOMDirector()`) holds.
pub mod sfx {
    use super::*;

    /// Returns the listener from the director's `listener` slot, taken and then released again,
    /// so no net reference is added.
    pub fn listener() -> Option<Rc<AudioListener>> {
        let d = get_audio_com_director();
        d.listener.borrow().clone()
    }

    /// Returns the sound manager held by the director's `sound_manager` slot.
    pub fn sound_manager() -> Option<Rc<AudioSoundManager>> {
        let d = get_audio_com_director();
        d.sound_manager.borrow().clone()
    }

    /// Returns the ambience manager held by the director's `ambience_manager` slot.
    pub fn ambience_manager() -> Option<Rc<AudioAmbienceManager>> {
        let d = get_audio_com_director();
        d.ambience_manager.borrow().clone()
    }
}

impl TSound {
    fn snd(&self) -> Rc<dyn SndInterface> {
        self.snd.borrow().clone().expect("tSound+0x10 (cIGZSnd) is null")
    }
    fn reg(&self) -> Rc<dyn SndRegisterSet> {
        self.register_set.borrow().clone().expect("tSound+0x18 (cIGZSndRegisterSet) is null")
    }
    /// Returns true when the slave list (`slaves`) is not empty.
    fn has_slaves(&self) -> bool {
        !self.slaves.borrow().is_empty()
    }
    /// `master != 0`.
    fn master(&self) -> Option<Rc<TSound>> {
        self.master.borrow().upgrade()
    }
    /// Returns `average_position` when there are slaves, otherwise `position`.
    fn effective_position(&self) -> Vector3 {
        if self.has_slaves() { self.snap().average_position } else { self.snap().position }
    }

    /// Counts pauses (`counter`). The first pause of a sound without a master turns its completion
    /// notification off and calls one sound method (`b` false) or another (`b` true). Returns the new count.
    pub fn pause(&self, b: bool) -> i32 {
        let count = self.snap().counter;
        {
            let val = count.wrapping_add(1);
            self.st.borrow_mut().counter = val;
        }
        if count != 0 || self.master().is_some() {
            return self.snap().counter;
        }
        self.enable_completion_notification(false);
        let snd = self.snd();
        if b {
            snd.kill();
        } else {
            snd.stop();
        }
        self.snap().counter
    }

    /// The last resume of a sound without a master turns the notification back on, Resets its cIHitTrackPlayer (when the SndInterface is one), sets register 16 to 3, and plays again with the instance, volume, 512 and 0 as arguments.
    /// Then calls `update_position` and `set_volume`. Returns the count (0 when it has a master).
    pub fn resume(&self) -> i32 {
        let count = self.snap().counter.wrapping_sub(1);
        {
            let val = count;
            self.st.borrow_mut().counter = val;
        }
        if count != 0 {
            return count;
        }
        if self.master().is_some() {
            return 0;
        }
        self.enable_completion_notification(true);
        let tp = self.snd().query_track_player();
        if let Some(tp) = &tp {
            tp.reset();
        }
        self.reg().set_register_val(16, 3, false);
        self.snd().play_args(self.snap().instance, self.snap().volume, 512, 0);
        self.update_position();
        self.set_volume(self.snap().volume);
        drop(tp);
        self.snap().counter
    }

    /// A sound flagged 0x20 (follows the simulation pause) pauses (flag 0x10) while the simulator is paused. A paused one resumes once the simulator is not paused, or once it is no longer flagged 0x20.
    pub fn start_stop_sound_for_simulation_pause(&self) {
        let sim = ctx().try_simulator();
        if self.snap().flags & 0x30 == 0x20
            && let Some(sim) = &sim
            && sim.is_paused()
        {
            {
                let val = self.snap().flags | 0x10;
                self.st.borrow_mut().flags = val;
            }
            self.pause(false);
            return;
        }
        if self.snap().flags & 0x10 == 0 {
            return;
        }
        if self.snap().flags & 0x20 != 0
            && let Some(sim) = &sim
            && sim.is_paused()
        {
            return;
        }
        {
            let val = self.snap().flags & !0x10;
            self.st.borrow_mut().flags = val;
        }
        self.resume();
    }

    /// Never for slaves or in the effects / no-distance modes. Otherwise returns whether the listener
    /// (via `sfx::listener`, used without a null check) is at least the pause distance away.
    pub fn should_pause_for_distance(&self) -> bool {
        self.should_pause_for_distance_with(|| sfx::listener().expect("SFX::Listener() is null").position.get())
    }

    /// The body of `should_pause_for_distance` with the listener's position as a closure, called
    /// at the same point as `sfx::listener`.
    pub fn should_pause_for_distance_with(&self, listener: impl FnOnce() -> Vector3) -> bool {
        let mode = self.reg().get_register_val(REG_MODE);
        if self.master().is_some() || mode == MODE_EFFECTS || mode == MODE_NO_DISTANCE {
            return false;
        }
        let p = self.effective_position();
        let l = listener();
        let dy = sub(l.y, p.y);
        let dz = sub(l.z, p.z);
        let dx = sub(l.x, p.x);
        let dy2 = mul(dy, dy);
        let dz2 = mul(dz, dz);
        sqrt(add(dz2, add(dy2, mul(dx, dx)))) >= self.snap().pause_distance
    }

    /// Looped sounds (register 51) without a master, and not in the effects / no-distance modes, pause (flag 8) when `should_pause_for_distance` is true and resume when it is false.
    /// The returned value is only the low byte of the result; nothing reads it.
    pub fn start_stop_sound_for_distance(&self) -> bool {
        self.start_stop_sound_for_distance_with(&mut || self.should_pause_for_distance())
    }

    fn start_stop_sound_for_distance_with(&self, should: &mut dyn FnMut() -> bool) -> bool {
        let looped = self.reg().get_register_val(REG_LOOPED);
        if looped == 0 {
            return false;
        }
        let mode = self.reg().get_register_val(REG_MODE);
        let moving = mode.trunc::<u8>() != 0;
        if self.master().is_some() || mode == MODE_EFFECTS || mode == MODE_NO_DISTANCE {
            return moving;
        }
        let mut flags = self.snap().flags.trunc::<u8>();
        let mut moving = moving;
        if flags & 8 == 0 {
            moving = should();
            flags = self.snap().flags.trunc::<u8>();
            if moving {
                {
                    let val = self.snap().flags | 8;
                    self.st.borrow_mut().flags = val;
                }
                return self.pause(false).trunc::<u8>() != 0;
            }
        }
        if flags & 8 == 0 {
            return moving;
        }
        if should() {
            return true;
        }
        {
            let val = self.snap().flags & !8;
            self.st.borrow_mut().flags = val;
        }
        self.resume().trunc::<u8>() != 0
    }

    /// Updates volume and pan in 3D: calls `update_average_position` with the listener's view direction
    /// (`attention_point` minus `position`) from its position (`position`). Zeros without a listener.
    pub fn update_vol_pan_3d(&self) {
        let (pos, at) = match sfx::listener() {
            Some(l) => (l.position.get(), l.attention_point.get()),
            None => (Vector3::default(), Vector3::default()),
        };
        self.update_vol_pan_3d_with(pos, at);
    }

    fn update_vol_pan_3d_with(&self, pos: Vector3, at: Vector3) {
        let z = sub(at.z, pos.z);
        let y = sub(at.y, pos.y);
        let mut dir = Vector3::new(sub(at.x, pos.x), y, z);
        self.update_average_position(&mut dir, &pos);
    }

    /// Updates volume and pan for effects: the same as the 3D update, but from the camera of the view
    /// utilities (its look-at point minus its eye). Does nothing without it.
    pub fn update_vol_pan_effects(&self) {
        let Some(v) = ::av_lib::sl_accessor::view_utilities() else { return };
        let view: ListenerView = crate::audio_listener::listener_view_of(&*v);
        let x = sub(view.look_at.x, view.eye.x);
        let y = sub(view.look_at.y, view.eye.y);
        let z = sub(view.look_at.z, view.eye.z);
        let mut dir = Vector3::new(x, y, z);
        self.update_average_position(&mut dir, &view.eye);
    }

    /// Updates the position: a master first refreshes its average position by mode (register 57).
    /// Then registers 32, 33 and 34 get the position (`average_position` for a master, `position`
    /// otherwise) truncated toward zero, the last write notifying.
    pub fn update_position(&self) -> bool {
        if self.has_slaves() {
            let mode = self.reg().get_register_val(REG_MODE);
            if mode == MODE_3D {
                self.update_vol_pan_3d();
            } else if mode == MODE_EFFECTS {
                self.update_vol_pan_effects();
            }
        }
        let p = self.effective_position();
        let (x, y, z) = (cvttss2si(p.x), cvttss2si(p.y), cvttss2si(p.z));
        self.reg().set_register_val(32, x, true);
        self.reg().set_register_val(33, y, true);
        self.reg().set_register_val(34, z, false)
    }

    /// Sets volume: `volume` = v, and register 21 = v times `f2c` truncated toward zero.
    /// Masters and slaves also call `update_position` and return its result.
    pub fn set_volume(&self, v: i32) -> bool {
        {
            let val = v;
            self.st.borrow_mut().volume = val;
        }
        let pan_scaled = mul(v.to_f32_lossy(), self.snap().volume_scale);
        self.reg().set_register_val(REG_VOLUME, cvttss2si(pan_scaled), false);
        if !self.has_slaves() && self.master().is_none() {
            return false;
        }
        self.update_position()
    }

    /// Moves `f58`'s first value toward its second by at most `ms` times the third (the comparison flips
    /// when the third is not positive), then calls `set_volume` with the first value as an integer.
    /// Does nothing when they are equal.
    pub fn update(&self, ms: u32) {
        let [current, target, rate] = self.snap().volume_ease;
        if target == current {
            return;
        }
        let mut step = mul(ms.to_f32_lossy(), rate);
        let diff = sub(target, current);
        let reached = if rate > 0.0 { diff > step } else { step > diff };
        if !reached {
            step = diff;
        }
        let next = add(current, step);
        {
            let val = [next, target, rate];
            self.st.borrow_mut().volume_ease = val;
        }
        self.set_volume(cvttss2si(next));
    }

    /// The first slave becomes the master: it takes the other slaves (their `master` and the list, by swap),
    /// this sound's `snd` and `register_set`. This sound then drops both.
    /// Returns the new master's `update_position`.
    pub fn transfer_slaves(&self) -> bool {
        let new_master = self.slaves.borrow_mut().remove(0);
        for s in self.slaves.borrow().iter() {
            *s.master.borrow_mut() = Rc::downgrade(&new_master);
        }
        if !std::ptr::eq(Rc::as_ptr(&new_master), self) {
            let snd = self.snd.borrow().clone();
            *new_master.snd.borrow_mut() = snd;
            let reg = self.register_set.borrow().clone();
            *new_master.register_set.borrow_mut() = reg;
        }
        std::mem::swap(&mut *new_master.slaves.borrow_mut(), &mut *self.slaves.borrow_mut());
        *new_master.master.borrow_mut() = Weak::new();
        drop(self.snd.borrow_mut().take());
        drop(self.register_set.borrow_mut().take());
        new_master.update_position()
    }

    /// Unlinks `s` (its `master` cleared) and returns true.
    /// Quirk: only a slave that is not found gets `update_position`.
    pub fn remove_slave(&self, s: &Rc<TSound>) -> bool {
        let i = self.slaves.borrow().iter().position(|x| Rc::ptr_eq(x, s));
        if let Some(i) = i {
            *s.master.borrow_mut() = Weak::new();
            let old = self.slaves.borrow_mut().remove(i);
            drop(old);
            return true;
        }
        self.update_position();
        false
    }

    /// The intrusive count is the `Rc`; the last reference runs the Drop.
    pub fn release(this: Rc<TSound>) {
        drop(this);
    }

    /// Sets `position` to `p`, calls `update_position` (for a master too), then
    /// `start_stop_sound_for_distance`.
    pub fn set_position(&self, p: &Vector3) -> bool {
        {
            let val = *p;
            self.st.borrow_mut().position = val;
        }
        self.update_position();
        if let Some(m) = self.master() {
            m.update_position();
        }
        self.start_stop_sound_for_distance()
    }
}

/// Tells whether a sound id must stay silent.
pub type SoundFilter = fn(u32) -> bool;

thread_local! {
    static SOUND_FILTER: Cell<Option<SoundFilter>> = const { Cell::new(None) };
}

/// Sets the test every new sound passes through; `None` lets every sound play. This exists only in Avenue: the crate
/// above installs it so that mods can silence sounds.
pub fn set_sound_filter(filter: Option<SoundFilter>) {
    SOUND_FILTER.set(filter);
}

impl AudioSoundManager {
    fn find(&self, id: u32) -> Option<Rc<TSound>> {
        self.sounds_by_id.borrow().get(&id).cloned()
    }
    fn list_at(&self, i: usize) -> Option<Rc<TSound>> {
        self.sound_list.borrow().get(i).cloned()
    }

    pub fn create() -> Rc<Self> {
        Self::new()
    }

    /// Updates every sound: each gets `set_volume` with its own volume, `start_stop_sound_for_distance` and `start_stop_sound_for_simulation_pause`. Returns true.
    pub fn update_all_sounds_now(&self) -> bool {
        let mut i = 0;
        while let Some(s) = self.list_at(i) {
            s.set_volume(s.snap().volume);
            s.start_stop_sound_for_distance();
            s.start_stop_sound_for_simulation_pause();
            i += 1;
        }
        true
    }

    /// Init: takes the sound system service (`snd_sys`) and the sound manager service (`snd_mgr`)
    /// (returns false without either), reads the tuning, registers as event handler and 20 ms update target,
    /// subscribes to the seven messages, and applies the preferences' master volume (0 when sound is off).
    pub fn init(&self) -> bool {
        let Some(ss) = crate::services::snd_sys::<dyn SoundManagerSndSys>() else { return false };
        *self.snd_sys.borrow_mut() = Some(ss);
        let Some(sm) = crate::services::snd_mgr::<dyn SoundManagerSndMgr>() else { return false };
        *self.snd_mgr.borrow_mut() = Some(sm);
        self.read_tuning_values();
        let me = self.me.upgrade().expect("cSC4AudioSoundManager alive");
        if let Some(ss) = self.snd_sys.borrow().clone() {
            ss.register_event_handler(me.clone());
            ss.register_target(me.clone(), 20);
        }
        if let Some(ms2) = ctx().try_ms2() {
            let t: TargetRef = me.clone();
            NOTIFICATIONS.add(&*ms2, &t);
        }
        let (on, vol) = sound_preferences();
        self.set_master_volume_level(if on == 0 { 0 } else { vol.cast_signed() });
        self.update_all_sounds_now();
        true
    }

    /// Shutdown: calls `stop_all_sounds(true)`, Panic, removes the seven notifications in reverse, unregisters from the sound system and drops both services. Returns true.
    pub fn shutdown(&self) -> bool {
        self.stop_all_sounds(true);
        if let Some(ss) = self.snd_sys.borrow().clone() {
            ss.panic();
        }
        let me = self.me.upgrade().expect("cSC4AudioSoundManager alive");
        if let Some(ms2) = ctx().try_ms2() {
            let t: TargetRef = me.clone();
            NOTIFICATIONS_REVERSED.remove(&*ms2, &t);
        }
        let ss = self.snd_sys.borrow().clone();
        if let Some(ss) = ss {
            let ut: Rc<dyn SndUpdateTarget> = me.clone();
            ss.unregister_target(&ut);
            let eh: Rc<dyn SndEventHandler> = me.clone();
            ss.unregister_event_handler(&eh);
            drop(self.snd_sys.borrow_mut().take());
        }
        drop(self.snd_mgr.borrow_mut().take());
        true
    }

    /// Takes the instance out of the list and the map. A sound without slaves stops (kill, or stop when looped) and leaves the counters. A master hands its slaves over; a slave leaves its master. Returns false when the instance is unknown.
    pub fn stop_sound_now(&self, instance: u32, kill: bool) -> bool {
        let Some(s) = self.find(instance) else { return false };
        self.remove_from_sound_list(&s);
        let old = self.sounds_by_id.borrow_mut().remove(&instance);
        drop(old);
        {
            let val = self.snap().sound_count.wrapping_sub(1);
            self.st.borrow_mut().sound_count = val;
        }
        if s.has_slaves() {
            s.transfer_slaves();
        } else {
            s.enable_completion_notification(false);
            let snd = s.snd();
            if snd.is_playing() {
                if kill {
                    snd.kill();
                } else if s.reg().get_register_val(REG_LOOPED) != 0 {
                    snd.stop();
                }
            }
            if s.reg().get_register_val(REG_LOOPED) == 0 {
                {
                    let val = self.snap().use_count.wrapping_sub(1);
                    self.st.borrow_mut().use_count = val;
                }
            } else if s.master().is_none() {
                {
                    let val = self.snap().use_count_high.wrapping_sub(1);
                    self.st.borrow_mut().use_count_high = val;
                }
            }
        }
        if let Some(m) = s.master() {
            m.remove_slave(&s);
        }
        drop(s.register_set.borrow_mut().take());
        drop(s.snd.borrow_mut().take());
        TSound::release(s);
        true
    }

    /// A reused instance is stopped first. A one-shot of `id` started less than 50 ms ago, or too many
    /// one-shots (at or above the one-shot limit) or instances of `id` (at or above the instance limit), is refused.
    /// The new sound becomes the slave of the first looped master of `id`, or plays itself; it goes into
    /// the map and the list. With other instances of a one-shot, every instance of `id` gets the response
    /// curve's gain.
    /// Flag 1 of `flags` = follows the simulation pause.
    pub fn start_sound_now(&self, id: u32, instance: u32, flags: u32) -> bool {
        let mut instance = instance;
        if self.find(instance).is_some() {
            self.stop_sound_now(instance, true);
        }
        if SOUND_FILTER.get().is_some_and(|silent| silent(id)) {
            return false;
        }
        if let Some((s, _)) = self.playing_sound_min_play_time(id)
            && s.reg().get_register_val(REG_LOOPED) == 0
            && (self.snap().time.cast_unsigned()).wrapping_sub(s.snap().end_time.cast_unsigned()) < 50
        {
            return false;
        }
        let mut count: i32 = 0;
        if !self.sound_list.borrow().is_empty() {
            let mut last = None;
            for s in self.sound_list.borrow().iter() {
                if s.snap().id == id {
                    count += 1;
                    last = Some(s.clone());
                }
            }
            if count > 0 {
                let l = last.expect("count > 0");
                let looped = l.reg().get_register_val(REG_LOOPED);
                if looped == 0
                    && (self.snap().use_count.cast_unsigned() >= self.snap().hard_limit
                        || count.cast_unsigned() >= self.snap().soft_limit)
                {
                    return false;
                }
            } else {
                count = 0;
            }
        }
        let mgr = self.snd_mgr.borrow().clone().expect("+0xa0 (cIGZSndMgr) is null");
        let Some(snd) = mgr.get_sound(id, 0, IID_IGZ_SND) else { return false };
        let Some(reg) = snd.clone().query_register_set() else { return false };
        if instance == 0 {
            instance = Self::generate_new_instance_id();
        }
        let t = TSound::new();
        {
            let val = 1.0;
            t.st.borrow_mut().volume_scale = val;
        }
        // AddRef() + `v24->f20 = this`: the Rc clone is the reference ~tSound releases.
        let me = self.me.upgrade().expect("cSC4AudioSoundManager alive");
        *t.manager.borrow_mut() = Some(me as Rc<dyn SndCompletionFunctionObject>);
        *t.snd.borrow_mut() = Some(snd.clone());
        *t.register_set.borrow_mut() = Some(reg.clone());
        {
            let val = id;
            t.st.borrow_mut().id = val;
        }
        {
            let val = instance.cast_signed();
            t.st.borrow_mut().instance = val;
        }
        {
            let val = 1024;
            t.st.borrow_mut().volume = val;
        }
        {
            let val = self.snap().time;
            t.st.borrow_mut().end_time = val;
        }
        if flags & 1 != 0 {
            {
                let val = t.snap().flags | 0x20;
                t.st.borrow_mut().flags = val;
            }
        }
        let min_dist_raw = reg.get_register_val(REG_MIN_DISTANCE);
        let min_dist = mul(div(min_dist_raw.to_f32_lossy(), 100.0), 100.0);
        {
            let val = min_dist;
            t.st.borrow_mut().min_distance = val;
        }
        {
            let val = mul(min_dist, 4.0);
            t.st.borrow_mut().pause_distance = val;
        }
        t.enable_completion_notification(true);
        let mut slave = false;
        let mut i = 0;
        while let Some(s) = self.list_at(i) {
            if s.snap().id == id && s.master().is_none() {
                if s.reg().get_register_val(REG_LOOPED) != 0 {
                    s.add_slave(Some(&t));
                    slave = true;
                }
                break;
            }
            i += 1;
        }
        if !slave {
            t.reg().set_register_val(16, 3, false);
            if !snd.play_args(instance.cast_signed(), self.snap().master_volume, 512, 0) {
                return false;
            }
            if t.reg().get_register_val(REG_LOOPED) == 0 {
                {
                    let val = self.snap().use_count.wrapping_add(1);
                    self.st.borrow_mut().use_count = val;
                }
            } else if t.master().is_none() {
                {
                    let val = self.snap().use_count_high.wrapping_add(1);
                    self.st.borrow_mut().use_count_high = val;
                }
            }
        }
        {
            let val = self.snap().sound_count.wrapping_add(1);
            self.st.borrow_mut().sound_count = val;
        }
        *self.sounds_by_id.borrow_mut().get_or_insert_with(instance, || t.clone()) = t.clone();
        self.sound_list.borrow_mut().push(t.clone());
        if count != 0 && t.reg().get_register_val(REG_LOOPED) == 0 {
            let curve_gain = response_curve_output(&self.response_curve.borrow(), count.to_f32_lossy());
            let gain = mul(curve_gain, 0.0009765625);
            let mut i = 0;
            while let Some(s) = self.list_at(i) {
                if s.snap().id == id {
                    {
                        let val = gain;
                        s.st.borrow_mut().volume_scale = val;
                    }
                    s.set_volume(s.snap().volume);
                }
                i += 1;
            }
        }
        t.start_stop_sound_for_simulation_pause();
        true
    }

    /// Handles a start-sound event: calls `start_sound_now` with Data1, Data2 and Data3 (or 0 when `HasData3` is false). Returns true.
    pub fn handle_start_sound(&self, evt: &SndEvent) -> bool {
        let flags = if evt.has_data(2) { evt.data_u32(2) } else { 0 };
        self.start_sound_now(evt.data_u32(0), evt.data_u32(1), flags);
        true
    }

    /// Handles a stop-sound event: calls `stop_sound_now` with Data1 and whether Data2 is nonzero. Returns true.
    pub fn handle_stop_sound(&self, evt: &SndEvent) -> bool {
        self.stop_sound_now(evt.data_u32(0), evt.data(1) != 0);
        true
    }

    /// Sets the position via `set_position` and sets flag 2. Returns false for an unknown instance.
    pub fn set_sound_position_now(&self, instance: u32, x: f32, y: f32, z: f32) -> bool {
        let Some(s) = self.find(instance) else { return false };
        s.set_position(&Vector3::new(x, y, z));
        {
            let val = s.snap().flags | 2;
            s.st.borrow_mut().flags = val;
        }
        TSound::release(s);
        true
    }

    /// Handles a set-position event: calls `set_sound_position_now` with Data1 and Data2..Data4 (each converted to int, then float). Returns true.
    pub fn handle_set_sound_position(&self, evt: &SndEvent) -> bool {
        let f = |n| evt.data_u32(n).cast_signed().to_f32_lossy();
        self.set_sound_position_now(evt.data_u32(0), f(1), f(2), f(3));
        true
    }

    /// Sets the volume via `set_volume` and sets flag 1. Returns false for an unknown instance.
    pub fn set_sound_volume_now(&self, instance: u32, volume: u32) -> bool {
        let Some(s) = self.find(instance) else { return false };
        s.set_volume(volume.cast_signed());
        {
            let val = s.snap().flags | 1;
            s.st.borrow_mut().flags = val;
        }
        TSound::release(s);
        true
    }

    /// Handles a set-volume event: calls `set_sound_volume_now` with Data1 and Data2. Returns true.
    pub fn handle_set_sound_volume(&self, evt: &SndEvent) -> bool {
        self.set_sound_volume_now(evt.data_u32(0), evt.data_u32(1));
        true
    }

    /// Resets a sound whose SndInterface is a cIHitTrackPlayer: it gets Reset and its register 21 rewritten with its own value. Returns false for an unknown instance.
    pub fn reset_sound_now(&self, instance: u32) -> bool {
        let Some(s) = self.find(instance) else { return false };
        if let Some(tp) = s.snd().query_track_player() {
            tp.reset();
            let r = tp.as_register_set();
            let v = r.get_register_val(REG_VOLUME);
            r.set_register_val(REG_VOLUME, v, false);
        }
        TSound::release(s);
        true
    }

    /// Handles a reset-sound event: calls `reset_sound_now` with Data1. Returns true.
    pub fn handle_reset_sound(&self, evt: &SndEvent) -> bool {
        self.reset_sound_now(evt.data_u32(0));
        true
    }

    /// Handles a set-master-volume event: sets `master_volume` to Data1 and calls `update_all_sounds_now`.
    /// Returns false.
    pub fn handle_set_master_volume(&self, evt: &SndEvent) -> bool {
        {
            let val = evt.data_u32(0).cast_signed();
            self.st.borrow_mut().master_volume = val;
        }
        self.update_all_sounds_now();
        false
    }

    /// Stops the first instance in the list repeatedly until the list is empty. An instance missing from the map makes this loop forever.
    pub fn stop_all_sounds_now(&self, kill: bool) {
        while let Some(s) = self.list_at(0) {
            let instance = s.snap().instance.cast_unsigned();
            drop(s);
            self.stop_sound_now(instance, kill);
        }
    }

    /// Returns false if there is no sound system. Losing focus (event Data1 0) pauses every sound and posts master volume 0. Regaining focus resumes them, posts the preferences' volume (0 when sound is off) and sets the volume-refresh countdown to 50 (brute-force volume refreshes). Returns true.
    pub fn handle_focus_change_event(&self, evt: &SndEvent) -> bool {
        if self.snd_sys.borrow().is_none() {
            return false;
        }
        let data = evt.data(0);
        let mut i = 0;
        while let Some(s) = self.list_at(i) {
            if data == 0 {
                s.pause(true);
            } else {
                s.resume();
            }
            i += 1;
        }
        let (on, vol) = sound_preferences();
        if data != 0 && on != 0 {
            self.set_master_volume(vol);
        } else {
            self.set_master_volume(0);
        }
        if data != 0 {
            {
                let val = 50;
                self.st.borrow_mut().volume_refresh_countdown = val;
            }
        }
        true
    }

    /// Advances the clock. While the volume-refresh countdown (starting at most at 50) is running, every update target of the sound system gets a brute-force volume update. Every sound is then updated; a reentrancy counter guards nested calls.
    pub fn update_sounds(&self, dt: i32) {
        {
            let val = self.snap().time.wrapping_add(dt);
            self.st.borrow_mut().time = val;
        }
        if self.snap().volume_refresh_countdown != 0 {
            let f = self.snap().volume_refresh_countdown;
            {
                let val = (if f < 51 { f } else { 50 }) - 1;
                self.st.borrow_mut().volume_refresh_countdown = val;
            };
            let ss = self.snd_sys.borrow().clone().expect("+0x98 (cIGZSndSys) is null");
            ss.enumerate_targets(&mut |t| brute_force_volume_update_enum_func(Some(t), 0, 0));
        }
        {
            let val = self.snap().update_depth.wrapping_add(1);
            self.st.borrow_mut().update_depth = val;
        }
        let mut i = 0;
        while let Some(s) = self.list_at(i) {
            s.update(dt.cast_unsigned());
            i += 1;
        }
        {
            let val = self.snap().update_depth.wrapping_sub(1);
            self.st.borrow_mut().update_depth = val;
        }
    }

    /// The instance is stored in the finished sound's register 52, and that instance is stopped with kill.
    pub fn do_completion(&self, snd: &Rc<dyn SndInterface>) {
        let Some(r) = snd.clone().query_register_set() else { return };
        let key = r.get_register_val(REG_INSTANCE).cast_unsigned();
        if let Some(s) = self.find(key) {
            self.stop_sound_now(s.snap().instance.cast_unsigned(), true);
            TSound::release(s);
        }
    }

    /// Dispatches by event id.
    pub fn do_event_std(&self, evt: &SndEvent) -> bool {
        match evt.event_id() {
            EV_START_SOUND | EV_START_SOUND_1 => self.handle_start_sound(evt),
            EV_SET_SOUND_POSITION => self.handle_set_sound_position(evt),
            EV_STOP_ALL_SOUNDS => {
                self.stop_all_sounds_now(evt.data(0) != 0);
                false
            }
            EV_SET_MASTER_VOLUME => {
                self.handle_set_master_volume(evt);
                false
            }
            EV_STOP_SOUND_2 | EV_STOP_SOUND => self.handle_stop_sound(evt),
            EV_ENUMERATE_SOUNDS => self.handle_enumerate_sounds(evt),
            EV_FOCUS_CHANGE => {
                self.handle_focus_change_event(evt);
                false
            }
            EV_SET_SOUND_VOLUME => self.handle_set_sound_volume(evt),
            EV_RESET_SOUND => self.handle_reset_sound(evt),
            EV_UPDATE_ALL_SOUNDS => {
                self.update_all_sounds_now();
                true
            }
            _ => false,
        }
    }

    pub fn do_message2(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::ListenerMoved(_) | msg::Pause(_) | msg::SimSpeed(_) => self.update_all_sounds(),
            msg::CityPreShutdown(_) | msg::AppShutdownBegin(_) => self.stop_all_sounds(false),
            msg::ExemplarChanged(_) => self.read_tuning_values(),
            msg::AppInitDone(_) => true,
            msg::AppFocus(_) => self.handle_focus_change_message(msg),
            _ => false,
        })
    }
}

impl SndCompletionFunctionObject for AudioSoundManager {
    fn do_completion_function(&self, snd: Option<Rc<dyn SndInterface>>) {
        self.do_completion(&snd.expect("DoCompletionFunction(null)"));
    }
}

impl SndEventHandler for AudioSoundManager {
    fn do_event(&self, evt: &Rc<SndEvent>) -> bool {
        self.do_event_std(evt)
    }
}

impl SndUpdateTarget for AudioSoundManager {
    /// Returns true.
    fn update(&self, dt: i32) -> bool {
        self.update_sounds(dt);
        true
    }
}

impl MessageTarget2Interface for AudioSoundManager {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message2(msg)
    }
}

#[cfg(test)]
mod preferences_blob_tests {
    use super::parse_sound_preferences;

    #[test]
    fn short_blobs_yield_zeros_instead_of_panicking() {
        assert_eq!(parse_sound_preferences(&[]), (0, 0));
        assert_eq!(parse_sound_preferences(&[1; 11]), (u32::from_le_bytes([1; 4]), 0));
        assert_eq!(parse_sound_preferences(&[0; 3]), (0, 0));
    }

    #[test]
    fn full_blob_reads_both_fields() {
        let mut b = [0u8; 12];
        b[4..8].copy_from_slice(&1u32.to_le_bytes());
        b[8..12].copy_from_slice(&77u32.to_le_bytes());
        assert_eq!(parse_sound_preferences(&b), (1, 77));
    }
}

#[cfg(test)]
mod tests_sound_filter {
    use super::*;

    /// Records the ids the manager asks the sound engine for.
    #[derive(Default)]
    struct Asked(RefCell<Vec<u32>>);

    impl SoundManagerSndMgr for Asked {
        fn get_sound(&self, id: u32, _: u32, _: u32) -> Option<Rc<dyn SndInterface>> {
            self.0.borrow_mut().push(id);
            None
        }
    }

    #[test]
    fn a_suppressed_sound_is_dropped_and_others_reach_the_engine() {
        let manager = AudioSoundManager::create();
        let asked = Rc::new(Asked::default());
        *manager.snd_mgr.borrow_mut() = Some(asked.clone());
        set_sound_filter(Some(|id| id == 7));
        assert!(!manager.start_sound_now(7, 0, 0));
        manager.start_sound_now(8, 0, 0);
        assert_eq!(*asked.0.borrow(), [8]);
        set_sound_filter(None);
        manager.start_sound_now(7, 0, 0);
        assert_eq!(*asked.0.borrow(), [8, 7]);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn ok<T: Send + Sync>() {}

    #[test]
    fn plain_state_is_send_and_sync() {
        ok::<TSoundState>();
        ok::<SoundManagerState>();
    }

    #[test]
    fn manager_defaults_match_constructor() {
        let m = AudioSoundManager::new();
        let st = m.snap();
        assert_eq!((st.master_volume, st.time, st.sound_count, st.use_count), (0x400, 0, 0, 0));
        assert_eq!((st.soft_limit, st.hard_limit, st.instance_limit), (3, 10, 30));
        assert_eq!(m.get_master_volume(), 0x400);
    }

    #[test]
    fn sound_starts_zeroed_and_updates_in_place() {
        let t = TSound::new();
        assert_eq!(t.snap().id, 0);
        assert_eq!(t.snap().flags, 0);
        t.st.borrow_mut().flags |= 0x20;
        assert_eq!(t.snap().flags, 0x20);
        assert!(t.st.try_borrow_mut().is_ok(), "snap must not leave a borrow open");
    }

    #[test]
    fn short_preferences_are_an_error() {
        assert_eq!(try_parse_sound_preferences(&[0; 11]), Err(PrefsError::TooShort { len: 11 }));
        assert_eq!(parse_sound_preferences(&[0; 3]), (0, 0));
        let mut b = [0u8; 12];
        b[4] = 1;
        b[8] = 7;
        assert_eq!(try_parse_sound_preferences(&b), Ok((1, 7)));
    }
}
