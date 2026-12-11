//! Test support: the clock and coefficient a dynamic limit timer reads, set up per test.
//!
//! The limit timers read `framework::clock::mach_absolute_time()` and the process-wide
//! milliseconds-to-cycles coefficient (`av_lib::limit_timer`). Both outlive a test: the virtual
//! clock is a thread-local that keeps its step, wait and read-hook state, and the coefficient is a
//! process global. A test that checks a work budget holds a [`LimitTimerClock`] so it starts from
//! the same state whatever ran before it on the thread or in the process, and leaves the state as
//! it found it, even when it fails.

/// A fresh virtual clock at 1000 ms on this thread and the limit-timer coefficients at their
/// initial 1.0, both for the guard's life.
pub(crate) struct LimitTimerClock {
    /// The coefficients in effect before the guard, put back on drop.
    previous_coeffs: (f32, f32),
}

impl LimitTimerClock {
    /// Drops any virtual clock an earlier test left on this thread (so no open step, wait or read
    /// hook carries over), installs a new one at 1000 ms, and resets the coefficients to 1.0.
    pub(crate) fn install() -> Self {
        let previous_coeffs = ::av_lib::limit_timer::limit_timer_coeffs();
        framework::clock::uninstall_virtual();
        framework::clock::install_virtual(1000);
        ::av_lib::limit_timer::reset_limit_timer_coeffs();
        LimitTimerClock { previous_coeffs }
    }
}

impl Drop for LimitTimerClock {
    fn drop(&mut self) {
        framework::clock::uninstall_virtual();
        let (c2m, m2c) = self.previous_coeffs;
        ::av_lib::limit_timer::set_limit_timer_coeffs(c2m, m2c);
    }
}
