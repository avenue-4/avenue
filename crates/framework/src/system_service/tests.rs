use super::*;

#[test]
fn test_two_arg_constructor() {
    let svc = SystemService::new(0x69E29ACB, 1250000);
    assert_eq!(svc.service_id(), 0x69E29ACB);
    assert_eq!(svc.service_priority(), 1250000);
    assert_eq!(svc.service_tick_priority(), 1250000);
    assert!(!svc.is_service_running());
}

#[test]
fn test_three_arg_constructor() {
    let svc = SystemService::with_tick_priority(0x4FA42B, 5000000, 3000000);
    assert_eq!(svc.service_id(), 0x4FA42B);
    assert_eq!(svc.service_priority(), 5000000);
    assert_eq!(svc.service_tick_priority(), 3000000);
}

#[test]
fn test_running_state() {
    let mut svc = SystemService::new(1, 100);
    assert!(!svc.is_service_running());
    svc.set_service_running(true);
    assert!(svc.is_service_running());
    svc.set_service_running(false);
    assert!(!svc.is_service_running());
}

#[test]
fn test_ref_counting() {
    let svc = SystemService::new(1, 100);
    assert_eq!(svc.ref_count(), 0);
    assert_eq!(svc.add_ref(), 1);
    assert_eq!(svc.add_ref(), 2);
    assert_eq!(svc.release(), 1);
    assert_eq!(svc.release(), 0);
}

#[test]
fn test_default_virtuals() {
    let mut svc = SystemService::new(1, 100);
    assert!(svc.init());
    assert!(svc.shutdown());
    assert!(svc.on_idle(0));
    assert!(svc.on_tick(0));
}
