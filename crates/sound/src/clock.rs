//! Millisecond clock behind Timer (units 4 = milliseconds) as the sound
//! code uses it. The platform clock (`framework::clock`) by default; tests can switch a thread to a
//! manual clock and advance it, so timer-driven code (the 20 ms sound
//! callback, the 250 ms list, SDL fade timers, the radio's 4 s gap) runs
//! deterministically.

use framework::cast::*;
use std::cell::Cell;

thread_local! {
    static MANUAL: Cell<Option<u64>> = const { Cell::new(None) };
    /// Host stall time removed from the clock by [`skip_stall`].
    static SKIPPED: Cell<u64> = const { Cell::new(0) };
}

/// The underlying clock (manual or platform), before skipped stalls.
fn raw_now_ms() -> u64 {
    if let Some(t) = MANUAL.with(std::cell::Cell::get) {
        return t;
    }
    // The platform clock (framework::clock: SDL_GetTicks, virtual in the test kernel).
    u64::from(framework::clock::sdl_get_ticks())
}

/// Milliseconds since an arbitrary origin on this thread, without the host
/// stalls [`skip_stall`] removed.
pub fn now_ms() -> u64 {
    raw_now_ms().saturating_sub(SKIPPED.with(Cell::get))
}

/// Removes `ms` from the sound clock so that sound timers (fades, the 20 ms sound-system tick, the beat clocks and the radio tick) do not count time that passed while the host loop was not pumping them.
/// The host loop is stopped or throttled while the window is minimized. Without this, the first pump after a return would deliver the whole gap to the beat engine at once, which processes every due beat in one call and starts a random ambient one-shot at each decision beat of the gap, producing a burst of sounds.
pub fn skip_stall(ms: u64) {
    SKIPPED.with(|s| s.set(s.get().wrapping_add(ms)));
}

/// Switches this thread to a manual clock starting at `t` ms (and forgets the
/// skipped stalls).
pub fn set_manual(t: u64) {
    MANUAL.with(|m| m.set(Some(t)));
    SKIPPED.with(|s| s.set(0));
}

/// Advances the manual clock (no effect on the real clock).
pub fn advance(ms: u64) {
    MANUAL.with(|m| {
        if let Some(t) = m.get() {
            m.set(Some(t + ms));
        }
    });
}

/// Back to real time.
pub fn set_real() {
    MANUAL.with(|m| m.set(None));
    SKIPPED.with(|s| s.set(0));
}

/// A millisecond stopwatch. `start` is the tick the running interval began at, and `accumulated` is the time banked by earlier intervals.
/// - Start: sets `start` to now and keeps the accumulated time. A running interval is discarded, not banked.
/// - Stop: if running, adds now minus `start` to `accumulated` and marks the timer stopped.
/// - Restart: sets `start` to now and clears `accumulated`. Reset: clears both.
/// - Elapsed time: `accumulated` plus (now minus `start` when running), truncated to 32 bits.
///   Stopped state is tracked with a separate flag rather than a start tick of 0, so a timer started at tick 0 still counts as running. This matters for a manual test clock that can sit at 0.
#[derive(Clone, Copy, Debug, Default)]
pub struct Timer {
    start: Option<u64>,
    accumulated: u64,
}

impl Timer {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn start(&mut self) {
        self.start = Some(now_ms());
    }
    pub fn stop(&mut self) {
        if let Some(s) = self.start.take() {
            self.accumulated = self.accumulated.wrapping_add(now_ms().wrapping_sub(s));
        }
    }
    pub fn restart(&mut self) {
        self.start = Some(now_ms());
        self.accumulated = 0;
    }
    pub fn reset(&mut self) {
        self.start = None;
        self.accumulated = 0;
    }
    pub fn is_running(&self) -> bool {
        self.start.is_some()
    }
    /// Elapsed time the timer shows at clock time `t` (ms).
    pub fn elapsed_at(&self, t: u64) -> u32 {
        let run = self.start.map_or(0, |s| t.wrapping_sub(s));
        self.accumulated.wrapping_add(run).trunc::<u32>()
    }

    /// `GetElapsedTime()` (milliseconds, 32-bit like the original).
    pub fn elapsed_ms(&self) -> u32 {
        self.elapsed_at(now_ms())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_start_keeps_the_time_stop_accumulated() {
        set_manual(100);
        let mut t = Timer::new();
        t.start();
        advance(30);
        t.stop();
        assert_eq!(t.elapsed_ms(), 30);
        advance(1000);
        assert_eq!(t.elapsed_ms(), 30, "stopped");
        t.start();
        advance(5);
        assert_eq!(t.elapsed_ms(), 35, "Start keeps the accumulated time");
        t.start();
        advance(5);
        assert_eq!(t.elapsed_ms(), 35, "a second Start drops the running interval");
        t.restart();
        advance(7);
        assert_eq!(t.elapsed_ms(), 7, "Restart clears it");
        t.reset();
        assert_eq!(t.elapsed_ms(), 0);
        set_real();
    }
}
