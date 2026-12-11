//! The order the controller manager walks its two occupant tables in. The original keys them by
//! occupant pointer in hash maps, so its walk order follows heap addresses and cannot be
//! reproduced; the port walks them in occupant creation order, which is the same on every run
//! (owner decision, B0619).
use super::*;

const CLSID_OCC: u32 = 0x7e57_0cc0;

/// An occupant with a creation serial that saves its serial as its body.
struct Occ {
    serial: Cell<u64>,
}
impl Object for Occ {
    framework::interfaces! { Occ { dyn OccupantInterface, dyn Serializable, dyn Object } }
}
impl FakeOccupantInterface for Occ {
    fn creation_serial(&self) -> u64 {
        self.serial.get()
    }
}
impl Serializable for Occ {
    fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint32(u32::try_from(self.serial.get()).expect("small serial"))
    }
    fn read(&self, _s: &dyn IStream) -> bool {
        true
    }
    fn get_gzclsid(&self) -> u32 {
        CLSID_OCC
    }
}

/// Eight occupants created in serial order 1 to 8, laid out in memory upward (each above the one
/// before) or downward.
fn occupants(upward: bool) -> Vec<Rc<Occ>> {
    let mut v: Vec<Rc<Occ>> = (0..8).map(|_| Rc::new(Occ { serial: Cell::new(0) })).collect();
    v.sort_by_key(|o| Rc::as_ptr(o).cast::<()>() as usize);
    if !upward {
        v.reverse();
    }
    for (o, serial) in v.iter().zip(1..) {
        o.serial.set(serial);
    }
    v
}

/// The order the entries are added in: not the creation order.
const INSERTION: [usize; 8] = [5, 0, 7, 2, 6, 1, 4, 3];

/// A manager with one attractor and one queue entry per occupant, inserted in [`INSERTION`] order.
/// The attractor's x position and the queue point's x carry the occupant's serial.
fn manager(occ: &[Rc<Occ>]) -> Rc<AutomataControllerManager> {
    let m = AutomataControllerManager::new();
    for i in INSERTION {
        let o = occ[i].clone() as Rc<dyn OccupantInterface>;
        let x = f32::from(u8::try_from(occ[i].serial.get()).expect("small serial"));
        let at = AutomataAttractor::new();
        framework::refcount::add_ref(&*at);
        at.base.put_position([x, 0.0, 0.0]);
        let k = occupant_key(Some(&o));
        m.controllers.borrow_mut().insert(
            k,
            OccupantControllers {
                occupant: Some(o.clone()),
                controllers: vec![at as Rc<dyn AutomataControllerInterface>],
            },
        );
        let mut info = ControllerQInfo::default();
        info.point = [x, 0.0, 0.0];
        m.qinfo.borrow_mut().insert(k, OccupantQInfo { occupant: Some(o), info });
    }
    m
}

fn serial(o: Option<&Rc<dyn OccupantInterface>>) -> u64 {
    o.map_or(0, |o| o.creation_serial())
}

/// The occupant serials of the controller table, in the order `controller_keys` walks it.
fn controller_walk(m: &AutomataControllerManager) -> Vec<u64> {
    m.controller_keys()
        .into_iter()
        .map(|k| serial(m.controllers.borrow().get(&k).and_then(|v| v.occupant.as_ref())))
        .collect()
}

/// Behaviour: entries inserted out of creation order are walked in creation order, in both tables.
/// Why: the original walks hash maps keyed by occupant pointer, an order set by where the heap put
/// each occupant; the port uses creation order instead.
#[test]
fn tables_walk_in_occupant_creation_order() {
    for upward in [true, false] {
        let m = manager(&occupants(upward));
        let expected: Vec<u64> = (1..=8).collect();
        assert_eq!(controller_walk(&m), expected, "controller keys, layout upward={upward}");
        let values: Vec<u64> = m.controllers.borrow().values().map(|v| serial(v.occupant.as_ref())).collect();
        assert_eq!(values, expected, "controller values, layout upward={upward}");
        let queues: Vec<u64> = m.qinfo.borrow().iter().map(|(_, v)| serial(v.occupant.as_ref())).collect();
        assert_eq!(queues, expected, "queue table, layout upward={upward}");
    }
}

/// Every record a save of the manager makes. The allocations made in between differ from run to run.
fn saved(upward: bool) -> std::collections::BTreeMap<av_testkit::ram::Tgi, Vec<u8>> {
    let unrelated: Vec<Rc<[u8; 40]>> = (0..if upward { 3 } else { 17 }).map(|_| Rc::new([0; 40])).collect();
    let m = manager(&occupants(upward));
    let seg = av_testkit::RamSegment::new();
    assert!(seg.write(&*m, 1, 2, 3));
    drop(unrelated);
    seg.records()
}

/// Behaviour: two managers built the same way, with their occupants at different addresses, save
/// identical bytes, with the occupants in creation order. Why: the save writes both tables in walk
/// order, and a walk that follows addresses would change the file from run to run.
#[test]
fn write_is_identical_whatever_the_addresses() {
    let (a, b) = (saved(true), saved(false));
    assert_eq!(a, b);
    // The segment numbers objects as they are first written: object 1 is the first occupant.
    let first = a.get(&(CLSID_OCC, av_testkit::ram::OBJECT_GROUP, 1)).expect("object 1 is an occupant");
    assert_eq!(first.as_slice(), 1u32.to_le_bytes());
}

/// Behaviour: entries with equal serials (the null occupant, occupants that keep none) are walked in
/// the order they were inserted, after nothing of their addresses. Why: the walk must be the same on
/// every run even without a serial.
#[test]
fn equal_serials_walk_in_insertion_order() {
    let m = AutomataControllerManager::new();
    for k in [30usize, 10, 20] {
        m.controllers.borrow_mut().insert(k, OccupantControllers::default());
    }
    assert_eq!(m.controller_keys(), [30, 10, 20]);
    m.controllers.borrow_mut().remove(&10);
    m.controllers.borrow_mut().insert(10, OccupantControllers::default());
    assert_eq!(m.controller_keys(), [30, 20, 10]);
}
