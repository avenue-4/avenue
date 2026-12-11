//! The framework list of [`Object`] elements, behind the [`UnknownListInterface`] trait. The trait is implemented here because this is the lowest crate that sees both.
//! The list is a `VecDeque` of `Option<Rc<..>>` and null entries are kept. Cloning and dropping an `Rc` take the place of `AddRef` and Release. The reference count is kept as a counter but frees nothing.
//! Querying an element for an interface checks the element's own face for the caller's IID, then falls back to its legacy `query_interface`. If it answers, the element itself is handed out in `out`, and callers query it again for the interface they want, as `pop_property` does. `GZIID_IGZ_UNKNOWN` is always accepted.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use crate::*;
use framework::cast::*;

/// The IID that every interface lookup accepts.
const GZIID_IGZ_UNKNOWN: u32 = 1;

type Elem = Option<Rc<dyn Object>>;

/// The element itself when it answers interface `iid` (every element answers the base unknown
/// interface), else `None`. A null entry panics: the list never holds one.
fn element_qi(e: &Elem, iid: u32) -> Elem {
    let e = e.as_ref().expect("cRZUnknownList: InterfaceLookup on a null element (the original crashes)");
    (iid == GZIID_IGZ_UNKNOWN || e.clone().by_id(iid).is_some()).then(|| e.clone())
}

/// UnknownList (sizeof 40).
pub struct UnknownList {
    /// A list of reference-counted objects.
    list: RefCell<VecDeque<Elem>>,
    /// Reference count. Kept as a real count (observable): the list's tests read it
    /// (`rz_unknown_list/tests.rs`); it frees nothing.
    ref_count: Cell<u32>,
}

impl UnknownList {
    /// Creates an empty list, with a count of 0.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { list: RefCell::new(VecDeque::new()), ref_count: Cell::new(0) })
    }

    /// The element at `i` (a clone of the entry), if any.
    fn at(&self, i: usize) -> Option<Elem> {
        self.list.borrow().get(i).cloned()
    }
}

impl Object for UnknownList {
    // The interface lookup accepts `GZIID_IGZ_UNKNOWN` (1) and [`UnknownListInterface`] (0x12e), and returns `this` with an added reference.
    framework::interfaces! { UnknownList {
        dyn Object, // Answers IID 1 for [`Object`].
        dyn UnknownListInterface, // Answers IID 0x12e for [`UnknownListInterface`].,
    } }
}

impl UnknownListInterface for UnknownList {
    /// Returns the element count, which is the list length.
    fn size(&self) -> u32 {
        self.list.borrow().len().trunc::<u32>()
    }

    /// Returns false when `index >= size`. Otherwise the element at `index` is queried through its interface lookup, as described above.
    fn get_element(&self, index: u32, iid: u32) -> Option<Rc<dyn Object>> {
        let e = self.at(index as usize)?;
        element_qi(&e, iid)
    }

    /// Calls the enumerator's element method with each element, the context and `a2`, from front to back, then returns true.
    /// The walk re-reads the list at each step, so it sees the live contents.
    fn enum_elements(
        &self,
        enumerator: &dyn UnknownEnumerator,
        context: Option<&Rc<dyn Object>>,
        method_value: u32,
    ) -> bool {
        let mut i = 0usize;
        while let Some(e) = self.at(i) {
            enumerator.enumerate(e.as_ref(), context, method_value);
            i += 1;
        }
        true
    }

    /// Pushes the element at the front. A null element is stored too. Returns true.
    fn push_front(&self, element: Option<&Rc<dyn Object>>) -> bool {
        self.list.borrow_mut().push_front(element.cloned());
        true
    }

    /// Collects the elements of `a0` that answer the `GZIID_IGZ_UNKNOWN` IID, in order, and inserts them together at the front. Returns true.
    fn push_front_2(&self, unknown_list: &dyn UnknownListInterface) -> bool {
        let n = unknown_list.size();
        let mut tmp: Vec<Elem> = Vec::new();
        for i in 0..n {
            if let Some(e) = unknown_list.get_element(i, GZIID_IGZ_UNKNOWN) {
                tmp.push(Some(e));
            }
        }
        let mut l = self.list.borrow_mut();
        for e in tmp.into_iter().rev() {
            l.push_front(e);
        }
        true
    }

    /// Pushes the element at the back. A null element is stored too. Returns true.
    fn push_back(&self, element: Option<&Rc<dyn Object>>) -> bool {
        self.list.borrow_mut().push_back(element.cloned());
        true
    }

    /// Pushes each element of `a0` that answers the `GZIID_IGZ_UNKNOWN` IID onto the back immediately. The size is read once. Returns true.
    fn push_back_2(&self, unknown_list: &dyn UnknownListInterface) -> bool {
        let n = unknown_list.size();
        for i in 0..n {
            if let Some(e) = unknown_list.get_element(i, GZIID_IGZ_UNKNOWN) {
                self.list.borrow_mut().push_back(Some(e));
            }
        }
        true
    }

    /// Returns false when empty. Otherwise hands out the front element's query result.
    fn peek_front(&self, iid: u32) -> Option<Rc<dyn Object>> {
        let e = self.list.borrow().front().cloned()?;
        element_qi(&e, iid)
    }

    /// Returns false when empty. Otherwise hands out the back element's query result.
    fn peek_back(&self, iid: u32) -> Option<Rc<dyn Object>> {
        let e = self.list.borrow().back().cloned()?;
        element_qi(&e, iid)
    }

    /// Returns false when empty, or when the front element's query fails, in which case the element stays. Otherwise removes the front element and returns true.
    fn pop_front(&self, iid: u32) -> Option<Rc<dyn Object>> {
        let e = self.list.borrow().front().cloned()?;
        let found = element_qi(&e, iid)?;
        self.list.borrow_mut().pop_front();
        Some(found)
    }

    /// As `pop_front`, but at the back.
    fn pop_back(&self, iid: u32) -> Option<Rc<dyn Object>> {
        let e = self.list.borrow().back().cloned()?;
        let found = element_qi(&e, iid)?;
        self.list.borrow_mut().pop_back();
        Some(found)
    }

    /// Empties the list. Returns true.
    fn clear(&self) -> bool {
        // Taken out first, so the Release of an element that reaches back into the list finds it
        // already empty (std::list::clear unlinks before destroying).
        let old = std::mem::take(&mut *self.list.borrow_mut());
        drop(old);
        true
    }

    /// Clears the list, then pushes the elements of `a0` onto the front.
    fn copy_from(&self, unknown_list: &dyn UnknownListInterface) -> bool {
        self.clear();
        self.push_front_2(unknown_list)
    }

    /// Creates a new list with reference count 1 and returns it, filled by pushing this list's elements to its front.
    fn create_clone(&self) -> Rc<dyn UnknownListInterface> {
        let c = UnknownList::new();
        c.ref_count.set(1);
        c.push_front_2(self);
        c
    }

    /// Same walk as `enum_elements`.
    fn const_enum_elements(
        &self,
        enumerator: &dyn UnknownEnumerator,
        context: Option<&Rc<dyn Object>>,
        method_value: u32,
    ) -> bool {
        let mut i = 0usize;
        while let Some(e) = self.at(i) {
            enumerator.enumerate(e.as_ref(), context, method_value);
            i += 1;
        }
        true
    }
}

#[cfg(test)]
mod tests;
