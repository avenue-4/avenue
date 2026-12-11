use super::*;

#[test]
fn test_critical_section_lock_unlock() {
    let cs = CriticalSection::new();
    assert!(!cs.is_locked());
    assert!(cs.is_valid());

    let count = cs.lock();
    assert_eq!(count, 1);
    assert!(cs.is_locked());

    let count = cs.unlock();
    assert_eq!(count, 0);
    assert!(!cs.is_locked());
}

#[test]
fn test_critical_section_try_lock() {
    let cs = CriticalSection::new();
    let result = cs.try_lock();
    assert!(result.is_some());
    assert_eq!(result.unwrap(), 1);
    cs.unlock();
}

#[test]
fn test_mutex_basic() {
    let m = NamedMutex::new("test_mutex");
    assert!(m.is_valid());
    assert_eq!(m.name(), "test_mutex");

    let guard = m.lock();
    assert!(guard.is_some());
}

#[test]
fn test_thread_signal_signal_wait() {
    let signal = ThreadSignal::new(false);
    assert!(signal.is_valid());

    signal.signal();
    let result = signal.timed_wait(100_000); // 100ms
    assert_eq!(result, WaitResult::Signaled);
}

#[test]
fn test_thread_signal_unsignal() {
    let signal = ThreadSignal::new(false);
    signal.signal();
    signal.unsignal();
    // After unsignal, a short wait should time out
    let result = signal.timed_wait(10_000); // 10ms
    assert_eq!(result, WaitResult::TimedOut);
}

#[test]
fn test_thread_signal_broadcast() {
    let signal = ThreadSignal::new(false);
    assert!(signal.broadcast());
}

#[test]
fn test_thread_id() {
    let id = Thread::current_thread_id();
    assert_ne!(id, 0);
    // Same thread should give same ID
    let id2 = Thread::current_thread_id();
    assert_eq!(id, id2);
}
