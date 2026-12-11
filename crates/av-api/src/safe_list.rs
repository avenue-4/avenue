//! Safe list of `T` (here lot pointers): elements are kept in order, alongside a registry of this list's live iterators and an element count.
//! An iterator holds its current node and the list it walks. Removing the element an iterator stands on moves that iterator to the next node, so iterating while removing is safe.
//! Here a node is an id in `items`, which keeps the list's order. An iterator is a shared cell holding the id of its current node (`None` means end). Its list pointer is a weak handle to `items` and to the iterator registry; once the list is dropped, the handle reads as null.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// The element of the game's one instance, SafeList<LotInterface*> (LotManager's lots).
pub type LotElement = framework::libcxx::ByAddress<Rc<dyn crate::LotInterface>>;

/// The nodes of a safe list, as (node id, value) pairs in list order.
pub type SafeListNodes<T> = RefCell<Vec<(u64, T)>>;

/// A safe list iterator. Its current node is `None` when the iterator is at the end of the list.
/// It also holds a reference to the list it walks, through `list`.
pub struct SafeListIterator<T: 'static = LotElement> {
    pub current: Cell<Option<u64>>,
    /// The list (its nodes).
    pub list: Option<Weak<SafeListNodes<T>>>,
    /// The iterator list of the same list, which is where Release takes the iterator off.
    pub list_iterators: Option<Weak<IteratorList<T>>>,
}

impl<T: 'static> Default for SafeListIterator<T> {
    fn default() -> Self {
        Self { current: Cell::new(None), list: None, list_iterators: None }
    }
}

impl<T: 'static> std::fmt::Debug for SafeListIterator<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SC4SafeListIterator").field("current", &self.current.get()).finish_non_exhaustive()
    }
}

/// The list's iterators, kept in `push_back` order.
pub type IteratorList<T = LotElement> = RefCell<Vec<Rc<SafeListIterator<T>>>>;

impl<T: 'static> SafeListIterator<T> {
    /// The nodes of the list (None if the list is gone).
    fn nodes(&self) -> Option<Rc<SafeListNodes<T>>> {
        self.list.as_ref()?.upgrade()
    }

    /// Rewinds the iterator to the first element of its list, or to end when the list is empty. An iterator whose list is gone is left unchanged.
    pub fn reset(&self) {
        if let Some(n) = self.nodes() {
            self.current.set(n.borrow().first().map(|(i, _)| *i));
        }
    }

    /// Returns the current element and advances the iterator to the next one. Returns `None` if the list is gone or the iterator is at the end.
    pub fn next_value(&self) -> Option<T>
    where
        T: Clone,
    {
        let n = self.nodes()?;
        let id = self.current.get()?;
        let items = n.borrow();
        let pos = items
            .iter()
            .position(|(i, _)| *i == id)
            .expect("cSC4SafeListIterator: its node is in the list (Remove moves the iterators off)");
        self.current.set(items.get(pos + 1).map(|(i, _)| *i));
        Some(items[pos].1.clone())
    }

    /// Unregisters the iterator from its list's registry of live iterators, removing every entry for it. The iterator itself is freed when the caller's `Rc` is dropped.
    pub fn release(self: &Rc<Self>) {
        if let Some(l) = self.list_iterators.as_ref().and_then(std::rc::Weak::upgrade) {
            l.borrow_mut().retain(|i| !Rc::ptr_eq(i, self));
        }
    }
}

/// SafeList<T>.
pub struct SafeList<T: 'static> {
    /// The list's nodes, as (node id, value) pairs in list order, shared with the iterators'
    /// `list`.
    pub items: Rc<SafeListNodes<T>>,
    /// The list's iterators, kept in `push_back` order, shared with the iterators' `list`.
    pub iterators: Rc<IteratorList<T>>,
    /// The number of items. Remove decrements it; the adders are inline in the callers.
    pub count: Cell<i32>,
    next_id: Cell<u64>,
}

impl<T: 'static> Default for SafeList<T> {
    fn default() -> Self {
        Self {
            items: Rc::new(RefCell::new(Vec::new())),
            iterators: Rc::new(RefCell::new(Vec::new())),
            count: Cell::new(0),
            next_id: Cell::new(1),
        }
    }
}

impl<T: PartialEq + 'static> SafeList<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a new node at the end of the list and returns its id.
    /// The count is updated by the caller, as in the original.
    pub fn push_back_node(&self, v: T) -> u64 {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        self.items.borrow_mut().push((id, v));
        id
    }

    /// Removes the first element equal to `v`; if there is none, nothing happens. Every live iterator on that element moves to the next one (or to end if it was the last). The element is unlinked and the element count is decremented.
    pub fn remove(&self, v: &T) {
        let mut items = self.items.borrow_mut();
        let Some(pos) = items.iter().position(|(_, x)| x == v) else {
            return;
        };
        let id = items[pos].0;
        let next = items.get(pos + 1).map(|(i, _)| *i);
        for it in self.iterators.borrow().iter() {
            if it.current.get() == Some(id) {
                it.current.set(next);
            }
        }
        items.remove(pos);
        self.count.set(self.count.get().wrapping_sub(1));
    }

    /// Creates an iterator positioned at the first element (or at end when the list is empty), bound to this list, and registers it in the list's live-iterator registry.
    pub fn get_iterator(&self) -> Rc<SafeListIterator<T>> {
        let first = self.items.borrow().first().map(|(i, _)| *i);
        let it = Rc::new(SafeListIterator {
            current: Cell::new(first),
            list: Some(Rc::downgrade(&self.items)),
            list_iterators: Some(Rc::downgrade(&self.iterators)),
        });
        self.iterators.borrow_mut().push(it.clone());
        it
    }

    /// Removes the given iterator from this list's registry of live iterators (see [`SafeListIterator::release`]).
    pub fn release_iterator(&self, it: &Rc<SafeListIterator<T>>) {
        self.iterators.borrow_mut().retain(|i| !Rc::ptr_eq(i, it));
    }

    /// The value at an iterator's node (`None` at `end()` or on a node no longer in the list).
    pub fn value_at(&self, it: &SafeListIterator<T>) -> Option<T>
    where
        T: Clone,
    {
        let id = it.current.get()?;
        self.items.borrow().iter().find(|(i, _)| *i == id).map(|(_, v)| v.clone())
    }
}

#[cfg(test)]
mod tests;
