//! Compares the property holder against a reference run that uses real property and variant types, following the same steps. The output text must match exactly.
use super::*;
use framework::object::RoleLookup;

/// Each element of `GetPropertyList` answers an interface query for the property interface, under both the generic ID 1 and the property interface ID, by returning itself. So a caller that pops property entries, such as the exemplar cache builder, or any other reader of the list, such as the exemplar editor, gets every property, by type.
#[test]
fn property_list_elements_answer_the_property_face() {
    let h = PropertyHolder::new();
    h.add_property_u32(30, 300, false);
    h.add_property_u32(10, 100, false);
    let list = h.get_property_list().unwrap();
    let mut ids = Vec::new();
    let iid = <dyn PropertyInterface as framework::object::InterfaceId>::IID;
    assert_eq!(iid, 0x452160ec);
    while let Some(out) = list.pop_front(iid) {
        let p = out.role::<dyn PropertyInterface>().expect("cISCProperty face");
        ids.push(p.get_property_id());
    }
    // Push_Front in vector order: the list is reversed.
    assert_eq!(ids, vec![30, 10]);
}
