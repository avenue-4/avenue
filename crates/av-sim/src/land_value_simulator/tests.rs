use super::*;

/// The inline iterator walks x within the rectangle and stops at its end; the restart marks the end if the rectangle does not contain (0, 0).
#[test]
fn tract_iterator_walks_like_the_inline_code() {
    let mut it = TractIterator::new();
    it.set_extent(2, 2);
    it.reset();
    let mut seen = Vec::new();
    while let Some(p) = it.step() {
        seen.push(p);
    }
    assert_eq!(seen, vec![(0, 0), (1, 0), (0, 1), (1, 1)]);
    assert_eq!(it.state, 2);
    it.rect.x1 = 1;
    it.reset();
    assert_eq!(it.step(), None);
}

/// Starting a timer reads the millisecond tick counter once. The idle step of the land value, growth, commercial and demand simulators starts such a timer first thing and never reads it. The read still advances the deterministic clock, which sets the timing of every later idle slice in the step.
/// Step 4 of the city.canon scenario makes 143 clock reads (`SC4E2E_TRACE_STEP=4`: 12 timer starts in the growth developer's idle step, one each in the demand, land value and commercial idle steps). Without them this code made 128, and the demand census merged one month early (B0317).
#[test]
fn idle_rz_timer_start_is_one_clock_read() {
    framework::clock::install_virtual(0);
    let before = framework::clock::step_reads();
    let t0 = framework::clock::virtual_now().unwrap();
    {
        let _step = framework::clock::begin_step();
        super::idle_rz_timer_start();
    }
    assert_eq!(framework::clock::step_reads() - before, 1);
    assert_eq!(framework::clock::virtual_now().unwrap() - t0, framework::clock::READ_NS);
    framework::clock::uninstall_virtual();
}

/// Behaviour: before the simulator calibrates the limit timer (coefficient 1.0), an idle slice of
/// 4 ms gets a deadline 4 clock units after the clock read that starts it.
/// Why: `LandValueSimulator::DoIdle` builds its inline dynamic limit timer with a deadline of
/// `mach_absolute_time() + (float)ms * LimitTimer::sMillisecsToCyclesCoeff`, the process-wide
/// coefficient that starts at 1.0f and is only rewritten by the simulator's calibration (B0606).
#[test]
fn idle_slice_budget_uses_the_limit_timer_coefficient() {
    let _clock = crate::tests_limit_timer_clock::LimitTimerClock::install();
    let now = framework::clock::mach_absolute_time();
    let timer = super::DynamicLimitTimer::start(4, &super::TIMER_HISTORY_SLOPE);
    assert_eq!(timer.deadline.wrapping_sub(now), 4);
}
