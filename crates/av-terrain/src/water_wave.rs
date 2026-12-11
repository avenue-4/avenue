//! The statics that the initializer builds. The color and percentage constants are Rust constants.

use av_api::msg::MessageId;
use std::sync::Mutex;

use framework::class_registry::LocalTime;
use framework::random::Random;

/// Salt `XORed` into the random generator seed.
pub const RAND_GEN_SEED_XOR: u32 = 0xac09_c596;

/// Packed render state: 8 bytes, zero-initialised.
pub static PACKED_RENDER_STATE: Mutex<[u32; 2]> = Mutex::new([0; 2]);
/// Random number generator, empty until initialised.
pub static RAND_GEN: Mutex<Option<Random>> = Mutex::new(None);
/// Distance from shore to where waves start: 320.0.
pub static K_DIST_FROM_SHORE_TO_WAVE_START_LOCATION: Mutex<f32> = Mutex::new(320.0);
/// Maximum wave travel distance, set by global initialisation.
pub static K_MAX_WAVE_TRAVEL_DIST: Mutex<f32> = Mutex::new(0.0);
/// Wave travel distance at sea, set by global initialisation.
pub static K_WAVE_SEA_TRAVEL_DIST: Mutex<f32> = Mutex::new(0.0);

/// Access to the shared random generator (`S_RAND_GEN`), in the order of the original's calls
/// (sequential). Unlike the original game, without the initializer the first use
/// seeds with the clock.
pub fn with_s_rand_gen<R>(f: impl FnOnce(&mut Random) -> R) -> R {
    let mut g = RAND_GEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(g.get_or_insert_with(|| {
        Random::new(::av_lib::lot_base_texture_occupant::static_random_seed(
            ::av_lib::lot_base_texture_occupant::local_now(),
            RAND_GEN_SEED_XOR,
        ))
    }))
}

/// Global initialisation entry point, using the current local time.
pub fn global_init() {
    global_init_at(::av_lib::lot_base_texture_occupant::local_now());
}

/// Global initialisation: zeroes the packed render state and seeds the random generator with `now` `XORed` with `0xac09c596`. The salt applies only when the Julian day is 0. Sets the maximum wave travel distance to 10.0 plus the distance from shore to wave start, and the sea travel distance to that distance times 0.7.
pub fn global_init_at(now: LocalTime) {
    *PACKED_RENDER_STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = [0; 2];
    let seed = ::av_lib::lot_base_texture_occupant::static_random_seed(now, RAND_GEN_SEED_XOR);
    *RAND_GEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Random::new(seed));
    let d = *K_DIST_FROM_SHORE_TO_WAVE_START_LOCATION.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    *K_MAX_WAVE_TRAVEL_DIST.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = f32::from_bits(0x4120_0000) + d;
    *K_WAVE_SEA_TRAVEL_DIST.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = d * f32::from_bits(0x3f33_3333);
}

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_api::msg;
use av_api::services::ctx;
use av_iface::{GridRect, Object};
use framework::cast::*;
use framework::message2::MessageServer2Ext;
use framework::message2::TargetRef;

/// Maximum wave width: 340.0.
pub static K_MAX_WAVE_WIDTH: Mutex<f32> = Mutex::new(340.0);
/// The message Shutdown removes from `SL::spMS2` (-1994976106).
pub const MSG_WATER_WAVE: u32 = <msg::TerrainEditB as MessageId>::ID;
/// The priority Shutdown passes to `RemoveTickableObject` (`movl $0xc0`).
pub const WATER_WAVE_TICK_PRIORITY: u32 = 192;

/// Wave producer record, 40 bytes, stored by value in the producer list.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WaveProducer {
    /// Set to 0 by `AddProducer`.
    pub zero_init_0: u32,
    /// Not written by `AddProducer`: the original copies an uninitialized stack word, while the
    /// port has 0.
    pub uninit_word_4: u32,
    /// The position.
    pub x: f32,
    pub y: f32,
    /// The orientation (radians).
    pub orientation: f32,
    /// Set to 3 by `AddProducer`.
    pub state_14: u32,
    /// The bound rect (`ComputeWaveBoundRectForProducer`).
    pub bounds: GridRect<f32>,
}

/// `__sincosf_stret` as (sin, cos): the double sin/cos rounded to float (the exhaustive check of
/// av_effects, see `av-disasters/src/disaster_earthquake.rs`).
fn sincosf(x: f32) -> (f32, f32) {
    let d = f64::from(x);
    (d.sin().to_f32_lossy(), d.cos().to_f32_lossy())
}

/// WaterWave (sizeof 0x90).
#[derive(Default)]
pub struct SteWaterWave {
    /// This object as a message target (set by the owner; `Shutdown` passes it to MS2/ATM).
    pub target: RefCell<Option<TargetRef>>,
    /// Whether the wave has been initialized.
    pub initialized: Cell<bool>,
    /// Released and nulled by `Shutdown`.
    pub owned_unknown: RefCell<Option<Rc<dyn Object>>>,
    /// Incremented by every `AddProducer` that succeeds.
    pub producer_count: Cell<i32>,
    /// Maximum number of producers. The wave producer update stops once the producer count reaches it. Nothing sets it, so it stays 0.
    pub max_producers: Cell<i32>,
    /// A list of wave producers (in `push_back` order; the size is the Vec's len).
    pub producers: RefCell<Vec<WaveProducer>>,
}

impl SteWaterWave {
    pub fn new() -> Self {
        Self::default()
    }

    /// Computes a producer's bounding rectangle. Half the maximum width is laid across the orientation (perpendicular to it, via sin and cos of orientation + pi/2), and the maximum travel distance runs along it. This gives four corners: (pos + w), (end + w), (end - w), (pos - w). The rect starts at (`f32::MAX`, `f32::MAX`, -`f32::MAX`, -`f32::MAX`) and takes strict min/max over the corners in that order. Uses no instance state.
    pub fn compute_wave_bound_rect_for_producer(p: &mut WaveProducer) {
        let width = *K_MAX_WAVE_WIDTH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let a = p.orientation;
        let half = width * 0.5_f32;
        let (s5, c5) = sincosf(f32::from_bits(0x3fc9_0fdb) + a);
        let off_x = c5 * half;
        let off_y = half * s5;
        let (pos_x, pos_y) = (p.x, p.y);
        let dist = *K_MAX_WAVE_TRAVEL_DIST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (s11, c11) = sincosf(a);
        let end_x = c11 * dist + pos_x;
        let end_y = dist * s11 + pos_y;
        let corners = [
            (pos_x + off_x, pos_y + off_y),
            (end_x + off_x, end_y + off_y),
            (end_x - off_x, end_y - off_y),
            (pos_x - off_x, pos_y - off_y),
        ];
        let b = &mut p.bounds;
        *b = GridRect { x1: f32::MAX, y1: f32::MAX, x2: -f32::MAX, y2: -f32::MAX };
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::MAX, f32::MAX, -f32::MAX, -f32::MAX);
        for (px, py) in corners {
            if min_x > px {
                b.x1 = px;
                min_x = px;
            }
            if min_y > py {
                b.y1 = py;
                min_y = py;
            }
            if px > max_x {
                b.x2 = px;
                max_x = px;
            }
            if py > max_y {
                b.y2 = py;
                max_y = py;
            }
        }
    }

    /// Computes the bound rect of a new producer. Returns false if it intersects the rect of any existing producer, checked from the first. Otherwise sets the new producer's leading field to 0 and another field to 3, appends it, increments the producer count, and returns true.
    pub fn add_producer(&self, x: f32, y: f32, orientation: f32) -> bool {
        let mut p = WaveProducer { x, y, orientation, ..WaveProducer::default() };
        Self::compute_wave_bound_rect_for_producer(&mut p);
        for q in self.producers.borrow().iter() {
            let mut out = GridRect::default();
            if out.intersect_rect(&p.bounds, &q.bounds) {
                return false;
            }
        }
        p.zero_init_0 = 0;
        p.state_14 = 3;
        self.producers.borrow_mut().push(p);
        self.producer_count.set(self.producer_count.get().wrapping_add(1));
        true
    }

    /// The first producer's orientation, or `None` when there are no producers.
    pub fn mean_wave_orientation(&self) -> Option<f32> {
        self.producers.borrow().first().map(|p| p.orientation)
    }

    /// Returns true straight away if not initialised. Otherwise clears a state field, removes the notification from the message service if it is available, and removes the tickable object from the ATM if one exists. Then releases and clears the held resource and returns true.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        self.initialized.set(false);
        let t = self.target.borrow().clone();
        if let Some(ms2) = ctx().try_ms2() {
            let t = t.as_ref().expect("+0x18 cIGZMessageTarget2 (set by the owner)");
            ms2.unsubscribe::<msg::TerrainEditB>(t);
        }
        let atm = ::av_api::services::ctx().try_animation_tick_manager();
        if let Some(atm) = atm {
            atm.remove_tickable_object(t.as_ref(), WATER_WAVE_TICK_PRIORITY);
        }
        let p = self.owned_unknown.borrow_mut().take();
        drop(p);
        true
    }
}

#[cfg(test)]
mod tests_static_seed;
