//! [`Slot`]: one SL service pointer.

use std::cell::RefCell;
use std::rc::Rc;

/// One global slot: empty or holds one object.
///
/// Unlike the original game, which in most cases stores a raw pointer with no reference count,
/// this slot holds an Rc, a reference-counted pointer. See docs/ARCHITECTURE-TARGET.md 2.2.
pub struct Slot<T: ?Sized>(RefCell<Option<Rc<T>>>);

impl<T: ?Sized> Slot<T> {
    /// An empty slot (the globals start null).
    pub const fn new() -> Self {
        Slot(RefCell::new(None))
    }

    /// The object, if any.
    pub fn get(&self) -> Option<Rc<T>> {
        self.0.borrow().clone()
    }

    /// Stores `v` (`SL::spX = v`). The object it replaces is dropped after the slot is released,
    /// so a destructor that reads the slot again finds the new value instead of a borrow panic.
    pub fn set(&self, v: Option<Rc<T>>) {
        let old = self.0.replace(v);
        drop(old);
    }

    /// Whether the slot holds an object.
    pub fn is_set(&self) -> bool {
        self.0.borrow().is_some()
    }
}

impl<T: ?Sized> Default for Slot<T> {
    fn default() -> Self {
        Slot::new()
    }
}

/// A slot with its type erased: what the context needs to clear a scope and report on it.
pub trait ErasedSlot {
    fn is_set(&self) -> bool;
    fn clear(&self);
}

impl<T: ?Sized> ErasedSlot for Slot<T> {
    fn is_set(&self) -> bool {
        Slot::is_set(self)
    }
    fn clear(&self) {
        self.set(None);
    }
}
