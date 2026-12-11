/// A deadline stored as one u64, in `mach_absolute_time` units. Callers pass a pointer to it to the `WorkOn`* steps.
/// Start: `deadline = mach_absolute_time() + (u64)(ms_to_cycles_coeff * ms)`; a product of 2^63 or more is converted after subtracting 2^63 and gets the top bit.
/// `is_time_up`: `(i64)(deadline - mach_absolute_time()) < 0`. Time is up only once the clock is past the deadline, not when it is exactly on it. An earlier microsecond-budget version stopped at `elapsed >= budget`, one loop early whenever the virtual clock (0.1 ms per read) landed exactly on the deadline. That changed the reference city's step 57 to handle 37 traffic sources instead of 38.
/// The ms left: `(i64)(deadline - mach_absolute_time())` converted to f32, times the cycles-to-ms coefficient, truncated toward zero.
/// Every reading is one call to `mach_absolute_time` (`framework::clock`, which is virtual in the test kernel's deterministic mode).
#[derive(Debug, Clone, Copy)]
pub struct LimitTimer {
    deadline: u64,
}

impl LimitTimer {
    /// A deadline `ms` milliseconds from now: `sMillisecsToCyclesCoeff * ms` in f32 (`mulss`, as
    /// `DoDailySimulation`'s `coeff * 4.0f`), then the u64 conversion of the compiler (one read).
    pub fn start_ms(ms: f32) -> Self {
        let now = framework::clock::mach_absolute_time();
        let (_, m2c) = limit_timer_coeffs();
        let v = m2c * ms;
        let add = if v >= 9.223_372e18f32 {
            (cvtt64(v - 9.223_372e18f32).cast_unsigned()) ^ 0x8000_0000_0000_0000
        } else {
            cvtt64(v).cast_unsigned()
        };
        Self { deadline: now.wrapping_add(add) }
    }

    /// No deadline: `mach_absolute_time() + 0x7fffffffffffffff`, so the signed difference stays positive (one read).
    pub fn unlimited() -> Self {
        Self { deadline: framework::clock::mach_absolute_time().wrapping_add(0x7fff_ffff_ffff_ffff) }
    }

    /// `IsTimeUp`: the clock past the deadline (one read).
    pub fn is_time_up(&self) -> bool {
        (self.deadline.wrapping_sub(framework::clock::mach_absolute_time()).cast_signed()) < 0
    }

    /// The milliseconds left, `cvttss2si((float)(i64)(deadline - now) * sCyclesToMillisecsCoeff)`
    /// (one read; 0x80000000 when out of range, as the instruction).
    pub fn remaining_ms(&self) -> i32 {
        let left = self.deadline.wrapping_sub(framework::clock::mach_absolute_time()).cast_signed();
        let (c2m, _) = limit_timer_coeffs();
        let v = left.to_f32_lossy() * c2m;
        if v.is_nan() || !(-2.147_483_6e9f32..2.147_483_6e9f32).contains(&v) { i32::MIN } else { v.trunc_sat::<i32>() }
    }

    /// The deadline (`mach_absolute_time` units).
    pub fn deadline(&self) -> u64 {
        self.deadline
    }
}

use framework::cast::*;
use framework::x86::cvttss2si64 as cvtt64;

/// Calibrator that estimates CPU cycles per ms. The timer type does not exist in the framework yet, so the ratios and clock readings are passed in as arguments.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LimitTimerCalibrator {
    /// estimativa (f32: `cvtsd2ss` no construtor)
    pub estimate: f32,
    /// último `mach_absolute_time`
    pub last_mach_time: u64,
    /// último `GetTimerCycle`
    pub last_timer_cycle: u64,
    /// intervalo mínimo em ciclos do timer (1 s)
    pub min_interval_cycles: u64,
    /// 1000 / (ciclos por segundo)
    pub per_cycle: f32,
}

impl LimitTimerCalibrator {
    /// `ms_to_cpu` and `sec_to_timer` are the ratios the timer source returns.
    pub fn new(ms_to_cpu: f64, sec_to_timer: f64) -> Self {
        let cycles_per_sec = 1.0f64 / sec_to_timer;
        Self {
            estimate: ms_to_cpu.to_f32_lossy(),
            last_mach_time: 0,
            last_timer_cycle: 0,
            // cvttsd2si de 64 bits: fora da faixa dá 0x8000000000000000.
            min_interval_cycles: if cycles_per_sec.is_nan()
                || cycles_per_sec >= 9.223_372_036_854_776e18
                || cycles_per_sec < -9.223_372_036_854_776e18
            {
                0x8000_0000_0000_0000
            } else {
                (cycles_per_sec.trunc_sat::<i64>()).cast_unsigned()
            },
            per_cycle: (1000.0f64 / cycles_per_sec).to_f32_lossy(),
        }
    }

    /// `timer_cycle` is the timer's current cycle count and `mach_time` is `mach_absolute_time`. Once the interval has passed (unsigned comparison), mixes 10% of the new measurement with 90% of the previous one, in f32.
    pub fn tick(&mut self, timer_cycle: u64, mach_time: u64) {
        let cycle_delta = timer_cycle.wrapping_sub(self.last_timer_cycle);
        if cycle_delta <= self.min_interval_cycles {
            return;
        }
        let mach_delta = mach_time.wrapping_sub(self.last_mach_time).cast_signed();
        if mach_delta > 0 {
            let ms_sample = (cycle_delta.cast_signed().to_f32_lossy()) / (mach_delta.to_f32_lossy()) * self.per_cycle;
            self.estimate = ms_sample * 0.1f32 + self.estimate * 0.9f32;
        }
        self.last_timer_cycle = timer_cycle;
        self.last_mach_time = mach_time;
    }
}

use std::sync::atomic::{AtomicU32, Ordering};

/// Both coefficients are stored as f32 bit patterns, and both start at 1.0.
static CYCLES_TO_MILLISECS_COEFF: AtomicU32 = AtomicU32::new(CYCLES_TO_MS_INIT);
static MILLISECS_TO_CYCLES_COEFF: AtomicU32 = AtomicU32::new(MS_TO_CYCLES_INIT);
/// Initial value of the cycles-to-milliseconds coefficient: 1.0f.
const CYCLES_TO_MS_INIT: u32 = 0x3f80_0000;
/// Initial value of the ms-to-cycles coefficient: 1.0f.
const MS_TO_CYCLES_INIT: u32 = 0x3f80_0000;

/// Reads the two process-wide coefficients the limit timer uses (cycles-to-ms and ms-to-cycles).
pub fn limit_timer_coeffs() -> (f32, f32) {
    (
        f32::from_bits(CYCLES_TO_MILLISECS_COEFF.load(Ordering::Relaxed)),
        f32::from_bits(MILLISECS_TO_CYCLES_COEFF.load(Ordering::Relaxed)),
    )
}

/// Restores both coefficients to their initial values (1.0). For tests: the coefficients are process globals and every simulator built writes them, so a test that reads the initial values restores them first.
pub fn reset_limit_timer_coeffs() {
    CYCLES_TO_MILLISECS_COEFF.store(CYCLES_TO_MS_INIT, Ordering::Relaxed);
    MILLISECS_TO_CYCLES_COEFF.store(MS_TO_CYCLES_INIT, Ordering::Relaxed);
}

/// Stores both coefficients; the simulator does this after calibration.
pub fn set_limit_timer_coeffs(c2m: f32, m2c: f32) {
    CYCLES_TO_MILLISECS_COEFF.store(c2m.to_bits(), Ordering::Relaxed);
    MILLISECS_TO_CYCLES_COEFF.store(m2c.to_bits(), Ordering::Relaxed);
}

/// Limit timer checked against the virtual clock (1 ms = `ms_to_mach(1)` units, as the deterministic takeover sets the coefficients). `is_time_up` is false while the clock is exactly on the deadline, and the ms left is the signed difference times the cycles-to-ms coefficient, truncated.
#[cfg(test)]
mod tests_deadline {
    use super::*;

    /// The coefficients are process globals, so the tests that set and reset them take turns.
    fn with_clock(f: impl FnOnce()) {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        framework::clock::install_virtual(1000);
        let m2c = framework::clock::ms_to_mach(1).to_f32_lossy();
        set_limit_timer_coeffs(1.0f32 / m2c, m2c);
        f();
        reset_limit_timer_coeffs();
        framework::clock::uninstall_virtual();
    }

    #[test]
    fn time_is_up_only_past_the_deadline() {
        with_clock(|| {
            let t = LimitTimer::start_ms(4.0);
            framework::clock::advance_units(framework::clock::ms_to_mach(4));
            assert!(!t.is_time_up(), "on the deadline: the original goes on (js not taken)");
            framework::clock::advance_units(1);
            assert!(t.is_time_up(), "one unit past the deadline");
        });
    }

    #[test]
    fn remaining_ms_is_the_truncated_difference() {
        with_clock(|| {
            let t = LimitTimer::start_ms(4.0);
            framework::clock::advance_units(framework::clock::ms_to_mach(1) / 2 * 3);
            assert_eq!(t.remaining_ms(), 2, "2.5 ms left truncates to 2");
            framework::clock::advance_units(framework::clock::ms_to_mach(3));
            assert_eq!(t.remaining_ms(), 0, "-0.5 ms truncates toward zero");
        });
    }

    #[test]
    fn unlimited_never_runs_out() {
        with_clock(|| {
            let t = LimitTimer::unlimited();
            framework::clock::advance_ms(1_000_000);
            assert!(!t.is_time_up());
        });
    }
}
