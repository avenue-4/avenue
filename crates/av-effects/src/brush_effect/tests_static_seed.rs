use super::{RANDOM_SEED_XOR, static_init, with_m_random};
use ::av_lib::lot_base_texture_occupant::static_random_seed;
use framework::class_registry::{GuidClock, LocalTime};
use framework::random::Random;

/// A clock stopped at 2001-09-08 22:46:40 local time.
struct FixedClock;

impl GuidClock for FixedClock {
    fn now(&self) -> i64 {
        0
    }

    fn local(&self, _: i64) -> LocalTime {
        LocalTime { sec: 40, min: 46, hour: 22, mday: 8, mon: 8, year: 101 }
    }
}

/// Behaviour: the brush effect generator's startup seed counts seconds from Julian day 0, xor its
/// salt. Why: the original builds `BrushEffect::mRandom` in the file's static initializer,
/// before the time module has set the reference date it subtracts.
#[test]
fn b0603_brush_static_seed_counts_from_julian_day_zero() {
    static_init(&FixedClock);
    let seed = static_random_seed(FixedClock.local(0), RANDOM_SEED_XOR);
    assert_eq!(with_m_random(|r| r.raw_state()), Random::new(seed).raw_state());
}
