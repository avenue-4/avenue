use super::{RAND_GEN_SEED_XOR, global_init_at, with_s_rand_gen};
use ::av_lib::lot_base_texture_occupant::static_random_seed;
use framework::class_registry::LocalTime;
use framework::random::Random;

/// Behaviour: the water wave generator's startup seed counts seconds from Julian day 0, xor its
/// salt. Why: the original builds `WaterWave::sRandGen` in the file's static initializer,
/// before the time module has set the reference date it subtracts.
#[test]
fn b0603_water_wave_static_seed_counts_from_julian_day_zero() {
    let now = LocalTime { sec: 40, min: 46, hour: 22, mday: 8, mon: 8, year: 101 };
    global_init_at(now);
    let seed = static_random_seed(now, RAND_GEN_SEED_XOR);
    assert_eq!(with_s_rand_gen(|r| r.raw_state()), Random::new(seed).raw_state());
}
