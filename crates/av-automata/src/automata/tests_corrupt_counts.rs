//! Counts read from a save are bounded: a corrupt count is refused instead of looping or allocating for billions of entries.
use super::*;
use av_iface::*;
use av_testkit::RamSegment;

/// A manager handle for the read, which does not use it.
struct Mgr;
impl Object for Mgr {}
impl FakeAutomataManagerInterface for Mgr {}

fn stream(bytes: Vec<u8>) -> Rc<dyn IStream> {
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, bytes);
    let key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
    let dseg: Rc<dyn DBSegmentInterface> = seg;
    dseg.open_i_stream(&key).unwrap().as_istream().unwrap()
}

/// Behaviour: an automata list with a count of 0xFFFFFFFF makes the manager read fail at once with an empty list. Why: the count comes straight from the save and drives the read loop.
#[test]
fn corrupt_automata_count_is_refused() {
    let mut rec = Vec::new();
    rec.extend_from_slice(&0i32.to_le_bytes()); // max count
    rec.extend_from_slice(&[0, 0]); // active, emergency paused
    rec.extend_from_slice(&u32::MAX.to_le_bytes()); // automata count
    let s = stream(rec);
    let m = Rc::new(AutomataManager::new());
    let dm: Rc<dyn AutomataManagerInterface> = Rc::new(Mgr);
    assert!(!m.read_internal(&*dm, &*s, 6));
    assert!(m.automata.borrow().is_empty());
}
