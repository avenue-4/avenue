use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};

/// IID for UnknownListInterface the interface lookup.
pub const IID_IGZUNKNOWNLIST: u32 = 302;

/// Trait for opaque objects stored in the unknown list.
/// In the original, this is Object with AddRef/Release/the interface lookup.
pub trait ListElement: Send + Sync {
    fn add_ref(&self) -> u32;
    fn release(&self) -> u32;
    fn query_interface(&self, iid: u32) -> bool;
}

/// List of COM-style unknown objects.
/// Backed by a linked list whose elements are reference-counted.
/// Supports `push_front`, `push_back`, `pop_front`, `pop_back`, `get_element`, and enumeration.
pub struct UnknownList<T: Clone> {
    elements: VecDeque<T>,
    ref_count: AtomicU32,
}

impl<T: Clone> UnknownList<T> {
    pub fn new() -> Self {
        Self { elements: VecDeque::new(), ref_count: AtomicU32::new(1) }
    }

    pub fn add_ref(&self) -> u32 {
        self.ref_count.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn release(&self) -> u32 {
        let prev = self.ref_count.fetch_sub(1, Ordering::SeqCst);
        prev - 1
    }

    pub fn ref_count(&self) -> u32 {
        self.ref_count.load(Ordering::SeqCst)
    }

    pub fn size(&self) -> usize {
        self.elements.len()
    }

    pub fn is_empty(&self) -> bool {
        self.elements.is_empty()
    }

    pub fn get_element(&self, index: usize) -> Option<&T> {
        self.elements.get(index)
    }

    pub fn push_front(&mut self, element: T) {
        self.elements.push_front(element);
    }

    pub fn push_back(&mut self, element: T) {
        self.elements.push_back(element);
    }

    pub fn pop_front(&mut self) -> Option<T> {
        self.elements.pop_front()
    }

    pub fn pop_back(&mut self) -> Option<T> {
        self.elements.pop_back()
    }

    pub fn peek_front(&self) -> Option<&T> {
        self.elements.front()
    }

    pub fn peek_back(&self) -> Option<&T> {
        self.elements.back()
    }

    pub fn clear(&mut self) {
        self.elements.clear();
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.elements.iter()
    }

    pub fn push_front_list(&mut self, other: &UnknownList<T>) {
        for elem in other.elements.iter().rev() {
            self.elements.push_front(elem.clone());
        }
    }

    pub fn push_back_list(&mut self, other: &UnknownList<T>) {
        for elem in &other.elements {
            self.elements.push_back(elem.clone());
        }
    }

    pub fn copy_from(&mut self, other: &UnknownList<T>) {
        self.elements.clear();
        for elem in &other.elements {
            self.elements.push_back(elem.clone());
        }
    }

    pub fn create_clone(&self) -> UnknownList<T> {
        let mut clone = UnknownList::new();
        clone.copy_from(self);
        clone
    }

    pub fn enumerate<F: FnMut(&T) -> bool>(&self, mut callback: F) -> bool {
        for elem in &self.elements {
            if !callback(elem) {
                return false;
            }
        }
        true
    }
}

impl<T: Clone> Default for UnknownList<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
