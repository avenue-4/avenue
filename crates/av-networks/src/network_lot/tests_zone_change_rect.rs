use super::*;
use crate::fakes::{FakeCityInterface, FakeTrafficNetworkMapInterface};
use av_iface::prelude::ctx;
use framework::message2::Message2;

/// Builds the zone-change message: the zone manager goes in the first object slot, the region in slot 2, and the zone type in slot 3.
fn zone_change(region: &CellRegion<i32>) -> framework::message2::MessageRef {
    let msg = framework::message2::StandardMessage::new();
    msg.set_type(<msg::ZoneChange as MessageId>::ID);
    msg.set_data(1, 0x1234);
    let other: Rc<dyn Object> = FakeCityInterface::new("zm");
    msg.set_unknown(Some(other));
    msg.set_void_object(
        2,
        Some(framework::concrete_slot::published::<dyn av_iface::CellRegionHolderInterface>(
            av_iface::CellRegionHolder::new(region.clone()),
        ) as Rc<dyn Object>),
    );
    msg.set_data(3, 10);
    msg
}

fn region(x1: i32, y1: i32, x2: i32, y2: i32) -> CellRegion<i32> {
    CellRegion {
        bounds: GridRect { x1, y1, x2, y2 },
        width: 7,
        height: 9,
        rows: vec![vec![u32::MAX]; 7],
        ..Default::default()
    }
}

/// `msg_rect` reads the bounds from the region in slot 2, not from the zone-manager slot, because reading the zone manager as a region panics.
#[test]
fn msg_rect_reads_region_bounds_of_slot_2() {
    let r = region(3, 4, 9, 12);
    let msg = zone_change(&r);
    assert_eq!(msg_rect(&msg), GridRect { x1: 3, y1: 4, x2: 9, y2: 12 });
}

#[test]
#[should_panic(expected = "GetData2 null")]
fn msg_rect_null_slot_panics() {
    let msg = framework::message2::StandardMessage::new();
    msg.set_type(<msg::ZoneChange as MessageId>::ID);
    let m: framework::message2::MessageRef = msg;
    msg_rect(&m);
}

/// Runs `DoMessage` 0x07699455 and returns the (x, z) cells `ProcessUpdateList` visits (one
/// `FindNetworkOccupantOfType` each; the fake answers null so `UpdateRoadsInCell` stops there).
fn cells_visited(r: &CellRegion<i32>, cx: u64, cz: u64) -> BTreeSet<(i32, i32)> {
    let tn = FakeTrafficNetworkMapInterface::new("tn");
    let city = FakeCityInterface::new("c");
    city.core.ret("CellCountX", cx).ret("CellCountZ", cz);
    city.core.ret("GetTrafficNetwork", crate::fakes::Val::obj(tn.clone() as Rc<dyn TrafficNetworkMapInterface>));
    let seen = Rc::new(RefCell::new(BTreeSet::new()));
    let s = seen.clone();
    tn.core.on("10", move |c| {
        s.borrow_mut().insert((c.int(0).trunc::<i32>(), c.int(1).trunc::<i32>()));
    });
    ctx().set_city(Some(city as Rc<dyn CityInterface>));
    let m = NetworkLotManager::new();
    let msg = zone_change(r);
    assert!(m.do_message_impl(&msg));
    ctx().set_city(None);
    assert!(m.update_set.borrow().is_empty(), "ProcessUpdateList empties +0xc0");

    seen.borrow().clone()
}

/// The rect is grown by one cell on each side, with cells clipped to [0, `CellCount`).
#[test]
fn cell_rect_updates_grown_rect() {
    let got = cells_visited(&region(3, 4, 5, 6), 64, 64);
    let want: BTreeSet<(i32, i32)> = (2..=6).flat_map(|x| (3..=7).map(move |z| (x, z))).collect();
    assert_eq!(got, want);
}

#[test]
fn cell_rect_clips_to_city() {
    let got = cells_visited(&region(0, 0, 3, 2), 3, 64);
    let want: BTreeSet<(i32, i32)> = (0..3).flat_map(|x| (0..=3).map(move |z| (x, z))).collect();
    assert_eq!(got, want);
}
