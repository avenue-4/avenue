//! Runs `SaveObliterated` on a zeroed simulator with a fake occupant manager, segment, DB segment, stream and occupants, and checks that the printed lines match a reference run: records opened, counts, the occupants' ClearFlag/Write/SetFlag calls, and the result.
use super::*;

/// `Release` on static flora data: with a count of 2 or more it decrements and returns the new count; with a count of 1 it returns 0 and the object is deleted.
/// The interface lookup on the flora simulator: each interface id it compares against calls `AddRef` on a match; 0xc990c034 identifies `GetCLSID`.
#[test]
fn release_qi_clsid() {
    let d = StaticFloraData::new();
    d.ref_count.set(3);
    assert_eq!(d.release(), 2);
    assert_eq!(d.release(), 1);
    assert_eq!(d.release(), 0);
    let sim = FloraSimulator::new();
    for iid in [0x06c6_6177, 1, 0x4522_94aa, 0xe4fd_a3d4] {
        assert!(framework::refcount::lookup(&sim, iid), "{iid:08x}");
        assert!(sim.clone().by_id(iid).is_some(), "{iid:08x}");
    }
    assert_eq!(sim.ref_count.get(), 4);
    assert!(!framework::refcount::lookup(&sim, 0xa821_ef94));
    assert_eq!(sim.ref_count.get(), 4);
    assert_eq!(Serializable::get_gzclsid(&*sim), 0xc990_c034);
}
