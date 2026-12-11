//! This exists only in Avenue: while a giant city's first-open replay builds its content, the network lot manager
//! collects the network cells its messages name and updates them all once, at the end
//! ([`with_giant_replay_defer_network_lots`]).
use super::*;
use crate::fakes::{
    FakeCityInterface, FakeLotInterface, FakeNetworkOccupantInterface, FakeOccupantInterface,
    FakeTrafficNetworkMapInterface, Val,
};
use av_iface::prelude::ctx;
use framework::message2::Message2;

/// The cells of the inclusive rectangle `(x1, z1)`..=`(x2, z2)`.
fn rect(x1: i32, z1: i32, x2: i32, z2: i32) -> BTreeSet<(i32, i32)> {
    (x1..=x2).flat_map(|x| (z1..=z2).map(move |z| (x, z))).collect()
}

use std::collections::VecDeque;

/// A `width` x `height` city whose traffic network finds no occupant, the cells the manager asked it for (one
/// `FindNetworkOccupantOfType` per cell [`NetworkLotManager::update_roads_in_cell`] updates, recorded in call order),
/// and a queue of `(x, z)` cells returned by successive `PositionToCell` calls.
fn city_recording_updates_sized(
    width: u64,
    height: u64,
) -> (Rc<FakeCityInterface>, Rc<RefCell<Vec<(i32, i32)>>>, Rc<RefCell<VecDeque<(i32, i32)>>>) {
    let tn = FakeTrafficNetworkMapInterface::new("tn");
    let city = FakeCityInterface::new("c");
    city.core.ret("CellCountX", width).ret("CellCountZ", height);
    city.core.ret("GetTrafficNetwork", Val::obj(tn.clone() as Rc<dyn TrafficNetworkMapInterface>));
    let updated = Rc::new(RefCell::new(Vec::new()));
    let seen = updated.clone();
    tn.core.on("10", move |c| {
        seen.borrow_mut().push((c.int(0).trunc::<i32>(), c.int(1).trunc::<i32>()));
    });
    let cells: Rc<RefCell<VecDeque<(i32, i32)>>> = Rc::new(RefCell::new(VecDeque::new()));
    let q = cells.clone();
    city.core.on("PositionToCell", move |c| {
        let (x, z) = q.borrow_mut().pop_front().expect("queued cell for PositionToCell");
        c.out(2, u64::from(x.cast_unsigned()));
        c.out(3, u64::from(z.cast_unsigned()));
    });
    (city, updated, cells)
}

/// Asserts that every recorded update happened exactly once and that the set equals `want`.
fn assert_updated_once(recorded: &[(i32, i32)], want: &BTreeSet<(i32, i32)>) {
    let set: BTreeSet<(i32, i32)> = recorded.iter().copied().collect();
    assert_eq!(set.len(), recorded.len(), "duplicate cell updates: {recorded:?}");
    assert_eq!(&set, want);
}

/// The cells waiting in the manager's update list.
fn pending(m: &NetworkLotManager) -> BTreeSet<(i32, i32)> {
    m.update_set.borrow().iter().map(|&k| m.key_cell(k)).collect()
}

/// A zone change over the cells `(x1, z1)`..=`(x2, z2)`.
fn zone_change(x1: i32, z1: i32, x2: i32, z2: i32) -> framework::message2::MessageRef {
    let region = CellRegion {
        bounds: GridRect { x1, y1: z1, x2, y2: z2 },
        width: 7,
        height: 9,
        rows: vec![vec![u32::MAX]; 7],
        ..Default::default()
    };
    let msg = framework::message2::StandardMessage::new();
    msg.set_type(<msg::ZoneChange as MessageId>::ID);
    let manager: Rc<dyn Object> = FakeCityInterface::new("zm");
    msg.set_unknown(Some(manager));
    msg.set_void_object(
        2,
        Some(framework::concrete_slot::published::<dyn av_iface::CellRegionHolderInterface>(
            av_iface::CellRegionHolder::new(region),
        ) as Rc<dyn Object>),
    );
    msg.set_data(3, 1);
    msg
}

/// A lot state change of a lot covering the cells `(x1, z1)`..=`(x2, z2)`.
fn lot_state_changed(x1: i32, z1: i32, x2: i32, z2: i32) -> framework::message2::MessageRef {
    let lot = FakeLotInterface::new("lot");
    lot.core.on("GetBoundingRect", move |c| {
        *c.any_mut::<GridRect<i32>>(0).expect("a rect") = GridRect { x1, y1: z1, x2, y2: z2 };
    });
    framework::message2::make::<msg::LotStateChanged>(&msg::LotStateChanged {
        lot: Some(lot as Rc<dyn LotInterface>),
        old_state: 0,
        data2: 1,
        data3: 0,
        data4: 0,
    })
}

/// A surface network occupant built at the cell the city places it in, `(x, z)`.
fn network_occupant_built(cells: &RefCell<VecDeque<(i32, i32)>>, x: i32, z: i32) -> framework::message2::MessageRef {
    cells.borrow_mut().push_back((x, z));
    let occupant = FakeOccupantInterface::new("o");
    let network = FakeNetworkOccupantInterface::new("n");
    network.core.ret("HasAnyNetworkFlag", 1u64).ret("HasNetworkFlag", 0u64);
    network.core.ret("AsOccupant", Val::obj(occupant as Rc<dyn OccupantInterface>));
    framework::message2::make::<msg::NetworkOccupantChanged>(&msg::NetworkOccupantChanged {
        occupant: Some(network as Rc<dyn NetworkOccupantInterface>),
        flag_set: true,
    })
}

/// Runs `msgs` through a new manager in a `width` x `height` city recording its updates, inside the giant city
/// replay when `deferred`; returns the manager, the cells updated while the messages ran, and the live recorder
/// handle so callers can verify what [`NetworkLotManager::flush_deferred_updates`] actually updated.
fn deliver_sized(
    width: u64,
    height: u64,
    deferred: bool,
    msgs: impl FnOnce(&RefCell<VecDeque<(i32, i32)>>) -> Vec<framework::message2::MessageRef>,
) -> (Rc<NetworkLotManager>, Vec<(i32, i32)>, Rc<RefCell<Vec<(i32, i32)>>>) {
    let (city, updated, cells) = city_recording_updates_sized(width, height);
    let msgs = msgs(&cells);
    ctx().set_city(Some(city as Rc<dyn CityInterface>));
    let m = NetworkLotManager::new();
    m.set_city_size(i32::try_from(width.max(height)).expect("city size"));
    let run = || msgs.iter().all(|msg| m.do_message_impl(msg));
    assert!(if deferred { with_giant_replay_defer_network_lots(run) } else { run() });
    let during = std::mem::take(&mut *updated.borrow_mut());
    (m, during, updated)
}

fn deliver(
    deferred: bool,
    msgs: impl FnOnce(&RefCell<VecDeque<(i32, i32)>>) -> Vec<framework::message2::MessageRef>,
) -> (Rc<NetworkLotManager>, Vec<(i32, i32)>, Rc<RefCell<Vec<(i32, i32)>>>) {
    deliver_sized(64, 64, deferred, msgs)
}

/// Behaviour: the giant city replay switch is on only inside [`with_giant_replay_defer_network_lots`], nested or
/// not, and goes off again when the replay inside it panics.
/// Why: the switch is per thread and outlives the replay; left on, the street lots of every road the player builds
/// in the next city would never be updated.
#[test]
fn the_switch_is_on_only_inside_the_replay_and_off_after_a_panic() {
    let _mode = framework::clock::deterministic_on_this_thread(false);
    assert!(!giant_replay_defer_network_lots(), "off outside a replay");
    assert!(with_giant_replay_defer_network_lots(giant_replay_defer_network_lots), "on inside a replay");
    assert!(with_giant_replay_defer_network_lots(
        || with_giant_replay_defer_network_lots(|| 1) == 1 && giant_replay_defer_network_lots()
    ));
    assert!(!giant_replay_defer_network_lots(), "off after a replay");
    let unwound = std::panic::catch_unwind(|| with_giant_replay_defer_network_lots(|| panic!("a replay that panics")));
    assert!(unwound.is_err());
    assert!(!giant_replay_defer_network_lots(), "off after a replay that panicked");
}

/// Behaviour: in a deterministic run the switch stays off, even inside [`with_giant_replay_defer_network_lots`].
/// Why: deterministic runs must update the street lots exactly when the original does, after every message.
#[test]
fn the_switch_is_never_on_in_deterministic_runs() {
    let _mode = framework::clock::deterministic_on_this_thread(true);
    assert!(!with_giant_replay_defer_network_lots(giant_replay_defer_network_lots));
}

/// Behaviour: outside a giant city replay, a zone change updates the network cells around the zone at once and
/// leaves nothing waiting.
/// Why: the original runs its update list at the end of every zone change; the switch must leave that as it was.
#[test]
fn a_zone_change_updates_at_once_outside_the_replay() {
    let _mode = framework::clock::deterministic_on_this_thread(false);
    let (m, updated, _) = deliver(false, |_| vec![zone_change(3, 4, 5, 6)]);
    ctx().set_city(None);
    assert_updated_once(&updated, &rect(2, 3, 6, 7));
    assert!(pending(&m).is_empty());
}

/// Behaviour: inside a giant city replay, zone changes only collect the network cells around their zones, each cell
/// once, and one flush updates them all.
/// Why: a converted city's replay posts thousands of zone changes; updating after each one walked the connected
/// avenues of the whole city again every time.
#[test]
fn zone_changes_wait_for_the_flush_inside_the_replay() {
    let _mode = framework::clock::deterministic_on_this_thread(false);
    let (m, during, flushed) = deliver(true, |_| vec![zone_change(3, 4, 5, 6), zone_change(5, 6, 8, 8)]);
    assert!(during.is_empty(), "nothing is updated while the replay runs: {during:?}");
    let want: BTreeSet<_> = rect(2, 3, 6, 7).union(&rect(4, 5, 9, 9)).copied().collect();
    assert_eq!(pending(&m), want);
    assert_eq!(m.flush_deferred_updates(), want.len());
    ctx().set_city(None);
    assert_updated_once(&flushed.borrow(), &want);
    assert!(pending(&m).is_empty(), "the flush empties the update list");
}

/// Behaviour: outside a giant city replay, a lot state change updates the network cells of the original's border
/// walk at once, the first row of the walk starting from the city's corner, and leaves nothing waiting.
/// Why: the original walks the border of the lot grown by one from cell (0, 0) and runs its update list right after;
/// the switch must leave that as it was.
#[test]
fn a_lot_state_change_updates_at_once_outside_the_replay() {
    let _mode = framework::clock::deterministic_on_this_thread(false);
    let (m, updated, _) = deliver(false, |_| vec![lot_state_changed(10, 20, 11, 21)]);
    ctx().set_city(None);
    let mut want = BTreeSet::new();
    for x in 0..=12 {
        want.insert((x, 0));
    }
    for z in 1..=21 {
        want.insert((9, z));
        want.insert((12, z));
    }
    for x in 9..=12 {
        want.insert((x, 22));
    }
    assert_eq!(want.len(), 59);
    assert_updated_once(&updated, &want);
    assert!(pending(&m).is_empty());
}

/// Behaviour: inside a giant city replay, a lot state change only collects the ring of cells around the lot, the
/// lot grown by one cell on each side, and one flush updates them.
/// Why: those are the cells whose streets face the lot; the original's walk from the city's corner also named a
/// row and two columns of far cells for every lot, and a converted city's replay places a hundred thousand lots.
#[test]
fn a_lot_state_change_collects_the_lots_ring_inside_the_replay() {
    let _mode = framework::clock::deterministic_on_this_thread(false);
    let (m, during, flushed) = deliver(true, |_| vec![lot_state_changed(10, 20, 11, 21)]);
    assert!(during.is_empty(), "nothing is updated while the replay runs: {during:?}");
    let ring: BTreeSet<_> = rect(9, 19, 12, 22).difference(&rect(10, 20, 11, 21)).copied().collect();
    assert_eq!(pending(&m), ring);
    assert_eq!(m.flush_deferred_updates(), ring.len());
    ctx().set_city(None);
    assert_updated_once(&flushed.borrow(), &ring);
    assert!(pending(&m).is_empty());
}

/// Behaviour: inside a giant city replay, the ring of a lot on any city edge and out-of-bounds network pieces keep
/// only in-bounds cells.
/// Why: the keys pack the cell's coordinates in a fixed number of bits, so a cell off the map would name another.
#[test]
fn a_lot_ring_on_the_city_edge_keeps_the_citys_cells() {
    let _mode = framework::clock::deterministic_on_this_thread(false);
    let (m, _, _) = deliver(true, |city| {
        vec![
            lot_state_changed(0, 62, 1, 63),
            lot_state_changed(62, 0, 63, 1),
            network_occupant_built(city, 64, 9),
            network_occupant_built(city, -1, 9),
        ]
    });
    ctx().set_city(None);
    let bottom_left: BTreeSet<_> = rect(0, 61, 2, 63).difference(&rect(0, 62, 1, 63)).copied().collect();
    let top_right: BTreeSet<_> = rect(61, 0, 63, 2).difference(&rect(62, 0, 63, 1)).copied().collect();
    let want: BTreeSet<_> = bottom_left.union(&top_right).copied().collect();
    assert_eq!(pending(&m), want);
}

/// Behaviour: outside a giant city replay, a built surface network piece updates its own cell at once.
/// Why: the original updates the roads of the cell as it handles the message; the switch must leave that as it was.
#[test]
fn a_built_network_piece_updates_its_cell_at_once_outside_the_replay() {
    let _mode = framework::clock::deterministic_on_this_thread(false);
    let (m, updated, _) = deliver(false, |city| vec![network_occupant_built(city, 7, 9)]);
    ctx().set_city(None);
    assert_updated_once(&updated, &BTreeSet::from([(7, 9)]));
    assert!(pending(&m).is_empty());
}

/// Behaviour: inside a giant city replay, built surface network pieces only collect their cells, and one flush
/// updates them.
/// Why: a converted city's replay lays tens of thousands of pieces, and updating an avenue piece walks every avenue
/// joined to it.
#[test]
fn built_network_pieces_wait_for_the_flush_inside_the_replay() {
    let _mode = framework::clock::deterministic_on_this_thread(false);
    let (m, during, flushed) = deliver(true, |city| vec![network_occupant_built(city, 7, 9)]);
    assert!(during.is_empty(), "nothing is updated while the replay runs: {during:?}");
    assert_eq!(pending(&m), BTreeSet::from([(7, 9)]));
    assert_eq!(m.flush_deferred_updates(), 1);
    ctx().set_city(None);
    assert_updated_once(&flushed.borrow(), &BTreeSet::from([(7, 9)]));
    assert!(pending(&m).is_empty());
}

/// Behaviour: in a deterministic run, a zone change inside [`with_giant_replay_defer_network_lots`] still updates at
/// once.
/// Why: deterministic runs must update the street lots exactly when the original does.
#[test]
fn a_deterministic_run_updates_at_once_inside_the_replay() {
    let _mode = framework::clock::deterministic_on_this_thread(true);
    let (m, updated, _) = deliver(true, |_| vec![zone_change(3, 4, 5, 6)]);
    ctx().set_city(None);
    assert_updated_once(&updated, &rect(2, 3, 6, 7));
    assert!(pending(&m).is_empty());
}

/// Behaviour: deferred cells past 512 in a non-square 1024x768 giant city round-trip through key packing and are
/// each flushed once without wrapping or clamping.
#[test]
fn deferred_cells_round_trip_in_a_1024_by_768_city() {
    let _mode = framework::clock::deterministic_on_this_thread(false);
    let (m, during, flushed) = deliver_sized(1024, 768, true, |city| {
        vec![
            zone_change(700, 600, 702, 602),
            lot_state_changed(1021, 765, 1022, 766),
            network_occupant_built(city, 1023, 767),
        ]
    });
    assert!(during.is_empty());
    let zone = rect(699, 599, 703, 603);
    let ring: BTreeSet<_> = rect(1020, 764, 1023, 767).difference(&rect(1021, 765, 1022, 766)).copied().collect();
    let mut want: BTreeSet<_> = zone.union(&ring).copied().collect();
    want.insert((1023, 767));
    assert!(want.iter().all(|&(x, z)| x < 1024 && z < 768));
    assert_eq!(pending(&m), want);
    assert_eq!(m.flush_deferred_updates(), want.len());
    ctx().set_city(None);
    assert_updated_once(&flushed.borrow(), &want);
}

/// Behaviour: in a tall 512x1024 city, key packing uses max(width, height) so z >= 512 never bleeds into x's bits.
#[test]
fn deferred_cells_in_a_512_by_1024_city_do_not_collide() {
    let _mode = framework::clock::deterministic_on_this_thread(false);
    let (m, during, flushed) = deliver_sized(512, 1024, true, |city| {
        vec![network_occupant_built(city, 0, 600), network_occupant_built(city, 1, 88)]
    });
    assert!(during.is_empty());
    let want = BTreeSet::from([(0, 600), (1, 88)]);
    assert_eq!(pending(&m), want);
    assert_eq!(m.flush_deferred_updates(), 2);
    ctx().set_city(None);
    assert_updated_once(&flushed.borrow(), &want);
}
