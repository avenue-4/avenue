use super::*;

/// The interface lookup/`AddRef`/`Release`: the four matched IIDs raise the count by 0x1c; other IIDs do not; `Release` at 2 or more lowers it.
#[test]
fn r5_o0_11a_qi_addref_release() {
    let s = TrafficSimulator::new();
    for iid in [IID_IGZ_SERIALIZABLE, 1, IID_IGZ_MESSAGE_TARGET2, IID_TRAFFIC_SIMULATOR] {
        assert!(framework::refcount::lookup(&s, iid));
    }
    assert!(!framework::refcount::lookup(&s, 0x1234));
    assert_eq!(s.ref_count.get(), 4);
    assert_eq!(framework::refcount::release(&*s), 3);
    assert!(framework::object::RoleLookup::role::<dyn TrafficSimulatorInterface>(&s).is_some());
}
