//! The module's statics. The occupant type itself is defined in another module.
//! The header constants (percentage zero and one hundred, `k_zero`/`k_one`, colour luminance and colour and ARGB8 constants) are kept once in `av-lib/src/lot_base_texture_occupant.rs`, where their types live, rather than copied here.

use std::sync::{LazyLock, Mutex};

use ::av_lib::lot_base_texture_occupant::{local_now, static_random_seed};
use framework::random::Random;

/// Salt mixed into the seed of `S_RANDOM`. When the date's Julian day is 0, the salt is used directly instead of being mixed in.
pub const FIRE_OCCUPANT_RANDOM_SALT: u32 = 0xec09_c147;

/// Up vector, (0, 0, 1).
pub const K_UP_VECTOR: [f32; 3] = [0.0, 0.0, 1.0];

/// Random generator seeded from the local time, counted as a program-start generator's ([`static_random_seed`]).
/// Seeded lazily, at first use or at [`global_init`], whichever comes first. The seed is the wall clock either way.
pub static RANDOM: LazyLock<Mutex<Random>> =
    LazyLock::new(|| Mutex::new(Random::new(static_random_seed(local_now(), FIRE_OCCUPANT_RANDOM_SALT)).game_static()));

/// Initialises the module's statics: the header constants (above), then the random generator with a local-time seed, then the up vector.
pub fn global_init() {
    LazyLock::force(&RANDOM);
}
