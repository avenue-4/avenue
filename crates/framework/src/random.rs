use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{LazyLock, Mutex};

use crate::cast::*;
use crate::time::c_clock;

/// `time(0)` truncated to `int`.
fn c_time() -> u32 {
    // The platform clock: the real time(), kFixedEpoch in deterministic mode.
    crate::clock::c_time().trunc::<u32>()
}

/// `clock()` stored as an `int`: the low 32 bits of `clock_t`.
fn clock_int() -> u32 {
    c_clock().trunc::<u32>()
}

/// Time-based seed `time(0) ^ (clock() << 16 | clock())`, used when seeding with -1 and by the static initializer. One `clock()` call; `<<` on int.
fn time_clock_seed() -> u32 {
    let t = c_time();
    let c = clock_int();
    t ^ (c << 16 | c)
}

// ---------------------------------------------------------------------------------------------
// Takeover reseed (deterministic mode, test kernel only)
// ---------------------------------------------------------------------------------------------

/// av_e2e.c kRngSeed (line 764): every `sRandom`/`mRandom` static of the game is reseeded with it
/// at the takeover after each `LoadCity` (av_e2e.c `rng_reseed` 765).
pub const TAKEOVER_SEED: u32 = 0x5c4e2e;

/// Takeovers so far (0: none). A generator marked [`Random::game_static`] /
/// [`RandomSuper::game_static`] remembers the last one it was reseeded for.
static TAKEOVER_GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Marker of a generator that is not one of the game's `sRandom`/`mRandom` statics.
const NOT_STATIC: u32 = u32::MAX;

/// The takeover's RNG part (av_e2e.c takeover 882: `rng_reseed()`): every generator marked as a
/// game static is reseeded with [`TAKEOVER_SEED`]. Port divergence in the mechanism only: the
/// dylib walks the 28 statics of the binary's symbol table (`7sRandom`/`7mRandom`: 9
/// RandomSuper, 19 Random) and seeds them at once; here each one notices at its next draw
/// (or is created after and seeds at its first), which nobody can tell apart since only draws read
/// the state. Lazily built statics of the port thus start where the original's (built at load,
/// reseeded at the takeover) are.
pub fn takeover_reseed() {
    TAKEOVER_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

fn takeover_gen() -> u32 {
    TAKEOVER_GEN.load(std::sync::atomic::Ordering::Relaxed)
}

/// Linear congruential generator used throughout the game. Uses multiplier 1103515245 and increment 12345. The secondary state (`state_b`) uses multiplier 663608941.
/// Arithmetic uses 32-bit wrapping with specific truncation points, matched exactly via `Wrapping`.
/// Every `clock()` read goes through [`c_clock`] (process CPU time in microseconds, truncated to `int`), not emulated.
pub struct Random {
    state_a: u32,
    state_b: u32,
    /// Cached-gaussian flag, an `i32`: tested for nonzero and set to 0 or 1 by the gaussian generator.
    gaussian_cached: i32,
    gaussian_value: f64,
    /// This exists only in Avenue. It holds the takeover this game static was last reseeded for
    /// ([`NOT_STATIC`]: not a game
    /// static). See [`takeover_reseed`].
    takeover: u32,
}

impl Random {
    /// Marks this generator as one of the game's `sRandom`/`mRandom` statics (the 19 Random of
    /// av_e2e.c `rng_reseed)`: reseeded with [`TAKEOVER_SEED`] after every takeover.
    pub fn game_static(mut self) -> Self {
        self.takeover = 0;
        self
    }

    /// Reseeded with `0x5c4e2e` if a takeover has happened since.
    #[inline]
    fn sync_takeover(&mut self) {
        if self.takeover != NOT_STATIC {
            let g = takeover_gen();
            if self.takeover != g {
                self.takeover = g;
                self.seed(TAKEOVER_SEED);
            }
        }
    }

    /// The four state words in save order: two `u32` states, the gaussian-cached `i32` flag, and the cached gaussian `f64`.
    /// Read by the save/load code when persisting the generator.
    pub fn raw_state(&self) -> (u32, u32, i32, f64) {
        (self.state_a, self.state_b, self.gaussian_cached, self.gaussian_value)
    }

    /// Sets the four words of [`raw_state`](Self::raw_state).
    pub fn set_raw_state(&mut self, a: u32, b: u32, gaussian_cached: i32, gaussian_value: f64) {
        if self.takeover != NOT_STATIC {
            self.takeover = takeover_gen();
        }
        self.state_a = a;
        self.state_b = b;
        self.gaussian_cached = gaussian_cached;
        self.gaussian_value = gaussian_value;
    }

    pub fn new(seed: u32) -> Self {
        let mut rng = Self { state_a: 0, state_b: 0, gaussian_cached: 0, gaussian_value: 0.0, takeover: NOT_STATIC };
        rng.seed(seed);
        rng
    }

    pub fn seed(&mut self, mut seed: u32) {
        // A seed after the takeover wins over the takeover's (it happened later in the original).
        if self.takeover != NOT_STATIC {
            self.takeover = takeover_gen();
        }
        if seed == u32::MAX {
            seed = time_clock_seed();
        }
        self.state_a = seed;
        self.state_b = seed;
    }

    /// `RandomUint32Uniform()` — raw 16-bit output
    pub fn random_uint32_uniform_raw(&mut self) -> u32 {
        self.step()
    }

    // Original multiplies in 64 bits and keeps bits 16..47 of the product.
    fn step(&mut self) -> u32 {
        self.sync_takeover();
        let wide = u64::from(self.state_a) * 1103515245 + 12345;
        self.state_a = wide.trunc::<u32>();
        (wide >> 16).trunc::<u32>()
    }

    /// RandomUint32Uniform(max) — [0, max) range
    pub fn random_uint32_uniform(&mut self, max: u32) -> u32 {
        if max == 0 {
            return 0;
        }
        let v = self.step();
        ((u64::from(v) * u64::from(max)) >> 32) as u32
    }

    /// RandomSint32RangeUniform(min, max) — [min, max) range
    pub fn random_sint32_range_uniform(&mut self, min: i32, max: i32) -> i32 {
        let range = max.wrapping_sub(min).cast_unsigned();
        (self.random_uint32_uniform(range).cast_signed()).wrapping_add(min)
    }

    /// Step performed at the start of every double draw: if the secondary state is zero it is reseeded from `clock()`, then multiplied by 663608941. Returns the new state as `int`.
    /// The multiplier is odd, so the state only becomes zero when it already was zero. The reseed checks repeated inside the gaussian loops are therefore the same check done before each draw, which is what calling this once per draw does. In practice they fire after seeding with 0.
    fn step_b(&mut self) -> i32 {
        self.sync_takeover();
        if self.state_b == 0 {
            self.state_b = clock_int();
        }
        self.state_b = self.state_b.wrapping_mul(663608941);
        self.state_b.cast_signed()
    }

    /// `RandomDoubleRangeUniform` (L41-49): `((double)((float)f4 * 2.3283064e-10f) + 0.5) * (x2 - x1) + x1`.
    pub fn random_double_range_uniform(&mut self, min: f64, max: f64) -> f64 {
        let v = (self.step_b().to_f32_lossy()) * 2.3283064e-10_f32;
        let normalized = f64::from(v) + 0.5;
        normalized * (max - min) + min
    }

    /// `RandomDoubleUniform` (L76-84) — [0, 1)
    pub fn random_double_uniform(&mut self) -> f64 {
        f64::from(self.step_b().to_f32_lossy() * 2.3283064e-10_f32) + 0.5
    }

    /// `RandomSint32RangeGaussianFast` — fast approximation using 4 LCG steps
    pub fn random_sint32_range_gaussian_fast(&mut self, min: i32, max: i32) -> i32 {
        let first = self.step();
        let second = self.step();
        let third = self.step();
        let fourth = self.step();

        let sum =
            ((u64::from(first) + u64::from(second) + u64::from(third) + u64::from(fourth) + 2) >> 2).trunc::<u32>();
        let range = max.wrapping_sub(min).cast_unsigned();
        (((u64::from(sum) * u64::from(range)) >> 32) as i32).wrapping_add(min)
    }

    /// `RandomDoubleGaussian` (L86-134) — polar Box-Muller. Each draw reseeds
    /// from `clock()` when f4 is 0 (see [`Self::step_b`]); `v9 + v9 + -1.0` is
    /// bit-identical to `v * 2.0 - 1.0`.
    pub fn random_double_gaussian(&mut self) -> f64 {
        self.sync_takeover();
        if self.gaussian_cached != 0 {
            self.gaussian_cached = 0;
            return self.gaussian_value;
        }

        loop {
            let d1 = self.random_double_uniform() * 2.0 - 1.0;
            let d2 = self.random_double_uniform() * 2.0 - 1.0;
            let s = d1 * d1 + d2 * d2;
            if s >= 1.0 {
                continue;
            }
            if s == 0.0 {
                continue;
            }
            // Uses the x86 libm `log` implementation rather than the Rust standard one.
            let mul = (-2.0 * crate::x86_libm::log(s) / s).sqrt();
            self.gaussian_value = d1 * mul;
            self.gaussian_cached = 1;
            return d2 * mul;
        }
    }

    /// Gaussian mapped to [min, max]. Multiplies by 0.16666666666666666 rather than dividing by 6, because that multiplication does not round like a division by 6.
    pub fn random_double_range_gaussian(&mut self, min: f64, max: f64) -> f64 {
        let v = self.random_double_gaussian() + 3.0;
        let clamped = if v >= 6.0 { 5.9999 } else { v };
        let positive = if 0.0 > clamped { 0.0 } else { clamped };
        let normalized = positive * 0.16666666666666666;
        min + normalized * (max - min)
    }

    /// `RandomDoubleRangeGaussianFast` (L145-179) — 3 draws, each with its
    /// `clock()` reseed when f4 is 0.
    pub fn random_double_range_gaussian_fast(&mut self, min: f64, max: f64) -> f64 {
        let d1 = self.random_double_uniform();
        let d2 = self.random_double_uniform();
        let d3 = self.random_double_uniform();
        let range = max - min;
        (d1 + d2 + d3) * (range / 3.0) + min
    }
}

/// Mersenne Twister (MT19937) used for higher quality randomness. Reload and tempering follow the game's behaviour exactly.
pub struct RandomSuper {
    state: [u32; 624],
    index: usize,
    ptr: usize,
    /// This exists only in Avenue: see [`Random::game_static`].
    takeover: u32,
}

impl RandomSuper {
    /// Marks this generator as one of the game's `sRandom`/`mRandom` statics (the 9
    /// RandomSuper of av_e2e.c `rng_reseed)`: reseeded with [`TAKEOVER_SEED`] after every takeover.
    pub fn game_static(mut self) -> Self {
        self.takeover = 0;
        self
    }

    /// Reseeded with `0x5c4e2e` if a takeover has happened since, with the bookkeeping fields set to NULL and 624 as the constructor leaves them.
    #[inline]
    fn sync_takeover(&mut self) {
        if self.takeover != NOT_STATIC {
            let g = takeover_gen();
            if self.takeover != g {
                self.takeover = g;
                self.index = 0;
                self.ptr = 624;
                self.seed(TAKEOVER_SEED);
            }
        }
    }

    pub fn new(seed: u32) -> Self {
        let mut rng = Self { state: [0; 624], index: 0, ptr: 624, takeover: NOT_STATIC };
        rng.seed(seed);
        rng
    }

    pub fn seed(&mut self, mut seed: u32) {
        // A seed after the takeover wins over the takeover's (it happened later in the original).
        if self.takeover != NOT_STATIC {
            self.takeover = takeover_gen();
        }
        // When seeded with `u32::MAX`, the seed is `hash(time(0), clock())`.
        if seed == u32::MAX {
            seed = Self::hash(c_time().cast_signed(), clock_int().cast_signed()).cast_unsigned();
        }
        let mut v = seed | 1;
        for i in 0..624 {
            self.state[i] = (v & 0xFFFF0000) | (v.wrapping_mul(69069) >> 16);
            v = v.wrapping_mul(475559465).wrapping_add(69070);
        }
        self.reload();
    }

    /// Hashes each int byte by byte, then combines as `(nIncrementor++ + h1) ^ h2`. The function-local static counter keeps two seedings with -1 in the same clock tick apart.
    fn hash(a: i32, b: i32) -> i32 {
        static N_INCREMENTOR: AtomicI32 = AtomicI32::new(0);
        let inc = N_INCREMENTOR.fetch_add(1, Ordering::Relaxed);
        Self::hash_with(a, b, inc)
    }

    /// Hash with an explicit nIncrementor value (the one before the `++`).
    fn hash_with(a: i32, b: i32, inc: i32) -> i32 {
        let a_bytes = a.to_le_bytes();
        let b_bytes = b.to_le_bytes();

        let mut h1: i32 = i32::from(a_bytes[0]);
        for &byte in &a_bytes[1..4] {
            h1 = i32::from(byte).wrapping_add(h1.wrapping_mul(257));
        }

        let mut h2: i32 = i32::from(b_bytes[0]);
        for &byte in &b_bytes[1..4] {
            h2 = i32::from(byte).wrapping_add(h2.wrapping_mul(257));
        }

        inc.wrapping_add(h1) ^ h2
    }

    /// Differs from textbook MT19937: the low word is masked with 0x7ffffffe, and the 0x9908b0df term is selected by bit 0 of the raw next word, not of the combined value (whose bit 0 is always clear after that mask).
    fn reload(&mut self) {
        fn twist(hi: u32, lo: u32) -> u32 {
            (((hi & 0x80000000) | (lo & 0x7FFFFFFE)) >> 1) ^ ((lo & 1).wrapping_neg() & 0x9908B0DF)
        }
        for i in 0..227 {
            self.state[i] = twist(self.state[i], self.state[i + 1]) ^ self.state[i + 397];
        }
        for i in 227..623 {
            self.state[i] = twist(self.state[i], self.state[i + 1]) ^ self.state[i - 227];
        }
        self.state[623] = twist(self.state[623], self.state[0]) ^ self.state[396];

        self.ptr = 0;
        self.index = 624;
    }

    pub fn random_uint32_uniform_raw(&mut self) -> u32 {
        self.sync_takeover();
        if self.index == 0 {
            self.reload();
        }
        self.index -= 1;

        let mut v = self.state[self.ptr];
        self.ptr += 1;

        // Tempering — exact match of original bit operations
        v ^= v >> 11;
        v ^= (v << 7) & 0x9D2C5680;
        v ^= (v << 15) & 0xEFC60000;
        v ^= v >> 18;
        v
    }

    pub fn random_uint32_uniform(&mut self, max: u32) -> u32 {
        let v = self.random_uint32_uniform_raw();
        ((u64::from(v) * u64::from(max)) >> 32) as u32
    }

    pub fn random_sint32_range_uniform(&mut self, min: i32, max: i32) -> i32 {
        let range = max.wrapping_sub(min).cast_unsigned();
        let v = self.random_uint32_uniform_raw();
        (((u64::from(range) * u64::from(v)) >> 32) as i32).wrapping_add(min)
    }

    /// Picks an index with probability proportional to its weight. Weights `<= 0` are skipped (NaN is not skipped). Fewer than 2 entries return 0 without drawing. An all-zero total falls back to a uniform index.
    pub fn random_uint32_weighted_choice(&mut self, weights: &[f64]) -> u32 {
        let n = weights.len().trunc::<u32>();
        if n < 2 {
            return 0;
        }
        let mut total = 0.0;
        for &w in weights {
            if !(w <= 0.0) {
                total += w;
            }
        }
        let r = self.random_uint32_uniform_raw();
        if total == 0.0 {
            return ((u64::from(n) * u64::from(r)) >> 32) as u32;
        }
        let mut x = total * (f64::from(r.cast_signed()) * 2.3283064365386963e-10 + 0.5) + 0.0;
        for (i, &w) in weights.iter().enumerate() {
            if !(w <= 0.0) {
                if w > x {
                    return i.trunc::<u32>();
                }
                x -= w;
            }
        }
        n - 1
    }

    pub fn random_double_uniform(&mut self) -> f64 {
        let v = self.random_uint32_uniform_raw().cast_signed();
        f64::from(v) * 2.3283064365386963e-10 + 0.5
    }

    pub fn random_double_range_uniform(&mut self, min: f64, max: f64) -> f64 {
        let v = self.random_uint32_uniform_raw().cast_signed();
        let normalized = f64::from(v) * 2.3283064365386963e-10 + 0.5;
        min + normalized * (max - min)
    }
}

/// File-local generator. Its initializer sets both states to `time(0) ^ (clock() << 16 | clock())` and the gaussian flag to 0. Nothing else reads it.
/// Here it is built on first use rather than at load time, so its `clock()` is read later.
pub fn static_random_generator() -> &'static Mutex<Random> {
    static GENERATOR: LazyLock<Mutex<Random>> = LazyLock::new(|| Mutex::new(Random::new(time_clock_seed())));
    &GENERATOR
}

#[cfg(test)]
mod tests;
