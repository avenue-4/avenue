//! The order the zone developer walks the lot configurations of a filter in when it sizes a lot.
//! The original walks a hash set keyed by configuration pointer, so its order follows heap
//! addresses and cannot be reproduced; the port walks the configurations in creation order, which
//! is the same on every run (owner decision, B0616).
use super::*;
use av_testkit::api::FakeLotConfigurationInterface;
use std::cell::Cell;

/// A lot configuration with an ID and a creation serial.
struct Config {
    id: Cell<u32>,
    serial: Cell<u64>,
}
impl Object for Config {}
impl FakeLotConfigurationInterface for Config {
    fn creation_serial(&self) -> u64 {
        self.serial.get()
    }
    fn get_id(&self) -> i32 {
        self.id.get().cast_signed()
    }
}

const IDS: [u32; 6] = [0x6000_1000, 0x6000_1001, 0x6000_2000, 0x6000_3000, 0x6000_3001, 0x6000_4000];

/// The configurations of `IDS`, created in that order (serials 1 to 6), laid out in memory
/// upward (each above the one before) or downward.
fn configurations(upward: bool) -> Vec<Rc<Config>> {
    let mut v: Vec<Rc<Config>> =
        IDS.iter().map(|_| Rc::new(Config { id: Cell::new(0), serial: Cell::new(0) })).collect();
    v.sort_by_key(|c| Rc::as_ptr(c).cast::<()>() as usize);
    if !upward {
        v.reverse();
    }
    for ((c, id), serial) in v.iter().zip(IDS).zip(1..) {
        c.id.set(id);
        c.serial.set(serial);
    }
    v
}

/// The IDs in the order the zone developer walks the filtered set of `configs`, filled with the
/// first-created configuration first and the rest scrambled. A hash set never walks its
/// first-inserted node first once it holds two or more, so a walk in set order cannot start with
/// the first-created configuration.
fn walk(configs: &[Rc<Config>]) -> Vec<u32> {
    let mut set: framework::libcxx::UnorderedSet<ByAddress<Rc<dyn LotConfigurationInterface>>, LotConfigurationHash> =
        framework::libcxx::UnorderedSet::new();
    for i in [0, 3, 5, 1, 4, 2] {
        set.insert(ByAddress(configs[i].clone() as Rc<dyn LotConfigurationInterface>));
    }
    configurations_in_creation_order(&set).iter().map(|c| c.get_id().cast_unsigned()).collect()
}

/// Behaviour: the lot-size pick walks the filtered lot configurations in creation order, whatever
/// their addresses and the order the filter added them in, so on a tie of the demand gap the
/// first-created configuration wins on every run. Why: the original fills a hash set keyed by
/// configuration pointer and keeps the first configuration with the smallest gap in that set's
/// order, which depends on where the heap put each configuration; the port cannot reproduce heap
/// addresses and uses creation order instead.
#[test]
fn filtered_configurations_walk_in_creation_order() {
    assert_eq!(walk(&configurations(true)), IDS);
    assert_eq!(walk(&configurations(false)), IDS);
}
