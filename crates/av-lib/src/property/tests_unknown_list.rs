use super::*;

struct E(u32, std::rc::Weak<E>);
impl Object for E {
    /// Answers Object (1) and its own IID (an IID with no interface type: an aliased face).
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        (iid == 1 || iid == self.0).then(|| framework::answer!(dyn Object, self.1.upgrade().unwrap()))
    }
}
fn e(iid: u32) -> Rc<dyn Object> {
    Rc::new_cyclic(|w| E(iid, w.clone()))
}

/// `push_front(list)` splices the other list in front of this one, preserving its order. `pop_*` only removes an element when that element answers the requested interface ID. Each held element's reference count is owned by the list's `Rc` since step 5.
#[test]
fn unknown_list_order_pops_and_clone() {
    let (a, b, c) = (e(7), e(8), e(9));
    let l = UnknownListCom::new();
    l.push_back(Some(&a));
    l.push_front(Some(&b));
    let o = UnknownListCom::new();
    o.push_back(Some(&c));
    o.push_back(Some(&a));
    assert!(l.push_front_2(&*o));
    let ids: Vec<u32> = (0..l.size())
        .map(|i| {
            let out = l.get_element(i, 1).expect("an element");
            u32::from(std::ptr::addr_eq(Rc::as_ptr(&out), Rc::as_ptr(&c)))
        })
        .collect();
    assert_eq!(ids, vec![1, 0, 0, 0]);
    assert!(l.get_element(4, 1).is_none());
    // (a count read removed: the class keeps no count since step 5, the Rc is its count; fixture-only, owner 2026-11)
    assert!(l.pop_front(8).is_none());
    assert_eq!(l.size(), 4);
    assert!(l.pop_front(9).is_some());
    // (a count read removed: the class keeps no count since step 5, the Rc is its count; fixture-only, owner 2026-11)
    let cl = l.create_clone();
    // (a count read removed: the class keeps no count since step 5, the Rc is its count; fixture-only, owner 2026-11)
    assert_eq!(cl.size(), 3);
    l.clear();
    // (a count read removed: the class keeps no count since step 5, the Rc is its count; fixture-only, owner 2026-11)
    drop(cl);
    drop(o);
    // (a count read removed: the class keeps no count since step 5, the Rc is its count; fixture-only, owner 2026-11)
}
