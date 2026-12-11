//! Sound description and effect components.
//! A description (48 bytes) carries the sound event id, an update interval and a stop time. An effect (72 bytes) posts events to the sound system, `SL::spSS` (an `SndSysInterface`), through its `PostEvent` method at vtable slot 10.
//! Memory is owned by `Rc`. The reference counter at offset 16 is still kept and mirrors AddRef/Release. A release that brings it below 2 returns 0 here, and the `Rc` frees the object.
//! The effect holds its description by `Rc` and also bumps the description's counter on construction, releasing it on drop.
//! The sound system is looked up as `SL::spSS` via `ctx().try_ss()`, and events go through `PostEvent(id, d1, d2, d3, d4)`.
//! `Read` initialises the local it reads into to 0. A failed read is not checked.
//! A null description makes `ApplyEffect` panic.

use av_api::msg::{self, MessageId};
use av_api::prelude::ctx;
use av_api::sl::SndSysInterface;
use av_iface::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Start event: `PostEvent(0xea451903, desc.start_arg, this, 0, 0)`.
pub const MSG_SND_START: u32 = <msg::SndStart as MessageId>::ID;
/// Update event: `PostEvent(0xca45190f, f30, (i64)f20, (i64)f24, (i64)f28)`.
pub const MSG_SND_UPDATE: u32 = 0xca45190f;
/// Stop event: `PostEvent(0x6a451908, f30, 0, 0, 0)`.
pub const MSG_SND_STOP: u32 = <msg::SndStop as MessageId>::ID;

/// The `SL::spSS` sound system service (an `SndSysInterface`), looked up via `GetSystemService(600755104, 274757586)`.
fn sl_ss() -> Option<Rc<dyn SndSysInterface>> {
    ctx().try_ss()
}

use framework::cast::*;
use framework::x86::cvttss2si64;

/// Increments the reference count.
fn ref_add(c: &Cell<u32>) -> u32 {
    let n = c.get().wrapping_add(1);
    c.set(n);
    n
}

/// Decrements the count while it is at least 2 and returns the new value.
/// Otherwise the count is left alone and 0 is returned. Here the owning `Rc` frees the object, rather than the counter deleting it.
fn ref_release(c: &Cell<u32>) -> u32 {
    let n = c.get();
    if n >= 2 {
        c.set(n - 1);
        return n - 1;
    }
    0
}

/// Sound description. Its reference count is kept in `ref_count`.
pub struct SoundDescription {
    /// Self handle: Instantiate (`&self`) hands the description to the new effect.
    me: Weak<SoundDescription>,
    /// The reference counter.
    pub ref_count: Cell<u32>,
    /// The sound event id. It is 8 bytes in the original: Read stores a zero-extended u32,
    /// and the constructor sets it to 0.
    pub event_id: Cell<u32>,
    /// A u32, read and written. Sent as `d1` of the start event.
    pub start_arg: Cell<u32>,
    /// A float: update interval (`ApplyEffect` posts again when `f34 > f38` and this is > 0).
    pub update_interval: Cell<f32>,
    /// A float: stop time (`ApplyEffect` stops when this is > 0 and `f34 >` it).
    pub stop_time: Cell<f32>,
}

impl SoundDescription {
    /// Starts with reference count 0, `f18` zeroed (8 bytes), `f20` = 0 (u32), `f24` = 0.5 (f32), and `f28` = 0.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| SoundDescription {
            me: me.clone(),
            ref_count: Cell::new(0),
            event_id: Cell::new(0),
            start_arg: Cell::new(0),
            update_interval: Cell::new(f32::from_bits(0x3f00_0000)),
            stop_time: Cell::new(0.0),
        })
    }
}

/// Nothing to do on drop; the reference counter needs no cleanup.
impl Drop for SoundDescription {
    fn drop(&mut self) {}
}

impl ComponentDescription for SoundDescription {
    /// Returns the component type id, 7.
    fn type_(&self) -> i32 {
        0x7
    }

    /// Creates a new sound effect for this description (72 bytes).
    fn instantiate(&self) -> Option<Rc<dyn ComponentEffect>> {
        let me = self.me.upgrade()?;
        Some(Rc::new(SoundEffect::new(Some(&me))))
    }

    /// Reads the fields in order: a `u16` that is discarded, a `u32` into `f18`, a `u32` into `f20`, then `f24` and `f28` as `f32`. Returns the result of the last read.
    fn read(&self, istream: &dyn IStream) -> bool {
        let mut version: u16 = 0;
        istream.get_uint16(&mut version);
        let mut id: u32 = 0;
        istream.get_uint32(&mut id);
        self.event_id.set(id);
        let mut f20 = self.start_arg.get();
        istream.get_uint32(&mut f20);
        self.start_arg.set(f20);
        let mut f24 = self.update_interval.get();
        istream.get_float32(&mut f24);
        self.update_interval.set(f24);
        let mut f28 = self.stop_time.get();
        let ok = istream.get_float32(&mut f28);
        self.stop_time.set(f28);
        ok
    }

    /// Writes a `u16` of 0, then `f18` and `f20` as `u32`, then `f24` as `f32`. Returns the result of writing `f28` as `f32`.
    fn write(&self, ostream: &dyn OStream) -> bool {
        ostream.set_uint16(0);
        ostream.set_uint32(self.event_id.get());
        ostream.set_uint32(self.start_arg.get());
        ostream.set_float32(self.update_interval.get());
        ostream.set_float32(self.stop_time.get())
    }

    /// Increments the reference count on the counter at offset 8.
    fn add_ref(&self) -> u32 {
        ref_add(&self.ref_count)
    }

    /// Releases a reference on the counter at offset 8.
    fn release(&self) -> u32 {
        ref_release(&self.ref_count)
    }
}

/// Sound effect. Its reference count is kept in `ref_count`.
pub struct SoundEffect {
    /// The reference counter.
    pub ref_count: Cell<u32>,
    /// The description. It takes a reference in the constructor and releases it in the destructor.
    pub desc: Option<Rc<SoundDescription>>,
    /// Three floats: world position (`SetTransforms`), sent truncated by `ApplyEffect`.
    pub pos: Cell<[f32; 3]>,
    /// A byte: started.
    pub started: Cell<bool>,
    /// Identity of the effect for the sound system: the low 32 bits of `this`.
    pub effect_id: Cell<u32>,
    /// A float: elapsed time (`ApplyEffect` adds the step with `addss`).
    pub elapsed: Cell<f32>,
    /// A float: time of the next update event.
    pub next_update_time: Cell<f32>,
    /// The sound system held between Start and Stop (shared ownership, counted with Rc).
    pub sound_sys: RefCell<Option<Rc<dyn SndSysInterface>>>,
}

impl SoundEffect {
    /// Starts with count 0 and stores the description in `f18`, bumping its reference count when it is not null.
    /// Bytes 32 to 44 and `f30`/`f34`/`f38`/`f40` are zeroed.
    pub fn new(desc: Option<&Rc<SoundDescription>>) -> Self {
        if let Some(d) = desc {
            d.add_ref();
        }
        SoundEffect {
            ref_count: Cell::new(0),
            desc: desc.cloned(),
            pos: Cell::new([0.0; 3]),
            started: Cell::new(false),
            effect_id: Cell::new(0),
            elapsed: Cell::new(0.0),
            next_update_time: Cell::new(0.0),
            sound_sys: RefCell::new(None),
        }
    }

    /// The identity token Start stores in `effect_id` and posts as `d2`: the low 32 bits of `this`.
    pub fn token(&self) -> u32 {
        (std::ptr::from_ref::<SoundEffect>(self) as usize).trunc::<u32>()
    }

    /// `PostEvent` on the held sound system, if any (the `f40 != 0` tests).
    fn post(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) {
        let s = self.sound_sys.borrow().clone();
        if let Some(s) = s {
            s.post_event_data(id, d1, d2, d3, d4);
        }
    }
}

/// On drop, releases `f40` when it is not null, then releases the description when it is not null, then cleans up the counter.
/// The `Rc` fields drop after this.
impl Drop for SoundEffect {
    fn drop(&mut self) {
        self.sound_sys.get_mut().take();
        if let Some(d) = &self.desc {
            d.release();
        }
    }
}

impl ComponentEffect for SoundEffect {
    /// Does nothing if already started. Otherwise `f40` becomes `SL::spSS`: the new one is referenced before storing and the old one is released after, with nothing done when they are the same.
    /// Sets `f34` and `f38` to 0 and `f30` to this. When `f40` is set, posts `PostEvent(0xea451903, desc.start_arg, this, 0, 0)`. Then marks the effect started.
    fn start(&self, _transition: VisualEffectTransitionType) {
        if self.started.get() {
            return;
        }
        let new = sl_ss();
        let same = match (&*self.sound_sys.borrow(), &new) {
            (None, None) => true,
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            _ => false,
        };
        if !same {
            let old = self.sound_sys.replace(new);
            drop(old);
        }
        self.elapsed.set(0.0);
        self.next_update_time.set(0.0);
        self.effect_id.set(self.token());
        if self.sound_sys.borrow().is_some() {
            let f20 = self.desc.as_ref().expect("cSC4SoundEffect::Start: null description").start_arg.get();
            self.post(MSG_SND_START, f20, self.token(), 0, 0);
        }
        self.started.set(true);
    }

    /// When started, clears the started flag.
    /// If `f40` is set, posts `PostEvent(0x6a451908, f30, 0, 0, 0)` and drops `f40`.
    fn stop(&self, _transition: VisualEffectTransitionType) {
        if !self.started.get() {
            return;
        }
        self.started.set(false);
        if self.sound_sys.borrow().is_none() {
            return;
        }
        self.post(MSG_SND_STOP, self.effect_id.get(), 0, 0, 0);
        let old = self.sound_sys.borrow_mut().take();
        drop(old);
    }

    /// Returns the started flag (the byte at offset 44).
    fn is_started(&self) -> bool {
        self.started.get()
    }

    /// Copies the second transform with its first field `f0` set to 0, then multiplies it by the first.
    /// Keeps its translation at offsets 40, 44 and 48 as the position.
    fn set_transforms(&self, source: &Transform, effect: &Transform) {
        let mut l80 =
            Transform { generation: 0, flags: effect.flags, rot: effect.rot, trans_scale: effect.trans_scale };
        l80.mul_assign(source);
        self.pos.set([l80.trans_scale[0], l80.trans_scale[1], l80.trans_scale[2]]);
    }

    /// Uses single-precision arithmetic throughout.
    /// Adds `seconds` to `f34`. If `desc.update_interval` is above 0 and `f34` is above `f38`, sets `f38` to `f34 + f24`. When `f40` is set, posts `PostEvent(0xca45190f, f30, (i64)f20, (i64)f24, (i64)f28)`, where the values are truncated to integers and only the low 32 bits are kept.
    /// Then, if `desc.stop_time` is above 0 and `f34` is above it, calls `Stop` with transition 1.
    fn apply_effect(&self, seconds: f32) {
        let desc = self.desc.as_ref().expect("cSC4SoundEffect::ApplyEffect: null description");
        let f34 = seconds + self.elapsed.get();
        self.elapsed.set(f34);
        let interval = desc.update_interval.get();
        if interval > 0.0 && f34 > self.next_update_time.get() {
            self.next_update_time.set(f34 + interval);
            let p = self.pos.get();
            self.post(
                MSG_SND_UPDATE,
                self.effect_id.get(),
                cvttss2si64(p[0]).trunc::<u32>(),
                cvttss2si64(p[1]).trunc::<u32>(),
                cvttss2si64(p[2]).trunc::<u32>(),
            );
        }
        let stop_at = desc.stop_time.get();
        if stop_at > 0.0 && self.elapsed.get() > stop_at {
            self.stop(VisualEffectTransitionType::HARD);
        }
    }

    /// Float parameters are not used; always returns false.
    fn set_float_params(&self, _param: VisualEffectParamType, _values: &[f32]) -> bool {
        false
    }

    /// Void parameters are not used; always returns false.
    fn set_void_params(&self, _param: VisualEffectParamType, _values: &[*mut std::ffi::c_void]) -> bool {
        false
    }

    /// Increments the reference count on the counter at offset 8.
    fn add_ref(&self) -> u32 {
        ref_add(&self.ref_count)
    }

    /// Releases a reference on the counter at offset 8.
    fn release(&self) -> u32 {
        ref_release(&self.ref_count)
    }
}
