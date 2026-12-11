use super::*;

/// `Delay` waits at least `ms` on the clock the timer reads and leaves the timer's own state alone.
#[test]
fn timer_delay_waits_and_keeps_this() {
    // The tick base, as new_win_command_system_support fixes it: Delay's own timer must not
    // start at tick 0 (it would count as stopped and never end).
    let _ = crate::twenty_four_hour_clock::sdl_get_ticks();
    std::thread::sleep(std::time::Duration::from_millis(2));
    let mut t = CmdTimer(Timer::new(4));
    assert!(!t.is_timer_running());
    let t0 = std::time::Instant::now();
    t.delay(20);
    assert!(t0.elapsed() >= std::time::Duration::from_millis(19));
    assert_eq!(t.0, Timer::new(4));
    // IsTimerRunning is true when the timer's stored tick count is non-zero. Starting at tick 0
    // leaves the timer stopped.
    crate::twenty_four_hour_clock::set_fake_ticks(Some(0));
    t.start();
    assert!(!t.is_timer_running());
    crate::twenty_four_hour_clock::set_fake_ticks(Some(500));
    t.start();
    assert!(t.is_timer_running());
    crate::twenty_four_hour_clock::set_fake_ticks(Some(530));
    assert_eq!(t.get_elapsed_time(), 30);
    t.stop();
    assert!(!t.is_timer_running());
    assert_eq!(t.get_elapsed_time(), 30);
    crate::twenty_four_hour_clock::set_fake_ticks(None);
    let t0 = std::time::Instant::now();
    mac_tools_sleep(0);
    mac_tools_sleep(3);
    assert!(t0.elapsed() >= std::time::Duration::from_millis(3));
}

/// On the test kernel's virtual clock, which is frozen between reads outside a step, `Delay` still ends, after exactly `ms` of SDL ticks, and a running timer on the same clock sees that time.
/// `Delay` must not wait on the wall clock: the timer would stay at 0 forever and the cursor move would never take a step.
#[test]
fn timer_delay_advances_the_virtual_clock() {
    framework::clock::install_virtual(1000);
    let mut own = CmdTimer(Timer::new(4));
    own.start();
    assert_eq!(own.get_elapsed_time(), 0);
    let mut d = CmdTimer(Timer::new(4));
    d.delay(50);
    assert_eq!(own.get_elapsed_time(), 50);
    assert_eq!(framework::clock::sdl_get_ticks(), 1050);
    // Frozen again after the wait.
    assert_eq!(own.get_elapsed_time(), 50);
    d.delay(0);
    assert_eq!(own.get_elapsed_time(), 50);
    framework::clock::uninstall_virtual();
}

/// The cursor walk with speed 200 and wait, as the drag operation sends it, run over the game's timer on the virtual clock. The canvas cursor is fixed at (0, 0) and its offset field is 0, so the cursor does not follow.
/// It previously spun forever because the timer never saw time pass.
/// Read by read: `Delay(50)` gives step 50 * 200 / 1000 = 10 toward (511, 383), and the target becomes (8, 5) (truncated). After the next `Delay`, the distance 9.43 <= 10 ends the loop.
#[test]
fn move_cursor_ends_on_the_virtual_clock() {
    struct Fixed;
    impl CommandCanvas for Fixed {
        fn last_cursor_position_x(&self) -> i32 {
            0
        }
        fn last_cursor_position_y(&self) -> i32 {
            0
        }
    }
    framework::clock::install_virtual(1000);
    let sup = WinCommandSystemSupport::new(None, Box::new(CmdTimer(Timer::new(4))));
    *sup.canvas.borrow_mut() = Some(Rc::new(Fixed));
    let po = ::av_lib::command::CommandParameterSet::new();
    sup.move_cursor_to_position(511, 383, 200.0, true, &*po);
    // Two Delay(50) of virtual time, and the timer stopped with them.
    assert_eq!(framework::clock::sdl_get_ticks(), 1100);
    let t = sup.timer.borrow();
    assert!(!t.as_ref().unwrap().is_timer_running());
    drop(t);
    framework::clock::uninstall_virtual();
}

/// The framework with no services registered: every lookup is null, as `GetFramework`'s
/// `GetSystemService` with nothing added.
#[test]
fn framework_lookups_are_null_without_services() {
    let fw = WinCommandFramework;
    assert!(fw.get_command_server().is_none());
    assert!(fw.get_message_server2().is_none());
    assert!(fw.get_canvas().is_none());
}

/// The window adapters over a av_win window: the lookup by ID (`GetChildWindowFromIDRecursive`
/// ends with `this`), size, move, caption, show/hide and the interface lookup for a plain window
/// (no button, list box nor grid).
#[test]
fn cmd_win_forwards_to_gzwin() {
    let w: WinRef = av_win::win::new_gzwin();
    w.set_id(7);
    w.set_w(20);
    w.set_h(10);
    let c: Rc<dyn CommandWin> = Rc::new(CmdWin(w.clone()));
    assert!(c.get_child_window_from_id_recursive(8).is_none());
    let found = c.get_child_window_from_id_recursive(7).expect("window 7");
    assert!(Rc::ptr_eq(&unwrap(&found), &w));
    assert_eq!((c.get_w(), c.get_h()), (20, 10));
    assert!(c.win_move_to(5, 6));
    assert_eq!((w.get_l(), w.get_t()), (5, 6));
    assert!(c.set_caption(&EngineString::from_str("hi")));
    assert_eq!(w.get_caption(), "hi");
    c.hide_window();
    assert!(!w.is_visible());
    c.show_window();
    assert!(w.is_visible());
    for iid in [IID_IGZ_WIN_BTN, IID_IGZ_WIN_LIST_BOX, IID_GZ_WIN_GRID, 1] {
        assert!(c.query_interface(iid).is_none(), "iid {iid:#x}");
    }
}
