//! The slot array: port of the original game module (cards R-O0-04 and R-O1-10).
//!
//! The type `SlotArray<T>` (a vector plus the head and tail of the free list) lives in
//! `ste_overlay_manager.rs`, where the manager keeps it; here are the methods of the template. The
//! original has no bodies: they come from the machine code (address in each method).
//!
//! The first word of each element is -1 in a slot in use; in a free slot it holds the index of the
//! next free (the list goes from the head to the tail; -1 = empty).

use crate::overlay_manager::{Decal, Overlay, RingDecal, SlotArray};
use framework::cast::*;

impl<T> SlotArray<T> {
    /// Destroys the elements from last to first, releasing each overlay's texture reference and freeing its owned buffer. Then resets the array to empty and marks the free list as empty.
    pub fn clear(&mut self) {
        while let Some(item) = self.items.pop() {
            drop(item);
        }
        self.free_head = u32::MAX;
        self.aux_head = u32::MAX;
    }

    /// Shared add logic for decals and ring decals, which differ only in element size. With no free slot, the copy is pushed to the back and its index (`size - 1`) is returned. With exactly one free slot, the free list becomes empty. Otherwise the free-list head advances to the next free index stored in the slot's word. The copy is written into the slot and its word is set to -1 to mark it in use. Returns the slot index.
    fn add_slot_by(&mut self, v: &T, word: impl Fn(&mut T) -> &mut u32) -> u32
    where
        T: Clone,
    {
        let head = self.free_head;
        if head == u32::MAX {
            self.items.push(v.clone());
            let last = self.items.len() - 1;
            *word(&mut self.items[last]) = u32::MAX;
            // `shrq; imull` (exact division by the stride) and `decl %eax`: 32 bits.
            return (self.items.len().trunc::<u32>()).wrapping_sub(1);
        }
        if head == self.aux_head {
            self.free_head = u32::MAX;
            self.aux_head = u32::MAX;
        } else {
            self.free_head = *word(&mut self.items[head as usize]);
        }
        self.items[head as usize] = v.clone();
        *word(&mut self.items[head as usize]) = u32::MAX;
        head
    }
}

impl SlotArray<Decal> {
    /// Adds a copy of the decal, copying all 48 bytes of the element.
    pub fn add_slot(&mut self, d: &Decal) -> u32 {
        self.add_slot_by(d, |x| &mut x.slot)
    }
}

impl SlotArray<RingDecal> {
    /// Adds a copy of the ring decal, copying all 36 bytes of the element.
    pub fn add_slot(&mut self, r: &RingDecal) -> u32 {
        self.add_slot_by(r, |x| &mut x.slot)
    }
}

impl SlotArray<Overlay> {
    /// Adds a clone of the overlay using the same slot logic. With no free slot, the clone is pushed to the back. With a free slot, it is assigned into that slot. Either way the clone takes its own reference to the new texture, and the old texture's reference is released when the assignment drops the previous value.
    pub fn add_slot(&mut self, o: &Overlay) -> u32 {
        self.add_slot_by(o, |x| &mut x.slot)
    }
}
