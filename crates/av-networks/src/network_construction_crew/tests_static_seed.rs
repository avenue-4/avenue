//! Seed of the construction crew file's static random generator.

use super::*;
use framework::class_registry::LocalTime;

const NOW: LocalTime = LocalTime { sec: 40, min: 46, hour: 22, mday: 8, mon: 8, year: 101 };

struct FixedClock;

impl GuidClock for FixedClock {
    fn now(&self) -> i64 {
        0
    }
    fn local(&self, _t: i64) -> LocalTime {
        NOW
    }
}

/// Behaviour: the static generator is seeded with the local time as seconds counted from Julian day 0, xor its salt.
/// Why: the original builds this file's `sRandom` in its static initializer, which runs before the time module sets its
/// reference date, so the Julian day it subtracts is still 0.
#[test]
fn static_seed_of_the_crew_generator_counts_from_julian_day_zero() {
    static_init(&FixedClock);
    let mut expected = RandomSuper::new(static_random_seed(NOW, RANDOM_SEED_XOR));
    for _ in 0..4 {
        assert_eq!(with_s_random(|r| r.random_uint32_uniform_raw()), expected.random_uint32_uniform_raw());
    }
}
