//! `SafeListIterator`: port of the original game module (sheet R4-O0-13).
//!
//! The original is a template over libc++ `std::list<T>`: `SafeList`<T> keeps the list (a
//! sentinel node at the start, plus its size), a list of its live iterators in `iterators` and a
//! change counter. An iterator holds a pointer to its current node (`cur`) and a pointer to its
//! owner. Here the list is an arena of nodes (index 0 is the sentinel) with the same links, so the
//! node order and the iterator position follow the original exactly.

use std::cell::RefCell;
use std::rc::Rc;

/// A node of the list, as in libc++: a link to the previous node, a link to the next node and the
/// value.
#[derive(Clone, Debug)]
pub struct SafeListNode<T> {
    pub prev: usize,
    pub next: usize,
    pub value: Option<T>,
}

/// `SafeList`<T>: the list (its nodes and size), the live iterators (`iterators`) and the change
/// counter.
#[derive(Debug)]
pub struct SafeList<T> {
    /// Node 0 is the sentinel (`end()`).
    pub nodes: Vec<SafeListNode<T>>,
    pub size: u64,
    /// The ids of the live iterators, in insertion order.
    pub iterators: Vec<u64>,
    pub change_count: i32,
}

impl<T> Default for SafeList<T> {
    fn default() -> Self {
        Self {
            nodes: vec![SafeListNode { prev: 0, next: 0, value: None }],
            size: 0,
            iterators: Vec::new(),
            change_count: 0,
        }
    }
}

impl<T: Clone> SafeList<T> {
    /// The values from begin to end.
    pub fn values(&self) -> Vec<T> {
        let mut out = Vec::new();
        let mut n = self.nodes[0].next;
        while n != 0 {
            out.push(self.nodes[n].value.clone().expect("node value"));
            n = self.nodes[n].next;
        }
        out
    }
    /// `push_back` (libc++ `__link_nodes_at_back`).
    pub fn push_back(&mut self, v: T) -> usize {
        let idx = self.alloc(v);
        self.link_before(0, idx);
        self.size += 1;
        idx
    }
    fn alloc(&mut self, v: T) -> usize {
        self.nodes.push(SafeListNode { prev: 0, next: 0, value: Some(v) });
        self.nodes.len() - 1
    }
    /// Links `new` before `at` (`new.next = at; new.prev = at.prev; at.prev.next = new;
    /// at.prev = new`).
    fn link_before(&mut self, at: usize, new: usize) {
        let p = self.nodes[at].prev;
        self.nodes[new].prev = p;
        self.nodes[new].next = at;
        self.nodes[p].next = new;
        self.nodes[at].prev = new;
    }
}

/// `SafeListIterator`<T>: the current node (`cur`) and the owner.
#[derive(Debug)]
pub struct SafeListIterator<T> {
    /// Index into the owner's nodes; 0 is `end()`.
    pub cur: usize,
    pub owner: Option<Rc<RefCell<SafeList<T>>>>,
    /// Stands for the iterator's address in the owner's iterator list.
    pub id: u64,
}

impl<T: Clone> SafeListIterator<T> {
    /// Does nothing without an owner. At `end()` the value goes to the back.
    /// Otherwise it goes right after the current node and the iterator steps back to the previous node (`cur = cur->prev`).
    /// Then the size and the change counter increase.
    pub fn add_after(&mut self, v: &T) {
        let Some(owner) = self.owner.clone() else { return };
        let mut l = owner.borrow_mut();
        let cur = self.cur;
        let new = l.alloc(v.clone());
        if cur != 0 {
            self.cur = l.nodes[cur].prev;
            let next = l.nodes[cur].next;
            l.link_before(next, new);
        } else {
            l.link_before(0, new);
        }
        l.size += 1;
        l.change_count = l.change_count.wrapping_add(1);
    }

    /// The owner removes this iterator from its list (every entry equal to it is removed), then the iterator is freed.
    pub fn release(self) {
        if let Some(owner) = &self.owner {
            owner.borrow_mut().iterators.retain(|&i| i != self.id);
        }
    }
}
