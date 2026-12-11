//! Layer D: letting time pass fast.
//! In the kernel's deterministic mode the simulator makes one step per frame, so the cost of a sim month is (frames per month) x (cost of a frame). The run helpers here:
//! - set the fastest speed the game has, SimSpeedFast (`SetSimSpeed(2)`; the speed setter accepts 0..=2), which is the most sim days per step;
//! - turn the 3D renderer's frame off while the time runs (`av_view::view3_d_win::set_render_suppressed`): the paint loop still runs its animation tick and deferred messages, so the simulation is the same (tests/time.rs `drawing_off_keeps_the_simulation` compares the typed snapshots of two runs);
//! - pause at the end and turn drawing back on.
//!   Measured cost: README.md ("Time").

use std::time::Instant;

use crate::game::{Date, Game};

/// Frames one helper may take per sim day before it gives up (a stuck clock), on top of the
/// wall cap of `Game::wait_until`. A day takes ~4.5 frames at speed 2.
const MAX_FRAMES_PER_DAY: u32 = 40;

/// Turns drawing off for its lifetime (back on when dropped, also on an early return).
pub struct DrawingOff;

impl DrawingOff {
    pub fn new() -> DrawingOff {
        av_view::view3_d_win::set_render_suppressed(true);
        DrawingOff
    }
}

impl Default for DrawingOff {
    fn default() -> Self {
        DrawingOff::new()
    }
}

impl Drop for DrawingOff {
    fn drop(&mut self) {
        av_view::view3_d_win::set_render_suppressed(false);
    }
}

/// What a run took: frames, wall time, sim days.
#[derive(Clone, Copy, Debug)]
pub struct RunStats {
    pub frames: u64,
    pub wall_ms: u128,
    pub days: i64,
}

impl RunStats {
    /// Wall milliseconds per 30 sim days.
    pub fn ms_per_month(&self) -> f64 {
        if self.days <= 0 { 0.0 } else { self.wall_ms as f64 * 30.0 / self.days as f64 }
    }
}

impl Game {
    /// Whether the time helpers draw while the time runs (default: no; `SC4E2E_DRAW=1` draws, or
    /// `set_draw_while_running`).
    pub fn draw_while_running(&self) -> bool {
        self.draw_on_run.get().unwrap_or_else(|| std::env::var_os("SC4E2E_DRAW").is_some_and(|v| v == "1"))
    }

    pub fn set_draw_while_running(&self, on: bool) {
        self.draw_on_run.set(Some(on));
    }

    /// Runs the simulation at the fastest speed until `done(date)` holds, then pauses. The budget
    /// is `max_days` sim days (an error past it).
    pub fn run_while(
        &self,
        what: &str,
        max_days: i64,
        mut done: impl FnMut(&Date) -> bool,
    ) -> Result<RunStats, String> {
        let d0 = self.date()?;
        let (f0, t0) = (self.frame_count(), Instant::now());
        self.note(format!("run until {what} from {d0:?}"));
        let _off = (!self.draw_while_running()).then(DrawingOff::new);
        let r = self.k.exec("SimSpeedFast");
        if r.status != 0 {
            return self.err(format!("SimSpeedFast: status {}", r.status));
        }
        let max_frames = (max_days.max(1) as u32).saturating_mul(MAX_FRAMES_PER_DAY);
        let res = self.wait_until(what, max_frames, |g| g.date().is_ok_and(|d| done(&d)));
        // Where the clock stopped tells a frozen simulation (date unchanged, or still paused)
        // from a slow one (the date moved, too little).
        let (reached, was_paused) = (self.date().ok(), self.paused());
        self.pause();
        drop(_off);
        if let Err(e) = res {
            let first = e.lines().next().unwrap_or_default();
            return self.err(format!(
                "{first}; the date went from {d0:?} to {reached:?}, paused when it stopped: {was_paused}"
            ));
        }
        let d1 = self.date()?;
        Ok(RunStats {
            frames: self.frame_count() - f0,
            wall_ms: t0.elapsed().as_millis(),
            days: d1.day_number - d0.day_number,
        })
    }

    /// Runs until the date is `date` or later (by day number), then pauses.
    pub fn run_until(&self, date: Date) -> Result<RunStats, String> {
        let now = self.date()?;
        self.run_while(&format!("{date:?}"), date.day_number - now.day_number + 2, |d| d.day_number >= date.day_number)
    }

    /// Runs `n` sim days, then pauses.
    pub fn run_days(&self, n: i64) -> Result<RunStats, String> {
        let d0 = self.date()?.day_number;
        self.run_while(&format!("{n} sim days"), n + 2, |d| d.day_number >= d0 + n)
    }

    /// Runs until `n` calendar month changes happened (the first day of the n-th next month),
    /// then pauses.
    pub fn run_months(&self, n: i64) -> Result<RunStats, String> {
        let m0 = self.date()?.month_index();
        self.run_while(&format!("{n} sim months"), 31 * n + 2, |d| d.month_index() >= m0 + n)
    }

    /// Runs `n` calendar months the way the original-game recordings run them
    /// (scenarios/evidence/original-weak/weak_probe.lua `popup_month`): for each month the fastest
    /// speed, the date read every second frame until the month changed, then a pause in which the
    /// advisor system makes two paused passes. Paused, the advisor system runs one pass per tick
    /// whose timer has at least 501 ms, and every paused frame moves the clock one step (10 s), so
    /// each paused frame is one pass; the advisors' poll days depend on how many passes ran.
    /// The advisor tick is handled before the frame's sim step: when the step of the month's last
    /// frame changed the day, the first paused frame is that new day's own pass, so one more paused
    /// frame is spent. Ends paused.
    pub fn run_months_with_paused_ends(&self, n: i64) -> Result<(), String> {
        const MAX_FRAMES_PER_MONTH: u32 = MAX_FRAMES_PER_DAY * 33;
        /// Paused advisor passes at each month end in the recordings.
        const PAUSED_PASSES: u32 = 2;
        let _off = (!self.draw_while_running()).then(DrawingOff::new);
        for _ in 0..n {
            let m0 = self.date()?.month_index();
            self.note("SimSpeedFast");
            let r = self.k.exec("SimSpeedFast");
            if r.status != 0 {
                return self.err(format!("SimSpeedFast: status {}", r.status));
            }
            let mut frames = 0;
            let last_frame_changed_day = loop {
                let mut changed = false;
                for _ in 0..2 {
                    let day = self.date()?.day_number;
                    self.frames(1);
                    changed = self.date()?.day_number != day;
                }
                frames += 2;
                if self.date()?.month_index() > m0 {
                    break changed;
                }
                if frames >= MAX_FRAMES_PER_MONTH {
                    self.pause();
                    return self.err(format!("the month after month index {m0} did not come in {frames} frames"));
                }
            };
            self.pause();
            self.frames(PAUSED_PASSES + u32::from(last_frame_changed_day));
        }
        Ok(())
    }
}
