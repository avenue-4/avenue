//! `SafeListIterator<LotInterface*>::AddAfter`, the insertion `CreateLot` uses when the traffic
//! simulator offers its lot walk as the desired insertion point (sim cycle state 1): where the new
//! lot lands and where the walking iterator ends up. Expected values read off the original's
//! machine code of `AddAfter`.
use super::*;
use av_testkit::api::FakeLotInterface;

/// A lot told apart by its address only (each `Rc` is its own allocation).
struct Lot;
impl Object for Lot {}
impl FakeLotInterface for Lot {}

type Lots = SafeList<ByAddress<Rc<dyn LotInterface>>>;

/// A lot list holding lots 0, 1 and 2, and four lots (lot 3 is the new one).
fn list() -> (Lots, Vec<Rc<dyn LotInterface>>) {
    let l = Lots::new();
    let lots: Vec<Rc<dyn LotInterface>> = (0..4).map(|_| Rc::new(Lot) as Rc<dyn LotInterface>).collect();
    for lot in &lots[..3] {
        l.push_back_node(ByAddress(lot.clone()));
        l.count.set(l.count.get() + 1);
    }
    (l, lots)
}

/// The index of each lot of `v` in `lots`.
fn names(lots: &[Rc<dyn LotInterface>], v: impl IntoIterator<Item = Rc<dyn LotInterface>>) -> Vec<usize> {
    v.into_iter().map(|x| lots.iter().position(|l| Rc::ptr_eq(l, &x)).expect("a known lot")).collect()
}

/// The list's lots in order.
fn order(l: &Lots, lots: &[Rc<dyn LotInterface>]) -> Vec<usize> {
    names(lots, l.items.borrow().iter().map(|(_, v)| v.0.clone()))
}

/// The lots the iterator still yields.
fn rest(it: &crate::safe_list::SafeListIterator, lots: &[Rc<dyn LotInterface>]) -> Vec<usize> {
    names(lots, std::iter::from_fn(|| it.next_value().map(|v| v.0)))
}

/// Behaviour: with the walk past lot 0 (standing on lot 1), the new lot goes right after lot 1, and
/// the walk steps back to lot 0, so it yields 0, 1, 3, 2: lot 0 comes again, then the new lot in
/// its place. The count goes up by one.
/// Why: `AddAfter` links the new node after the current one, sets the iterator to the current
/// node's previous node, and increments the list size and the safe list's count.
#[test]
fn a_lot_added_mid_walk_lands_after_the_current_lot_and_the_walk_steps_back() {
    let (l, lots) = list();
    let it = l.get_iterator();
    assert_eq!(names(&lots, it.next_value().map(|v| v.0)), [0]);
    safe_list_add_after(&l, &it, ByAddress(lots[3].clone()));
    assert_eq!(order(&l, &lots), [0, 1, 3, 2]);
    assert_eq!(l.count.get(), 4);
    assert_eq!(rest(&it, &lots), [0, 1, 3, 2]);
}

/// Behaviour: with the walk on the first lot, the new lot goes second and the walk ends: stepping
/// back from the first node reaches the list's end.
/// Why: `AddAfter` sets the iterator to the previous node, and the previous node of the first one
/// is the list's end node.
#[test]
fn a_lot_added_at_the_first_lot_ends_the_walk() {
    let (l, lots) = list();
    let it = l.get_iterator();
    safe_list_add_after(&l, &it, ByAddress(lots[3].clone()));
    assert_eq!(order(&l, &lots), [0, 3, 1, 2]);
    assert_eq!(rest(&it, &lots), Vec::<usize>::new());
}

/// Behaviour: with the walk at the end, the new lot goes last and the walk stays at the end.
/// Why: `AddAfter` at the end node links the new node before the end node (a push back) and leaves
/// the iterator alone.
#[test]
fn a_lot_added_at_the_end_goes_last() {
    let (l, lots) = list();
    let it = l.get_iterator();
    assert_eq!(rest(&it, &lots), [0, 1, 2]);
    safe_list_add_after(&l, &it, ByAddress(lots[3].clone()));
    assert_eq!(order(&l, &lots), [0, 1, 2, 3]);
    assert_eq!((l.count.get(), rest(&it, &lots)), (4, vec![]));
}
