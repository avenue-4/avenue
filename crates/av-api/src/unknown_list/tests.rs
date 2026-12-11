//! Order and interface-query gating of the unknown list: pushing a list onto the front keeps that list's own order, so it is built in a temporary list with `push_back` and inserted before `begin()`.
//! Popping the front element leaves it in place when its interface query fails, because the check returns before `pop_front` runs.
use super::*;
use std::any::Any;

struct E(u32);
impl Object for E {
    // a fake answering only its own IID (0x1000 + id)
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        (iid == 0x1000 + self.0).then_some(self as framework::DynObj)
    }
}
fn e(i: u32) -> Rc<dyn Object> {
    Rc::new(E(i))
}
fn id(u: &Elem) -> u32 {
    (u.as_ref().unwrap().as_ref() as &dyn Any).downcast_ref::<E>().unwrap().0
}
fn ids(l: &UnknownList) -> Vec<u32> {
    l.list.borrow().iter().map(id).collect()
}

#[test]
fn push_front_list_keeps_order_and_pop_is_gated_by_qi() {
    let a = UnknownList::new();
    a.push_back(Some(&e(1)));
    a.push_back(Some(&e(2)));
    let b = UnknownList::new();
    b.push_back(Some(&e(9)));
    b.push_front_2(&*a);
    assert_eq!(ids(&b), [1, 2, 9]);
    b.push_back_2(&*a);
    assert_eq!(ids(&b), [1, 2, 9, 1, 2]);
    assert!(b.pop_front(0x1002).is_none());
    assert_eq!(b.size(), 5);
    assert_eq!(id(&b.pop_front(0x1001)), 1);
    assert_eq!(id(&b.get_element(1, 1)), 9);
    assert!(b.get_element(4, 1).is_none());
    let c = b.create_clone();
    // (a count read removed: the class keeps no count since step 5, the Rc is its count; fixture-only, owner 2026-11)
    assert_eq!(c.size(), 4);
    assert!(c.copy_from(&*a) && c.size() == 2);
    assert!(framework::object::RoleLookup::role::<dyn UnknownListInterface>(&c).is_some());
}

#[test]
fn interfaces_answer_the_original_ids() {
    use framework::object::RoleLookup;
    let l = UnknownList::new();
    assert_eq!(UnknownList::interface_ids(), &[GZIID_IGZ_UNKNOWN, IID_IGZ_UNKNOWN_LIST]);
    for &iid in UnknownList::interface_ids() {
        assert!(l.clone().by_id(iid).is_some(), "{iid:#x}");
    }
    assert!(l.clone().by_id(0x12f).is_none());
    assert!(l.role::<dyn UnknownListInterface>().is_some());
    let u = l.role::<dyn Object>().unwrap();
    assert!(u.role::<dyn UnknownListInterface>().is_some(), "from the Object face too");
}
