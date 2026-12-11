use super::*;

#[test]
fn map_index_inserts_false_once() {
    let mut m = BTreeMap::new();
    assert!(!*map_index(&mut m, 0x10));
    assert_eq!(m.len(), 1);
    *map_index(&mut m, 0x10) = true;
    assert!(*map_index(&mut m, 0x10));
    assert_eq!(m.len(), 1);
    tree_clear(&mut m);
    assert!(m.is_empty());
}

#[test]
fn safe_swaps_guard_each_record_once_until_reset() {
    let mut s = Snd::new();
    let p = s.alloc(16, "rec");
    let before = s.bytes(p, 16).to_vec();
    type Swap = fn(&mut Snd, SndPtr) -> u8;
    type Reset = fn(&mut Snd);
    type Len = fn(&Snd) -> usize;
    type Case = (Swap, Reset, Len);
    let cases: [Case; 3] = [
        (safe_swap_enumlists, reset_swap_enumlists, |s| s.swapped_enum_lists.len()),
        (safe_swap_complinks, reset_swap_complinks, |s| s.swapped_comp_links.len()),
        (safe_swap_connectionlists, reset_swap_connectionlists, |s| s.swapped_connection_lists.len()),
    ];
    for (swap, reset, len) in cases {
        assert_eq!(swap(&mut s, p), 1);
        assert_eq!(swap(&mut s, p), 0, "second swap of the same record");
        assert_eq!(swap(&mut s, p + 8), 1);
        assert_eq!(len(&s), 2);
        reset(&mut s);
        assert_eq!(len(&s), 0);
        assert_eq!(swap(&mut s, p), 1, "swappable again after the reset");
    }
    // The swaps themselves are no-ops on this little-endian build.
    assert_eq!(s.bytes(p, 16), &before[..]);
}

#[test]
fn initializer_empties_the_maps() {
    let mut s = Snd::new();
    s.swapped_enum_lists.insert(1, true);
    s.swapped_comp_links.insert(2, true);
    s.swapped_connection_lists.insert(3, false);
    global_sub_i_enum_list_swap(&mut s);
    assert!(
        s.swapped_enum_lists.is_empty() && s.swapped_comp_links.is_empty() && s.swapped_connection_lists.is_empty()
    );
}
