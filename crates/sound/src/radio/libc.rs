//! The C and C++ runtime pieces the radio's behaviour depends on, as the Mac game actually runs them. None of this is game code, but the radio's selection sequence is a function of it, so it is reproduced exactly:
//!
//! - `rand()` / `srand()` of the system libc. The radio's idle handling calls the system `rand`, not the game's own random class. Apple's Libc uses FreeBSD's `rand.c` without `USE_WEAK_SEEDING`: Park–Miller "minimal standard" (x·16807 mod 2³¹−1, Schrage's method), state 1 before any `srand`, state 0 replaced by 123459876. Verified on a Mac (macOS 27.2, arm64 and `x86_64` under translation, the game's architecture): see the ground-truth sequences in `tests/radio_runtime.rs`.
//! - `std::random_shuffle(first, last)`: libc++'s Fisher–Yates with `uniform_int_distribution<long>` over `__independent_bits_engine<__rs_default, unsigned long long>`. `__rs_default` lives in the system libc++.dylib: a function-static `mt19937` with the default seed 5489, shared by every `random_shuffle` of the process.
//! - `std::sort` with `FileTimeSort`: the pre-LLVM-14 libc++ quicksort without introsort fallback (insertion sort up to 6 non-trivial elements, median of 3, median of 5 from 1000 elements, `__insertion_sort_incomplete` after a swap-free partition). It is unstable, so the order of equal keys is part of the behaviour.
//! - `atoi` (libc: `(int)strtol(s, NULL, 10)`).
//!
//! The process-wide states (libc `next`, libc++ `__rs_g`) are the single globals of the framework ([`framework::libc_rand`], [`framework::libcxx::random_shuffle`]), so the radio, Freshness and every other `rand()` / `random_shuffle` caller (traffic, props, pipes, buildings...) advance the same sequences as in the game.

/// `RAND_MAX` of the Mac libc.
pub const RAND_MAX: i32 = 0x7fff_ffff;

// ---------------------------------------------------------------------------
// libc rand / srand
// ---------------------------------------------------------------------------

/// libc `rand()`: the one process-wide state, shared with Freshness
/// ([`framework::libc_rand`], same Apple Libc `do_rand`).
pub use framework::libc_rand::{rand, srand};

/// The current libc rand state (tests / diagnostics).
pub fn rand_state() -> u64 {
    framework::libc_rand::state()
}

// ---------------------------------------------------------------------------
// mt19937 (libc++ __rs_default)
// ---------------------------------------------------------------------------

/// `std::mt19937` (32-bit Mersenne Twister): the one port in
/// [`framework::libcxx::Mt19937`] (R0-cxx-b), same outputs.
pub use framework::libcxx::Mt19937;

/// `__rs_default`'s call operator (the shared `__rs_g`), its reset (used by tests; the game never reseeds it), `uniform_int_distribution<long>` over it, and `std::random_shuffle(first, last)` for `int` and string-pointer ranges: the one process-wide `__rs_g` of [`framework::libcxx`], shared with every other `random_shuffle` in the game.
pub use framework::libcxx::{
    random_shuffle, rs_default_next, rs_default_reset, uniform_int_rs_default as uniform_int_rs,
};

// ---------------------------------------------------------------------------
// libc++ std::sort (pre-LLVM-14 __sort)
// ---------------------------------------------------------------------------

/// `std::__sort(first, last, comp)` for a non-trivially-copyable value type (limit 6), as used for the file-time comparator. It is the same sort as every other instance, so the body is [`framework::libcxx::sort_nontrivial`] (R0-cxx-b).
pub fn libcxx_sort<T, F: FnMut(&T, &T) -> bool>(v: &mut [T], c: F) {
    framework::libcxx::sort_nontrivial(v, c);
}

// ---------------------------------------------------------------------------
// atoi
// ---------------------------------------------------------------------------

/// libc `atoi(s)` = `(int)strtol(s, NULL, 10)`: leading white space
/// (isspace in the C locale), an optional sign, decimal digits; strtol
/// saturates at `LONG_MIN/LONG_MAX` and the cast keeps the low 32 bits.
pub fn atoi(s: &str) -> i32 {
    av_core::cstr::atoi(s.as_bytes())
}

#[cfg(test)]
mod tests;
