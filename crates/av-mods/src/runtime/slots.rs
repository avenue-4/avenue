//! Stable handles to the loaded mods. A [`ModKey`] names one load of one mod: unloading frees its slot and bumps the
//! slot's generation, so a job, Part or system that still carries the old key can never reach the mod that reuses the
//! slot. This exists only in Avenue, since the original game has no mods; it is a tiny generational vector rather
//! than a new crate.

/// A handle to one load of one mod: the slot and the generation the slot had when the mod was put in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModKey {
    index: u32,
    generation: u32,
}

impl ModKey {
    /// A key no slot ever has (a placeholder while a mod is checked before it is inserted).
    pub(crate) const DANGLING: ModKey = ModKey { index: u32::MAX, generation: u32::MAX };

    /// The slot number (reused after an unload; never compare it alone).
    #[must_use]
    pub fn slot(self) -> u32 {
        self.index
    }

    /// The generation of the slot this key was made for.
    #[must_use]
    pub fn generation(self) -> u32 {
        self.generation
    }
}

struct Slot<T> {
    generation: u32,
    value: Option<T>,
}

/// A vector whose entries keep their [`ModKey`] for as long as they live; freed slots are reused.
pub(crate) struct SlotVec<T> {
    slots: Vec<Slot<T>>,
    free: Vec<u32>,
    len: usize,
}

impl<T> Default for SlotVec<T> {
    fn default() -> Self {
        SlotVec { slots: Vec::new(), free: Vec::new(), len: 0 }
    }
}

impl<T> SlotVec<T> {
    /// Puts `value` in a free slot (the most recently freed one first) or a new one.
    pub fn insert(&mut self, value: T) -> ModKey {
        self.len += 1;
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.value = Some(value);
            return ModKey { index, generation: slot.generation };
        }
        let index = u32::try_from(self.slots.len()).expect("fewer than 2^32 mods");
        self.slots.push(Slot { generation: 0, value: Some(value) });
        ModKey { index, generation: 0 }
    }

    /// Takes the value out; the key and every copy of it are dead from now on.
    pub fn remove(&mut self, key: ModKey) -> Option<T> {
        let slot = self.slots.get_mut(key.index as usize)?;
        if slot.generation != key.generation {
            return None;
        }
        let value = slot.value.take()?;
        slot.generation = slot.generation.wrapping_add(1);
        self.free.push(key.index);
        self.len -= 1;
        Some(value)
    }

    pub fn get(&self, key: ModKey) -> Option<&T> {
        let slot = self.slots.get(key.index as usize)?;
        if slot.generation == key.generation { slot.value.as_ref() } else { None }
    }

    pub fn get_mut(&mut self, key: ModKey) -> Option<&mut T> {
        let slot = self.slots.get_mut(key.index as usize)?;
        if slot.generation == key.generation { slot.value.as_mut() } else { None }
    }

    /// The live entries.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.len
    }

    /// The slots ever made, live or free: what an unload/reload loop must keep flat.
    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    /// The live entries in slot order (not load order; `Mods::order` has that).
    pub fn iter(&self) -> impl Iterator<Item = (ModKey, &T)> {
        self.slots.iter().zip(0u32..).filter_map(|(slot, index)| {
            slot.value.as_ref().map(|value| (ModKey { index, generation: slot.generation }, value))
        })
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.slots.iter_mut().filter_map(|slot| slot.value.as_mut())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_removed_key_is_dead_even_when_its_slot_is_reused() {
        let mut slots = SlotVec::default();
        let a = slots.insert("a");
        let b = slots.insert("b");
        assert_eq!(slots.remove(a), Some("a"));
        assert_eq!(slots.get(a), None);
        assert_eq!(slots.remove(a), None, "a second remove finds nothing");
        let c = slots.insert("c");
        assert_eq!(c.slot(), a.slot(), "the freed slot is reused");
        assert_ne!(c, a);
        assert_eq!(slots.get(a), None, "the old key does not reach the new value");
        assert_eq!(slots.get(c), Some(&"c"));
        assert_eq!(slots.get(b), Some(&"b"));
        assert_eq!((slots.len(), slots.slot_count()), (2, 2));
    }

    #[test]
    fn a_remove_insert_loop_keeps_the_slot_count_flat() {
        let mut slots = SlotVec::default();
        let mut key = slots.insert(0);
        for round in 1..=50 {
            assert_eq!(slots.remove(key), Some(round - 1));
            key = slots.insert(round);
        }
        assert_eq!((slots.len(), slots.slot_count()), (1, 1));
        assert_eq!(key.generation(), 50);
        assert_eq!(slots.iter().map(|(k, v)| (k, *v)).collect::<Vec<_>>(), [(key, 50)]);
    }
}
