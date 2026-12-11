//! Loading a dispatch record must never leave out-of-range route cursors, must replace previously held
//! entries, and must stop at the first stream error instead of looping over a corrupt count.
use super::*;
use av_testkit::{RamSegment, World};

fn save(d: &MySimDispatch) -> (Rc<RamSegment>, Vec<u8>) {
    let seg = RamSegment::new();
    assert!(seg.write(d, CLSID_MY_SIM_DISPATCH, 0, 1));
    let bytes = seg.record(CLSID_MY_SIM_DISPATCH, 0, 1).expect("record written");
    (seg, bytes)
}

fn load(bytes: Vec<u8>, into: &MySimDispatch) -> bool {
    let seg = RamSegment::new();
    seg.set_record(CLSID_MY_SIM_DISPATCH, 0, 1, bytes);
    seg.read(into, CLSID_MY_SIM_DISPATCH, 0, 1)
}

fn route_of(n: u8) -> Rc<MySimDispatch> {
    let d = MySimDispatch::new(None);
    for i in 0..n {
        d.route.borrow_mut().push_back(PathFinder_RouteData::new(u16::from(i), u16::from(i), 3));
    }
    d
}

/// A saved cursor beyond the saved route is clamped to the route length after loading.
#[test]
fn out_of_range_cursors_are_clamped_to_the_route() {
    let _w = World::builder().bus().build();
    let d = route_of(2);
    d.put_route_index(50);
    d.put_leg_end(-4);
    let (_s, bytes) = save(&d);
    let back = MySimDispatch::new(None);
    load(bytes, &back);
    assert_eq!(back.route.borrow().len(), 2);
    assert_eq!(back.route_index(), 2);
    assert_eq!(back.leg_end(), 0);
}

/// In-range cursors are loaded unchanged.
#[test]
fn in_range_cursors_are_unchanged() {
    let _w = World::builder().bus().build();
    let d = route_of(3);
    d.put_route_index(1);
    d.put_leg_end(3);
    let (_s, bytes) = save(&d);
    let back = MySimDispatch::new(None);
    assert!(load(bytes, &back));
    assert_eq!((back.route_index(), back.leg_end()), (1, 3));
}

/// Reloading into a dispatch that already holds a route, models and destinations replaces them.
#[test]
fn reload_clears_previous_entries() {
    let _w = World::builder().bus().build();
    let src = route_of(1);
    let (_s, bytes) = save(&src);
    let back = MySimDispatch::new(None);
    for i in 0..5 {
        back.route.borrow_mut().push_back(PathFinder_RouteData::new(i, 0, 0));
        back.destinations.borrow_mut().push_back(Location::new());
    }
    back.set_model_base_res_key(9, &PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 }, 0);
    assert!(load(bytes, &back));
    assert_eq!(back.route.borrow().len(), 1);
    assert!(back.destinations.borrow().is_empty());
    assert!(back.models.borrow().is_empty());
}

/// A truncated record neither panics nor leaves cursors out of range; the load reports failure.
#[test]
fn truncated_stream_fails_cleanly() {
    let _w = World::builder().bus().build();
    let d = route_of(4);
    d.put_route_index(3);
    d.put_leg_end(4);
    let (_s, bytes) = save(&d);
    for cut in [0, 4, 20, bytes.len() / 2, bytes.len() - 1] {
        let back = MySimDispatch::new(None);
        let ok = load(bytes[..cut].to_vec(), &back);
        assert!(!ok, "cut at {cut}");
        let len = back.route.borrow().len().trunc::<i32>();
        assert!((0..=len).contains(&back.route_index()));
        assert!((0..=len).contains(&back.leg_end()));
    }
}

/// A corrupt route count far larger than the data stops at the first stream error.
#[test]
fn corrupt_count_is_bounded_by_the_stream_error() {
    let _w = World::builder().bus().build();
    let d = route_of(0);
    d.route.borrow_mut().push_back(PathFinder_RouteData::new(0xa1, 0xb2, 0xc3));
    let (_s, mut bytes) = save(&d);
    // The route count (1) sits right before the only route entry.
    let mut needle = 1i32.to_le_bytes().to_vec();
    needle.extend([0xa1, 0xb2, 0xc3]);
    let at = bytes.windows(needle.len()).position(|w| w == needle).expect("route count in the record");
    bytes[at..at + 4].copy_from_slice(&i32::MAX.to_le_bytes());
    let back = MySimDispatch::new(None);
    assert!(!load(bytes, &back));
}

/// A route with cells past 255 survives a save and a load, while a route inside 256 cells keeps the version 1
/// record with one byte per coordinate. Why: a byte cell folds (350, 420) onto (94, 164) in a 512-cell city, and
/// saves of ordinary cities must stay byte-identical.
#[test]
fn wide_route_cells_round_trip_and_narrow_ones_stay_legacy() {
    let _w = World::builder().bus().build();
    let wide = route_of(0);
    for (x, z) in [(350, 420), (511, 511)] {
        wide.route.borrow_mut().push_back(PathFinder_RouteData::new(x, z, 1));
    }
    let (_s, bytes) = save(&wide);
    let back = MySimDispatch::new(None);
    assert!(load(bytes.clone(), &back));
    assert_eq!(
        back.route.borrow().iter().copied().collect::<Vec<_>>(),
        wide.route.borrow().iter().copied().collect::<Vec<_>>()
    );
    assert_eq!(&bytes[..4], &2i32.to_le_bytes());

    let narrow = route_of(0);
    narrow.route.borrow_mut().push_back(PathFinder_RouteData::new(255, 7, 3));
    let (_s, bytes) = save(&narrow);
    assert_eq!(&bytes[..4], &1i32.to_le_bytes());
    let mut needle = 1i32.to_le_bytes().to_vec();
    needle.extend([255, 7, 3]);
    assert!(bytes.windows(needle.len()).any(|w| w == needle));
}
