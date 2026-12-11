//! Emulates the C library `rand()` / `srand()` that the game uses on macOS, reproduced exactly.
//! Callers include the traffic, power and landfill simulators, the cell iterators, the audio event handler, SimRadio and Freshness. Lua's math.random/randomseed are not among them: the vendored Lua (crates/lua50-sys) has its own generator.
//! Uses FreeBSD's classic `do_rand`: the Park-Miller "minimal standard" generator, 16807 * x mod (2^31 - 1), computed with Schrage's method in 64-bit `long`. A seed of 0 is replaced by 123459876, and the initial state is 1.
//! Verified against the platform's `rand()` on x86_64 and arm64: from the default state the first outputs are 16807, 282475249, 1622650073, 984943658, 1144108930; `srand(0)` yields 520932930; `srand(0x7fffffff)` yields 0 then 520932930 (see sound/tests/radio_runtime.rs).
//! The state is a single process-wide `next` shared by every `rand()` caller, from any thread, behind a Mutex. The C library's `rand()` takes no lock, so concurrent callers would race there; the Mutex makes each call atomic, which a single caller cannot tell apart.
//! In Win32 parity mode ([`crate::platform_mode`]) a live run draws the Microsoft C runtime's generator instead: `state = state * 214013 + 2531011` (modulo 2^32), and the result is bits 16 to 30 of the new state, so `RAND_MAX` is 0x7fff ([`rand_max`]). The Windows game runs several threads, so it links the Microsoft runtime's multithreaded form, which keeps the state in each thread's own data, starting at 1: here too every thread has its own Win32 state. `srand(1)` gives 41, 18467, 6334, 26500, 19169, ..., the sequence every Windows program prints for that seed. [`state`] and [`set_state`] keep reading and writing the Mac state.
//! Deterministic mode replaces `rand()` with the test library's generator in both modes, so a deterministic run never reads the platform mode.

use crate::cast::*;
use crate::platform_mode::PlatformMode;
use std::cell::Cell;
use std::sync::{Mutex, MutexGuard};

/// `static u_long next = 1;`
static NEXT: Mutex<u64> = Mutex::new(1);

fn next() -> MutexGuard<'static, u64> {
    NEXT.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `RAND_MAX` of macOS (0x7fffffff).
pub const RAND_MAX: i32 = 0x7fff_ffff;

/// `RAND_MAX` of the Microsoft C runtime (0x7fff), what [`rand_max`] answers in Win32 parity mode.
pub const WIN32_RAND_MAX: i32 = 0x7fff;

thread_local! {
    /// This thread's state of the Microsoft C runtime's `rand()` (Win32 parity mode). It starts at 1, as the
    /// runtime's per-thread data does.
    static WIN32_STATE: Cell<u32> = const { Cell::new(1) };
}

/// FreeBSD/macOS `do_rand(&next)`.
fn do_rand(ctx: &mut u64) -> i32 {
    if *ctx == 0 {
        *ctx = 123459876;
    }
    let c = (*ctx).cast_signed();
    let hi = c / 127773;
    let lo = c % 127773;
    let mut x = 16807 * lo - 2836 * hi;
    if x < 0 {
        x += 0x7fff_ffff;
    }
    *ctx = x.cast_unsigned();
    (x.cast_unsigned() % (RAND_MAX as u64 + 1)).trunc::<i32>()
}

/// The Microsoft C runtime's `rand()` on this thread's state: the state steps by `* 214013 + 2531011` (wrapping
/// at 2^32) and the result is bits 16 to 30 of the new state (0 to 0x7fff).
fn win32_rand() -> i32 {
    WIN32_STATE.with(|state| {
        let next = state.get().wrapping_mul(214_013).wrapping_add(2_531_011);
        state.set(next);
        ((next >> 16) & 0x7fff).cast_signed()
    })
}

/// `rand()`. The Mac C library's generator, or the Microsoft C runtime's one in Win32 parity mode. In
/// deterministic mode the game's calls go to the e2e generator instead, whatever the mode.
pub fn rand() -> i32 {
    if crate::clock::deterministic() {
        return e2e_rand();
    }
    match crate::platform_mode::current() {
        PlatformMode::Mac => do_rand(&mut next()),
        PlatformMode::Win32 => win32_rand(),
    }
}

/// `srand(seed)`. On the Mac `next = seed` (the unsigned int widened to `u_long`); in Win32 parity mode this
/// thread's Microsoft runtime state becomes `seed`. In deterministic mode it seeds the e2e generator instead,
/// whatever the mode.
pub fn srand(seed: u32) {
    if crate::clock::deterministic() {
        *e2e_state() = u64::from(seed);
        return;
    }
    match crate::platform_mode::current() {
        PlatformMode::Mac => *next() = u64::from(seed),
        PlatformMode::Win32 => WIN32_STATE.with(|state| state.set(seed)),
    }
}

/// `RAND_MAX` as the running game sees it: [`WIN32_RAND_MAX`] in a live Win32 parity run, [`RAND_MAX`] otherwise.
/// Deterministic mode keeps [`RAND_MAX`] in both modes, the range of the e2e generator its `rand()` draws from.
pub fn rand_max() -> i32 {
    if !crate::clock::deterministic() && crate::platform_mode::is_win32_parity() { WIN32_RAND_MAX } else { RAND_MAX }
}

// ---------------------------------------------------------------------------------------------
// Deterministic mode (test kernel): the e2e dylib's rand()
// ---------------------------------------------------------------------------------------------

/// av_e2e.c kRandSeed (413): the state the takeover resets.
pub const E2E_RAND_SEED: u64 = 1;

/// av_e2e.c `g_rand_state` (414): the game's private `rand()` state under the e2e dylib, which
/// rebinds the game's `_rand`/`_srand` imports to it (`arena_init` 434).
static E2E_STATE: Mutex<u64> = Mutex::new(E2E_RAND_SEED);

/// Calls of the e2e generator since the last takeover. This exists only in Avenue: the per-step
/// trace of the test kernel logs it with the state ([`e2e_trace_state`]), as the original's test
/// library logs its own `g_rand` calls.
static E2E_DRAWS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn e2e_state() -> MutexGuard<'static, u64> {
    E2E_STATE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// av_e2e.c `g_rand` (415): FreeBSD's newer `do_rand` (`x = s % 0x7ffffffe + 1`, Park-Miller
/// 16807 by Schrage, `s = x - 1`). Not the macOS libc variant above: it is what the original
/// runs under the dylib, so the port runs it in deterministic mode.
fn e2e_rand() -> i32 {
    E2E_DRAWS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut st = e2e_state();
    let mut x = (*st % 0x7fff_fffe).cast_signed() + 1;
    let hi = x / 127773;
    let lo = x % 127773;
    x = 16807 * lo - 2836 * hi;
    if x < 0 {
        x += 0x7fff_ffff;
    }
    *st = (x - 1).cast_unsigned();
    (x - 1).trunc::<i32>()
}

/// The takeover's `g_rand_state = kRandSeed` (av_e2e.c takeover 883).
pub fn e2e_takeover_reset() {
    *e2e_state() = E2E_RAND_SEED;
    E2E_DRAWS.store(0, std::sync::atomic::Ordering::Relaxed);
}

/// The e2e generator's state and its calls since the last takeover (the per-step trace).
pub fn e2e_trace_state() -> (u64, u64) {
    (*e2e_state(), E2E_DRAWS.load(std::sync::atomic::Ordering::Relaxed))
}

/// The current state of the Mac generator (tests / save of the sequence).
pub fn state() -> u64 {
    *next()
}

/// Restores a Mac generator state returned by [`state`].
pub fn set_state(v: u64) {
    *next() = v;
}

#[cfg(test)]
mod tests;
