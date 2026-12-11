//! Where each pipe sits in the simulator's pipe list, found without walking the list.

use std::collections::HashMap;

/// The positions of the pipes in the pipe list.
///
/// Every entry of the list (null entries included) carries a stamp, and the stamps grow along the list, so
/// the first entry holding a pipe is found by a binary search for that pipe's oldest stamp. Erasing an entry
/// drops its stamp and touches no other pipe, so bulldozing a network costs a fixed amount of index work per
/// pipe. A pipe listed more than once (a save can hold that) keeps all its stamps, oldest first, so a lookup
/// always answers the first matching entry, as a front-to-back search of the list would.
#[derive(Default)]
pub(super) struct PipeIndex {
    /// One stamp per entry of the pipe list, in list order (strictly increasing).
    stamps: Vec<u64>,
    /// The stamps of the entries holding each pipe, keyed by the pipe's address, oldest first. Never
    /// iterated, so its order is irrelevant.
    by_pipe: HashMap<usize, Vec<u64>>,
    /// The stamp of the next appended entry.
    next: u64,
}

impl PipeIndex {
    /// Forgets every entry.
    pub(super) fn clear(&mut self) {
        self.stamps.clear();
        self.by_pipe.clear();
        self.next = 0;
    }

    /// Records an entry appended to the end of the list: the pipe at `key`, or a null entry.
    pub(super) fn push(&mut self, key: Option<usize>) {
        let stamp = self.next;
        self.next += 1;
        self.stamps.push(stamp);
        #[cfg(test)]
        super::tests_pipe_index::count(1);
        if let Some(key) = key {
            self.by_pipe.entry(key).or_default().push(stamp);
            #[cfg(test)]
            super::tests_pipe_index::count(1);
        }
    }

    /// The position of the first entry holding the pipe at `key`.
    pub(super) fn first(&self, key: usize) -> Option<usize> {
        let stamp = *self.by_pipe.get(&key)?.first()?;
        Some(self.stamps.binary_search(&stamp).expect("every indexed stamp is in the stamp list"))
    }

    /// Records that the entry at `pos`, the first one holding the pipe at `key`, was erased from the list.
    pub(super) fn remove_first(&mut self, key: usize, pos: usize) {
        self.stamps.remove(pos);
        #[cfg(test)]
        super::tests_pipe_index::count(1);
        if let Some(stamps) = self.by_pipe.get_mut(&key) {
            stamps.remove(0);
            if stamps.is_empty() {
                self.by_pipe.remove(&key);
            }
            #[cfg(test)]
            super::tests_pipe_index::count(1);
        }
    }
}
