//! The multimap walk performed when handling event 11 in player drive input.
use super::*;

fn view(keys: &[(u8, u32, u32)]) -> DispatchVehicleView {
    let v = DispatchVehicleView::new();
    for &(k, seq, flags) in keys {
        v.track_infos.borrow_mut().insert((k, seq), TrackInfo { flags, ..Default::default() });
    }
    v
}
fn flags(v: &DispatchVehicleView) -> Vec<u32> {
    v.track_infos.borrow().values().map(|t| t.flags).collect()
}

#[test]
fn marks_only_the_first_node_of_the_key() {
    let v = view(&[(1, 0, 0x28), (3, 1, 0x2a), (3, 2, 0x28), (7, 3, 0)]);
    v.mark_first_track_of_key(3);
    assert_eq!(flags(&v), vec![0x28, 0x42a, 0x28, 0]);
    // Already set: stays.
    v.mark_first_track_of_key(3);
    assert_eq!(flags(&v), vec![0x28, 0x42a, 0x28, 0]);
}

#[test]
fn lower_bound_with_another_key_or_end_marks_nothing() {
    let v = view(&[(1, 0, 0x28), (7, 1, 0)]);
    v.mark_first_track_of_key(3);
    v.mark_first_track_of_key(9);
    assert_eq!(flags(&v), vec![0x28, 0]);
    let empty = view(&[]);
    empty.mark_first_track_of_key(0);
    assert!(empty.track_infos.borrow().is_empty());
}
