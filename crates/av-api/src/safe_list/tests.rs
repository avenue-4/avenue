//! Iterators over the safe list walk from begin to end.
//! Removing a node moves any iterator sitting on it off that node.
//! Releasing an iterator unlinks it from the list's set of live iterators.
use super::*;

fn list(v: &[u32]) -> SafeList<u32> {
    let l = SafeList::new();
    for x in v {
        l.push_back_node(*x);
        l.count.set(l.count.get() + 1);
    }
    l
}

fn walk(it: &SafeListIterator<u32>) -> Vec<u32> {
    let mut out = Vec::new();
    while let Some(v) = it.next_value() {
        out.push(v);
    }
    out
}

#[test]
fn get_iterator_starts_at_begin_and_registers() {
    let l = list(&[7, 8, 9]);
    let it = l.get_iterator();
    assert_eq!(l.value_at(&it), Some(7));
    assert_eq!(l.iterators.borrow().len(), 1);
    assert!(Rc::ptr_eq(&l.iterators.borrow()[0], &it));
    assert_eq!(walk(&it), vec![7, 8, 9]);
    // At end(): no value, and next stays None.
    assert_eq!(it.current.get(), None);
    assert_eq!(it.next_value(), None);
    assert_eq!(l.value_at(&it), None);
}

#[test]
fn get_iterator_on_empty_list_is_end() {
    let l = list(&[]);
    let it = l.get_iterator();
    assert_eq!(it.current.get(), None);
    assert_eq!(walk(&it), Vec::<u32>::new());
    // reset on an empty list stays at end().
    it.reset();
    assert_eq!(it.current.get(), None);
}

#[test]
fn reset_goes_back_to_begin() {
    let l = list(&[1, 2]);
    let it = l.get_iterator();
    assert_eq!(walk(&it), vec![1, 2]);
    it.reset();
    assert_eq!(walk(&it), vec![1, 2]);
}

#[test]
fn remove_moves_iterators_on_the_node_and_decrements_count() {
    let l = list(&[1, 2, 3]);
    let a = l.get_iterator();
    let b = l.get_iterator();
    assert_eq!(a.next_value(), Some(1)); // a on 2, b on 1
    l.remove(&2);
    assert_eq!(l.count.get(), 2);
    assert_eq!(l.value_at(&a), Some(3));
    assert_eq!(l.value_at(&b), Some(1));
    l.remove(&3); // a was on the last node: end()
    assert_eq!(a.current.get(), None);
    // Not in the list: nothing happens.
    l.remove(&42);
    assert_eq!(l.count.get(), 1);
    assert_eq!(walk(&b), vec![1]);
}

#[test]
fn release_takes_the_iterator_off_its_list() {
    let l = list(&[1]);
    let a = l.get_iterator();
    let b = l.get_iterator();
    a.release();
    assert_eq!(l.iterators.borrow().len(), 1);
    assert!(Rc::ptr_eq(&l.iterators.borrow()[0], &b));
    // Releasing again finds nothing to remove.
    a.release();
    assert_eq!(l.iterators.borrow().len(), 1);
    l.release_iterator(&b);
    assert!(l.iterators.borrow().is_empty());
}

#[test]
fn iterator_outliving_its_list_reads_as_null_list() {
    let it = {
        let l = list(&[5]);
        l.get_iterator()
    };
    // The list is gone: next is None, reset and release do nothing.
    assert_eq!(it.next_value(), None);
    it.reset();
    it.release();
    // A default iterator has no list at all.
    let d = Rc::new(SafeListIterator::<u32>::default());
    assert_eq!(d.next_value(), None);
    d.release();
}
