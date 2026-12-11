//! Loading the ferry routes of the watercraft manager's save record.
use super::*;
use crate::manager_leaves::WatercraftManagerCom;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (1, 2, 3);

/// A manager record ending in one ferry terminal with one route, both of the route's vectors empty.
fn ferry_record() -> Vec<u8> {
    let m = WatercraftManagerCom::new();
    m.m.ferry_terminals.borrow_mut().insert(
        WcRef(None),
        FerryTerminalInformation {
            docked_boat: None,
            queued_boat: None,
            routes: vec![FerryRouteInformation {
                ferry: None,
                info: TrafficSimulator_FerryRouteInfo::default(),
                next_starts_at_other: 1,
            }],
            occupant: None,
        },
    );
    let seg = RamSegment::new();
    assert!(seg.write(&*m, KEY.0, KEY.1, KEY.2));
    seg.record(KEY.0, KEY.1, KEY.2).unwrap()
}

fn load(rec: Vec<u8>) -> bool {
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    seg.read(&*WatercraftManagerCom::new(), KEY.0, KEY.1, KEY.2)
}

/// Loads [`ferry_record`] with the vector count `from_end` bytes before its end replaced by one no vector may have.
fn load_with_bad_count(from_end: usize) -> bool {
    let mut rec = ferry_record();
    let at = rec.len() - from_end;
    assert_eq!(rec[at..at + 4], [0; 4], "an empty vector's count");
    rec[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    load(rec)
}

/// Loads the record of a manager holding `terminals` ferry terminals without routes, cut right after the 32-bit count
/// `from_end` bytes before its end, with that count replaced by `count`. The load must fail; returns the manager.
fn load_cut_after_count(terminals: usize, from_end: usize, count: u32) -> Rc<WatercraftManagerCom> {
    let m = WatercraftManagerCom::new();
    if terminals == 1 {
        let t = FerryTerminalInformation { docked_boat: None, queued_boat: None, routes: Vec::new(), occupant: None };
        m.m.ferry_terminals.borrow_mut().insert(WcRef(None), t);
    }
    let seg = RamSegment::new();
    assert!(seg.write(&*m, KEY.0, KEY.1, KEY.2));
    let mut rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    let at = rec.len() - from_end;
    assert_eq!(rec[at..at + 4], [0; 4], "an empty list's count");
    rec[at..at + 4].copy_from_slice(&count.to_le_bytes());
    rec.truncate(at + 4);
    let seg = RamSegment::new();
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let loaded = WatercraftManagerCom::new();
    assert!(!seg.read(&*loaded, KEY.0, KEY.1, KEY.2), "count {count}");
    loaded
}

/// Behaviour: a lot, source boat or ferry terminal count past the limit or past the record fails the load and adds no entry. Why: the original writes the size of each map; a count the record cannot supply is a broken record.
#[test]
fn map_count_past_the_record_adds_nothing() {
    // An empty manager's record ends with the lot count, the source boat count and the terminal count.
    for from_end in [12, 8, 4] {
        for count in [1000, u32::MAX] {
            let m = load_cut_after_count(0, from_end, count);
            assert_eq!(m.m.lot_props.borrow().iter().count(), 0);
            assert_eq!(m.m.source_boats.borrow().iter().count(), 0);
            assert_eq!(m.m.ferry_terminals.borrow().iter().count(), 0);
        }
    }
}

/// Behaviour: a route count past the limit or past the record fails the load and drops the half-read terminal. Why: as for the map counts.
#[test]
fn route_count_past_the_record_adds_nothing() {
    for count in [1000, u32::MAX] {
        let m = load_cut_after_count(1, 4, count);
        assert_eq!(m.m.ferry_terminals.borrow().iter().count(), 0);
    }
}

/// Behaviour: the unchanged record loads. Why: it is what the writer produces.
#[test]
fn ferry_record_loads() {
    assert!(load(ferry_record()));
}

/// Behaviour: a route whose first vector cannot be read fails the load. Why: the original writes a count and that many bytes, so a refused count is a broken record.
#[test]
fn bad_route_count_fails_the_load() {
    assert!(!load_with_bad_count(8));
}

/// Behaviour: a route whose second vector cannot be read fails the load. Why: as for the first vector.
#[test]
fn bad_second_route_vector_count_fails_the_load() {
    assert!(!load_with_bad_count(4));
}
