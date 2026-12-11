//! The advisor head of the situation window: an advisor image window animated by its own paint timer rather than the animation tick manager.
//! The base lives in the `Advisors` crate (`av_advisors::advisor_ui_image_win_proc`), above this one. This type builds it through the advisor statics slot of the services table (`ctx().advisor_ui_image_win_proc_statics()`) and uses it through [`AdvisorUIImageWinProcInterface`]. Rather than deriving from the base, this type holds the base's `Rc`.

use std::cell::Cell;
use std::rc::Rc;

use av_iface::WinInterface;
use av_iface::advisors_api::AdvisorUIImageWinProcInterface;
use av_iface::prelude::ctx;
use framework::cast::*;

/// Milliseconds since SDL initialisation, as a 32-bit value.
/// Reads the platform clock (`framework::clock`, which is virtual under the test kernel's deterministic mode).
pub fn sdl_get_ticks() -> u32 {
    framework::clock::sdl_get_ticks()
}

/// Timer state: the units, the tick of the last start (0 means stopped), and the milliseconds accumulated by stops.
/// Dropping the timer does nothing extra.
pub struct Timer {
    units: u32,
    start: Cell<u64>,
    elapsed: Cell<u64>,
}

impl Timer {
    /// Starts stopped, with the start tick and accumulated time zeroed.
    pub fn new(units: u32) -> Self {
        Self { units, start: Cell::new(0), elapsed: Cell::new(0) }
    }

    /// Records the current tick as the start time.
    pub fn start(&self) {
        self.start.set(u64::from(sdl_get_ticks()));
    }

    /// If running, adds the ticks elapsed since the start to the accumulated time (64-bit wrapping) and marks the timer stopped.
    pub fn stop(&self) {
        if self.start.get() == 0 {
            return;
        }
        let now = u64::from(sdl_get_ticks());
        self.elapsed.set(self.elapsed.get().wrapping_add(now.wrapping_sub(self.start.get())));
        self.start.set(0);
    }

    /// Records the current tick as the start time, clears the accumulated time, and returns the tick.
    pub fn restart(&self) -> u32 {
        let now = sdl_get_ticks();
        self.start.set(u64::from(now));
        self.elapsed.set(0);
        now
    }

    /// Writes the elapsed time in the timer's units: the accumulated time plus, while running, the ticks since start (64-bit wrapping).
    /// Conversion by unit: 3 `x * 1000`; 4 milliseconds (u64 -> double -> float); 5 `x / 1000`; 6 `x / 60000` (u64 -> float in single precision first). Any other unit gives 0.
    pub fn get_elapsed_time_f32(&self, out: &mut f32) {
        let mut v = self.elapsed.get();
        if self.start.get() != 0 {
            let now = u64::from(sdl_get_ticks());
            v = v.wrapping_sub(self.start.get()).wrapping_add(now);
        }
        *out = match self.units {
            3 => v.to_f32_lossy() * 1000.0,
            4 => v.to_f64_lossy().to_f32_lossy(),
            5 => v.to_f32_lossy() / 1000.0,
            6 => v.to_f32_lossy() / 60000.0,
            _ => 0.0,
        };
    }
}

/// Milliseconds `do_paint` waits between animation ticks.
pub const PAINT_TICK_MS: f32 = 25.0;
/// Units of the paint timer: milliseconds.
pub const TIMER_UNITS_MS: u32 = 4;

/// The advisor base part and the paint timer.
/// Dropping this type drops the timer, then the base. The base is released once its last `Rc` goes away.
pub struct SituationUIImageWinProc {
    /// The advisor UI image window proc part, held as `AdvisorUIImageWinProcInterface`.
    pub base: Rc<dyn AdvisorUIImageWinProcInterface>,
    /// A timer.
    pub timer: Timer,
}

impl SituationUIImageWinProc {
    /// Builds the type for the given advisor: the base is built with that advisor through the advisor statics slot of the services table (`Advisors`), and the paint timer is created in milliseconds.
    pub fn new(advisor: i32) -> Self {
        Self::with_base(ctx().advisor_ui_image_win_proc_statics().new(advisor))
    }

    /// Builds this type around an already-constructed base.
    pub fn with_base(base: Rc<dyn AdvisorUIImageWinProcInterface>) -> Self {
        Self { base, timer: Timer::new(TIMER_UNITS_MS) }
    }

    /// Initialises once: returns true if already initialised.
    /// Otherwise replaces the stored window (taking a new reference and releasing the old one) and delegates to the base's init. The base's init repeats the same check and swap as a no-op, so calling the base's init alone gives the same state and result. The initialised flag and window are not reachable through the base's interface.
    pub fn init(&self, win: Option<&Rc<dyn WinInterface>>) -> bool {
        self.base.init(win)
    }

    /// Sets the enabled flag. If the flag does not change, nothing happens.
    /// Otherwise the paint timer starts when enabling or stops when disabling, and models are loaded with the same flag. Unlike the base's enable, no animation tick manager is involved.
    pub fn enable(&self, on: bool) {
        if self.base.enabled() == on {
            return;
        }
        self.base.set_enabled(on);
        if on {
            self.timer.start();
        } else {
            self.timer.stop();
        }
        self.base.load_models(on);
    }

    /// Forces the advisor mood. Not overridden here, so the base's implementation is used.
    pub fn force_mood(&self, mood: i32) {
        self.base.force_mood(mood);
    }

    /// Reads the paint timer's elapsed milliseconds. If under 25 (or NaN), only the base's paint runs.
    /// Otherwise stops the timer, runs an animation tick with the elapsed time, runs the base's paint, and restarts the timer.
    pub fn do_paint(&self) {
        let mut t = 0.0f32;
        self.timer.get_elapsed_time_f32(&mut t);
        if !(t >= PAINT_TICK_MS) {
            self.base.do_paint();
            return;
        }
        self.timer.stop();
        self.base.do_animation_tick(t);
        self.base.do_paint();
        self.timer.restart();
    }
}

impl av_win::win::WinProcInterface for SituationUIImageWinProc {
    /// Not overridden here, so the base's implementation is used.
    fn query_interface(&self, iid: u32) -> bool {
        av_win::win::WinProcInterface::query_interface(&*self.base, iid)
    }
    /// Not overridden here, so the base's message handling is used. Its paint and enable calls are virtual, so they dispatch to this type's paint and enable.
    fn do_win_proc_message(&self, win: &dyn WinInterface, msg: &mut av_win::message::Message) -> bool {
        self.base.do_win_proc_message_with(win, msg, &|| self.do_paint(), &|on| self.enable(on))
    }
}
