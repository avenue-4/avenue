//! [`LayerTimer`] counts milliseconds from `SDL_GetTicks`. The fire and toxic spill updates run only when the elapsed time reaches their next update time, so the elapsed time must never go backwards.

use super::LayerTimer;

/// A virtual `SDL_GetTicks` on this test's thread, removed when the test ends.
struct VirtualClock;

impl VirtualClock {
    fn at(ms: u32) -> Self {
        framework::clock::install_virtual(ms);
        VirtualClock
    }
}

impl Drop for VirtualClock {
    fn drop(&mut self) {
        framework::clock::uninstall_virtual();
    }
}

/// Unit 4 is milliseconds from `SDL_GetTicks` since `Start`.
#[test]
fn a_running_timer_counts_sdl_ticks_in_milliseconds() {
    let _c = VirtualClock::at(5_000);
    let mut t = LayerTimer::new(4);
    t.start();
    framework::clock::advance_ms(1_500);
    assert_eq!(t.elapsed(), 1_500);
    assert_eq!(t.elapsed_f32(), 1_500.0);
}

/// The regression behind the fires that never went out (task-850): the sound pump drops a host
/// stall from the sound clock (`sound::clock::skip_stall`, which exists only in Avenue).
/// The game's timer reads the system tick counter, which knows nothing of it, so the fire's
/// elapsed time keeps going forward and its next update (once elapsed reaches the threshold) comes.
#[test]
fn a_sound_stall_skip_does_not_move_the_timer_back() {
    let _c = VirtualClock::at(10_000);
    let mut t = LayerTimer::new(4);
    t.start();
    framework::clock::advance_ms(20_000);
    let before = t.elapsed();
    sound::clock::skip_stall(19_000);
    framework::clock::advance_ms(33);
    assert_eq!(before, 20_000);
    assert_eq!(t.elapsed(), 20_033, "the elapsed time went back after a sound stall skip");
}

/// `Stop` adds the running interval to the accumulated time and the clock stops counting; `Reset` zeroes both.
#[test]
fn stop_accumulates_and_reset_zeroes() {
    let _c = VirtualClock::at(0);
    let mut t = LayerTimer::new(4);
    t.start();
    framework::clock::advance_ms(250);
    t.stop();
    framework::clock::advance_ms(1_000);
    assert!(!t.is_running());
    assert_eq!(t.elapsed(), 250);
    t.start();
    framework::clock::advance_ms(100);
    assert_eq!(t.elapsed(), 350);
    t.reset();
    assert_eq!(t.elapsed(), 0);
}

/// `GetElapsedTime()`: unit 3 is the milliseconds times 1000 (cut to 32 bits), other units than 3 and 4 give 0; the float version divides by 1000 for unit 5.
#[test]
fn the_units_scale_the_elapsed_time() {
    let _c = VirtualClock::at(0);
    let mut us = LayerTimer::new(3);
    let mut s = LayerTimer::new(5);
    let mut other = LayerTimer::new(7);
    us.start();
    s.start();
    other.start();
    framework::clock::advance_ms(2_000);
    assert_eq!(us.elapsed(), 2_000_000);
    assert_eq!(s.elapsed(), 0);
    assert_eq!(s.elapsed_f32(), 2.0);
    assert_eq!(other.elapsed(), 0);
}
