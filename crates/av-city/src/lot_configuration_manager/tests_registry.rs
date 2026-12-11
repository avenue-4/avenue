//! Registry behaviour of the lot configuration manager: adding, replacing, removing, the searches and the filter cache.

use super::*;
use ::av_networks::lot_configuration::LotConfiguration;

type Dyn = Rc<dyn LotConfigurationInterface>;
type Filter = Rc<dyn LotConfigurationFilterInterface>;

/// Accepts the configurations whose lot is exactly `width` cells wide and counts how often it is asked.
struct WidthFilter {
    width: u32,
    asked: Cell<u32>,
}

impl Object for WidthFilter {}

impl LotConfigurationFilterInterface for WidthFilter {
    fn is_lot_configuration_included(&self, config: Option<&Rc<dyn LotConfigurationInterface>>) -> bool {
        self.asked.set(self.asked.get() + 1);
        let (mut x, mut z) = (0u32, 0u32);
        config.expect("configuration").get_size(&mut x, &mut z);
        x == self.width
    }
}

fn filter(width: u32) -> (Rc<WidthFilter>, Filter) {
    let f = Rc::new(WidthFilter { width, asked: Cell::new(0) });
    let d: Filter = f.clone();
    (f, d)
}

fn cfg(id: u32, width: u8, depth: u8, families: &[u32]) -> Rc<LotConfiguration> {
    let c = LotConfiguration::new();
    c.id.set(id);
    c.size_x.set(width);
    c.size_z.set(depth);
    *c.family_ids.borrow_mut() = Rc::new(families.to_vec());
    c
}

fn as_dyn(c: &Rc<LotConfiguration>) -> Dyn {
    c.clone()
}

/// A manager over an empty configuration map and an empty family set.
fn setup() -> Rc<LotConfigurationManager> {
    LOT_CONFIGURATION_MAP.with(|m| m.borrow_mut().clear());
    THREAD_STATE.with(|t| t.lot_configuration_family_id_set.borrow_mut().clear());
    LotConfigurationManager::new()
}

fn add(m: &LotConfigurationManager, c: &Rc<LotConfiguration>) -> bool {
    m.add_lot_configuration(Some(&as_dyn(c)), true)
}

fn object(kind: u8, ids: &[u32]) -> Rc<LotConfigObject> {
    Rc::new(LotConfigObject { kind, ids: ids.to_vec(), ..Default::default() })
}

fn with_objects(objs: Vec<Rc<LotConfigObject>>) -> Dyn {
    let c = LotConfiguration::new();
    *c.objects.borrow_mut() = Rc::new(objs);
    c
}

fn map_len() -> usize {
    LOT_CONFIGURATION_MAP.with(|m| m.borrow().len())
}

fn by_filter(m: &LotConfigurationManager, f: Option<&Filter>) -> u32 {
    let mut set = LotSet::default();
    m.get_lot_configurations_by_filter(&mut set, f)
}

/// Behaviour: a configuration added in add mode can be fetched by its id. Why: the original stores it in the id map and the lookup finds it again.
#[test]
fn added_configuration_is_found_by_id() {
    let m = setup();
    let c = cfg(0x10, 2, 2, &[]);
    assert!(add(&m, &c));
    let got = m.get_lot_configuration(0x10).expect("found");
    assert_eq!(got.get_id(), 0x10);
    assert_eq!(map_len(), 1);
}

/// Behaviour: looking up an unknown id gives nothing. Why: the original returns a null pointer when the map has no such key.
#[test]
fn unknown_id_is_not_found() {
    let m = setup();
    assert!(m.get_lot_configuration(0x99).is_none());
}

/// Behaviour: an empty city has no configurations to search. Why: every search walks the (empty) map and counts nothing.
#[test]
fn searches_on_empty_map_find_nothing() {
    let m = setup();
    let mut set = LotSet::default();
    assert_eq!(m.get_lot_configurations_by_family(&mut set, 5), 0);
    assert_eq!(m.get_lot_configurations_by_size(&mut set, 1, 1), 0);
    assert_eq!(by_filter(&m, None), 0);
    assert!(set.is_empty());
}

/// Behaviour: adding a new configuration records each of its family ids in the shared family set. Why: the original inserts every id of the configuration's family list when it is new.
#[test]
fn adding_new_configuration_records_its_families() {
    let m = setup();
    add(&m, &cfg(1, 1, 1, &[0x100, 0x200]));
    let set = m.get_lot_configuration_family_id_set();
    assert_eq!(set.len(), 2);
    assert!(set.contains(&0x100));
    assert!(set.contains(&0x200));
}

/// Behaviour: two configurations sharing a family list it once. Why: the family id set holds each id only once.
#[test]
fn shared_family_is_recorded_once() {
    let m = setup();
    add(&m, &cfg(1, 1, 1, &[0x100]));
    add(&m, &cfg(2, 1, 1, &[0x100, 0x300]));
    assert_eq!(m.get_lot_configuration_family_id_set().len(), 2);
}

/// Behaviour: removal mode on an unknown id does nothing and still answers true. Why: the original returns 1 when it is not found and removing.
#[test]
fn remove_mode_with_unknown_id_is_a_noop() {
    let m = setup();
    let c = cfg(7, 1, 1, &[]);
    assert!(m.add_lot_configuration(Some(&as_dyn(&c)), false));
    assert_eq!(map_len(), 0);
}

/// Behaviour: removal mode erases a known configuration. Why: the original erases the map entry when the id is found and add mode is off.
#[test]
fn remove_mode_erases_known_configuration() {
    let m = setup();
    let c = cfg(7, 1, 1, &[]);
    add(&m, &c);
    assert!(m.add_lot_configuration(Some(&as_dyn(&c)), false));
    assert!(m.get_lot_configuration(7).is_none());
}

/// Behaviour: removing an unknown id reports failure. Why: the original returns 0 when the lookup finds nothing.
#[test]
fn remove_unknown_id_fails() {
    let m = setup();
    assert!(!m.remove_lot_configuration(0x1234));
}

/// Behaviour: removing a known id takes it out of the map. Why: the original forwards to the add path in removal mode.
#[test]
fn remove_known_id_removes_it() {
    let m = setup();
    add(&m, &cfg(3, 1, 1, &[]));
    add(&m, &cfg(4, 1, 1, &[]));
    m.remove_lot_configuration(3);
    assert!(m.get_lot_configuration(3).is_none());
    assert!(m.get_lot_configuration(4).is_some());
}

/// Behaviour: removing a configuration leaves its families in the family set. Why: the original never erases from the family id set, only the add path inserts.
#[test]
fn removal_keeps_families_in_the_set() {
    let m = setup();
    add(&m, &cfg(3, 1, 1, &[0x42]));
    m.remove_lot_configuration(3);
    assert!(m.get_lot_configuration_family_id_set().contains(&0x42));
}

/// Behaviour: adding a configuration with a known id replaces the stored one. Why: the original releases the old entry and keeps the new pointer under the same key.
#[test]
fn add_with_known_id_replaces_the_entry() {
    let m = setup();
    let old = cfg(5, 1, 1, &[]);
    let new = cfg(5, 4, 4, &[]);
    add(&m, &old);
    assert!(add(&m, &new));
    assert_eq!(map_len(), 1);
    let (mut x, mut z) = (0, 0);
    m.get_lot_configuration(5).expect("found").get_size(&mut x, &mut z);
    assert_eq!((x, z), (4, 4));
}

/// Behaviour: replacing does not record the new configuration's families. Why: the original only inserts family ids on the not-found path.
#[test]
fn replacing_does_not_record_families() {
    let m = setup();
    add(&m, &cfg(5, 1, 1, &[0x1]));
    add(&m, &cfg(5, 1, 1, &[0x2]));
    let set = m.get_lot_configuration_family_id_set();
    assert!(set.contains(&0x1));
    assert!(!set.contains(&0x2));
}

/// Behaviour: the family search returns only configurations that list the family. Why: the original keeps each configuration whose `BelongsToFamily` is true.
#[test]
fn family_search_counts_members() {
    let m = setup();
    add(&m, &cfg(1, 1, 1, &[0xa]));
    add(&m, &cfg(2, 1, 1, &[0xa, 0xb]));
    add(&m, &cfg(3, 1, 1, &[0xb]));
    let mut set = LotSet::default();
    assert_eq!(m.get_lot_configurations_by_family(&mut set, 0xa), 2);
    assert_eq!(set.len(), 2);
    let mut none = LotSet::default();
    assert_eq!(m.get_lot_configurations_by_family(&mut none, 0xc), 0);
}

/// Behaviour: the size search compares width then depth, so a 2x3 lot is not a 3x2 lot. Why: the original matches both values of `GetSize` in order.
#[test]
fn size_search_does_not_swap_axes() {
    let m = setup();
    add(&m, &cfg(1, 2, 3, &[]));
    add(&m, &cfg(2, 3, 2, &[]));
    add(&m, &cfg(3, 2, 3, &[]));
    let mut set = LotSet::default();
    assert_eq!(m.get_lot_configurations_by_size(&mut set, 2, 3), 2);
    let mut other = LotSet::default();
    assert_eq!(m.get_lot_configurations_by_size(&mut other, 3, 2), 1);
}

/// Behaviour: the id searches give the ids of the same configurations the object searches find. Why: the original runs the same walk and stores the ids instead of the objects.
#[test]
fn id_searches_report_matching_ids() {
    let m = setup();
    add(&m, &cfg(11, 1, 1, &[0xa]));
    add(&m, &cfg(12, 2, 2, &[0xa]));
    add(&m, &cfg(13, 2, 2, &[]));
    let mut by_family = UnorderedSet::<u32>::new();
    assert_eq!(m.get_lot_configuration_ids_by_family(&mut by_family, 0xa), 2);
    assert!(by_family.contains(&11) && by_family.contains(&12));
    let mut by_size = UnorderedSet::<u32>::new();
    assert_eq!(m.get_lot_configuration_ids_by_size(&mut by_size, 2, 2), 2);
    assert!(by_size.contains(&12) && by_size.contains(&13));
    let mut all = UnorderedSet::<u32>::new();
    assert_eq!(m.get_lot_configuration_ids_by_filter(&mut all, None), 3);
}

/// Behaviour: the id search by filter keeps only what the filter accepts and never caches. Why: the original walks the map each time without the filter cache.
#[test]
fn id_search_by_filter_is_not_cached() {
    let m = setup();
    add(&m, &cfg(1, 1, 1, &[]));
    add(&m, &cfg(2, 2, 2, &[]));
    let (f, d) = filter(2);
    m.register_lot_configuration_filter(Some(&d));
    let mut ids = UnorderedSet::<u32>::new();
    assert_eq!(m.get_lot_configuration_ids_by_filter(&mut ids, Some(&d)), 1);
    assert!(ids.contains(&2));
    let first = f.asked.get();
    let mut again = UnorderedSet::<u32>::new();
    m.get_lot_configuration_ids_by_filter(&mut again, Some(&d));
    assert_eq!(f.asked.get(), first * 2);
}

/// Behaviour: no filter means every configuration. Why: the original treats a null filter as accepting everything.
#[test]
fn null_filter_returns_everything() {
    let m = setup();
    add(&m, &cfg(1, 1, 1, &[]));
    add(&m, &cfg(2, 2, 2, &[]));
    assert_eq!(by_filter(&m, None), 2);
}

/// Behaviour: an unregistered filter is asked about every configuration on every search. Why: only registered filters get a cached list.
#[test]
fn unregistered_filter_is_asked_every_time() {
    let m = setup();
    add(&m, &cfg(1, 1, 1, &[]));
    add(&m, &cfg(2, 2, 2, &[]));
    let (f, d) = filter(2);
    assert_eq!(by_filter(&m, Some(&d)), 1);
    assert_eq!(f.asked.get(), 2);
    assert_eq!(by_filter(&m, Some(&d)), 1);
    assert_eq!(f.asked.get(), 4);
}

/// Behaviour: a registered filter is evaluated once, then its list is reused. Why: the original keeps a cached vector per registered filter until a flush.
#[test]
fn registered_filter_result_is_cached() {
    let m = setup();
    add(&m, &cfg(1, 1, 1, &[]));
    add(&m, &cfg(2, 2, 2, &[]));
    let (f, d) = filter(2);
    m.register_lot_configuration_filter(Some(&d));
    assert_eq!(by_filter(&m, Some(&d)), 1);
    let asked = f.asked.get();
    assert_eq!(by_filter(&m, Some(&d)), 1);
    assert_eq!(f.asked.get(), asked);
}

/// Behaviour: adding a new configuration drops the cached searches, so the next search sees it. Why: the original flushes the filter cache before inserting.
#[test]
fn adding_flushes_the_cache() {
    let m = setup();
    add(&m, &cfg(1, 2, 2, &[]));
    let (_f, d) = filter(2);
    m.register_lot_configuration_filter(Some(&d));
    assert_eq!(by_filter(&m, Some(&d)), 1);
    add(&m, &cfg(2, 2, 2, &[]));
    assert_eq!(by_filter(&m, Some(&d)), 2);
}

/// Behaviour: removing a configuration drops the cached searches. Why: the original flushes the cache before erasing the entry.
#[test]
fn removing_flushes_the_cache() {
    let m = setup();
    add(&m, &cfg(1, 2, 2, &[]));
    add(&m, &cfg(2, 2, 2, &[]));
    let (_f, d) = filter(2);
    m.register_lot_configuration_filter(Some(&d));
    assert_eq!(by_filter(&m, Some(&d)), 2);
    m.remove_lot_configuration(1);
    assert_eq!(by_filter(&m, Some(&d)), 1);
}

/// Behaviour: replacing an entry keeps the cached searches. Why: the replace path of the original does not call the flush.
#[test]
fn replacing_keeps_the_cache() {
    let m = setup();
    add(&m, &cfg(1, 2, 2, &[]));
    let (f, d) = filter(2);
    m.register_lot_configuration_filter(Some(&d));
    by_filter(&m, Some(&d));
    let asked = f.asked.get();
    add(&m, &cfg(1, 2, 2, &[]));
    by_filter(&m, Some(&d));
    assert_eq!(f.asked.get(), asked);
}

/// Behaviour: registering the same filter twice keeps one entry. Why: the original looks the filter up by address and returns when it is already there.
#[test]
fn registering_twice_keeps_one_entry() {
    let m = setup();
    let (_f, d) = filter(1);
    m.register_lot_configuration_filter(Some(&d));
    m.register_lot_configuration_filter(Some(&d));
    assert_eq!(m.filter_cache.borrow().len(), 1);
}

/// Behaviour: distinct filters get distinct entries. Why: the cache is keyed by the filter's address.
#[test]
fn distinct_filters_get_distinct_entries() {
    let m = setup();
    let (_a, da) = filter(1);
    let (_b, db) = filter(2);
    m.register_lot_configuration_filter(Some(&da));
    m.register_lot_configuration_filter(Some(&db));
    assert_eq!(m.filter_cache.borrow().len(), 2);
}

/// Behaviour: unregistering removes the entry, and unregistering an unknown filter does nothing. Why: the original erases a found node and returns when none matches.
#[test]
fn unregister_removes_and_unknown_is_ignored() {
    let m = setup();
    let (_a, da) = filter(1);
    let (_b, db) = filter(2);
    m.register_lot_configuration_filter(Some(&da));
    m.unregister_lot_configuration_filter(Some(&db));
    assert_eq!(m.filter_cache.borrow().len(), 1);
    m.unregister_lot_configuration_filter(Some(&da));
    assert!(m.filter_cache.borrow().is_empty());
    m.unregister_lot_configuration_filter(Some(&da));
}

/// Behaviour: an unregistered filter goes back to being evaluated on each search. Why: its cached list is freed with the entry.
#[test]
fn unregistered_filter_loses_its_cache() {
    let m = setup();
    add(&m, &cfg(1, 2, 2, &[]));
    let (f, d) = filter(2);
    m.register_lot_configuration_filter(Some(&d));
    by_filter(&m, Some(&d));
    m.unregister_lot_configuration_filter(Some(&d));
    let asked = f.asked.get();
    by_filter(&m, Some(&d));
    assert_eq!(f.asked.get(), asked + 1);
}

/// Behaviour: clearing a result set empties it. Why: the original releases each element and then clears the set.
#[test]
fn clearing_a_result_set_empties_it() {
    let m = setup();
    add(&m, &cfg(1, 1, 1, &[]));
    let mut set = LotSet::default();
    by_filter(&m, None);
    m.get_lot_configurations_by_size(&mut set, 1, 1);
    assert_eq!(set.len(), 1);
    m.clear_lot_configuration_set(&mut set);
    assert!(set.is_empty());
}

/// Behaviour: the map accessor shows every configuration by id. Why: the original hands out the manager's static id map.
#[test]
fn map_accessor_lists_all_ids() {
    let m = setup();
    add(&m, &cfg(1, 1, 1, &[]));
    add(&m, &cfg(2, 1, 1, &[]));
    let map = m.get_lot_configuration_map();
    assert_eq!(map.len(), 2);
    assert!(map.contains(&1) && map.contains(&2));
}

/// Behaviour: the family search for a building object needs a null-safe configuration and a nonzero family. Why: the original returns false for a null configuration or family 0.
#[test]
fn building_family_rejects_null_and_zero() {
    let m = setup();
    let c = with_objects(vec![object(0, &[0x5])]);
    assert!(!m.lot_configuration_has_building_family(None, 0x5, None));
    assert!(!m.lot_configuration_has_building_family(Some(&c), 0, None));
}

/// Behaviour: the first building object listing the family is returned. Why: the original scans the object array in order and hands back the first hit.
#[test]
fn building_family_returns_first_match() {
    let m = setup();
    let first = object(0, &[0x5, 0x6]);
    let second = object(0, &[0x5]);
    let c = with_objects(vec![object(0, &[0x9]), first.clone(), second]);
    let mut out = None;
    assert!(m.lot_configuration_has_building_family(Some(&c), 0x5, Some(&mut out)));
    assert!(Rc::ptr_eq(&out.expect("object"), &first));
}

/// Behaviour: only building objects (type 0) count for the family search. Why: the original skips every object whose type byte is not zero.
#[test]
fn building_family_ignores_other_object_kinds() {
    let m = setup();
    let c = with_objects(vec![object(2, &[0x5]), object(3, &[0x5])]);
    assert!(!m.lot_configuration_has_building_family(Some(&c), 0x5, None));
}

/// Behaviour: a failed family search leaves the output empty, and a stale output is cleared first. Why: the original writes null to the output before searching.
#[test]
fn building_family_clears_the_output_on_failure() {
    let m = setup();
    let c = with_objects(vec![object(0, &[0x9])]);
    let mut out = Some(object(0, &[1]));
    assert!(!m.lot_configuration_has_building_family(Some(&c), 0x5, Some(&mut out)));
    assert!(out.is_none());
}

/// Behaviour: a building object with no ids never matches a family. Why: the original only reports a hit when the id was actually found in the list.
#[test]
fn building_family_empty_id_list_never_matches() {
    let m = setup();
    let c = with_objects(vec![object(0, &[])]);
    assert!(!m.lot_configuration_has_building_family(Some(&c), 0x5, None));
}

/// Behaviour: a building type listed directly on a building object matches without asking the simulator. Why: the original compares the type against the object's ids first.
#[test]
fn building_type_direct_match() {
    let m = setup();
    let target = object(0, &[0x77]);
    let c = with_objects(vec![object(0, &[]), target.clone()]);
    let mut out = None;
    assert!(m.lot_configuration_has_building_type(Some(&c), 0x77, Some(&mut out)));
    assert!(Rc::ptr_eq(&out.expect("object"), &target));
}

/// Behaviour: building type 0 and a null configuration never match, and the output is cleared. Why: the original returns false early for both after clearing the output.
#[test]
fn building_type_rejects_null_and_zero() {
    let m = setup();
    let c = with_objects(vec![object(0, &[0])]);
    let mut out = Some(object(0, &[1]));
    assert!(!m.lot_configuration_has_building_type(Some(&c), 0, Some(&mut out)));
    assert!(out.is_none());
    assert!(!m.lot_configuration_has_building_type(None, 0x77, None));
}

/// Behaviour: objects that are not buildings are skipped for the type search. Why: the original only looks at objects whose type byte is zero.
#[test]
fn building_type_ignores_other_object_kinds() {
    let m = setup();
    let c = with_objects(vec![object(3, &[0x77])]);
    assert!(!m.lot_configuration_has_building_type(Some(&c), 0x77, None));
}
