use super::*;

/// Init registers the service for ticking through the framework hook; Shutdown unregisters it.
#[test]
fn init_and_shutdown_register_with_the_framework_tick() {
    let ds = DrawSystemImpl::new();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let c = calls.clone();
    ds.set_framework_tick(Some(Rc::new(move |add| c.borrow_mut().push(add))));
    assert!(ds.init());
    assert_eq!(*calls.borrow(), vec![true]);
    assert_eq!(ds.factories.borrow().len(), 1);
    assert!(ds.shutdown());
    assert_eq!(*calls.borrow(), vec![true, false]);
    // The factory list is kept.
    assert_eq!(ds.factories.borrow().len(), 1);
}

#[test]
fn without_a_framework_hook_init_and_shutdown_still_succeed() {
    let ds = DrawSystemImpl::new();
    assert!(ds.init());
    assert!(ds.running.get());
    assert!(ds.shutdown());
    assert!(!ds.running.get());
}

/// `OnTick` advances the clock every tick; `FlushOldBufferCaches` runs when the clock value read before the increment is a multiple of 5.
#[test]
fn on_tick_advances_the_clock() {
    let ds = DrawSystemImpl::new();
    for _ in 0..7 {
        assert!(ds.on_tick(0));
    }
    assert_eq!(ds.get_buffer_cache_clock(), 7);
}
