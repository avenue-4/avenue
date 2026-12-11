//! Tests the candidate lot bookkeeping of the tract developer: the starting values of a candidate, its bounding rectangle for each facing, how candidates are ranked, and how the active building styles are kept.
use super::*;

fn lot(facing: i32, x: i32, z: i32, sx: u8, sz: u8) -> CandidateLot {
    let mut c = CandidateLot::new();
    c.facing = facing;
    c.x = x;
    c.z = z;
    c.size_x = sx;
    c.size_z = sz;
    c
}

fn rect_of(c: &CandidateLot) -> (i32, i32, i32, i32) {
    (c.rect.x1, c.rect.y1, c.rect.x2, c.rect.y2)
}

/// Behaviour: a new candidate has no lot, no location, no score and no counted capacity. Why: the original constructor stores -1 in the location, facing, capacities and rectangle, and -1.0 as the score.
#[test]
fn new_candidate_starts_unset() {
    let c = CandidateLot::new();
    assert_eq!(c.kind, 0);
    assert!(c.lot.is_none());
    assert_eq!((c.x, c.z, c.facing), (-1, -1, -1));
    assert_eq!((c.size_x, c.size_z), (0, 0));
    assert_eq!((c.capacity, c.state4_capacity), (-1, -1));
    assert_eq!(rect_of(&c), (-1, -1, -1, -1));
    assert_eq!(c.score.to_bits(), (-1.0f32).to_bits());
    assert!(c.lots.is_empty());
}

/// Behaviour: a new candidate has four zero counters per side for streets, roads, avenues and rails. Why: the original constructor fills each of the four lists with four zeros.
#[test]
fn new_candidate_has_four_zero_counters_per_network() {
    let c = CandidateLot::new();
    for v in [&c.street_counts, &c.road_counts, &c.avenue_counts, &c.rail_counts] {
        assert_eq!(v, &vec![0, 0, 0, 0]);
    }
}

/// Behaviour: a facing-0 lot extends from its location toward lower x and higher z. Why: the original gives x1 = x + 1 - sizeX, x2 = x, y1 = z, y2 = z + sizeZ - 1.
#[test]
fn bounding_rect_facing_zero() {
    let mut c = lot(0, 10, 20, 3, 2);
    TractDeveloper::get_bounding_rect(&mut c);
    assert_eq!(rect_of(&c), (8, 20, 10, 21));
}

/// Behaviour: a facing-1 lot swaps the sizes and extends toward lower x and lower z. Why: the original gives x1 = x + 1 - sizeZ, x2 = x, y1 = z + 1 - sizeX, y2 = z.
#[test]
fn bounding_rect_facing_one() {
    let mut c = lot(1, 10, 20, 3, 2);
    TractDeveloper::get_bounding_rect(&mut c);
    assert_eq!(rect_of(&c), (9, 18, 10, 20));
}

/// Behaviour: a facing-2 lot extends toward higher x and lower z. Why: the original gives x1 = x, x2 = x + sizeX - 1, y1 = z + 1 - sizeZ, y2 = z.
#[test]
fn bounding_rect_facing_two() {
    let mut c = lot(2, 10, 20, 3, 2);
    TractDeveloper::get_bounding_rect(&mut c);
    assert_eq!(rect_of(&c), (10, 19, 12, 20));
}

/// Behaviour: a facing-3 lot swaps the sizes and extends toward higher x and higher z. Why: the original gives x1 = x, x2 = x + sizeZ - 1, y1 = z, y2 = z + sizeX - 1.
#[test]
fn bounding_rect_facing_three() {
    let mut c = lot(3, 10, 20, 3, 2);
    TractDeveloper::get_bounding_rect(&mut c);
    assert_eq!(rect_of(&c), (10, 20, 11, 22));
}

/// Behaviour: a one-cell lot is a one-cell rectangle for every facing. Why: each original formula adds size and subtracts one.
#[test]
fn bounding_rect_single_cell_for_every_facing() {
    for f in 0..4 {
        let mut c = lot(f, 5, 7, 1, 1);
        TractDeveloper::get_bounding_rect(&mut c);
        assert_eq!(rect_of(&c), (5, 7, 5, 7), "facing {f}");
    }
}

/// Behaviour: a square lot covers the same area for every facing. Why: the original swaps the two sizes for facings 1 and 3, so a square gives the same extent.
#[test]
fn bounding_rect_square_lot_same_extent_for_every_facing() {
    for f in 0..4 {
        let mut c = lot(f, 30, 30, 4, 4);
        TractDeveloper::get_bounding_rect(&mut c);
        assert_eq!(c.rect.x2 - c.rect.x1, 3, "facing {f}");
        assert_eq!(c.rect.y2 - c.rect.y1, 3, "facing {f}");
    }
}

/// Behaviour: a rectangle already computed is left alone. Why: the original returns at once when all four coordinates are at least 0.
#[test]
fn bounding_rect_complete_rect_is_kept() {
    let mut c = lot(2, 10, 20, 3, 2);
    c.rect = GridRect { x1: 1, y1: 2, x2: 3, y2: 4 };
    TractDeveloper::get_bounding_rect(&mut c);
    assert_eq!(rect_of(&c), (1, 2, 3, 4));
}

/// Behaviour: a rectangle with one coordinate still unset is computed again. Why: the original keeps the early return only when all four are 0 or more.
#[test]
fn bounding_rect_partial_rect_is_recomputed() {
    let mut c = lot(2, 10, 20, 3, 2);
    c.rect = GridRect { x1: 1, y1: 2, x2: 3, y2: -1 };
    TractDeveloper::get_bounding_rect(&mut c);
    assert_eq!(rect_of(&c), (10, 19, 12, 20));
}

/// Behaviour: a facing outside 0 to 3 (other than the unset marker) leaves the rectangle unset. Why: the original switch has no case for it.
#[test]
fn bounding_rect_unknown_facing_does_nothing() {
    let mut c = lot(7, 10, 20, 3, 2);
    TractDeveloper::get_bounding_rect(&mut c);
    assert_eq!(rect_of(&c), (-1, -1, -1, -1));
}

/// Behaviour: a candidate ranks before another when the other's score is greater, so a sort puts the lowest score first and the best candidate last. Why: the original comparison is "second score > first score".
#[test]
fn compare_ranks_the_lower_score_first() {
    let mut a = CandidateLot::new();
    let mut b = CandidateLot::new();
    a.score = 1.0;
    b.score = 2.0;
    assert!(TractDeveloper::compare_candidate_lots(&a, &b));
    assert!(!TractDeveloper::compare_candidate_lots(&b, &a));
}

/// Behaviour: equal scores do not rank before each other. Why: the original comparison is strict; the order of tied candidates is left to libc++'s `std::sort`, which is not a stable sort.
#[test]
fn compare_equal_scores_is_false_both_ways() {
    let mut a = CandidateLot::new();
    let mut b = CandidateLot::new();
    a.score = 3.5;
    b.score = 3.5;
    assert!(!TractDeveloper::compare_candidate_lots(&a, &b));
    assert!(!TractDeveloper::compare_candidate_lots(&b, &a));
}

/// Sorts candidates (shared references, as the growth pass keeps them) with libc++'s `std::sort` and the comparison, and returns the original positions in the sorted order.
fn sorted_positions(scores: &[f32]) -> Vec<usize> {
    let mut v: Vec<(usize, CandidateLotRef)> = scores
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let mut c = CandidateLot::new();
            c.score = s;
            (i, Rc::new(RefCell::new(c)))
        })
        .collect();
    framework::libcxx::sort(&mut v[..], |a, b| TractDeveloper::compare_candidate_lots(&a.1.borrow(), &b.1.borrow()));
    v.iter().map(|x| x.0).collect()
}

/// Behaviour: sorting candidates puts them in rising score order, the best last.
/// Why: the original sorts its candidate pointers with `std::sort` and this comparison.
#[test]
fn compare_sorts_by_rising_score() {
    assert_eq!(sorted_positions(&[0.5, 9.0, -1.0, 4.0]), vec![2, 0, 3, 1]);
}

/// Behaviour: twenty candidates with many tied scores (and both signed zeros) come out in the order the original's `std::sort` gives.
/// Why: the original sorts the candidate pointers with libc++'s `std::sort`; the expected order is the one the original produced for these scores (the recorded `CandidateLot*` sort case of the libc++ parity tests).
#[test]
fn tied_scores_keep_the_original_sort_order() {
    let scores = [1.0, 0.5, -0.0, 3.0, 1.0, 0.0, 3.0, 0.5, 1.0, 0.0, 1.0, 2.0, 1.0, 0.5, 3.0, 1.0, -0.0, 3.0, 0.5, 1.0];
    assert_eq!(sorted_positions(&scores), vec![2, 5, 9, 16, 1, 7, 13, 18, 0, 4, 8, 10, 12, 15, 19, 11, 3, 6, 14, 17]);
}

/// Behaviour: a candidate whose score is NaN is not moved past by the sort, which leaves it between the 0.5 and the zeros.
/// Why: NaN breaks the comparison's strict weak order, so the result depends on libc++'s exact steps; the expected order is the one the original produced for these scores.
#[test]
fn nan_score_lands_where_the_original_sort_leaves_it() {
    let scores = [0.5, f32::NAN, 2.0, 0.5, 0.0, -0.0, -0.0];
    assert_eq!(sorted_positions(&scores), vec![0, 1, 4, 5, 6, 3, 2]);
}

fn styles_dev(styles: &[u32], index: u32) -> Rc<TractDeveloper> {
    let td = TractDeveloper::new();
    *td.active_styles_mut() = styles.to_vec();
    td.current_style_index.set(index);
    td
}

/// Behaviour: with no active style the current style is 0. Why: the original returns 0 when the style list is empty.
#[test]
fn current_style_is_zero_without_styles() {
    let td = styles_dev(&[], 0);
    assert_eq!(td.get_current_style_impl(), 0);
}

/// Behaviour: the current style is the one at the current index. Why: the original reads the style list at the stored index.
#[test]
fn current_style_reads_the_indexed_entry() {
    let td = styles_dev(&[0x2000, 0x2001, 0x2002], 2);
    assert_eq!(td.get_current_style_impl(), 0x2002);
}

/// Behaviour: replacing the style list keeps the index on the same style when it is still present. Why: the original looks the old current style up in the new list and moves the index there.
#[test]
fn set_styles_follows_the_current_style() {
    let td = styles_dev(&[0x2000, 0x2001, 0x2002], 1);
    td.set_active_styles_impl(&[0x2002, 0x2001, 0x2000]);
    assert_eq!(td.current_style_index.get(), 1);
    td.set_active_styles_impl(&[0x2005, 0x2006, 0x2001]);
    assert_eq!(td.current_style_index.get(), 2);
    assert_eq!(td.get_current_style_impl(), 0x2001);
}

/// Behaviour: when the current style is gone, the old index is kept if it still fits the new list. Why: the original keeps the index when it is below the new count.
#[test]
fn set_styles_keeps_index_when_style_is_gone_and_index_fits() {
    let td = styles_dev(&[0x2000, 0x2001, 0x2002], 1);
    td.set_active_styles_impl(&[0x3000, 0x3001, 0x3002]);
    assert_eq!(td.current_style_index.get(), 1);
}

/// Behaviour: when the current style is gone and the index no longer fits, the index goes to 0. Why: the original falls back to 0 for an index at or past the new count.
#[test]
fn set_styles_resets_index_when_it_no_longer_fits() {
    let td = styles_dev(&[0x2000, 0x2001, 0x2002], 2);
    td.set_active_styles_impl(&[0x3000, 0x3001]);
    assert_eq!(td.current_style_index.get(), 0);
}

/// Behaviour: replacing the list with an empty one resets the index to 0. Why: no index fits an empty list.
#[test]
fn set_styles_empty_list_resets_index() {
    let td = styles_dev(&[0x2000, 0x2001], 1);
    td.set_active_styles_impl(&[]);
    assert_eq!(td.current_style_index.get(), 0);
    assert_eq!(td.get_current_style_impl(), 0);
}

/// Behaviour: the active style list is stored as given. Why: the original copies the new list over the old one.
#[test]
fn set_styles_stores_the_new_list() {
    let td = styles_dev(&[0x2000], 0);
    td.set_active_styles_impl(&[0x2000, 0x2001, 0x2002]);
    assert_eq!(*td.active_styles_ref(), vec![0x2000, 0x2001, 0x2002]);
}

/// Behaviour: the "all styles at once" switch is the opposite of the one-style flag. Why: the original stores the negated flag and reports the switch as flag == 0.
#[test]
fn all_styles_switch_is_inverse_of_one_style_flag() {
    let td = TractDeveloper::new();
    TractDeveloperInterface::use_all_styles_at_once(&*td, true);
    assert_eq!(td.one_style_at_a_time.get(), 0);
    assert!(TractDeveloperInterface::is_using_all_styles_at_once(&*td));
    TractDeveloperInterface::use_all_styles_at_once(&*td, false);
    assert_eq!(td.one_style_at_a_time.get(), 1);
    assert!(!TractDeveloperInterface::is_using_all_styles_at_once(&*td));
}
