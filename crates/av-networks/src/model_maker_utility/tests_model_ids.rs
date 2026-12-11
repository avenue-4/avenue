//! Model instance lookup for occupants and network pieces: the per-zoom level-of-detail table, the
//! counter-rotation of rotated model IDs, the six model-list property layouts, the night variant
//! and the zoom mask, the occupant orientation/state query, and the building-style and
//! model-class queries.
//!
//! The LOD offset is never changed here: only the renderer sets it, so every lookup below reads
//! the identity row (LOD = zoom).
use std::rc::Rc;

use super::*;
use crate::test_doubles::{Building, Flora, Foundation, Landfill, Occ, Prop, dyn_occ, holder_with, set_u32};

/// Plain layout: group, instance, model.
const K20: u32 = 0x2781_2820;
/// Rotated layout: group, instance, base model (rotation and LOD added).
const K21: u32 = 0x2781_2821;
/// Table layout: group, instance, 20 models (4 rotations per LOD).
const K22: u32 = 0x2781_2822;
/// Per-LOD layout: group, instance, one model per LOD.
const K23: u32 = 0x2781_2823;
/// Multi-model layout: records of start index, position, kind and a nested layout.
const K24: u32 = 0x2781_2824;
/// Rotated layout whose model also carries the start index in its high half.
const K25: u32 = 0x2781_2825;
/// Added to every model-list property ID for the night variant.
const NIGHT: u32 = 0x100;
/// The per-zoom visibility mask.
const ZOOM_MASK: u32 = 0x0abf_c024;
/// The model-class list.
const MODEL_CLASS: u32 = 0xea12_3cef;
/// Present: the occupant type below takes the first model class instead of the prop-state pairs.
const CLASS_IGNORES_STATE: u32 = 0x4a70_d491;
/// The occupant type whose model class may depend on its prop state.
const STATEFUL_TYPE: u32 = 0xa823_821e;
/// Present: never use building-style models.
const NO_BUILDING_STYLE: u32 = 0xe982_2d62;
/// Present: a foundation does not use building-style models.
const FOUNDATION_OWN_MODEL: u32 = 0x68fc_ff37;
/// The occupant flag that selects the night models.
const NIGHT_FLAG: u32 = 0x80;

/// The view rotation counter-rotated into model order: `rotation * 3 mod 4`.
const COUNTER: [u32; 4] = [0, 3, 2, 1];

fn u(v: i32) -> u32 {
    v.cast_unsigned()
}

/// `get_model_instance_id_vec` with both outputs pre-set to junk: (model, first, second).
fn vec_id(v: &[u32], kind: u32, i: u32, zoom: i32, rotation: i32, offset: i32, ignore: bool) -> (u32, u32, u32) {
    let (mut a, mut b) = (0xdead, 0xbeef);
    let id = get_model_instance_id_vec(v, kind, i, zoom, rotation, offset, ignore, Some(&mut a), Some(&mut b));
    (id, a, b)
}

/// What `get_all_model_instance_ids_holder` produced, starting from junk in every output.
struct All {
    ids: Vec<u32>,
    floats: Vec<f32>,
    first: u32,
    second: u32,
}

fn all_ids(h: &dyn PropertyHolderInterface, night: bool, zoom: i32, rotation: i32, start: u32) -> All {
    let (mut ids, mut floats) = (vec![0xffff], vec![9.0]);
    let (mut first, mut second) = (0xaaaa, 0xbbbb);
    get_all_model_instance_ids_holder(
        &mut ids,
        Some(&mut floats),
        h,
        night,
        zoom,
        rotation,
        0,
        false,
        start,
        Some(&mut first),
        Some(&mut second),
    );
    All { ids, floats, first, second }
}

// ---- LOD table, index and property-1 packing ----

/// The LOD table's first row (offset 0, the default) is the identity, and the coarser rows reuse
/// lower LODs at the far zooms; every row only grows and stays within the five LODs.
#[test]
fn lod_table_rows_and_default_offset() {
    assert_eq!(N_MODEL_LOD_FROM_ZOOM[0], [0, 1, 2, 3, 4]);
    assert_eq!(N_MODEL_LOD_FROM_ZOOM[1], [0, 1, 2, 3, 3]);
    assert_eq!(N_MODEL_LOD_FROM_ZOOM[2], [0, 0, 1, 2, 3]);
    assert_eq!(N_MODEL_LOD_OFFSET.load(Ordering::Relaxed), 0);
    for row in N_MODEL_LOD_FROM_ZOOM {
        assert!(row.windows(2).all(|w| w[0] <= w[1]), "{row:?}");
        assert!(row.iter().all(|&l| l <= 4), "{row:?}");
    }
}

/// The table index is `rotation + 4 * zoom`: the 20 (zoom, rotation) pairs map one-to-one onto
/// 0..20.
#[test]
fn zoom_and_rotation_index_is_dense_over_the_twenty_views() {
    let mut all = Vec::new();
    for zoom in 0..5 {
        for rot in 0..4 {
            let i = zoom_and_rotation_to_index(zoom, rot);
            assert_eq!(i, rot + zoom * 4);
            all.push(i);
        }
    }
    all.sort_unstable();
    assert_eq!(all, (0..20).collect::<Vec<_>>());
}

/// Out-of-range inputs wrap instead of panicking on overflow.
#[test]
fn zoom_and_rotation_index_wraps_instead_of_overflowing() {
    assert_eq!(zoom_and_rotation_to_index(i32::MAX, 0), -4);
    assert_eq!(zoom_and_rotation_to_index(0, -1), -1);
    assert_eq!(zoom_and_rotation_to_index(1, i32::MAX), i32::MIN + 3);
}

/// The property-1 instance is the base with the zoom in bits 8.. and the selection in bits 4..
#[test]
fn property1_instance_packs_zoom_and_selection_above_the_base() {
    assert_eq!(get_model_property1_instance(0x1000_0000, 0, 0), 0x1000_0000);
    assert_eq!(get_model_property1_instance(0x1000_0000, 3, 2), 0x1000_0320);
    assert_eq!(get_model_property1_instance(0, 4, 15), 0x4f0);
}

/// The parts are added, not OR-ed: a selection of 16 carries into the zoom nibble, and a base at
/// the top of the range or a negative zoom wraps.
#[test]
fn property1_instance_adds_with_carry_and_wraps() {
    assert_eq!(get_model_property1_instance(0, 0, 16), 0x100);
    assert_eq!(get_model_property1_instance(0x10, 0, 1), 0x20);
    assert_eq!(get_model_property1_instance(0xffff_ffff, 0, 1), 0x0f);
    assert_eq!(get_model_property1_instance(5, -1, 0), 5u32.wrapping_sub(0x100));
}

// ---- get_model_instance_id_vec ----

/// A kind outside the four model layouts has no model and zeroes both outputs, including the
/// multi-model and start-index kinds, which this lookup does not handle.
#[test]
fn vec_lookup_of_an_unknown_kind_is_zero_and_zeroes_the_outputs() {
    let v = [1, 2, 3, 4, 5, 6, 7];
    for kind in [0, K20 - 1, K24, K25, 0xffff_ffff] {
        assert_eq!(vec_id(&v, kind, 0, 0, 0, 0, false), (0, 0, 0), "kind {kind:#x}");
    }
}

/// The plain layout reads group, instance and model at the record index, whatever the view.
#[test]
fn plain_kind_reads_group_instance_and_model_at_the_index() {
    let v = [9, 9, 0x10, 0x20, 0x30];
    for zoom in 0..5 {
        for rot in 0..4 {
            assert_eq!(vec_id(&v, K20, 2, zoom, rot, 1, false), (0x30, 0x10, 0x20));
        }
    }
}

/// The rotated layout adds the counter-rotated view (1 and 3 swap) in bits 4..7 and the zoom's
/// LOD in bits 8..11 to the stored base.
#[test]
fn rotated_kind_adds_counter_rotation_and_lod_to_the_base() {
    let v = [0xa, 0xb, 0x5000_0000];
    for zoom in 0..5 {
        for rot in 0..4 {
            let want = 0x5000_0000 + (COUNTER[rot as usize] << 4) + (u(zoom) << 8);
            assert_eq!(vec_id(&v, K21, 0, zoom, rot, 0, false), (want, 0xa, 0xb));
        }
    }
}

/// The rotation offset is added before the modulo, so it wraps around the four views, and it is
/// dropped when the caller asks to ignore it.
#[test]
fn rotated_kind_offset_is_added_unless_ignored() {
    let v = [0, 0, 0x100_0000];
    assert_eq!(vec_id(&v, K21, 0, 0, 0, 1, false).0, 0x100_0010);
    assert_eq!(vec_id(&v, K21, 0, 0, 0, 1, true).0, 0x100_0000);
    assert_eq!(vec_id(&v, K21, 0, 0, 1, 1, false).0, 0x100_0000, "3 + 1 wraps to 0");
    assert_eq!(vec_id(&v, K21, 0, 0, 2, 3, false).0, 0x100_0010, "6 + 3 is view 1");
}

/// A zero base means "no model": nothing is added to it, whatever the view.
#[test]
fn rotated_kind_with_a_zero_base_has_no_model() {
    let v = [7, 8, 0];
    assert_eq!(vec_id(&v, K21, 0, 4, 3, 2, false), (0, 7, 8));
}

/// The remainder keeps the sign of the dividend, so a negative rotation subtracts from the base
/// instead of wrapping into 0..3.
#[test]
fn rotated_kind_with_a_negative_rotation_keeps_the_signed_remainder() {
    let v = [0, 0, 0x100_0000];
    assert_eq!(vec_id(&v, K21, 0, 0, -1, 0, false).0, 0x100_0000 - 0x30);
    assert_eq!(vec_id(&v, K21, 0, 0, -1, 3, false).0, 0x100_0000);
}

/// The table layout stores 20 models, one per (LOD, view): the entry read is `LOD * 4 +
/// counter-rotation`.
#[test]
fn table_kind_picks_the_entry_for_lod_and_rotation() {
    let mut v = vec![0x77, 0x88];
    v.extend((0..20).map(|k| 0x1000 + k));
    for zoom in 0..5 {
        for rot in 0..4 {
            let want = 0x1000 + u(zoom) * 4 + COUNTER[rot as usize];
            assert_eq!(vec_id(&v, K22, 0, zoom, rot, 0, false), (want, 0x77, 0x88), "zoom {zoom} rot {rot}");
        }
    }
}

/// Every layout reads relative to the record index, not the start of the list.
#[test]
fn table_kind_reads_relative_to_the_record_index() {
    let mut v = vec![0xdead; 5];
    v.extend([1, 2]);
    v.extend((0..20).map(|k| 0x2000 + k));
    assert_eq!(vec_id(&v, K22, 5, 2, 2, 0, false), (0x2000 + 8 + 2, 1, 2));
}

/// The per-LOD layout picks one model per zoom and ignores the view rotation.
#[test]
fn lod_kind_picks_one_model_per_zoom_and_ignores_rotation() {
    let v = [3, 4, 0x50, 0x51, 0x52, 0x53, 0x54];
    for zoom in 0..5 {
        for rot in 0..4 {
            assert_eq!(vec_id(&v, K23, 0, zoom, rot, 2, false), (0x50 + u(zoom), 3, 4));
        }
    }
}

/// Either output may be absent; the model is answered the same.
#[test]
fn vec_lookup_without_outputs_still_answers_the_model() {
    let v = [1, 2, 3];
    assert_eq!(get_model_instance_id_vec(&v, K20, 0, 0, 0, 0, false, None, None), 3);
    let mut only_second = 0;
    assert_eq!(get_model_instance_id_vec(&v, K20, 0, 0, 0, 0, false, None, Some(&mut only_second)), 3);
    assert_eq!(only_second, 2);
}

/// A record cut short is a caller error: the lookup indexes past the list and panics.
#[test]
#[should_panic(expected = "index out of bounds")]
fn vec_lookup_past_the_end_panics() {
    let v = [1, 2];
    let _ = get_model_instance_id_vec(&v, K20, 0, 0, 0, 0, false, None, None);
}

// ---- get_all_model_instance_ids_holder ----

/// Without any model property the lists are emptied and the outputs left alone.
#[test]
fn holder_without_model_properties_clears_the_lists() {
    let h = holder_with(&[]);
    let r = all_ids(&*h, false, 0, 0, 0);
    assert!(r.ids.is_empty());
    assert!(r.floats.is_empty());
    assert_eq!((r.first, r.second), (0xaaaa, 0xbbbb));
}

/// The zoom mask hides the model at every zoom whose bit is clear (lists emptied, outputs left
/// alone) and shows it where the bit is set.
#[test]
fn zoom_mask_hides_the_model_at_zooms_whose_bit_is_clear() {
    let h = holder_with(&[(K20, &[1, 2, 0x99])]);
    set_u32(&h, ZOOM_MASK, 0b1_0110);
    for zoom in 0..5 {
        let r = all_ids(&*h, false, zoom, 0, 0);
        let shown = (0b1_0110 >> zoom) & 1 == 1;
        assert_eq!(r.ids, if shown { vec![0x99] } else { vec![] }, "zoom {zoom}");
        if !shown {
            assert_eq!((r.first, r.second), (0xaaaa, 0xbbbb));
            assert!(r.floats.is_empty());
        }
    }
}

/// The mask bit is taken modulo 32, so zoom 32 reads the same bit as zoom 0.
#[test]
fn zoom_mask_bit_is_taken_modulo_32() {
    let h = holder_with(&[(K20, &[1, 2, 0x99])]);
    set_u32(&h, ZOOM_MASK, 1);
    assert_eq!(all_ids(&*h, false, 32, 0, 0).ids, vec![0x99]);
    assert!(all_ids(&*h, false, 33, 0, 0).ids.is_empty());
}

/// The plain layout gives one model, its group and instance, and one zero position.
#[test]
fn holder_plain_layout_gives_one_model_at_the_origin() {
    let h = holder_with(&[(K20, &[0x11, 0x22, 0x33])]);
    let r = all_ids(&*h, false, 3, 1, 0);
    assert_eq!(r.ids, vec![0x33]);
    assert_eq!(r.floats, vec![0.0, 0.0, 0.0]);
    assert_eq!((r.first, r.second), (0x11, 0x22));
}

/// At night the property IDs move up by 0x100: the night list is read, and a holder with only day
/// models has none at night.
#[test]
fn night_reads_the_night_variant_only() {
    let both = holder_with(&[(K20, &[1, 2, 0x11]), (K20 + NIGHT, &[3, 4, 0x22])]);
    assert_eq!(all_ids(&*both, false, 0, 0, 0).ids, vec![0x11]);
    let r = all_ids(&*both, true, 0, 0, 0);
    assert_eq!((r.ids, r.first, r.second), (vec![0x22], 3, 4));
    let day_only = holder_with(&[(K21, &[1, 2, 0x5000])]);
    assert!(all_ids(&*day_only, true, 0, 0, 0).ids.is_empty());
    let night_only = holder_with(&[(K21 + NIGHT, &[1, 2, 0x5000])]);
    assert_eq!(all_ids(&*night_only, true, 2, 1, 0).ids, vec![0x5000 + 0x30 + 0x200]);
}

/// The rotated layout through the holder: counter-rotation and LOD added, zero base kept at 0.
#[test]
fn holder_rotated_layout_adds_rotation_and_lod() {
    let h = holder_with(&[(K21, &[5, 6, 0x0700_0000])]);
    let r = all_ids(&*h, false, 4, 3, 0);
    assert_eq!(r.ids, vec![0x0700_0000 + 0x10 + 0x400]);
    assert_eq!((r.first, r.second), (5, 6));
    let zero = holder_with(&[(K21, &[5, 6, 0])]);
    assert_eq!(all_ids(&*zero, false, 4, 3, 0).ids, vec![0]);
}

/// The table and per-LOD layouts through the holder.
#[test]
fn holder_table_and_lod_layouts_pick_by_view() {
    let mut table = vec![7, 8];
    table.extend((0..20).map(|k| 0x300 + k));
    let h = holder_with(&[(K22, &table)]);
    let r = all_ids(&*h, false, 1, 3, 0);
    assert_eq!((r.ids, r.first, r.second), (vec![0x300 + 4 + 1], 7, 8));
    let h = holder_with(&[(K23, &[9, 10, 0x40, 0x41, 0x42, 0x43, 0x44])]);
    let r = all_ids(&*h, false, 3, 2, 0);
    assert_eq!((r.ids, r.first, r.second), (vec![0x43], 9, 10));
}

/// The layouts are tried in a fixed order and only the first present one counts.
#[test]
fn holder_layouts_are_tried_in_order() {
    let h = holder_with(&[(K23, &[1, 1, 0x40, 0x41, 0x42, 0x43, 0x44]), (K21, &[2, 2, 0x900])]);
    assert_eq!(all_ids(&*h, false, 0, 0, 0).ids, vec![0x900], "rotated before per-LOD");
    let h = holder_with(&[(K21, &[2, 2, 0x900]), (K20, &[3, 3, 0x123])]);
    assert_eq!(all_ids(&*h, false, 0, 0, 0).ids, vec![0x123], "plain before rotated");
    let h = holder_with(&[(K25, &[4, 4, 0x700]), (K24, &[0, 0, 0, 0, K20, 5, 5, 0x55])]);
    assert_eq!(all_ids(&*h, false, 0, 0, 0).ids, vec![0x55], "multi-model before start-index");
}

/// A multi-model list shorter than one record header gives nothing and leaves the outputs alone.
#[test]
fn multi_model_list_shorter_than_a_header_gives_nothing() {
    let h = holder_with(&[(K24, &[0, 0, 0, K20])]);
    let r = all_ids(&*h, false, 0, 0, 0);
    assert!(r.ids.is_empty() && r.floats.is_empty());
    assert_eq!((r.first, r.second), (0xaaaa, 0xbbbb));
}

/// Two multi-model records: a plain one for start index 0 and a per-LOD one for start index 1.
fn two_records() -> Vec<u32> {
    // Start index 0, placed at (1, 2, -1): a plain record.
    let plain = [0, 0x0001_0000, 0x0002_0000, 0xffff_0000, K20, 0xa, 0xb, 0x111];
    // Start index 1, placed at the origin: a per-LOD record.
    let per_lod = [1, 0, 0, 0, K23, 0xc, 0xd, 0x220, 0x221, 0x222];
    [&plain[..], &per_lod[..]].concat()
}

/// Each record whose start index matches gives its model and its position in 16.16 fixed point
/// (signed); records for other start indices are skipped.
#[test]
fn multi_model_records_are_selected_by_start_index() {
    let h = holder_with(&[(K24, &two_records())]);
    let r = all_ids(&*h, false, 0, 0, 0);
    assert_eq!(r.ids, vec![0x111]);
    assert_eq!(r.floats, vec![1.0, 2.0, -1.0]);
    assert_eq!((r.first, r.second), (0xa, 0xb));
    let r = all_ids(&*h, false, 2, 0, 1);
    assert_eq!(r.ids, vec![0x222]);
    assert_eq!(r.floats, vec![0.0, 0.0, 0.0]);
    assert_eq!((r.first, r.second), (0xc, 0xd));
    let r = all_ids(&*h, false, 0, 0, 2);
    assert!(r.ids.is_empty() && r.floats.is_empty());
    assert_eq!((r.first, r.second), (0xaaaa, 0xbbbb));
}

/// Several records with the same start index all give their model, in list order, and the
/// outputs keep the last record's group and instance.
#[test]
fn multi_model_records_with_the_same_start_index_all_count() {
    let mut l = two_records();
    l[8] = 0;
    let h = holder_with(&[(K24, &l)]);
    let r = all_ids(&*h, false, 1, 0, 0);
    assert_eq!(r.ids, vec![0x111, 0x221]);
    assert_eq!(r.floats.len(), 6);
    assert_eq!((r.first, r.second), (0xc, 0xd));
}

/// A record whose payload runs past the end of the list stops the walk before it is read.
#[test]
fn multi_model_truncated_record_stops_the_walk() {
    let h = holder_with(&[(K24, &[0, 0, 0, 0, K20, 1, 2])]);
    assert!(all_ids(&*h, false, 0, 0, 0).ids.is_empty());
    let mut l = two_records();
    l.pop();
    let h = holder_with(&[(K24, &l)]);
    assert_eq!(all_ids(&*h, false, 0, 0, 0).ids, vec![0x111], "the complete first record still counts");
    assert!(all_ids(&*h, false, 0, 0, 1).ids.is_empty());
}

/// A record of an unknown kind ends the walk: later records are never reached.
#[test]
fn multi_model_unknown_kind_ends_the_walk() {
    let mut l = vec![0, 0, 0, 0, 0x1234_5678, 1, 2, 3];
    l.extend([0, 0, 0, 0, K20, 4, 5, 0x66]);
    let h = holder_with(&[(K24, &l)]);
    assert!(all_ids(&*h, false, 0, 0, 0).ids.is_empty());
}

/// Rotated and table records inside a multi-model list follow their own layout rules.
#[test]
fn multi_model_rotated_and_table_records() {
    let mut l = vec![3, 0, 0, 0, K21, 1, 2, 0x0800_0000];
    l.extend([3, 0, 0, 0, K22, 7, 8]);
    l.extend((0..28).map(|k| 0x500 + k));
    let h = holder_with(&[(K24, &l)]);
    let r = all_ids(&*h, false, 1, 1, 3);
    assert_eq!(r.ids, vec![0x0800_0000 + 0x30 + 0x100, 0x500 + 4 + 3]);
    assert_eq!((r.first, r.second), (7, 8));
}

/// The position list is optional for multi-model lists.
#[test]
fn multi_model_without_a_position_list() {
    let h = holder_with(&[(K24, &two_records())]);
    let mut ids = Vec::new();
    get_all_model_instance_ids_holder(&mut ids, None, &*h, false, 0, 0, 0, false, 0, None, None);
    assert_eq!(ids, vec![0x111]);
}

/// The start-index layout is the rotated layout with the start index added in the high half,
/// which makes even a zero base a non-zero model.
#[test]
fn start_index_layout_adds_the_start_index_in_the_high_half() {
    let h = holder_with(&[(K25, &[1, 2, 0x0100_0000])]);
    let r = all_ids(&*h, false, 2, 1, 3);
    assert_eq!(r.ids, vec![0x0100_0000 + 0x30 + 0x200 + 0x3_0000]);
    assert_eq!((r.first, r.second), (1, 2));
    let zero = holder_with(&[(K25, &[1, 2, 0])]);
    assert_eq!(all_ids(&*zero, false, 2, 1, 3).ids, vec![0x3_0000]);
}

// ---- get_occupant_orientation_and_state ----

fn orientation_and_state(o: &Occ) -> (i32, u32) {
    let (mut state, mut orientation) = (0x55, 0x66);
    let occ: &dyn OccupantInterface = o;
    get_occupant_orientation_and_state(occ, &mut state, &mut orientation);
    (orientation, state)
}

/// An occupant with no oriented view answers orientation 0 and state 0, overwriting the outputs.
#[test]
fn orientation_of_a_plain_occupant_is_zero() {
    assert_eq!(orientation_and_state(&Occ::default()), (0, 0));
}

/// A building gives its orientation and no state.
#[test]
fn orientation_of_a_building() {
    let o = Occ { building: Some(Rc::new(Building(3))), ..Occ::default() };
    assert_eq!(orientation_and_state(&o), (3, 0));
}

/// A prop gives its orientation (stored unsigned, read back signed) and its state.
#[test]
fn orientation_and_state_of_a_prop() {
    let o = Occ { prop: Some(Rc::new(Prop { orientation: 2, state: 7 })), ..Occ::default() };
    assert_eq!(orientation_and_state(&o), (2, 7));
    let o = Occ { prop: Some(Rc::new(Prop { orientation: u32::MAX, state: 0 })), ..Occ::default() };
    assert_eq!(orientation_and_state(&o), (-1, 0));
}

/// A flora item gives its orientation and its state (stored signed, read back unsigned).
#[test]
fn orientation_and_state_of_flora() {
    let o = Occ { flora: Some(Rc::new(Flora { orientation: 1, state: 4 })), ..Occ::default() };
    assert_eq!(orientation_and_state(&o), (1, 4));
    let o = Occ { flora: Some(Rc::new(Flora { orientation: 0, state: -1 })), ..Occ::default() };
    assert_eq!(orientation_and_state(&o), (0, u32::MAX));
}

/// Landfill and foundations give their orientation only.
#[test]
fn orientation_of_landfill_and_foundations() {
    let o = Occ { landfill: Some(Rc::new(Landfill(2))), ..Occ::default() };
    assert_eq!(orientation_and_state(&o), (2, 0));
    let o = Occ { foundation: Some(Rc::new(Foundation(1))), ..Occ::default() };
    assert_eq!(orientation_and_state(&o), (1, 0));
}

/// The first view that answers wins: building, then prop, then flora, then landfill, then
/// foundation.
#[test]
fn orientation_views_are_tried_in_order() {
    let o = Occ {
        building: Some(Rc::new(Building(3))),
        prop: Some(Rc::new(Prop { orientation: 1, state: 9 })),
        flora: Some(Rc::new(Flora { orientation: 2, state: 8 })),
        ..Occ::default()
    };
    assert_eq!(orientation_and_state(&o), (3, 0));
    let o = Occ {
        prop: Some(Rc::new(Prop { orientation: 1, state: 9 })),
        flora: Some(Rc::new(Flora { orientation: 2, state: 8 })),
        landfill: Some(Rc::new(Landfill(3))),
        ..Occ::default()
    };
    assert_eq!(orientation_and_state(&o), (1, 9));
    let o = Occ { landfill: Some(Rc::new(Landfill(3))), foundation: Some(Rc::new(Foundation(2))), ..Occ::default() };
    assert_eq!(orientation_and_state(&o), (3, 0));
}

// ---- occupant model lookups ----

/// Without a property holder the occupant has no model and the outputs are left alone.
#[test]
fn occupant_without_a_holder_has_no_model() {
    let o = Occ { holder: None, ..Occ::default() };
    let (mut a, mut b) = (1, 2);
    assert_eq!(get_model_instance_id_occupant(&o, 0, 0, 0, false, Some(&mut a), Some(&mut b)), 0);
    assert_eq!((a, b), (1, 2));
}

/// The occupant's night flag selects the night models.
#[test]
fn occupant_night_flag_selects_the_night_model() {
    let h = holder_with(&[(K20, &[1, 2, 0x11]), (K20 + NIGHT, &[3, 4, 0x22])]);
    let day = Occ { holder: Some(h.clone()), ..Occ::default() };
    let night = Occ { holder: Some(h), flags: NIGHT_FLAG, ..Occ::default() };
    let (mut a, mut b) = (0, 0);
    assert_eq!(get_model_instance_id_occupant(&day, 0, 0, 0, false, Some(&mut a), Some(&mut b)), 0x11);
    assert_eq!((a, b), (1, 2));
    assert_eq!(get_model_instance_id_occupant(&night, 0, 0, 0, false, Some(&mut a), Some(&mut b)), 0x22);
    assert_eq!((a, b), (3, 4));
}

/// The single-model lookup is the first model of start index 0, and 0 when no record matches.
#[test]
fn occupant_single_model_is_the_first_of_start_index_zero() {
    let mut l = two_records();
    l[0] = 1;
    l[8] = 0;
    let o = Occ { holder: Some(holder_with(&[(K24, &l)])), ..Occ::default() };
    assert_eq!(get_model_instance_id_occupant(&o, 0, 0, 0, false, None, None), 0x220);
    let none = Occ { holder: Some(holder_with(&[(K24, &[5, 0, 0, 0, K20, 1, 2, 3])])), ..Occ::default() };
    assert_eq!(get_model_instance_id_occupant(&none, 0, 0, 0, false, None, None), 0);
}

/// Without a property holder the model lists are left exactly as they were.
#[test]
fn occupant_all_models_without_a_holder_leaves_the_lists() {
    let o = Occ { holder: None, ..Occ::default() };
    let (mut ids, mut floats) = (vec![1, 2], vec![3.0]);
    get_all_model_instance_ids_occupant(&mut ids, Some(&mut floats), &o, 0, 0, 0, false, 0, None, None);
    assert_eq!((ids, floats), (vec![1, 2], vec![3.0]));
}

/// With a holder, every model of the asked start index is listed with its position.
#[test]
fn occupant_all_models_for_a_start_index() {
    let o = Occ { holder: Some(holder_with(&[(K24, &two_records())])), ..Occ::default() };
    let (mut ids, mut floats) = (Vec::new(), Vec::new());
    get_all_model_instance_ids_occupant(&mut ids, Some(&mut floats), &o, 2, 0, 0, false, 1, None, None);
    assert_eq!(ids, vec![0x222]);
    assert_eq!(floats, vec![0.0, 0.0, 0.0]);
}

/// A per-LOD record inside a multi-model list holds three models, so the two closest zooms read
/// past it into the next record's header (the start index, then the x position).
#[test]
fn multi_model_lod_record_at_close_zooms_reads_into_the_next_record() {
    let l = [0, 0, 0, 0, K23, 1, 2, 0x40, 0x41, 0x42, 5, 0x7000, 0, 0, K20, 3, 4, 0x99];
    let h = holder_with(&[(K24, &l)]);
    assert_eq!(all_ids(&*h, false, 2, 0, 0).ids, vec![0x42]);
    assert_eq!(all_ids(&*h, false, 3, 0, 0).ids, vec![5]);
    assert_eq!(all_ids(&*h, false, 4, 0, 0).ids, vec![0x7000]);
}

/// When that per-LOD record is the last one, the closest zoom reads past the end of the list,
/// which panics (the lookup documents that an index past the end panics).
#[test]
#[should_panic(expected = "index out of bounds")]
fn multi_model_last_lod_record_at_the_closest_zoom_panics() {
    let h = holder_with(&[(K24, &[0, 0, 0, 0, K23, 1, 2, 0x40, 0x41, 0x42])]);
    let _ = all_ids(&*h, false, 4, 0, 0);
}

// ---- building-style models ----

fn occ_with(props: &[(u32, &[u32])]) -> Occ {
    Occ { holder: Some(holder_with(props)), ..Occ::default() }
}

/// A foundation uses building-style models unless either opt-out property is present; without a
/// holder it does not.
#[test]
fn foundation_building_style_models() {
    assert!(foundation_occupant_uses_building_style_models(&occ_with(&[])));
    assert!(!foundation_occupant_uses_building_style_models(&occ_with(&[(NO_BUILDING_STYLE, &[1])])));
    assert!(!foundation_occupant_uses_building_style_models(&occ_with(&[(FOUNDATION_OWN_MODEL, &[1])])));
    assert!(!foundation_occupant_uses_building_style_models(&Occ { holder: None, ..Occ::default() }));
}

/// An occupant uses building-style models when it has any of the first five model layouts; the
/// start-index layout alone does not count, and the opt-out property overrides them all.
#[test]
fn occupant_building_style_models() {
    for k in [K20, K21, K22, K23, K24] {
        assert!(occupant_uses_building_style_models(&occ_with(&[(k, &[1])])), "{k:#x}");
        assert!(!occupant_uses_building_style_models(&occ_with(&[(k, &[1]), (NO_BUILDING_STYLE, &[1])])));
    }
    assert!(!occupant_uses_building_style_models(&occ_with(&[(K25, &[1])])));
    assert!(!occupant_uses_building_style_models(&occ_with(&[(K20 + NIGHT, &[1])])), "night lists do not count");
    assert!(!occupant_uses_building_style_models(&occ_with(&[])));
    assert!(!occupant_uses_building_style_models(&Occ { holder: None, ..Occ::default() }));
}

// ---- model classes ----

fn prop_occ(ty: u32, state: u32, classes: &[u32]) -> Occ {
    Occ {
        ty,
        holder: Some(holder_with(&[(MODEL_CLASS, classes)])),
        prop: Some(Rc::new(Prop { orientation: 0, state })),
        ..Occ::default()
    }
}

/// No holder or no class list: class 0.
#[test]
fn model_class_without_a_list_is_zero() {
    assert_eq!(get_occupant_model_class(&Occ { holder: None, ..Occ::default() }), 0);
    assert_eq!(get_occupant_model_class(&occ_with(&[])), 0);
}

/// Any occupant other than the stateful type takes the first class, even with a prop view, and an
/// empty list gives 0.
#[test]
fn model_class_of_other_types_is_the_first_entry() {
    assert_eq!(get_occupant_model_class(&occ_with(&[(MODEL_CLASS, &[0x30, 0x40])])), 0x30);
    assert_eq!(get_occupant_model_class(&prop_occ(0x1234, 5, &[0x30, 0x40])), 0x30);
    assert_eq!(get_occupant_model_class(&occ_with(&[(MODEL_CLASS, &[])])), 0);
}

/// The stateful type with the "ignore state" property takes the first class too.
#[test]
fn model_class_ignores_state_when_told_to() {
    let o = prop_occ(STATEFUL_TYPE, 5, &[0x30, 0x31, 5, 0x50]);
    set_u32(o.props(), CLASS_IGNORES_STATE, 1);
    assert_eq!(get_occupant_model_class(&o), 0x30, "not the pair for state 5");
    let o = prop_occ(STATEFUL_TYPE, 5, &[0x99]);
    set_u32(o.props(), CLASS_IGNORES_STATE, 1);
    assert_eq!(get_occupant_model_class(&o), 0x99, "a single class applies even in state 5");
}

/// The stateful type without a prop view has class 0.
#[test]
fn model_class_of_the_stateful_type_without_a_prop_is_zero() {
    let o = Occ { ty: STATEFUL_TYPE, ..occ_with(&[(MODEL_CLASS, &[0x30])]) };
    assert_eq!(get_occupant_model_class(&o), 0);
}

/// A single class applies to a prop in state 0 only.
#[test]
fn model_class_single_entry_applies_to_state_zero_only() {
    assert_eq!(get_occupant_model_class(&prop_occ(STATEFUL_TYPE, 0, &[0x77])), 0x77);
    assert_eq!(get_occupant_model_class(&prop_occ(STATEFUL_TYPE, 1, &[0x77])), 0);
}

/// (state, class) pairs are looked up by the prop's state; a state with no pair, or a list of odd
/// length, gives 0.
#[test]
fn model_class_pairs_are_looked_up_by_state() {
    let pairs = [0, 0x10, 2, 0x12, 7, 0x17];
    assert_eq!(get_occupant_model_class(&prop_occ(STATEFUL_TYPE, 0, &pairs)), 0x10);
    assert_eq!(get_occupant_model_class(&prop_occ(STATEFUL_TYPE, 2, &pairs)), 0x12);
    assert_eq!(get_occupant_model_class(&prop_occ(STATEFUL_TYPE, 7, &pairs)), 0x17);
    assert_eq!(get_occupant_model_class(&prop_occ(STATEFUL_TYPE, 3, &pairs)), 0);
    assert_eq!(get_occupant_model_class(&prop_occ(STATEFUL_TYPE, 0, &[0, 0x10, 2])), 0);
}

/// The first matching state wins when a state is listed twice.
#[test]
fn model_class_first_pair_for_a_state_wins() {
    assert_eq!(get_occupant_model_class(&prop_occ(STATEFUL_TYPE, 4, &[4, 0xa, 4, 0xb])), 0xa);
}

/// Membership for other occupants checks the first class only.
#[test]
fn has_model_class_of_other_types_checks_the_first_entry() {
    let o = occ_with(&[(MODEL_CLASS, &[0x30, 0x40])]);
    assert!(has_occupant_model_class(&o, &[0x30]));
    assert!(!has_occupant_model_class(&o, &[0x40]));
    assert!(!has_occupant_model_class(&o, &[]));
    assert!(!has_occupant_model_class(&occ_with(&[(MODEL_CLASS, &[])]), &[0]));
    assert!(!has_occupant_model_class(&occ_with(&[]), &[0]));
    assert!(!has_occupant_model_class(&Occ { holder: None, ..Occ::default() }, &[0]));
}

/// Membership for the stateful type: no prop view is never a member; a single class is matched
/// whatever the prop's state; pairs match their class entries only, never their states, and the
/// prop's state is not read; an odd list longer than one never matches.
#[test]
fn has_model_class_of_the_stateful_type() {
    let no_prop = Occ { ty: STATEFUL_TYPE, ..occ_with(&[(MODEL_CLASS, &[0x30])]) };
    assert!(!has_occupant_model_class(&no_prop, &[0x30]));
    assert!(has_occupant_model_class(&prop_occ(STATEFUL_TYPE, 9, &[0x30]), &[0x30]));
    assert!(!has_occupant_model_class(&prop_occ(STATEFUL_TYPE, 0, &[0x30]), &[0x31]));
    let pairs = [0, 0x10, 2, 0x12];
    assert!(has_occupant_model_class(&prop_occ(STATEFUL_TYPE, 0, &pairs), &[0x12]));
    assert!(has_occupant_model_class(&prop_occ(STATEFUL_TYPE, 99, &pairs), &[0x10]));
    assert!(!has_occupant_model_class(&prop_occ(STATEFUL_TYPE, 0, &pairs), &[2]), "states are not classes");
    assert!(!has_occupant_model_class(&prop_occ(STATEFUL_TYPE, 0, &[0x10, 0x10, 0x10]), &[0x10]));
}

/// The holder is asked for once per class query.
#[test]
fn model_class_queries_ask_for_the_holder_once() {
    let o = Rc::new(prop_occ(STATEFUL_TYPE, 0, &[0x77]));
    let occ = dyn_occ(&o);
    let _ = get_occupant_model_class(&*occ);
    assert_eq!(o.holder_asks.get(), 1);
    let _ = has_occupant_model_class(&*occ, &[0x77]);
    assert_eq!(o.holder_asks.get(), 2);
}
