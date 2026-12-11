use super::*;
use framework::object::RoleLookup as _;

/// Answers `framework::qi` for four interface IDs (0x452294aa, 0xe4fda3d4, 0xca09f544, 1) on objects created by the component factories. `get_gzclsid` is reached through the serializable interface, and its class ID is a fixed constant.
#[test]
fn advisor_interfaces_answer_the_original_ids() {
    let a = AdvisorObject::new();
    let s = a.role::<dyn Serializable>().expect("0xe4fda3d4");
    assert_eq!(s.get_gzclsid(), 0xeac9_37b4);
    assert!(a.role::<dyn AdvisorInterface>().is_some());
    assert!(a.role::<dyn framework::message2::MessageTarget2Interface>().is_some());
    assert!(std::rc::Rc::clone(&a).by_id(0x1234_5678).is_none());
    let safety = crate::advisor_safety::AdvisorSafety::new();
    let s = safety.role::<dyn Serializable>().expect("0xe4fda3d4");
    assert_eq!(s.get_gzclsid(), 0xea19_e825);
    assert!(safety.this_advisor().is_some());
}

/// Unit test checking each expected value. The complete set of checks for these functions lives in `tests/oracle_advisor_ctor.rs`.
/// The constructor sets the field at offset 0xf0 to -1 and the field at 0xf4 to 1.
#[test]
fn advisor_ctor_and_heads() {
    let a = Advisor::new();
    assert_eq!(a.head_anim(), None);
    assert!(a.head_is_male());
    // Returns the fixed class ID 0xeac937b4.
    assert_eq!(a.get_gzclsid(), 0xeac9_37b4);
    // Rejects a negative index, or one not below the count, by setting the field at 0xf0 to -1 and returning false. Otherwise it writes the fields at 0xf0 and 0xf4 and returns true.
    assert!(!a.set_head_anim(true, 0));
    a.heads_female.borrow_mut().extend([3, 7]);
    assert!(a.set_head_anim(false, 1));
    assert_eq!((a.head_anim(), a.head_is_male()), (Some(1), false));
    assert!(!a.set_head_anim(false, 2));
    assert_eq!(a.head_anim(), None);
    // Without a current head, returns 0 before consulting the advisor system's shared instance.
    assert_eq!(a.get_head_anim_id(5), 0);
    // The `multimap<int,int>` at offset 0xa8 inserts at its upper bound, so entries with equal keys keep their arrival order.
    let mut m = Vec::new();
    for (k, v) in [(5, 0), (3, 1), (5, 2), (3, 3)] {
        multimap_insert(&mut m, k, v);
    }
    assert_eq!(m, vec![(3, 1), (3, 3), (5, 0), (5, 2)]);
}

/// Matches the reference city census: every advisor subclass and exactly two base advisors subscribe to messages B0217, B0220, B0232 and B0254, registered during initialisation. The set must match regardless of the order the notifications are added.
#[test]
fn advisor_subscriptions_are_the_census_set() {
    let mut ids = super::ADVISOR_SUBSCRIPTIONS.ids().to_vec();
    ids.sort_unstable();
    assert_eq!(ids, [0x4a91_dd6e, 0x4a92_ecef, 0x8a91_7759, 0xea91_7750]);
}

/// Behaviour: the plain advisor (CLSID 0xeac937b4) subscribes to a target field on its own object,
/// an advisor object; the census maps that type to the plain advisor
/// (tools/sc4kit/detectors/_census.py).
#[test]
fn plain_advisor_target_is_advisor_object() {
    use framework::message2::MessageTarget2Interface as _;
    let a = super::AdvisorObject::new();
    assert!(a.census_type_name().ends_with("advisor::AdvisorObject"), "{}", a.census_type_name());
}
