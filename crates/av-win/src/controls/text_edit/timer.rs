//! A stopwatch the text edit control uses to detect double-clicks.
//! Fields: units; start tick (`SDL_GetTicks`, where 0 means stopped); accumulated ticks.
//! Ticks come from [`crate::rz::clock_ms`], so tests can drive time with `rz::set_clock`. A timer started at tick 0 reads as not running.

use framework::cast::*;
use std::cell::Cell;

/// Unit values that `GetElapsedTime` converts to. Values 3 through 6 are handled; any other value reads as 0.
pub mod units {
    /// Microseconds (ticks * 1000).
    pub const MICROSECONDS: u32 = 3;
    /// Milliseconds (ticks as they are).
    pub const MILLISECONDS: u32 = 4;
    /// Seconds (ticks / 1000).
    pub const SECONDS: u32 = 5;
    /// Minutes (ticks / 60000).
    pub const MINUTES: u32 = 6;
}

fn ticks() -> u64 {
    u64::from(crate::rz::ticks_ms())
}

/// Timer
pub struct Timer {
    units: Cell<u32>,
    start: Cell<u64>,
    accumulated: Cell<u64>,
}

impl Timer {
    /// Creates a stopped timer with nothing accumulated.
    pub fn new(units: u32) -> Timer {
        Timer { units: Cell::new(units), start: Cell::new(0), accumulated: Cell::new(0) }
    }

    /// `GetUnits()`
    pub fn get_units(&self) -> u32 {
        self.units.get()
    }

    /// SetUnits(Units): also clears the start tick and the accumulated time.
    pub fn set_units(&self, units: u32) {
        self.units.set(units);
        self.start.set(0);
        self.accumulated.set(0);
    }

    /// `Reset()`: stopped, nothing accumulated.
    pub fn reset(&self) {
        self.start.set(0);
        self.accumulated.set(0);
    }

    /// `IsTimerRunning()`: `start != 0`.
    pub fn is_timer_running(&self) -> bool {
        self.start.get() != 0
    }

    /// `GetElapsedTime()`: accumulated plus the running span, in the units,
    /// truncated to 32 bits.
    pub fn get_elapsed_time(&self) -> u32 {
        let mut t = self.accumulated.get();
        if self.start.get() != 0 {
            t = t.wrapping_sub(self.start.get()).wrapping_add(ticks());
        }
        let v = match self.units.get() {
            units::MICROSECONDS => t.wrapping_mul(1000),
            units::MILLISECONDS => t,
            units::SECONDS => t / 1000,
            units::MINUTES => t / 60000,
            _ => 0,
        };
        v.trunc::<u32>()
    }

    /// `Restart()`: start now, accumulated cleared.
    pub fn restart(&self) {
        self.start.set(ticks());
        self.accumulated.set(0);
    }

    /// `Start()`: start now, accumulated kept.
    pub fn start(&self) {
        self.start.set(ticks());
    }

    /// `Stop()`: the running span is added to the accumulated time.
    pub fn stop(&self) {
        if self.start.get() != 0 {
            let span = ticks().wrapping_sub(self.start.get());
            self.accumulated.set(self.accumulated.get().wrapping_add(span));
            self.start.set(0);
        }
    }
}

#[cfg(test)]
mod tests;
