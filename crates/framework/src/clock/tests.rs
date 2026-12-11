use super::*;

#[test]
fn virtual_clock_is_frozen_outside_a_step() {
    install_virtual(1000);
    let a = mach_absolute_time();
    let b = mach_absolute_time();
    assert_eq!(a, b);
    assert_eq!(sdl_get_ticks(), 1000);
    assert_eq!(mach_timebase_info(), (1, 1));
    assert_eq!(sdl_get_performance_frequency(), 1_000_000_000);
    uninstall_virtual();
}

/// av_e2e.c `my_mach_absolute_time` (152): inside a step each read advances kReadNs and
/// returns the new value.
#[test]
fn each_read_inside_a_step_advances_read_ns() {
    install_virtual(0);
    let t0 = virtual_now().unwrap();
    {
        let _g = begin_step();
        assert_eq!(mach_absolute_time(), t0 + READ_NS);
        assert_eq!(mach_absolute_time(), t0 + 2 * READ_NS);
        // SDL_GetTicks is a read too: 3 reads = 0.3 ms -> still tick 0.
        assert_eq!(sdl_get_ticks(), 0);
        for _ in 0..7 {
            mach_absolute_time();
        }
        // 10 reads = 1 ms.
        assert_eq!(virtual_now().unwrap(), t0 + NS_PER_MS);
        assert_eq!(sdl_get_ticks(), 1);
    }
    assert_eq!(step_reads(), 11);
    let t = mach_absolute_time();
    assert_eq!(mach_absolute_time(), t);
    uninstall_virtual();
}

/// `vclock_arm` (`sc4e2e_scenario.c` 487): the next whole millisecond of the tick epoch.
#[test]
fn arm_moves_to_the_next_whole_millisecond() {
    install_virtual(5);
    arm_for_load();
    assert_eq!(virtual_now().unwrap(), VIRTUAL_SDL_START + 6 * NS_PER_MS);
    {
        let _g = begin_step();
        mach_absolute_time();
        mach_absolute_time();
        mach_absolute_time();
    }
    arm_for_load();
    assert_eq!(virtual_now().unwrap(), VIRTUAL_SDL_START + 7 * NS_PER_MS);
    advance_ms(STEP_MS);
    assert_eq!(u64::from(sdl_get_ticks()), 7 + STEP_MS);
    uninstall_virtual();
}

/// A wait outside a step: each read advances `READ_NS` (10 reads = 1 ms of SDL ticks), the
/// reads are not step reads, and the clock freezes again once the guard is gone.
#[test]
fn each_read_inside_a_wait_advances_read_ns() {
    install_virtual(100);
    let reads = step_reads();
    {
        let _w = begin_wait();
        let t0 = sdl_get_ticks();
        let mut n = 1;
        loop {
            n += 1;
            if sdl_get_ticks().wrapping_sub(t0) >= 50 {
                break;
            }
        }
        // The first read is 100.0001 ms; the one that sees 50 ms more is read 500.
        assert_eq!((t0, n), (100, 500));
    }
    assert_eq!(step_reads(), reads);
    let t = sdl_get_ticks();
    assert_eq!((t, sdl_get_ticks()), (150, 150));
    uninstall_virtual();
    // The real clock: the guard changes nothing.
    let _w = begin_wait();
    assert!(!is_virtual());
}

#[test]
fn the_read_hook_advances_before_the_read() {
    install_virtual(0);
    set_read_hook(Some(Rc::new(|| 2 * NS_PER_MS)));
    assert_eq!(sdl_get_ticks(), 2);
    assert_eq!(sdl_get_ticks(), 4);
    set_read_hook(None);
    assert_eq!(sdl_get_ticks(), 4);
    uninstall_virtual();
}

#[test]
fn other_threads_keep_the_real_clock() {
    install_virtual(0);
    let real = std::thread::spawn(|| (is_virtual(), mach_timebase_info())).join().unwrap();
    assert!(!real.0);
    assert_eq!(real.1, real_timebase());
    uninstall_virtual();
}

/// Behaviour: a thread that sets the deterministic switch for itself sees it until its guard drops,
/// and no other thread sees it. Why: the switch is process-wide in a test-kernel run, but the unit
/// tests that check both modes run in parallel threads of one process; a process-wide flip made
/// one test's live-only path (the graphics replay, the anisotropic sampler) fail at random while
/// another test had the switch on (B0599).
#[test]
fn a_thread_sets_the_switch_for_itself_only() {
    assert!(!deterministic());
    {
        let _on = deterministic_on_this_thread(true);
        assert!(deterministic());
        assert!(!std::thread::spawn(deterministic).join().unwrap(), "another thread keeps the process value");
        {
            let _off = deterministic_on_this_thread(false);
            assert!(!deterministic(), "the innermost guard wins");
        }
        assert!(deterministic(), "the outer guard is back");
    }
    assert!(!deterministic(), "the guard puts the process value back");
}
