use std::sync::{Mutex, OnceLock};

use framework::random::Random;

/// The shared Gaussian-noise generator is a `Random` seeded with `0xffffffff`. It is built lazily on first use through `OnceLock` rather than at load time, with the same seed. There is one generator, drawn from sequentially.
pub fn s_rand_gen() -> &'static Mutex<Random> {
    static GEN: OnceLock<Mutex<Random>> = OnceLock::new();
    GEN.get_or_init(|| Mutex::new(Random::new(0xffff_ffff)))
}
