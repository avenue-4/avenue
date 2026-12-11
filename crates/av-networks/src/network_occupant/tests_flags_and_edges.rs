//! Pure state of a network occupant: network flags, rotation and flip, edge configuration folds, costs. No services are needed.
use super::*;

fn occ() -> Rc<NetworkOccupant> {
    NetworkOccupant::new_rc()
}

fn store(primary_type: u8, primary_config: u32, extra: &[(u8, u32)]) -> EdgeConnectionStore {
    EdgeConnectionStore {
        count: u8::try_from(extra.len()).unwrap(),
        primary_type,
        primary_config,
        extra: if extra.is_empty() {
            None
        } else {
            Some(extra.iter().map(|&(t, c)| EdgeConnection { network_type: t, config: c }).collect())
        },
    }
}

/// Behaviour: `has_network_flag` needs every requested bit. Why: the original tests `flags & f == f`, so asking for two bits when one is set answers no.
#[test]
fn has_network_flag_needs_all_bits() {
    let o = occ();
    o.network_flag.set(0b0101);
    assert!(o.has_network_flag(0b0101));
    assert!(o.has_network_flag(0b0001));
    assert!(!o.has_network_flag(0b0111));
}

/// Behaviour: `has_any_network_flag` answers yes when at least one bit matches. Why: the original masks and compares against zero.
#[test]
fn has_any_network_flag_needs_one_bit() {
    let o = occ();
    o.network_flag.set(0b0100);
    assert!(o.has_any_network_flag(0b0110));
    assert!(!o.has_any_network_flag(0b0011));
}

/// Behaviour: asking for no bits at all. Why: an empty mask is contained in any flag set, but matches no bit.
#[test]
fn empty_mask_is_all_but_not_any() {
    let o = occ();
    o.network_flag.set(0xffff);
    assert!(o.has_network_flag(0));
    assert!(!o.has_any_network_flag(0));
}

/// Behaviour: the flag getter returns the raw word. Why: saves and the rest of the game read the whole word.
#[test]
fn get_network_flag_returns_word() {
    let o = occ();
    o.network_flag.set(0xdead_beef);
    assert_eq!(o.get_network_flag(), 0xdead_beef);
}

/// Behaviour: setting flags ORs them in. Why: the original does `networkFlag |= a2`.
#[test]
fn set_network_flag_ors_bits() {
    let o = occ();
    o.network_flag.set(0x1);
    o.set_network_flag(&BaseVirtuals, 0x6);
    assert_eq!(o.get_network_flag(), 0x7);
    o.set_network_flag(&BaseVirtuals, 0x6);
    assert_eq!(o.get_network_flag(), 0x7, "setting twice changes nothing");
}

/// Behaviour: clearing flags removes only the named bits. Why: the original does `networkFlag &= ~a2`.
#[test]
fn clear_network_flag_removes_only_named_bits() {
    let o = occ();
    o.network_flag.set(0x7);
    o.clear_network_flag(&BaseVirtuals, 0x2);
    assert_eq!(o.get_network_flag(), 0x5);
    o.clear_network_flag(&BaseVirtuals, 0x2);
    assert_eq!(o.get_network_flag(), 0x5, "clearing an unset bit is a no-op");
}

/// Behaviour: the immovable flag is bit 22 and `set_immovable` toggles it. Why: the original sets or clears flag 0x400000 through the flag setters.
#[test]
fn immovable_flag_round_trip() {
    let o = occ();
    assert!(!o.is_immovable(&BaseVirtuals));
    o.set_immovable(&BaseVirtuals, true);
    assert_eq!(o.get_network_flag(), 0x40_0000);
    assert!(o.is_immovable(&BaseVirtuals));
    o.set_immovable(&BaseVirtuals, false);
    assert!(!o.is_immovable(&BaseVirtuals));
}

/// Behaviour: the usable flag is bit 28. Why: the original asks for flag 0x10000000 to know if the piece is usable.
#[test]
fn usable_reads_bit_28() {
    let o = occ();
    assert!(!o.is_usable(&BaseVirtuals));
    o.network_flag.set(0x1000_0000);
    assert!(o.is_usable(&BaseVirtuals));
}

/// Behaviour: clearing the usable flag when it is not set posts nothing and changes nothing. Why: the original only announces the change when the bit is currently set.
#[test]
fn clearing_unset_usable_is_silent() {
    let w = av_testkit::World::builder().bus().build();
    let o = occ();
    o.network_flag.set(0x2);
    o.set_usable(&BaseVirtuals, false);
    assert_eq!(o.get_network_flag(), 0x2);
    assert!(w.sent().is_empty(), "nothing is posted when the usable bit was clear");
    // Control: clearing the bit while it is set does announce the change (message 0x89d3e9f3).
    o.network_flag.set(0x1000_0002);
    o.set_usable(&BaseVirtuals, false);
    assert_eq!(o.get_network_flag(), 0x2);
    let sent = w.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].id, 0x89d3_e9f3);
}

/// Behaviour: the support pylon is bit 30 of the flags. Why: the original reads `(flags >> 24) & 0x40`.
#[test]
fn support_pylon_is_bit_30() {
    let o = occ();
    o.network_flag.set(0x4000_0000);
    assert!(o.is_support_pylon_present());
    o.network_flag.set(0xbfff_ffff);
    assert!(!o.is_support_pylon_present());
}

/// Behaviour: the lit state is bit 29 of the flags. Why: the original reads `(flags >> 24) & 0x20`.
#[test]
fn lit_is_bit_29() {
    let o = occ();
    assert!(!o.is_lit());
    o.network_flag.set(0x2000_0000);
    assert!(o.is_lit());
    o.network_flag.set(0xdfff_ffff);
    assert!(!o.is_lit());
}

/// Behaviour: a network occupant never can be lit by itself. Why: the original answers no and lets derived classes override.
#[test]
fn base_cannot_be_lit() {
    assert!(!occ().can_be_lit());
}

/// Behaviour: the class id the save uses. Why: the original returns -910140306, which is the id the save files carry.
#[test]
fn class_id_matches_saves() {
    assert_eq!(occ().get_gzclsid(), 0xc9c0_5c6e);
    assert_eq!(0xc9c0_5c6eu32.cast_signed(), -910_140_306);
}

/// Behaviour: the base is not globally managed. Why: the original answers no.
#[test]
fn not_managed_globally() {
    assert!(!occ().is_managed_globally());
}

/// Behaviour: the rotation is the low seven bits of the rotation-and-flip byte. Why: bit 7 is the flip.
#[test]
fn rotation_masks_flip_bit() {
    let o = occ();
    for r in 0u8..4 {
        o.set_rotation_and_flip(r | 0x80);
        assert_eq!(o.get_rotation(), i32::from(r));
        assert!(o.get_flip());
        o.set_rotation_and_flip(r);
        assert_eq!(o.get_rotation(), i32::from(r));
        assert!(!o.get_flip());
    }
}

/// Behaviour: the raw rotation-and-flip getter is zero-extended. Why: the byte is unsigned, so 0x83 reads 131 and not a negative number.
#[test]
fn rotation_and_flip_is_zero_extended() {
    let o = occ();
    o.set_rotation_and_flip(0x83);
    assert_eq!(o.get_rotation_and_flip(), 131);
}

/// Behaviour: the demolition cost keeps 64-bit values, including negative ones. Why: the original stores a long long.
#[test]
fn cost_of_demolition_round_trip() {
    let o = occ();
    assert_eq!(o.get_cost_of_demolition(), 0);
    o.set_cost_of_demolition(5_000_000_000);
    assert_eq!(o.get_cost_of_demolition(), 5_000_000_000);
    o.set_cost_of_demolition(-7);
    assert_eq!(o.get_cost_of_demolition(), -7);
}

/// Behaviour: the piece id getter returns what was set. Why: it is a plain member read.
#[test]
fn piece_id_reads_member() {
    let o = occ();
    o.piece_id.set(0x1234);
    assert_eq!(o.piece_id(), 0x1234);
}

/// Behaviour: a network type is "of type" when its flag bit is set; the flag of type `t` is `1 << t`. Why: the original maps each of the 13 types to one bit.
#[test]
fn is_of_type_uses_one_bit_per_type() {
    let o = occ();
    o.network_flag.set(1 << 6);
    assert!(o.is_of_type(&BaseVirtuals, 6));
    assert!(!o.is_of_type(&BaseVirtuals, 5));
    assert!(!o.is_of_type(&BaseVirtuals, 7));
}

/// Behaviour: marking lighting as needing an update clears bit 15 only. Why: the original clears flag 0x8000 and nothing else.
#[test]
fn mark_lighting_update_clears_bit_15() {
    let o = occ();
    o.network_flag.set(0x8003);
    o.mark_lighting_update_needed(&BaseVirtuals);
    assert_eq!(o.get_network_flag(), 0x3);
}

/// Behaviour: active edges of an occupant with one primary config: a bit per edge byte with any of the low three bits set. Why: the original folds each byte with `(b & 7) + 7 & 8`.
#[test]
fn active_edges_one_bit_per_edge_byte() {
    let o = occ();
    o.edge_store.replace(store(2, 0x0100_0001, &[]));
    assert_eq!(o.get_active_edges(), 0b1001);
    o.edge_store.replace(store(2, 0x0000_0700, &[]));
    assert_eq!(o.get_active_edges(), 0b0010);
}

/// Behaviour: the edge value bit 3 and above does not count as an active edge. Why: the fold keeps only the low three bits of each byte.
#[test]
fn active_edges_ignore_high_bits() {
    let o = occ();
    o.edge_store.replace(store(2, 0x0808_0808, &[]));
    assert_eq!(o.get_active_edges(), 0);
}

/// Behaviour: with extra network types, the active edges are the union of all configs. Why: the original ORs the primary config with every extra entry.
#[test]
fn active_edges_union_all_types() {
    let o = occ();
    o.edge_store.replace(store(2, 0x0000_0001, &[(4, 0x0001_0000), (5, 0x0100_0000)]));
    assert_eq!(o.get_active_edges(), 0b1101);
}

/// Behaviour: active edges for one type look at that type only, whether it is the primary or an extra one. Why: the original reads the matching config.
#[test]
fn active_edges_for_type_selects_config() {
    let o = occ();
    o.edge_store.replace(store(2, 0x0000_0001, &[(4, 0x0001_0000)]));
    assert_eq!(o.get_active_edges_for_type(2), 0b0001);
    assert_eq!(o.get_active_edges_for_type(4), 0b0100);
}

/// Behaviour: a type the occupant does not carry has no active edges. Why: the original falls back to a zero config.
#[test]
fn active_edges_for_unknown_type_is_zero() {
    let o = occ();
    o.edge_store.replace(store(2, 0x0101_0101, &[(4, 0x0001_0000)]));
    assert_eq!(o.get_active_edges_for_type(9), 0);
    assert_eq!(o.get_active_edges_for_type_no_group(9), 0);
    assert_eq!(o.get_edge_types_flag(9), 0);
}

/// Behaviour: the no-group variant ignores the group bit of each byte. Why: it keeps only the low two bits per byte, so a byte of 4 is not an edge.
#[test]
fn active_edges_no_group_keeps_two_bits() {
    let o = occ();
    o.edge_store.replace(store(2, 0x0402_0301, &[]));
    assert_eq!(o.get_active_edges_for_type_no_group(2), 0b0111);
    assert_eq!(o.get_active_edges_for_type(2), 0b1111);
}

/// Behaviour: grouped edges report bit 2 of each byte across all types. Why: the original ORs all configs and keeps `0x04040404`.
#[test]
fn grouped_edges_union_group_bits() {
    let o = occ();
    o.edge_store.replace(store(2, 0x0000_0004, &[(4, 0x0400_0000)]));
    assert_eq!(o.get_grouped_edges(), 0b1001);
    o.edge_store.replace(store(2, 0x0303_0303, &[]));
    assert_eq!(o.get_grouped_edges(), 0);
}

/// Behaviour: an occupant with an empty edge store has no edges of any kind. Why: all configs are zero.
#[test]
fn empty_store_has_no_edges() {
    let o = occ();
    assert_eq!(o.get_active_edges(), 0);
    assert_eq!(o.get_grouped_edges(), 0);
}

/// Behaviour: `get_edge_types_flag` returns the raw config of that type. Why: it is the inline lookup the original uses everywhere.
#[test]
fn edge_types_flag_returns_raw_config() {
    let o = occ();
    o.edge_store.replace(store(2, 0x0a0b_0c0d, &[(4, 0x1122_3344)]));
    assert_eq!(o.get_edge_types_flag(2), 0x0a0b_0c0d);
    assert_eq!(o.get_edge_types_flag(4), 0x1122_3344);
}

/// Behaviour: the arrow edge mask is one bit per edge byte, set when the low two bits are non-zero. Why: the original folds `(b & 3) + 3 & 4` and gathers the four bits with one multiply.
#[test]
fn arrow_edge_mask_per_byte() {
    assert_eq!(arrow_edge_mask(0), 0);
    assert_eq!(arrow_edge_mask(0x0000_0001), 0b0001);
    assert_eq!(arrow_edge_mask(0x0000_0200), 0b0010);
    assert_eq!(arrow_edge_mask(0x0003_0000), 0b0100);
    assert_eq!(arrow_edge_mask(0x0100_0000), 0b1000);
    assert_eq!(arrow_edge_mask(0x0101_0101), 0b1111);
    assert_eq!(arrow_edge_mask(0x0404_0404), 0, "bit 2 is the group bit, not an edge");
}

/// Behaviour: the active-edge folds are pure functions of the four bytes. Why: all 16 byte patterns of 0 and 1 map to the matching bit pattern.
#[test]
fn active_edges_all_sixteen_patterns() {
    for m in 0u32..16 {
        let cfg = (0..4).fold(0u32, |a, i| if m >> i & 1 != 0 { a | 1 << (8 * i) } else { a });
        assert_eq!(active_edges(cfg), i32::try_from(m).unwrap());
        assert_eq!(active_edges_no_group(cfg), i32::try_from(m).unwrap());
    }
}

/// Behaviour: version 5 flags keep bits 0..4. Why: the conversion copies the low five bits and moves the rest.
#[test]
fn convert_v5_keeps_low_bits() {
    let r = convert_network_flags_v5(0x1f | 0x80);
    assert_eq!(r & 0x1f, 0x1f);
}

/// Behaviour: version 5 bits 5 and 6 move to bits 18 and 19. Why: the original shifts them left by 13.
#[test]
fn convert_v5_moves_bits_5_6() {
    assert_eq!(convert_network_flags_v5(0x80 | 0x20) & 0xc_0000, 0x4_0000);
    assert_eq!(convert_network_flags_v5(0x80 | 0x40) & 0xc_0000, 0x8_0000);
}

/// Behaviour: version 5 bits 9..12 move to bits 23..26. Why: the original shifts them left by 14.
#[test]
fn convert_v5_moves_bits_9_to_12() {
    assert_eq!(convert_network_flags_v5(0x80 | 0x200) & 0x780_0000, 0x80_0000);
    assert_eq!(convert_network_flags_v5(0x80 | 0x1000) & 0x780_0000, 0x400_0000);
}

/// Behaviour: version 5 bit 16 becomes the usable flag. Why: old `0x10000` maps to `0x10000000`.
#[test]
fn convert_v5_usable() {
    assert_eq!(convert_network_flags_v5(0x80 | 0x1_0000) & 0x1000_0000, 0x1000_0000);
}

/// Behaviour: version 5 bit 7 decides bits 25..27. Why: without it the result keeps only bit 27, with it the converted bits stay as they are.
#[test]
fn convert_v5_without_bit_7_sets_bit_27_only() {
    let r = convert_network_flags_v5(0);
    assert_eq!(r & 0x0e00_0000, 0x0800_0000);
    let with = convert_network_flags_v5(0x80);
    assert_eq!(with & 0x0e00_0000, 0);
}

/// Behaviour: the old complex piece origin is the cell of the middle of vertex 0 and vertex 2 plus the offset, over 16. Why: cells are 16 metres wide.
#[test]
fn old_origin_is_cell_of_midpoint() {
    let mut v = [NetworkVertex::default(); 4];
    v[0].pos = [0.0, 0.0, 0.0];
    v[2].pos = [32.0, 0.0, 48.0];
    assert_eq!(old_complex_piece_origin(&v, 0.0, 0.0), (1, 1));
    v[2].pos = [40.0, 0.0, 70.0];
    assert_eq!(old_complex_piece_origin(&v, 0.0, 0.0), (1, 2));
}

/// Behaviour: the offsets move the origin and negative positions round down. Why: the original floors, so -1 metre is cell -1.
#[test]
fn old_origin_floors_negative() {
    let mut v = [NetworkVertex::default(); 4];
    v[0].pos = [-2.0, 0.0, -2.0];
    v[2].pos = [0.0, 0.0, 0.0];
    assert_eq!(old_complex_piece_origin(&v, 0.0, 0.0), (-1, -1));
    assert_eq!(old_complex_piece_origin(&v, 17.0, 33.0), (1, 2));
}
