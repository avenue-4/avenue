use super::*;

/// Fake target: counts the messages and keeps (data2, data3) of the last one.
struct Target {
    hits: Cell<u32>,
    last: Cell<(u64, u64)>,
    on_msg: RefCell<Option<Box<dyn Fn()>>>,
}
impl MessageTarget2Interface for Target {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.hits.set(self.hits.get() + 1);
        self.last.set((msg.get_data(2), msg.get_data(3)));
        if let Some(f) = self.on_msg.borrow().as_ref() {
            f();
        }
        true
    }
}
fn target() -> Rc<Target> {
    Rc::new(Target { hits: Cell::new(0), last: Cell::new((0, 0)), on_msg: RefCell::new(None) })
}

/// Ranges and phases: range 0 (>191) runs on every tick, and range 3 (<=63) runs only on phases 3 and 7. The phase masks are 3, 5, 3, 9, 3, 5, 3, 1.
/// delta = max(min, min(now - last, max)) in microseconds, and data3 holds the bits of the float `delta * 0.001f`.
#[test]
fn tick_phases_and_deltas() {
    let m = AnimationTickManager::new();
    AnimationTickManagerInterface::init(&*m);
    let hi = target();
    let lo = target();
    let hi_ref: TargetRef = hi.clone();
    let lo_ref: TargetRef = lo.clone();
    assert!(m.add_tickable_object(Some(&hi_ref), 200));
    assert!(m.add_tickable_object(Some(&lo_ref), 10));
    assert!(m.find_tickable_object(Some(&hi_ref), 255));
    assert!(!m.find_tickable_object(Some(&hi_ref), 10));
    assert!(m.find_tickable_object(Some(&lo_ref), u32::MAX));
    for k in 1..=8u32 {
        // Paused + step: time advances step_tick_time_delta per lane (cpp:915).
        m.st.borrow_mut().pause_count = 1;
        m.st.borrow_mut().step_pending = true;
        let r = m.do_animation_tick();
        assert_eq!(r, 100_000, "tick {k}");
    }
    assert_eq!(hi.hits.get(), 8);
    assert_eq!(lo.hits.get(), 1);
    // Converts the delta to f32, then multiplies by the f32 `0.001`. In single precision, 100000 * 0.001f is 100.00000763 (bit pattern 0x42c80001), one ulp above 100.
    assert_eq!(hi.last.get(), (100_000, 0x42c8_0001));
    // Paused without a step: nothing runs and returns 0 (cpp:902-903).
    m.st.borrow_mut().step_pending = false;
    assert_eq!(m.do_animation_tick(), 0);
    assert_eq!(hi.hits.get(), 8);
    // Removal during the tick is left for later and the pending target does not receive it (cpp:936-953).
    let mm = Rc::downgrade(&m);
    let lo2 = lo_ref.clone();
    *hi.on_msg.borrow_mut() = Some(Box::new(move || {
        let m = mm.upgrade().unwrap();
        m.remove_tickable_object(Some(&lo2), u32::MAX);
    }));
    m.st.borrow_mut().tick_count = 2; // next phase 3: lanes 0 and 3 (mask 9).
    m.st.borrow_mut().step_pending = true;
    m.do_animation_tick();
    assert_eq!(lo.hits.get(), 1);
    assert!(!m.find_tickable_object(Some(&lo_ref), u32::MAX));
    assert!(m.st.borrow().delayed.is_empty());
    // SetMinAndMax: the delta stays at the ceiling.
    *hi.on_msg.borrow_mut() = None;
    m.set_min_and_max_tick_time_deltas(10, 5000);
    m.st.borrow_mut().step_pending = true;
    assert_eq!(m.do_animation_tick(), 5000);
    AnimationTickManagerInterface::shutdown(&*m);
    assert!(!m.find_tickable_object(Some(&hi_ref), u32::MAX));
    assert_eq!(Rc::strong_count(&hi), 2);
}

/// Fake target that appends its id to a shared log on every tick message.
struct Logger {
    id: u32,
    log: Rc<RefCell<Vec<u32>>>,
}
impl MessageTarget2Interface for Logger {
    fn do_message(&self, _: &MessageRef) -> bool {
        self.log.borrow_mut().push(self.id);
        true
    }
}

/// Allocates `n` loggers and returns them sorted by descending address, so registering them in
/// the returned order means each later target lives at a lower address than the ones before it.
fn loggers_by_descending_address(n: u32, log: &Rc<RefCell<Vec<u32>>>) -> Vec<Rc<Logger>> {
    let mut v: Vec<Rc<Logger>> = (0..n).map(|id| Rc::new(Logger { id, log: log.clone() })).collect();
    v.sort_by_key(|t| std::cmp::Reverse(Rc::as_ptr(t) as usize));
    v
}

/// Runs one stepped tick (band 0 fires on every phase) and returns the ids ticked, in order.
fn tick_once(m: &AnimationTickManager, log: &Rc<RefCell<Vec<u32>>>) -> Vec<u32> {
    log.borrow_mut().clear();
    m.st.borrow_mut().pause_count = 1;
    m.st.borrow_mut().step_pending = true;
    m.do_animation_tick();
    log.borrow().clone()
}

/// Behaviour: a band delivers the tick to its targets in the order they were registered, not in
/// the order of their heap addresses. Why: the original walks a pointer-hashed set, so its order
/// follows where the allocator put each target; the simulation reacts to that order (construction
/// sites posting their completion draw one random number each), so an address-dependent order
/// makes two runs of the same city diverge. The port uses creation order instead. Today's
/// address-hashed set fails this: targets registered at falling addresses come out in hash order.
#[test]
fn band_ticks_targets_in_registration_order_not_address_order() {
    let m = AnimationTickManager::new();
    AnimationTickManagerInterface::init(&*m);
    let log = Rc::new(RefCell::new(Vec::new()));
    let targets = loggers_by_descending_address(8, &log);
    let expected: Vec<u32> = targets.iter().map(|t| t.id).collect();
    for t in &targets {
        let r: TargetRef = t.clone();
        assert!(m.add_tickable_object(Some(&r), 200));
    }
    assert_eq!(tick_once(&m, &log), expected);
    AnimationTickManagerInterface::shutdown(&*m);
}

/// Behaviour: a target removed and freed, then a new target registered (which may take the freed
/// address), ticks after every target that was already registered. Why: registration order, not
/// the address, decides the place in the band, so a reused address must not inherit the old
/// target's earlier place.
#[test]
fn target_registered_after_a_removal_ticks_last_even_at_a_reused_address() {
    let m = AnimationTickManager::new();
    AnimationTickManagerInterface::init(&*m);
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut targets = loggers_by_descending_address(6, &log);
    for t in &targets {
        let r: TargetRef = t.clone();
        assert!(m.add_tickable_object(Some(&r), 200));
    }
    // Remove the first-registered target and free it, so its block is free for the next one.
    let gone = targets.remove(0);
    let gone_ref: TargetRef = gone.clone();
    assert!(m.remove_tickable_object(Some(&gone_ref), 200));
    drop(gone_ref);
    drop(gone);
    let fresh = Rc::new(Logger { id: 99, log: log.clone() });
    let fresh_ref: TargetRef = fresh.clone();
    assert!(m.add_tickable_object(Some(&fresh_ref), 200));
    let mut expected: Vec<u32> = targets.iter().map(|t| t.id).collect();
    expected.push(99);
    assert_eq!(tick_once(&m, &log), expected);
    AnimationTickManagerInterface::shutdown(&*m);
}

/// Serializability check: returns true only when a query for interface id `0xe4fda3d4` succeeds.
#[test]
fn is_gz_serializable() {
    let m = AnimationTickManager::new();
    assert!(framework::object::RoleLookup::role::<dyn Serializable>(&m).is_some());
    struct Plain;
    impl Object for Plain {}
    assert!(!is_serializable(&(Rc::new(Plain) as Rc<dyn Object>)));
}
