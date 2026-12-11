//! Seed of the prop occupant file's static random generator.

use super::*;
use crate::lot_base_texture_occupant::{local_time_random_seed, static_random_seed};
use framework::class_registry::LocalTime;

/// Behaviour: the static generator is seeded with the local time as seconds counted from Julian day 0, xor its salt.
/// Why: the original builds this file's `sRandom` in its static initializer, which runs before the time module sets its
/// reference date, so the Julian day it subtracts is still 0.
#[test]
fn static_seed_of_the_prop_generator_counts_from_julian_day_zero() {
    let now = LocalTime { sec: 40, min: 46, hour: 22, mday: 8, mon: 8, year: 101 };
    assert_eq!(static_seed_at(now), static_random_seed(now, PROP_OCCUPANT_RANDOM_SALT));
    assert_ne!(static_seed_at(now), local_time_random_seed(now, PROP_OCCUPANT_RANDOM_SALT));
}
