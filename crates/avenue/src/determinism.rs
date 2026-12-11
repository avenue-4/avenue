//! Deterministic-mode city loads for the test kernel.
//! The switch is `framework::clock::set_deterministic`. The test harness (`av_test`) turns it on, and the game binary never does. With it on, every city loaded through the app (`LoadCity` and `RequestNewCity`) runs on the virtual clock and is taken over right after loading. From then on the simulator's `OnTick` runs one step per frame (`av_ui::simulator::Simulator::e2e_step`).

use av_iface::prelude::ctx;
use framework::clock;

use crate::app::Application;

/// `sc4e2e_scenario.c` `load_begin` (494): the virtual clock armed on a whole millisecond of SDL's
/// tick epoch, and every read inside the load advances kReadNs. None outside deterministic mode.
pub fn load_begin() -> Option<clock::StepGuard> {
    if !clock::deterministic() || !clock::is_virtual() {
        return None;
    }
    clock::arm_for_load();
    Some(clock::begin_step())
}

/// `sc4e2e_scenario.c` `load_end` (499): the load's step ends (`guard` dropped first); with a city
/// open, the takeover.
pub fn load_end(app: &Application, guard: Option<clock::StepGuard>) {
    let Some(g) = guard else { return };
    drop(g);
    if ctx().try_city().is_some() {
        takeover(app);
    }
}

/// Takes over a freshly loaded city so that its run is deterministic, in this order:
/// Turns off popups and the full-game pause on focus loss.
/// Sets the limit timer coefficients, sets simulation speed to 2, clears pauses, and restarts the simulator's timers (`Simulator::e2e_takeover`).
/// Reseeds every game RNG static with `0x5c4e2e` and resets the `rand()` state to 1.
/// Holds the automata off for the whole session by setting the automata manager's sim-speed-paused flag to 1
/// (0 when the test kernel lets them run, `av_ui::simulator::e2e::set_automata_running`).
/// Restarts the 24-hour clock's timer.
/// Moves the framework's tick counter to the next multiple of the idle interval (see [`av_base::Framework::e2e_align_tick_phase`]).
/// Then advances the clock by `kStepMs`.
pub fn takeover(app: &Application) {
    app.set_popup_dialogs_enabled(false);
    app.enable_full_game_pause_on_app_focus_loss(false);
    framework::random::takeover_reseed();
    framework::libc_rand::e2e_takeover_reset();
    if let Some(sim) = av_ui::simulator::Simulator::current() {
        sim.e2e_takeover();
    }
    av_ui::simulator::e2e::hold_automata();
    if let Some(c) = crate::twenty_four_hour_clock::TwentyFourHourClock::current() {
        c.e2e_restart_timer();
    }
    // Harness divergence (B0312, class (b)): the original leaves the idle phase to the boot's
    // frame count; the bank pins it so two runs of a case match.
    if let Some(fw) = ctx().try_fw() {
        fw.e2e_align_tick_phase();
    }
    clock::advance_ms(clock::STEP_MS);
}
