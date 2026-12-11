//! The list of burnt flora occupants, in the order they burnt.
//!
//! The daily clean-up takes entries from the front, and every flora occupant that leaves the city is
//! looked up so its entry can be dropped. The entries live in a queue, so taking the oldest is free, and a
//! count per occupant answers "is it listed?" without a walk, so the notice for a healthy tree (by far the
//! common case) costs nothing. A listed occupant is still found by a front-to-back search, which keeps the
//! first-match erase of the list exactly as it was.

use std::collections::{HashMap, VecDeque};
use std::ops::Index;
use std::rc::Rc;

use av_iface::OccupantInterface;

/// One entry: a burnt flora occupant, or an empty slot read back from a save.
pub type BurntEntry = Option<Rc<dyn OccupantInterface>>;

/// The identity an entry is matched by: the occupant's address, or 0 for an empty entry.
fn key_of(entry: Option<&Rc<dyn OccupantInterface>>) -> usize {
    entry.map_or(0, |o| Rc::as_ptr(o).cast::<()>().addr())
}

/// Burnt flora in burn order, with a count of the entries holding each occupant.
#[derive(Default)]
pub struct BurntList {
    entries: VecDeque<BurntEntry>,
    /// How many entries hold each occupant, keyed by [`key_of`]. Never iterated, so its order is irrelevant.
    listed: HashMap<usize, u32>,
}

impl BurntList {
    /// The number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the list has no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entries, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &BurntEntry> {
        self.entries.iter()
    }

    /// Appends an entry at the back.
    pub fn push(&mut self, entry: BurntEntry) {
        *self.listed.entry(key_of(entry.as_ref())).or_insert(0) += 1;
        self.entries.push_back(entry);
    }

    /// Takes the oldest entry, if any.
    pub fn pop_front(&mut self) -> Option<BurntEntry> {
        #[cfg(test)]
        super::tests_burnt_scaling::count(1);
        let entry = self.entries.pop_front()?;
        self.forget(key_of(entry.as_ref()));
        Some(entry)
    }

    /// Erases the first entry holding `occ` (an empty entry when `occ` is absent) and returns it; an
    /// occupant that is not listed is answered from the counts without searching.
    pub fn remove_first(&mut self, occ: Option<&Rc<dyn OccupantInterface>>) -> Option<BurntEntry> {
        let key = key_of(occ);
        #[cfg(test)]
        super::tests_burnt_scaling::count(1);
        if !self.listed.contains_key(&key) {
            return None;
        }
        let i = self.entries.iter().position(|e| key_of(e.as_ref()) == key)?;
        #[cfg(test)]
        super::tests_burnt_scaling::count(i + 1 + i.min(self.entries.len() - 1 - i));
        let entry = self.entries.remove(i)?;
        self.forget(key);
        Some(entry)
    }

    /// Drops every entry.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.listed.clear();
    }

    /// Takes every entry out, oldest first, leaving the list empty.
    pub fn take_all(&mut self) -> Vec<BurntEntry> {
        self.listed.clear();
        self.entries.drain(..).collect()
    }

    /// Replaces the entries with `entries`, oldest first.
    pub fn replace_all(&mut self, entries: Vec<BurntEntry>) {
        self.clear();
        self.extend(entries);
    }

    /// The entries as one slice, oldest first.
    pub fn as_slice(&mut self) -> &[BurntEntry] {
        self.entries.make_contiguous()
    }

    fn forget(&mut self, key: usize) {
        if let Some(n) = self.listed.get_mut(&key) {
            *n -= 1;
            if *n == 0 {
                self.listed.remove(&key);
            }
        }
    }
}

impl Extend<BurntEntry> for BurntList {
    fn extend<I: IntoIterator<Item = BurntEntry>>(&mut self, entries: I) {
        for entry in entries {
            self.push(entry);
        }
    }
}

impl Index<usize> for BurntList {
    type Output = BurntEntry;

    fn index(&self, i: usize) -> &BurntEntry {
        &self.entries[i]
    }
}
