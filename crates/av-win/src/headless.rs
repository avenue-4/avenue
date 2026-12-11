//! Used only in Avenue, to stop headless runs (the test kernel) from hanging.
//!
//! Nested loops of the game (the delay window used by `GameDelay`, the `GameDelay` loop in
//! `WinWaitForWindow`, message boxes and any other modal dialog) keep pumping until their clock
//! moves or a click ends them. With a fake clock that only moves per outer frame, or with nobody to
//! click, they spin forever. Three pieces:
//!
//! - [`VirtualClock`]: the clock closure installed with `rz::set_clock`. Outside a modal loop it
//!   only moves when the kernel calls [`VirtualClock::advance`]; inside one (`WindowManager::is_modal`)
//!   every read advances it by `nested_step_ms`, so timed loops (`GameDelay`) end. It counts the
//!   reads made inside the current modal and panics with the modal window's id once the budget is
//!   spent (a loop nothing will end: a message box, `WaitForWindow` on a window that never comes),
//!   or at once under [`ModalPolicy::FailOnOpen`].
//! - [`ModalWatchdog::check`]: per frame, fails when a modal window is open between frames (should
//!   not happen; a modal returns before the frame).
//! - [`WallWatchdog`]: a timer thread for loops that read no hooked clock (`MoveCursorToPosition`'s
//!   wall-clock Delay): when not fed within its budget it prints the case label and the last note
//!   and ends the process (another thread cannot be unwound); the kernel's parent respawns.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::services;
use framework::cast::*;

/// What to do when a modal window opens headless.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModalPolicy {
    /// Let it run with the clock advancing per read; fail when it lasts more
    /// than `max_nested_reads` clock reads.
    Budget,
    /// Fail at the first clock read inside any modal window.
    FailOnOpen,
}

/// The modal window on top, as text for a failure message.
pub fn modal_description() -> Option<String> {
    let wm = services::wm()?;
    let w = wm.get_modal_win()?;
    Some(format!("modal window id {:#010x} (nest {})", w.get_id(), wm.get_modal_nest_count()))
}

fn modal_nest() -> u32 {
    services::wm().map_or(0, |wm| wm.get_modal_nest_count())
}

/// The kernel's fake clock (see the module doc). The time itself is the platform clock's
/// virtual one on this thread (`framework::clock`, task K8): this type installs it and adds the
/// modal-loop policy as its per-read hook, so every reader (`SDL_GetTicks`, `mach_absolute_time`)
/// sees the same time.
pub struct VirtualClock {
    nested_step_ms: u32,
    max_nested_reads: u64,
    policy: ModalPolicy,
    nested_reads: Cell<u64>,
    /// Test seam: the modal nest count (default: `WM()`'s).
    nest: Box<dyn Fn() -> u32>,
}

impl VirtualClock {
    /// A clock at `start_ms`; inside a modal loop each read adds
    /// `nested_step_ms`, at most `max_nested_reads` reads per modal.
    pub fn new(start_ms: u32, nested_step_ms: u32, max_nested_reads: u64, policy: ModalPolicy) -> Rc<Self> {
        Self::with_nest(start_ms, nested_step_ms, max_nested_reads, policy, Box::new(modal_nest))
    }

    /// `new` with the modal nest count read from `nest` (tests). Installs the virtual platform
    /// clock on this thread at `start_ms`.
    pub fn with_nest(
        start_ms: u32,
        nested_step_ms: u32,
        max_nested_reads: u64,
        policy: ModalPolicy,
        nest: Box<dyn Fn() -> u32>,
    ) -> Rc<Self> {
        framework::clock::install_virtual(start_ms);
        let c = Rc::new(Self { nested_step_ms, max_nested_reads, policy, nested_reads: Cell::new(0), nest });
        c.install();
        c
    }

    /// Makes the modal policy the platform clock's per-read hook (done by the constructor). `clock()` (`rz::clock_ms`,
    /// the fades) is the platform's: CPU time, or 0 in deterministic mode as under the e2e dylib
    /// (av_e2e.c `my_clock` 186).
    pub fn install(self: &Rc<Self>) {
        let c = Rc::downgrade(self);
        framework::clock::set_read_hook(Some(Rc::new(move || c.upgrade().map_or(0, |c| c.on_read()))));
    }

    /// Removes the hook and the virtual clock (back to the real one on this thread).
    pub fn uninstall() {
        framework::clock::set_read_hook(None);
        framework::clock::uninstall_virtual();
    }

    /// One outer frame's worth of time.
    pub fn advance(&self, ms: u32) {
        framework::clock::advance_ms(u64::from(ms));
    }

    /// The current time in SDL milliseconds, without a read.
    pub fn now(&self) -> u32 {
        framework::clock::virtual_now()
            .map_or(0, |n| ((n - framework::clock::VIRTUAL_SDL_START) / framework::clock::NS_PER_MS).trunc::<u32>())
    }

    /// A clock read (`SDL_GetTicks` of the platform clock).
    pub fn read(&self) -> u32 {
        framework::clock::sdl_get_ticks()
    }

    /// The per-read hook: outside a modal loop nothing; inside one, count the read against the
    /// budget and advance `nested_step_ms`.
    fn on_read(&self) -> u64 {
        // The watchdog fails a case once: while that panic unwinds, the modal windows being dropped
        // read the clock again, and a second panic in a destructor aborts the process (SIGABRT).
        // Plumbing of the headless harness; the original has no watchdog.
        if std::thread::panicking() {
            return 0;
        }
        if (self.nest)() == 0 {
            self.nested_reads.set(0);
            return 0;
        }
        let n = self.nested_reads.get() + 1;
        self.nested_reads.set(n);
        let what = || modal_description().unwrap_or_else(|| "modal loop".to_string());
        assert!(self.policy != ModalPolicy::FailOnOpen, "headless watchdog: a modal window opened: {}", what());
        assert!(
            n <= self.max_nested_reads,
            "headless watchdog: {} still running after {} clock reads ({} ms of virtual time): nothing ends it headless",
            what(),
            n - 1,
            (n - 1) * u64::from(self.nested_step_ms)
        );
        u64::from(self.nested_step_ms) * framework::clock::NS_PER_MS
    }
}

/// Per-frame check between frames.
pub struct ModalWatchdog;

impl ModalWatchdog {
    /// Panics when a modal window is open at a frame boundary.
    pub fn check(frame: u64) {
        if std::thread::panicking() {
            return;
        }
        if let Some(d) = modal_description() {
            panic!("headless watchdog: {d} open at frame {frame}");
        }
    }
}

enum Msg {
    Feed(String),
    Stop,
}

/// A timer thread that ends the process when not fed in time.
pub struct WallWatchdog {
    tx: Sender<Msg>,
    handle: Option<JoinHandle<()>>,
    last: Arc<Mutex<String>>,
}

/// The process exit code of an expired watchdog (as `timeout`'s).
pub const WATCHDOG_EXIT_CODE: i32 = 124;

impl WallWatchdog {
    /// Starts the thread: `label` names the case; when `budget` passes
    /// without a `feed`, prints the label and the last note to stderr and
    /// exits with [`WATCHDOG_EXIT_CODE`].
    pub fn start(label: &str, budget: Duration) -> Self {
        Self::start_with(
            label,
            budget,
            Box::new(|msg: String| {
                eprintln!("{msg}");
                std::process::exit(WATCHDOG_EXIT_CODE);
            }),
        )
    }

    /// `start` with another action on expiry (tests).
    pub fn start_with(label: &str, budget: Duration, on_expire: Box<dyn FnOnce(String) + Send>) -> Self {
        let (tx, rx) = mpsc::channel::<Msg>();
        let last = Arc::new(Mutex::new(String::from("started")));
        let (label, last2) = (label.to_string(), last.clone());
        let handle = std::thread::Builder::new()
            .name("headless-watchdog".into())
            .spawn(move || {
                loop {
                    match rx.recv_timeout(budget) {
                        Ok(Msg::Feed(note)) => *last2.lock().unwrap() = note,
                        Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                        Err(RecvTimeoutError::Timeout) => {
                            let note = last2.lock().unwrap().clone();
                            on_expire(format!(
                                "headless watchdog: case {label:?} made no progress for {budget:?}; last: {note}"
                            ));
                            return;
                        }
                    }
                }
            })
            .expect("watchdog thread");
        Self { tx, handle: Some(handle), last }
    }

    /// Progress: restarts the budget, `note` is what the expiry prints.
    pub fn feed(&self, note: impl Into<String>) {
        let _ = self.tx.send(Msg::Feed(note.into()));
    }

    /// The last note the thread received.
    pub fn last_note(&self) -> String {
        self.last.lock().unwrap().clone()
    }
}

impl Drop for WallWatchdog {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests;
