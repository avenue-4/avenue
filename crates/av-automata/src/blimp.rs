//! Blimp aircraft. No explicit destructor is needed: the base automaton's cleanup runs through the fields' Drop impls.

use av_iface::prelude::ctx;
use std::cell::Cell;

use av_iface::Vector3;
use framework::cast::*;
use framework::random::RandomSuper;

use crate::aircraft::{Aircraft, AircraftClass, with_aircraft_manager_random};

/// The model instance id for blimps.
pub const BLIMP_MODEL_RESOURCE_INSTANCE: u32 = 0x0818_f120;

/// x86 default NaN (0xffc00000) where an SSE op makes a NaN from non-NaN operands (`AArch64` gives
/// 0x7fc00000), as in aircraft.rs.
fn x86_nan(r: f32, a: f32, b: f32) -> f32 {
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}
fn mulss(a: f32, b: f32) -> f32 {
    x86_nan(a * b, a, b)
}
fn addss(a: f32, b: f32) -> f32 {
    x86_nan(a + b, a, b)
}
fn subss(a: f32, b: f32) -> f32 {
    x86_nan(a - b, a, b)
}
fn divss(a: f32, b: f32) -> f32 {
    x86_nan(a / b, a, b)
}
fn sqrtss(a: f32) -> f32 {
    x86_nan(a.sqrt(), a, 0.0)
}

/// A blimp is an aircraft with a few extra fields after the base aircraft data.
pub struct Blimp {
    /// The base aircraft data, stored as `Aircraft`.
    pub aircraft: Aircraft,
    /// Set to 0x3bb60b61 (about 1/180) by the constructor; nothing in this class reads it.
    pub unused_const_310: Cell<f32>,
    /// A 3D vector holding the flight direction (`GetNewDirection` from Init).
    pub flight_direction: Cell<Vector3>,
    /// Zeroed by the constructor; nothing here reads it.
    pub byte_320: Cell<u8>,
}

/// The two methods blimps add on top of the aircraft trait.
pub trait BlimpClass: AircraftClass {
    fn blimp(&self) -> &Blimp;
    fn get_new_direction(&self, p2: &Vector3, p3: &mut Vector3) {
        Blimp::get_new_direction(p2, p3);
    }
    fn get_model_resource_instance(&self) -> u32 {
        Blimp::get_model_resource_instance()
    }
}

impl Blimp {
    /// Wraps the given aircraft as the base. The first extra field is set to 0x3bb60b61; the remaining extra fields start at zero.
    /// Method dispatch comes from the trait implementations.
    pub fn new(aircraft: Aircraft) -> Self {
        Self {
            aircraft,
            unused_const_310: Cell::new(f32::from_bits(0x3bb6_0b61)),
            flight_direction: Cell::new(Vector3 { x: 0.0, y: 0.0, z: 0.0 }),
            byte_320: Cell::new(0),
        }
    }

    /// Initialises the blimp. If already initialised (checked via the occupant base's is-initialised query, not overridden here), returns true.
    /// Otherwise runs the aircraft's base init, computes a new direction from the current position, stores it in the blimp's direction field, and returns true.
    pub fn init(&self, this: &dyn BlimpClass) -> bool {
        if self.aircraft.automaton.occ.is_initialized() {
            return true;
        }
        self.aircraft.init(this.as_class());
        let pos = self.aircraft.automaton.position.get();
        let mut d = self.flight_direction.get();
        this.get_new_direction(&pos, &mut d);
        self.flight_direction.set(d);
        true
    }

    /// Animation tick does nothing and returns true; it skips the base aircraft's tick.
    pub fn do_animation_tick(&self, _ticks: u32, _dt: f32) -> bool {
        true
    }

    /// Returns the blimp model's resource instance id, 0x818f120.
    pub fn get_model_resource_instance() -> u32 {
        BLIMP_MODEL_RESOURCE_INSTANCE
    }

    /// Picks a new direction using [`Self::get_new_direction_with`], with the random source set up by the aircraft manager's init and the city's cell counts in X and Z.
    /// The receiver is unused.
    pub fn get_new_direction(p2: &Vector3, p3: &mut Vector3) {
        let city = ctx().city();
        with_aircraft_manager_random(|rng| {
            Self::get_new_direction_with(rng, || city.cell_count_x(), || city.cell_count_z(), p2, p3);
        });
    }

    /// x is a uniform random value in 0..CellCountX (in cells, not metres), y is copied from p2, and z is a uniform random value in 0..CellCountZ.
    /// p3 is (x, y, z) minus p2, normalised to unit length.
    /// The two random draws happen in sequence: x first, then z.
    pub fn get_new_direction_with(
        rng: &mut RandomSuper,
        cell_count_x: impl FnOnce() -> i32,
        cell_count_z: impl FnOnce() -> i32,
        p2: &Vector3,
        p3: &mut Vector3,
    ) {
        let cx = cell_count_x();
        p3.x = rng.random_double_range_uniform(0.0, f64::from(cx)).to_f32_lossy();
        p3.y = p2.y;
        let cz = cell_count_z();
        let z = rng.random_double_range_uniform(0.0, f64::from(cz)).to_f32_lossy();
        p3.z = z;
        let dx = subss(p3.x, p2.x);
        p3.x = dx;
        let dy = subss(p3.y, p2.y);
        p3.y = dy;
        let dz = subss(z, p2.z);
        let sum = addss(mulss(dz, dz), addss(mulss(dy, dy), mulss(dx, dx)));
        let inv = divss(1.0, sqrtss(sum));
        p3.x = mulss(dx, inv);
        p3.y = mulss(dy, inv);
        p3.z = mulss(inv, dz);
    }
}
