use super::*;
use std::sync::Arc;
use std::sync::atomic::AtomicU32;

#[test]
fn recursive_on_one_thread() {
    let l = SndLock::new();
    l.lock();
    l.lock();
    assert_eq!(l.depth_here(), 2);
    l.unlock();
    assert_eq!(l.depth_here(), 1);
    l.unlock();
    assert_eq!(l.depth_here(), 0);
    l.unlock(); // not owned: no-op
    assert_eq!(l.depth_here(), 0);
}

#[test]
fn exclusion_across_two_threads() {
    let l = Arc::new(SndLock::new());
    let inside = Arc::new(AtomicU32::new(0));
    l.lock();
    let (l2, in2) = (l.clone(), inside.clone());
    let t = std::thread::spawn(move || {
        l2.lock();
        l2.lock();
        in2.store(1, Ordering::SeqCst);
        l2.unlock();
        l2.unlock();
    });
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(inside.load(Ordering::SeqCst), 0, "the other thread must wait while we hold it");
    assert_eq!(l.depth_here(), 1);
    l.unlock();
    t.join().unwrap();
    assert_eq!(inside.load(Ordering::SeqCst), 1);
}

#[test]
fn cell_hands_out_one_borrow() {
    let c = SndCell::new();
    let v = c.with(|s| {
        s.w8(globals::SNDGS, 7);
        s.r8(globals::SNDGS)
    });
    assert_eq!(v, 7);
    assert_eq!(c.with(|s| s.r8(globals::SNDGS)), 7);
    assert_eq!(SNDLOCK.depth_here(), 0);
    let nested = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| c.with(|_| c.with(|_| ()))));
    assert!(nested.is_err());
    assert_eq!(SNDLOCK.depth_here(), 0, "the lock is released after the panic");
    assert_eq!(c.with(|s| s.r8(globals::SNDGS)), 7);
}

#[test]
fn try_with_releases_the_library_lock_when_the_closure_panics() {
    let cell = SndCell::new();
    // SNDLOCK is process-wide: another test may hold it, and `try_with` then answers None without
    // running the closure. Retry until it gets the lock and the closure panics.
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        while cell.try_with(|_| -> () { panic!("closure panics while the lock is held") }).is_none() {
            std::thread::yield_now();
        }
    }));
    assert!(r.is_err());
    assert_eq!(SNDLOCK.depth_here(), 0, "the lock must not stay held after a panic");
}
