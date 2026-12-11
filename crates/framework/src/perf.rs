//! This module exists only in Avenue, with no counterpart in the original game: it holds named
//! phase timers for the frame log (`AVENUE_FRAME_LOG`).
//! The timers are global atomics, so any thread can add to them; `span` costs one `OnceLock` read
//! when the log is off.
//! It is used to find where a frame's milliseconds go before deciding what to move off the game
//! thread (multithread plan, W0).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

/// The phases of a frame that are timed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Phase {
    /// The simulator's slice inside `OnTick`.
    SimSlice,
    /// The av_win manager painting the windows into the UI surface.
    UiPaint,
    /// The 3D scene walk.
    Walk3d,
    /// The graphics driver executing one frame's commands (`Renderer::submit`).
    DriverSubmit,
    /// The frame path's stage step.
    Stage,
    /// The frame path's commit step.
    Commit,
    /// The animation tick (vehicles, pedestrians) run from the 3D view's paint.
    AnimTick,
}

/// Number of [`Phase`]s.
pub const PHASES: usize = 7;

/// Names in [`Phase`] order, for the log line.
pub const NAMES: [&str; PHASES] = ["sim-slice", "ui-paint", "walk3d", "driver-submit", "stage", "commit", "anim-tick"];

static NS: [AtomicU64; PHASES] = [const { AtomicU64::new(0) }; PHASES];
static COUNT: [AtomicU32; PHASES] = [const { AtomicU32::new(0) }; PHASES];

/// True when `AVENUE_FRAME_LOG` is set (read once).
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("AVENUE_FRAME_LOG").is_some())
}

/// True when `AVENUE_FRAME_LOG=2`: also one `paint-list` line per frame with the painted windows.
pub fn paint_list_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("AVENUE_FRAME_LOG").is_ok_and(|v| v == "2"))
}

/// Adds the time until it is dropped to its phase.
pub struct Span(Option<(Phase, Instant)>);

/// Starts timing `phase`; inert unless [`enabled`].
#[must_use = "the span measures until it is dropped"]
pub fn span(phase: Phase) -> Span {
    Span(enabled().then(|| (phase, Instant::now())))
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some((phase, t0)) = self.0 {
            let ns = u64::try_from(t0.elapsed().as_nanos()).unwrap_or(u64::MAX);
            NS[phase as usize].fetch_add(ns, Ordering::Relaxed);
            COUNT[phase as usize].fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Returns `(total ns, span count)` per phase since the last call and resets them.
pub fn take() -> [(u64, u32); PHASES] {
    std::array::from_fn(|i| (NS[i].swap(0, Ordering::Relaxed), COUNT[i].swap(0, Ordering::Relaxed)))
}

/// One painted window, keyed by its id and absolute area `[left, top, right, bottom]`.
type PaintKey = (u32, [i32; 4]);

static PAINTS: std::sync::Mutex<Vec<(PaintKey, u32)>> = std::sync::Mutex::new(Vec::new());

/// Records that a window's `Paint` ran; inert unless [`enabled`]. Diagnostic only, for finding windows that repaint every frame with nothing changed.
pub fn note_paint(id: u32, area: [i32; 4]) {
    if !enabled() {
        return;
    }
    let mut v = PAINTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    match v.iter_mut().find(|(k, _)| *k == (id, area)) {
        Some((_, n)) => *n += 1,
        None => v.push(((id, area), 1)),
    }
}

/// Returns the windows painted since the last call with their paint counts, most painted first, and
/// resets the tally.
pub fn take_paints() -> Vec<(u32, [i32; 4], u32)> {
    let mut v = std::mem::take(&mut *PAINTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    v.sort_by_key(|e| std::cmp::Reverse(e.1));
    v.into_iter().map(|((id, a), n)| (id, a, n)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The timers and the paint tally are process-wide, so the tests that read them run one at a
    /// time even when the harness runs tests in parallel.
    static GLOBALS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        GLOBALS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A span adds to its own phase and `take` resets it; the accumulation is the same whether or
    /// not the log is on, so the test adds directly.
    #[test]
    fn take_resets_and_accumulates() {
        let _serial = serial();
        let _ = take();
        NS[Phase::Commit as usize].fetch_add(5, Ordering::Relaxed);
        COUNT[Phase::Commit as usize].fetch_add(1, Ordering::Relaxed);
        let t = take();
        assert_eq!(t[Phase::Commit as usize], (5, 1));
        assert_eq!(take()[Phase::Commit as usize], (0, 0));
    }

    /// The phases index the timer arrays in declaration order and `NAMES` labels them in that order.
    #[test]
    fn phase_indices_match_names() {
        let phases = [
            Phase::SimSlice,
            Phase::UiPaint,
            Phase::Walk3d,
            Phase::DriverSubmit,
            Phase::Stage,
            Phase::Commit,
            Phase::AnimTick,
        ];
        assert_eq!(phases.len(), PHASES);
        assert_eq!(NAMES.len(), PHASES);
        for (i, p) in phases.iter().enumerate() {
            assert_eq!(*p as usize, i);
        }
        assert_eq!(NAMES[Phase::SimSlice as usize], "sim-slice");
        assert_eq!(NAMES[Phase::DriverSubmit as usize], "driver-submit");
        assert_eq!(NAMES[Phase::AnimTick as usize], "anim-tick");
    }

    /// A live span adds at least the time it was alive to its own phase and counts once; the
    /// other phases are untouched.
    #[test]
    fn live_span_adds_elapsed_time_to_its_phase() {
        let _serial = serial();
        let _ = take();
        drop(Span(Some((Phase::Walk3d, Instant::now()))));
        assert_eq!(take()[Phase::Walk3d as usize].1, 1);
        let started = Instant::now();
        let span = Span(Some((Phase::Stage, started)));
        std::thread::sleep(std::time::Duration::from_millis(2));
        drop(span);
        let t = take();
        assert_eq!(t[Phase::Stage as usize].1, 1);
        assert!(t[Phase::Stage as usize].0 >= 2_000_000, "{:?}", t[Phase::Stage as usize]);
        for (i, e) in t.iter().enumerate() {
            if i != Phase::Stage as usize {
                assert_eq!(*e, (0, 0), "phase {}", NAMES[i]);
            }
        }
    }

    /// An inert span (the log is off) records nothing when dropped.
    #[test]
    fn inert_span_records_nothing() {
        let _serial = serial();
        let _ = take();
        drop(Span(None));
        assert_eq!(take(), [(0, 0); PHASES]);
    }

    /// `span` is live exactly when the log is enabled, and a dropped span counts only then.
    #[test]
    fn span_follows_enabled() {
        let _serial = serial();
        let _ = take();
        let s = span(Phase::UiPaint);
        assert_eq!(s.0.is_some(), enabled());
        assert_eq!(s.0.map(|(p, _)| p), enabled().then_some(Phase::UiPaint));
        drop(s);
        assert_eq!(take()[Phase::UiPaint as usize].1, u32::from(enabled()));
        // The paint list is a finer level of the same log.
        if paint_list_enabled() {
            assert!(enabled());
        }
    }

    /// Spans dropped on several threads at once all land in the same totals.
    #[test]
    fn spans_accumulate_across_threads() {
        let _serial = serial();
        let _ = take();
        std::thread::scope(|sc| {
            for _ in 0..4 {
                sc.spawn(|| {
                    for _ in 0..25 {
                        drop(Span(Some((Phase::AnimTick, Instant::now()))));
                    }
                });
            }
        });
        assert_eq!(take()[Phase::AnimTick as usize].1, 100);
        assert_eq!(take()[Phase::AnimTick as usize], (0, 0));
    }

    /// `take_paints` returns the tally most-painted first (ties keep their recording order) and
    /// empties it.
    #[test]
    fn take_paints_sorts_by_count_and_resets() {
        let _serial = serial();
        let _ = take_paints();
        {
            let mut v = PAINTS.lock().unwrap();
            v.push(((1, [0, 0, 10, 10]), 2));
            v.push(((2, [5, 5, 6, 6]), 5));
            v.push(((3, [0, 0, 1, 1]), 2));
            v.push(((4, [1, 2, 3, 4]), 1));
        }
        let got = take_paints();
        assert_eq!(got, vec![(2, [5, 5, 6, 6], 5), (1, [0, 0, 10, 10], 2), (3, [0, 0, 1, 1], 2), (4, [1, 2, 3, 4], 1)]);
        assert!(take_paints().is_empty());
    }

    /// `note_paint` tallies repeated paints of the same window and area into one entry, but only
    /// while the log is enabled; otherwise it records nothing.
    #[test]
    fn note_paint_tallies_only_when_enabled() {
        let _serial = serial();
        let _ = take_paints();
        note_paint(7, [0, 0, 4, 4]);
        note_paint(7, [0, 0, 4, 4]);
        note_paint(7, [0, 0, 4, 5]);
        let got = take_paints();
        if enabled() {
            assert_eq!(got, vec![(7, [0, 0, 4, 4], 2), (7, [0, 0, 4, 5], 1)]);
        } else {
            assert!(got.is_empty());
        }
    }
}
