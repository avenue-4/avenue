//! Shared fixtures of the history warehouse tests: a simulator with a settable date, a rig that
//! installs it, and small helpers to fill and read back a key's records.
use super::*;
use av_testkit::api::FakeSimulatorInterface;
use av_testkit::{RamSegment, World};
use framework::date::{DateInterface, SharedDate};
use framework::message2::{Message2, StandardMessage};

/// A (day number, value) pair of one stored record.
pub(super) type Rec = (u32, i32);

/// A simulator whose current day number is the stored one.
pub(super) struct Sim {
    pub today: Cell<u32>,
}

impl Object for Sim {}

impl FakeSimulatorInterface for Sim {
    fn get_sim_date_number(&self) -> i32 {
        self.today.get().cast_signed()
    }
    fn get_sim_date(&self) -> Option<Rc<dyn DateInterface>> {
        let d: Rc<dyn DateInterface> = SharedDate::new_rc(self.today.get());
        Some(d)
    }
}

/// A warehouse and the simulator it finds through the context.
pub(super) struct Rig {
    pub wh: Rc<HistoryWarehouse>,
    pub sim: Rc<Sim>,
    _world: World,
}

/// A fresh warehouse with the simulator set to day number `today`.
pub(super) fn rig(today: u32) -> Rig {
    let sim = Rc::new(Sim { today: Cell::new(today) });
    let world = World::builder().simulator(sim.clone()).build();
    Rig { wh: HistoryWarehouse::new(), sim, _world: world }
}

/// Day number of a calendar date.
pub(super) fn jd(month: u32, day: u32, year: u32) -> u32 {
    JulianDate::to_jday(month, day, year)
}

/// Stores each record of `recs` under `key`, at its own day.
pub(super) fn put(wh: &HistoryWarehouse, key: u32, recs: &[Rec]) {
    for &(d, v) in recs {
        assert!(wh.store_at(key, v, d));
    }
}

/// The records of `key`, oldest first (empty when the key is unknown).
pub(super) fn recs(wh: &HistoryWarehouse, key: u32) -> Vec<Rec> {
    wh.inner
        .borrow()
        .map
        .get(&key)
        .map(|h| h.list.nodes().iter().map(|n| (n.date, n.value)).collect())
        .unwrap_or_default()
}

/// The maximum size stored for `key`.
pub(super) fn max_of(wh: &HistoryWarehouse, key: u32) -> i32 {
    wh.inner.borrow().map[&key].max_len
}

/// A standard message of type `ty` with data1 and data2 set.
pub(super) fn msg(ty: u32, d1: u64, d2: u64) -> MessageRef {
    let m = StandardMessage::with_type(ty);
    Message2::set_data(&*m, 1, d1);
    Message2::set_data(&*m, 2, d2);
    m
}

/// The little-endian bytes of a list of 32-bit words.
pub(super) fn le(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// A save record of the given format version followed by the 32-bit words.
pub(super) fn record(version: u16, words: &[u32]) -> Vec<u8> {
    let mut b = version.to_le_bytes().to_vec();
    b.extend(le(words));
    b
}

/// Reads `bytes` into the warehouse as its save record.
pub(super) fn read_bytes(wh: &HistoryWarehouse, bytes: Vec<u8>) -> bool {
    let seg = RamSegment::new();
    seg.set_record(1, 2, 3, bytes);
    seg.read(wh, 1, 2, 3)
}

/// The save record the warehouse writes.
pub(super) fn written(wh: &HistoryWarehouse) -> Vec<u8> {
    let seg = RamSegment::new();
    assert!(seg.write(wh, 1, 2, 3));
    seg.record(1, 2, 3).unwrap()
}
