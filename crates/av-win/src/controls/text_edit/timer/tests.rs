use super::*;
use std::rc::Rc;

thread_local! {
    static NOW: Cell<u32> = const { Cell::new(0) };
}

#[test]
fn stopwatch_semantics_of_the_binary() {
    crate::rz::set_clock(Some(Rc::new(|| NOW.with(std::cell::Cell::get))));
    let t = Timer::new(units::MILLISECONDS);
    assert!(!t.is_timer_running());
    // Started at tick 0: reads as stopped (start == 0).
    t.restart();
    assert!(!t.is_timer_running());
    NOW.with(|n| n.set(1000));
    t.restart();
    assert!(t.is_timer_running());
    NOW.with(|n| n.set(1250));
    assert_eq!(t.get_elapsed_time(), 250);
    t.stop();
    NOW.with(|n| n.set(5000));
    assert_eq!(t.get_elapsed_time(), 250);
    t.start();
    NOW.with(|n| n.set(5100));
    assert_eq!(t.get_elapsed_time(), 350);
    t.set_units(units::SECONDS);
    assert_eq!(t.get_elapsed_time(), 0);
    t.restart();
    NOW.with(|n| n.set(7100));
    assert_eq!(t.get_elapsed_time(), 2);
    t.set_units(units::MICROSECONDS);
    t.restart();
    NOW.with(|n| n.set(7103));
    assert_eq!(t.get_elapsed_time(), 3000);
    t.set_units(2);
    t.restart();
    NOW.with(|n| n.set(9000));
    assert_eq!(t.get_elapsed_time(), 0);
    t.reset();
    assert!(!t.is_timer_running());
    crate::rz::set_clock(None);
}
