//! A brush effect applies a terrain brush (`ApplyBrush`) along the path of the effect, `rate * dt` stamps per frame. The two scales of the stamp come from the brush effect's random generator (two draws per `set_description`, sequential, in order).

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use ::av_lib::lot_base_texture_occupant::static_random_seed;
use av_api::prelude::ctx;
use av_iface::*;
use framework::class_registry::GuidClock;
use framework::random::Random;

/// XOR mask applied to the brush random generator's seed.
pub const RANDOM_SEED_XOR: u32 = 0xac09_c1ef;

/// Load-time setup: constructs the random generator with the program-start seed ([`static_random_seed`]) of the local time (one construction at load). The header constants it also fills are Rust constants where their types live, not per file.
pub fn static_init(clock: &dyn GuidClock) {
    let seed = static_random_seed(clock.local(clock.now()), RANDOM_SEED_XOR);
    THREAD_STATE.with(|tls| *tls.brush_effect_m_random.borrow_mut() = Some(Random::new(seed).game_static()));
}

/// Lazily initialises the generator. There is no load-time hook here, so if [`static_init`] has not run, the first use seeds the generator from the system clock using the same formula. Earlier, the first effect of this class panicked in that case.
pub fn with_m_random<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    THREAD_STATE.with(|tls| {
        let r = &tls.brush_effect_m_random;
        let mut r = r.borrow_mut();
        let clock = framework::class_registry::SystemClock;
        let rng = r.get_or_insert_with(|| {
            Random::new(static_random_seed(clock.local(clock.now()), RANDOM_SEED_XOR)).game_static()
        });
        f(rng)
    })
}

use framework::x86::cvttss2si;

/// Floor of `v` computed with a round-to-nearest magic-constant trick: rounds `v - 0.5` to nearest, then adds one if the result equals `v`.
pub(crate) fn floor_magic(v: f32) -> i32 {
    let bits = ((-0.5f32 + v) + 12_582_912.0f32).to_bits().cast_signed();
    let r = bits.wrapping_sub(1_262_485_504);
    let r1 = bits.wrapping_sub(1_262_485_503);
    if v == r1.to_f32_lossy() { r1 } else { r }
}

// Reads a 3D 2D vector from a stream using the shared load/save helper.
use crate::thread_state::THREAD_STATE;
use ::av_lib::load_save_help::read_s3d_vector2;
use framework::cast::*;

pub struct BrushDescription {
    /// Reference count.
    ref_count: Cell<u32>,
    /// Terrain brush ID, passed as the first argument when the brush is applied to the terrain
    /// (default 7).
    pub brush_id: Cell<u32>,
    /// Stamps per second; with `one_shot`, the number of stamps (default 1.0).
    pub rate: Cell<f32>,
    /// Life in seconds; <= 0 forever (default 0.0).
    pub life: Cell<f32>,
    /// Nonzero: one brush application of `(int)rate` stamps and stop.
    pub one_shot: Cell<u8>,
    /// Brush size (default -1).
    pub size: Cell<u32>,
    /// Range of the first scale (default (1, 1)).
    pub scale_a_range: Cell<Vector2>,
    /// Range of the second scale (default (1, 1)).
    pub scale_b_range: Cell<Vector2>,
    /// Altitude (default 100.0).
    pub altitude: Cell<f32>,
    /// Self handle: Instantiate (`&self`) hands the description to the new effect.
    me: Weak<BrushDescription>,
}

impl BrushDescription {
    /// Default description: count 0, ID 7, rate 1.0, life 0, not one-shot, size -1, both ranges (1, 1), altitude 100.0.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| BrushDescription {
            ref_count: Cell::new(0),
            brush_id: Cell::new(7),
            rate: Cell::new(1.0),
            life: Cell::new(0.0),
            one_shot: Cell::new(0),
            size: Cell::new(u32::MAX),
            scale_a_range: Cell::new(Vector2 { x: 1.0, y: 1.0 }),
            scale_b_range: Cell::new(Vector2 { x: 1.0, y: 1.0 }),
            altitude: Cell::new(100.0),
            me: me.clone(),
        })
    }
}

impl ComponentDescription for BrushDescription {
    /// Type identifier for this description kind: 3.
    fn type_(&self) -> i32 {
        3
    }

    /// Creates a new brush effect (not started) for this description and sets the description on it.
    fn instantiate(&self) -> Option<Rc<dyn ComponentEffect>> {
        let desc = self.me.upgrade()?;
        let effect = Rc::new(BrushEffect::new_empty());
        effect.set_description(&desc);
        Some(effect)
    }

    /// Reads the description: a u16 version (ignored), u32 ID, f32 rate, f32 life, u8 one-shot flag, u32 size, the two ranges, f32 altitude. Returns the result of the last read.
    fn read(&self, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        let mut u = self.brush_id.get();
        s.get_uint32(&mut u);
        self.brush_id.set(u);
        let mut f = self.rate.get();
        s.get_float32(&mut f);
        self.rate.set(f);
        let mut f = self.life.get();
        s.get_float32(&mut f);
        self.life.set(f);
        let mut b = self.one_shot.get();
        s.get_uint8(&mut b);
        self.one_shot.set(b);
        let mut u = self.size.get();
        s.get_uint32(&mut u);
        self.size.set(u);
        let mut v = self.scale_a_range.get();
        read_s3d_vector2(s, &mut v);
        self.scale_a_range.set(v);
        let mut v = self.scale_b_range.get();
        read_s3d_vector2(s, &mut v);
        self.scale_b_range.set(v);
        let mut f = self.altitude.get();
        let ok = s.get_float32(&mut f);
        self.altitude.set(f);
        ok
    }

    /// Writes the description: u16 version 0, then the fields in the same order as read; returns the result of the final float write.
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(0);
        s.set_uint32(self.brush_id.get());
        s.set_float32(self.rate.get());
        s.set_float32(self.life.get());
        s.set_uint8(self.one_shot.get());
        s.set_uint32(self.size.get());
        ::av_lib::load_save_help::write_s3d_vector2(s, &self.scale_a_range.get());
        ::av_lib::load_save_help::write_s3d_vector2(s, &self.scale_b_range.get());
        s.set_float32(self.altitude.get())
    }

    /// Adds a reference via the embedded reference count.
    fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Decrements the embedded reference count. The memory belongs to the owner's `Rc`, so it is not freed here.
    fn release(&self) -> u32 {
        let n = self.ref_count.get().wrapping_sub(1);
        self.ref_count.set(n);
        n
    }
}

/// Plain per-effect state of [`BrushEffect`]: no handles, so it is `Send + Sync`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BrushEffectState {
    /// Whether the effect is started.
    is_started: bool,
    /// Inside `BeginLongTerrainOperation`.
    in_long_op: bool,
    /// Current (x, z): translation x and z of the effect transform.
    pos: [f32; 2],
    /// (x, z) of the last stamp.
    last_pos: [f32; 2],
    /// Fractional stamps carried to the next frame.
    accum: f32,
    /// Seconds since Start.
    elapsed: f32,
    /// Scale drawn from the description's first range.
    scale_a: f32,
    /// Scale drawn from the second range.
    scale_b: f32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<BrushEffectState>();
};

pub struct BrushEffect {
    /// Reference count.
    ref_count: Cell<u32>,
    /// Counted reference to the description.
    description: RefCell<Option<Rc<BrushDescription>>>,
    /// Counted reference to the terrain, taken by `SetDescription`.
    terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// Plain data; never borrowed across terrain or RNG calls.
    st: Cell<BrushEffectState>,
}

impl BrushEffect {
    /// Creates an effect before `set_description`. Fields that start and `set_transforms` write later are zeroed here rather than left as uninitialised memory.
    fn new_empty() -> Self {
        BrushEffect {
            ref_count: Cell::new(0),
            description: RefCell::new(None),
            terrain: RefCell::new(None),
            st: Cell::new(BrushEffectState {
                is_started: false,
                in_long_op: false,
                pos: [0.0; 2],
                last_pos: [0.0; 2],
                accum: 0.0,
                elapsed: 0.0,
                scale_a: 0.0,
                scale_b: 0.0,
            }),
        }
    }

    /// Copies the state out, applies `f`, and stores it back; never holds a borrow.
    fn update(&self, f: impl FnOnce(&mut BrushEffectState)) {
        let mut st = self.st.get();
        f(&mut st);
        self.st.set(st);
    }

    /// The description.
    pub fn description(&self) -> Option<Rc<BrushDescription>> {
        self.description.borrow().clone()
    }

    /// Swaps in the new description, taking a reference to it before releasing the old one. Draws `scale_a` from the first range and then `scale_b` from the second (two RNG calls, in this order), and takes the terrain handle once if it exists.
    pub fn set_description(&self, desc: &Rc<BrushDescription>) {
        let same = self.description.borrow().as_ref().is_some_and(|d| Rc::ptr_eq(d, desc));
        if !same {
            let old = self.description.replace(Some(desc.clone()));
            drop(old);
        }
        let a = desc.scale_a_range.get();
        let sa = with_m_random(|r| r.random_double_range_uniform(f64::from(a.x), f64::from(a.y))).to_f32_lossy();
        self.update(|st| st.scale_a = sa);
        let b = desc.scale_b_range.get();
        let sb = with_m_random(|r| r.random_double_range_uniform(f64::from(b.x), f64::from(b.y))).to_f32_lossy();
        self.update(|st| st.scale_b = sb);
        if self.terrain.borrow().is_none()
            && let Some(t) = ctx().try_terrain()
        {
            *self.terrain.borrow_mut() = Some(t);
        }
    }

    /// Applies the brush along the path from the last position to the current one, if both are in bounds of the city; otherwise does nothing. Applies the brush `count` times from last to current, only the last with amount 1 (the redisplay), then the last position becomes the current one. `count` is an int: a negative one counts down to zero through the wrap.
    pub fn apply_brush(&self, count: i32) {
        let desc = self.description.borrow().clone().expect("cSC4BrushEffect without description");
        let mut params = TerrainBrushParameters {
            size: desc.size.get().cast_signed(),
            amount: 1,
            scale_a: self.st.get().scale_a,
            scale_b: self.st.get().scale_b,
            redisplay_flags: 3,
            altitude: desc.altitude.get(),
            ..Default::default()
        };
        let city = ctx().try_city().expect("SL::spCity");
        let last = self.st.get().last_pos;
        if !city.location_is_in_bounds(last[0], last[1]) {
            return;
        }
        let pos = self.st.get().pos;
        if !city.location_is_in_bounds(pos[0], pos[1]) {
            return;
        }
        let mut n = count;
        while n != 0 {
            let BrushEffectState { pos, last_pos: last, .. } = self.st.get();
            params.x = pos[0];
            params.z = pos[1];
            params.start_x = last[0];
            params.start_z = last[1];
            params.amount = i32::from(n == 1);
            let terrain = self.terrain.borrow().clone().expect("cSC4BrushEffect without terrain");
            terrain.apply_brush(desc.brush_id.get(), &mut params);
            n = n.wrapping_sub(1);
        }
        self.update(|st| st.last_pos = st.pos);
    }
}

impl Drop for BrushEffect {
    /// Releases the terrain handle, then the description handle, then the base teardown. The two handles are dropped in that order.
    fn drop(&mut self) {
        drop(self.terrain.borrow_mut().take());
        drop(self.description.borrow_mut().take());
    }
}

impl ComponentEffect for BrushEffect {
    /// Marks the effect as started, clearing the adjacent flag too, and resets state: last position = current, accumulator and elapsed time zero.
    fn start(&self, _transition: VisualEffectTransitionType) {
        self.update(|st| {
            st.is_started = true;
            st.in_long_op = false;
            st.last_pos = st.pos;
            st.accum = 0.0;
            st.elapsed = 0.0;
        });
    }

    /// Ends the long terrain operation if one is open, then marks the effect as not started.
    fn stop(&self, _transition: VisualEffectTransitionType) {
        if self.st.get().in_long_op {
            let terrain = self.terrain.borrow().clone().expect("cSC4BrushEffect without terrain");
            terrain.end_long_terrain_operation();
            self.update(|st| st.in_long_op = false);
        }
        self.update(|st| st.is_started = false);
    }

    /// Whether the effect is started.
    fn is_started(&self) -> bool {
        self.st.get().is_started
    }

    /// Stores the transform: a copy of the second transform with its leading field zeroed, multiplied by the first. The current position is taken from its translation x and z.
    fn set_transforms(&self, source: &Transform, effect: &Transform) {
        let mut t = effect.clone();
        t.generation = 0;
        t.mul_assign(source);
        self.update(|st| st.pos = [t.trans_scale[0], t.trans_scale[2]]);
    }

    /// Advances the effect by `dt`. A one-shot effect that is not started applies the brush once, with `rate` as the count. Otherwise opens the long terrain operation once, adds `rate * dt` to the accumulator and `dt` to elapsed time, applies the brush for the whole-number part of the accumulator, and subtracts that whole part, keeping the fraction. Stops once life is positive and elapsed exceeds it.
    fn apply_effect(&self, dt: f32) {
        let desc = self.description.borrow().clone().expect("cSC4BrushEffect without description");
        if desc.one_shot.get() != 0 {
            self.update(|st| st.is_started = false);
            self.apply_brush(cvttss2si(desc.rate.get()));
            return;
        }
        if !self.st.get().in_long_op {
            let terrain = self.terrain.borrow().clone().expect("cSC4BrushEffect without terrain");
            terrain.begin_long_terrain_operation();
            self.update(|st| st.in_long_op = true);
        }
        let accum_total = desc.rate.get() * dt + self.st.get().accum;
        self.update(|st| {
            st.accum = accum_total;
            st.elapsed = dt + st.elapsed;
        });
        let n = floor_magic(accum_total);
        self.apply_brush(n);
        self.update(|st| st.accum -= n.to_f32_lossy());
        let life = desc.life.get();
        if life > 0.0 && self.st.get().elapsed > life {
            self.update(|st| st.is_started = false);
        }
    }

    /// Float parameters are not supported; always returns false.
    fn set_float_params(&self, _param: VisualEffectParamType, _values: &[f32]) -> bool {
        false
    }

    /// Pointer parameters are not supported; always returns false.
    fn set_void_params(&self, _param: VisualEffectParamType, _values: &[*mut c_void]) -> bool {
        false
    }

    /// Adds a reference via the embedded reference count.
    fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Decrements the embedded reference count. The memory belongs to the owner's `Rc`.
    fn release(&self) -> u32 {
        let n = self.ref_count.get().wrapping_sub(1);
        self.ref_count.set(n);
        n
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_sync_and_starts_idle() {
        fn ok<T: Send + Sync>() {}
        ok::<BrushEffectState>();
        let e = BrushEffect::new_empty();
        let st = e.st.get();
        assert!(!st.is_started && !st.in_long_op);
        assert_eq!((st.accum, st.elapsed), (0.0, 0.0));
    }

    #[test]
    fn start_resets_cursor_and_flags() {
        let e = BrushEffect::new_empty();
        e.update(|st| {
            st.pos = [3.0, 4.0];
            st.accum = 2.0;
            st.in_long_op = true;
        });
        e.start(VisualEffectTransitionType::default());
        let st = e.st.get();
        assert!(st.is_started && !st.in_long_op);
        assert_eq!(st.last_pos, [3.0, 4.0]);
        assert_eq!(st.accum, 0.0);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_static_seed;
