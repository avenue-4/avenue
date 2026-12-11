use super::*;

fn nest_cell() -> (Rc<Cell<u32>>, Box<dyn Fn() -> u32>) {
    let n = Rc::new(Cell::new(0));
    let n2 = n.clone();
    (n, Box::new(move || n2.get()))
}

#[test]
fn clock_moves_per_read_only_inside_a_modal() {
    let (nest, f) = nest_cell();
    let c = VirtualClock::with_nest(1000, 10, 100, ModalPolicy::Budget, f);
    assert_eq!((c.read(), c.read()), (1000, 1000));
    c.advance(16);
    assert_eq!(c.read(), 1016);
    nest.set(1);
    assert_eq!((c.read(), c.read()), (1026, 1036));
    nest.set(0);
    assert_eq!(c.read(), 1036);
}

/// The watchdog fails a test case once. Modal windows dropped while that panic unwinds read the clock again, so they must not panic a second time: a panic in a destructor during unwinding aborts the process (SIGABRT). This is test-harness plumbing.
#[test]
fn a_read_while_unwinding_does_not_panic_again() {
    struct ReadOnDrop(Rc<VirtualClock>);
    impl Drop for ReadOnDrop {
        fn drop(&mut self) {
            self.0.read();
        }
    }
    let (nest, f) = nest_cell();
    let c = VirtualClock::with_nest(0, 10, 1, ModalPolicy::Budget, f);
    nest.set(1);
    let c2 = c.clone();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _g = ReadOnDrop(c2.clone());
        // Two reads exceed the budget of 1: the first panic.
        c2.read();
        c2.read();
    }));
    // An abort would have killed the test; the unwind ended with the one watchdog panic.
    assert!(r.is_err());
    VirtualClock::uninstall();
}

#[test]
fn a_timed_nested_loop_ends() {
    // GameDelay(100 ms): spins until 100 ms of clock pass.
    let (nest, f) = nest_cell();
    let c = VirtualClock::with_nest(0, 10, 1000, ModalPolicy::Budget, f);
    nest.set(1);
    let t0 = c.read();
    let mut spins = 0;
    while c.read().wrapping_sub(t0) < 100 {
        spins += 1;
    }
    assert_eq!(spins, 9);
}

#[test]
#[should_panic(expected = "still running after 50 clock reads")]
fn an_endless_modal_fails_with_a_message() {
    let (nest, f) = nest_cell();
    let c = VirtualClock::with_nest(0, 10, 50, ModalPolicy::Budget, f);
    nest.set(1);
    loop {
        c.read();
    }
}

#[test]
#[should_panic(expected = "a modal window opened")]
fn fail_on_open() {
    let (nest, f) = nest_cell();
    let c = VirtualClock::with_nest(0, 10, 50, ModalPolicy::FailOnOpen, f);
    c.read();
    nest.set(1);
    c.read();
}

#[test]
fn budget_resets_between_modals() {
    let (nest, f) = nest_cell();
    let c = VirtualClock::with_nest(0, 1, 5, ModalPolicy::Budget, f);
    for _ in 0..3 {
        nest.set(1);
        for _ in 0..5 {
            c.read();
        }
        nest.set(0);
        c.read();
    }
}

#[test]
fn wall_watchdog_expires_with_the_last_note() {
    let (tx, rx) = mpsc::channel();
    let w = WallWatchdog::start_with("case-a", Duration::from_millis(50), Box::new(move |m| tx.send(m).unwrap()));
    w.feed("frame 7");
    let m = rx.recv_timeout(Duration::from_secs(5)).expect("expired");
    assert!(m.contains("case-a") && m.contains("frame 7"), "{m}");
}

#[test]
fn wall_watchdog_fed_in_time_does_not_fire() {
    let (tx, rx) = mpsc::channel::<String>();
    let w = WallWatchdog::start_with("case-b", Duration::from_millis(300), Box::new(move |m| tx.send(m).unwrap()));
    for i in 0..5 {
        std::thread::sleep(Duration::from_millis(20));
        w.feed(format!("frame {i}"));
    }
    drop(w);
    assert!(rx.try_recv().is_err());
}
