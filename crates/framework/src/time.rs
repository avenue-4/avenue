//! Time types, and the C library `clock()` used as the source of system time in several places.

/// The C library `clock()`: CPU time used by the whole process (every thread),
/// in microseconds (`CLOCKS_PER_SEC` = 1000000 on macOS, which is the reference platform). This is not wall time: it does not advance while the
/// process sleeps or waits for events, and it advances faster than wall time when several threads are busy.
///
/// Callers include random-number seeding and the system-time helper below. This is the only place that reads it. Callers truncate to 32 bits, e.g. `int v = clock();` keeps the low 32 bits.
///
/// Every OS answers with the process CPU time in microseconds ([`crate::os::process_cpu_time_micros`]). On Windows that is not the Microsoft C runtime's `clock()`, which counts wall time since the process started.
use crate::cast::*;
pub fn c_clock() -> u64 {
    // The platform clock (crate::clock): the real clock(), 0 in deterministic mode.
    crate::clock::c_clock()
}

/// Only the first field, the seconds since the reference date (day 2415386), is read when a date is set from a time value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Time {
    pub seconds: u32,
}

impl Time {
    /// Returns `clock() / 1000`, i.e. milliseconds of CPU time. The 64-bit `clock_t` is divided by 1000 as an unsigned value first, and the quotient is truncated to 32 bits.
    ///
    /// Because this reads CPU time, the value only moves while the process burns CPU. An idle game blocked waiting for events sees this system time stand still, and a busy multithreaded one sees it run ahead of the wall clock. Anything timed with it (fades, timers) inherits that.
    pub fn get_millisecond_system_time() -> u32 {
        (c_clock() / 1000).trunc::<u32>()
    }
}

#[cfg(test)]
mod tests;
