//! Guards for the AEMS loaders' byte swapping. Big-endian AEMS data is swapped in place, and a record reachable from two places (an enum list shared by two events, a component link list shared by two outputs) must be swapped only once per load. The system-add and module-bank resolve loaders go through these guards, which remember swapped records in three ordered maps.
//! The maps are [`Snd`] fields (`BTreeMap<SndPtr, bool>`, same ordered lookup). Their tree nodes are only reached through these functions, so they are not held in `Mem`. The map operations are [`map_index`] and [`tree_clear`].

use std::collections::BTreeMap;

use crate::Snd;
use crate::cmn::saems::{swap_enumlist, swap_int, swap_short, swap_ushort};
use crate::mem::{Mem, SndPtr};

/// Returns the value for `key`, inserting `false` (a node with the key and a value-initialized bool) when absent.
pub fn map_index(map: &mut BTreeMap<SndPtr, bool>, key: SndPtr) -> &mut bool {
    map.entry(key).or_insert(false)
}

/// Destroys every node, leaving the map empty.
pub fn tree_clear(map: &mut BTreeMap<SndPtr, bool>) {
    map.clear();
}

/// Clears the enum-list swap record.
pub fn reset_swap_enumlists(s: &mut Snd) {
    tree_clear(&mut s.swapped_enum_lists);
}

/// Returns 0 if the enum list reader `p` was already swapped since the last reset. Otherwise swaps it, marks it as swapped, and returns 1.
pub fn safe_swap_enumlists(s: &mut Snd, p: SndPtr) -> u8 {
    if *map_index(&mut s.swapped_enum_lists, p) {
        return 0;
    }
    swap_enumlist(&mut s.mem, p);
    *map_index(&mut s.swapped_enum_lists, p) = true;
    1
}

/// Clears the component link swap record.
pub fn reset_swap_complinks(s: &mut Snd) {
    tree_clear(&mut s.swapped_comp_links);
}

/// As [`safe_swap_enumlists`], for a component link ([`swap_complink`]).
pub fn safe_swap_complinks(s: &mut Snd, p: SndPtr) -> u8 {
    if *map_index(&mut s.swapped_comp_links, p) {
        return 0;
    }
    swap_complink(&mut s.mem, p);
    *map_index(&mut s.swapped_comp_links, p) = true;
    1
}

/// Swaps the two `u16` fields at offsets 0 and 2; these are no-ops on this little-endian build.
pub fn swap_complink(m: &mut Mem, p: SndPtr) {
    swap_ushort(m, p);
    swap_ushort(m, p + 2);
}

/// Clears the connection list swap record.
pub fn reset_swap_connectionlists(s: &mut Snd) {
    tree_clear(&mut s.swapped_connection_lists);
}

/// As [`safe_swap_enumlists`], for a connection list ([`swap_connectlist`]).
pub fn safe_swap_connectionlists(s: &mut Snd, p: SndPtr) -> u8 {
    if *map_index(&mut s.swapped_connection_lists, p) {
        return 0;
    }
    swap_connectlist(&mut s.mem, p);
    *map_index(&mut s.swapped_connection_lists, p) = true;
    1
}

/// Swaps a 32-bit field at offset 0 and 16-bit fields at offsets 4 and 6; these are no-ops on this little-endian build.
pub fn swap_connectlist(m: &mut Mem, p: SndPtr) {
    swap_int(m, p);
    swap_short(m, p + 4);
    swap_short(m, p + 6);
}

/// Initializes the enum-list swap map as empty. Its destructor is registered for process exit; dropping the [`Snd`] plays that role here.
pub fn cxx_global_var_init(s: &mut Snd) {
    s.swapped_enum_lists = BTreeMap::new();
}

/// Initializes the component link swap map as empty.
pub fn cxx_global_var_init_1(s: &mut Snd) {
    s.swapped_comp_links = BTreeMap::new();
}

/// Initializes the connection list swap map as empty.
pub fn cxx_global_var_init_2(s: &mut Snd) {
    s.swapped_connection_lists = BTreeMap::new();
}

/// Module initializer: sets up the three swap maps in order. [`Snd::new`] runs it on load.
pub fn global_sub_i_enum_list_swap(s: &mut Snd) {
    cxx_global_var_init(s);
    cxx_global_var_init_1(s);
    cxx_global_var_init_2(s);
}

#[cfg(test)]
mod tests;
