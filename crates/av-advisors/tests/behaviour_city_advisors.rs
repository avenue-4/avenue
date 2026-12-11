//! Behaviour tests of the utility, transport and city-planning advisors (AdvisorUtility,
//! AdvisorTraffic, AdvisorCityPlanning) through the test facade only
//! (docs/CONTRACT-TESTS.md): the real classes created by CLSID, the real bus, a `RamSegment` for
//! their saved state, fakes by interface for the advisor system and the simulators.
//! Inventory: tests/BEHAVIOURS.md.

use av_api::msg::{self, MessageId};
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::{RamSegment, original};

use crate::behaviour_support::*;
use framework::cast::*;

const OCCUPANT_NETWORK: u32 = 0xc772_bf98;

fn world() -> (World, Rc<FakeAdvisorSystem>) {
    let sys = FakeAdvisorSystem::rc();
    let w = World::builder()
        .classes(av_advisors::CLASSES)
        .bus()
        .advisor_system(sys.clone())
        .city(FakeCity::new().with_size(1024.0, 1024.0).rc())
        .build();
    (w, sys)
}

fn le_i32(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn saved(w: &World, a: &Rc<dyn AdvisorInterface>, inst: u32) -> Vec<u8> {
    let seg = RamSegment::new();
    let ser = w.role::<dyn Serializable, _>(a).expect("an advisor is cIGZSerializable");
    assert!(seg.write(&*ser, 0x1234, 0, inst));
    seg.record(0x1234, 0, inst).unwrap()
}

/// A power plant strike sets `g_power_strike` to 1 and queues event `0xea31a30a` with no subject. Its end sets the global to 0 and queues `0x2a31a30f`.
/// Why: the power-strike advice is triggered by the event and dismissed when the global drops.
#[test]
fn a_power_strike_sets_its_global_and_event() {
    let (w, sys) = world();
    let fact = original!("cSC4AdvisorUtility::DoMessage", "power strike on/off: global and event");
    let a = w.create::<dyn AdvisorInterface>(CLSID_ADVISOR_UTILITY).expect("cSC4AdvisorUtility");
    deliver(&a, 0xca35_8f85, Msg::new());
    assert_eq!(sys.global("g_power_strike"), Some(1.0), "{fact}");
    assert_eq!(
        sys.events.borrow().last().map(|(e, s)| ((*e).cast_unsigned(), s.is_some())),
        Some((0xea31_a30a, false)),
        "{fact}"
    );
    deliver(&a, 0xca35_8f9c, Msg::new());
    assert_eq!(sys.global("g_power_strike"), Some(0.0), "{fact}");
    assert_eq!(sys.events.borrow().last().map(|(e, _)| (*e).cast_unsigned()), Some(0x2a31_a30f), "{fact}");
}

/// A neighbour deal change of kind 3..6 (`data1`) is queued as an event of the utility advisor itself, not the system. The event ID comes from a lookup table (3 0x3a383059, 4 0x0a383053, 5 0xaa383052, 6 0x4a383049) and the event carries a subject holding the deal. Other kinds queue nothing.
/// The queue is saved with the advisor: the count, then (event, subject) pairs.
/// Why: the neighbour-deal advice ("your neighbour cut the water deal") reads these queued events on the next simulated day. A wrong table entry gives the wrong deal's advice.
#[test]
fn neighbour_deal_changes_queue_the_advisors_own_events() {
    let (w, sys) = world();
    let fact = original!("cSC4AdvisorUtility::DoMessage", "kinds 3..6 pick the event from the table");
    let save = original!("cSC4Advisor::Write", "the event queue is saved: count then (id, subject)");
    let a = w.create::<dyn AdvisorInterface>(CLSID_ADVISOR_UTILITY).unwrap();
    let deal = FakeOccupant::at_cell(OCCUPANT_BUILDING, 0, 0).occupant() as Rc<dyn Object>;
    for (kind, event) in [(3u64, 0x3a38_3059u32), (4, 0x0a38_3053), (5, 0xaa38_3052), (6, 0x4a38_3049)] {
        let a = w.create::<dyn AdvisorInterface>(CLSID_ADVISOR_UTILITY).unwrap();
        deliver(&a, <msg::UtilityStatus as MessageId>::ID, Msg::new().data(1, kind).unknown(deal.clone()));
        let b = saved(&w, &a, kind.trunc::<u32>());
        let n = b.len();
        assert_eq!((le_i32(&b, n - 12), le_i32(&b, n - 8).cast_unsigned()), (1, event), "{fact}: kind {kind}; {save}");
        assert_ne!(le_i32(&b, n - 4), 0, "{save}: the subject is saved with the event");
    }
    for kind in [0u64, 2, 7] {
        deliver(&a, <msg::UtilityStatus as MessageId>::ID, Msg::new().data(1, kind).unknown(deal.clone()));
    }
    let b = saved(&w, &a, 99);
    assert_eq!(le_i32(&b, b.len() - 4), 0, "{fact}: kinds outside 3..6 queue nothing");
    assert!(sys.events.borrow().is_empty(), "{fact}: the system gets no event");
}

/// The utility and transport advisors coalesce building and network changes (`0x99ef1142` or `0x99ef1143` of type `0x278128a0` or `0xc772bf98`) into one self-update. Other types are ignored.
/// The update is posted only when none is already pending, and it sets update flags 3. The utility advisor also coalesces a neighbour deal change into the same self-update, setting flag 4.
/// Why: roads and power lines change the utility and traffic numbers as much as buildings do.
#[test]
fn networks_and_buildings_coalesce_into_one_update() {
    let (w, _sys) = world();
    let util = original!("cSC4AdvisorUtility::DoMessage", "buildings, networks and deals share one self-update");
    let traffic = original!("cSC4AdvisorTraffic::DoMessage", "buildings and networks share one self-update");
    let occ = |ty: u32| Msg::new().unknown(FakeOccupant::at_cell(ty, 0, 0).occupant());
    let posts = |w: &World| w.sent().iter().filter(|s| s.id == MSG_ADVISOR_SELF_UPDATE).count();
    for (clsid, fact) in [(CLSID_ADVISOR_UTILITY, util), (CLSID_ADVISOR_TRAFFIC, traffic)] {
        w.clear_sent();
        let a = w.create::<dyn AdvisorInterface>(clsid).unwrap();
        deliver(&a, MSG_OCCUPANT_INSERTED, occ(OCCUPANT_FLORA));
        assert_eq!(posts(&w), 0, "{fact}: flora is ignored");
        deliver(&a, MSG_OCCUPANT_INSERTED, occ(OCCUPANT_NETWORK));
        deliver(&a, MSG_OCCUPANT_REMOVED, occ(OCCUPANT_BUILDING));
        assert_eq!(posts(&w), 1, "{fact}");
    }
    w.clear_sent();
    let a = w.create::<dyn AdvisorInterface>(CLSID_ADVISOR_UTILITY).unwrap();
    deliver(&a, <msg::UtilityStatus as MessageId>::ID, Msg::new().data(1, 0));
    deliver(&a, MSG_OCCUPANT_INSERTED, occ(OCCUPANT_NETWORK));
    assert_eq!(posts(&w), 1, "{util}: the deal change shares the self-update");
}

/// The transport advisor counts the distinct cars zotted. Data1 1 adds the message's object to a set, and 2 removes it. After every such message it publishes the set's size as `g_car_zot_count`.
/// Why: the "your citizens hate the traffic" advice reads the count. A car zotted twice is one.
#[test]
fn zotted_cars_are_counted_once() {
    let (w, sys) = world();
    let fact = original!("cSC4AdvisorTraffic::DoMessage", "a set of zotted objects; g_car_zot_count its size");
    let a = w.create::<dyn AdvisorInterface>(CLSID_ADVISOR_TRAFFIC).unwrap();
    let car1 = FakeOccupant::at_cell(0, 0, 0).occupant() as Rc<dyn Object>;
    let car2 = FakeOccupant::at_cell(0, 1, 0).occupant() as Rc<dyn Object>;
    let zot = |d1: u64, c: &Rc<dyn Object>| {
        deliver(&a, <msg::ZotRoadAccess as MessageId>::ID, Msg::new().data(1, d1).unknown(c.clone()));
        sys.global("g_car_zot_count")
    };
    assert_eq!(zot(1, &car1), Some(1.0), "{fact}");
    assert_eq!(zot(1, &car1), Some(1.0), "{fact}: the same car once");
    assert_eq!(zot(1, &car2), Some(2.0), "{fact}");
    assert_eq!(zot(2, &car1), Some(1.0), "{fact}: data1 2 removes");
    assert_eq!(zot(3, &car1), Some(1.0), "{fact}: another data1 only republishes");
}

/// A building of the landmark group (0x150a) whose building type maps to a key.
struct Building {
    me: std::rc::Weak<Building>,
    groups: Vec<u32>,
    // The field name mirrors the occupant's `building_type` property.
    #[allow(clippy::struct_field_names)]
    building_type: i32,
    holder: Rc<FakePropertyHolder>,
}
impl Object for Building {
    framework::interfaces! { Building { dyn OccupantInterface, dyn BuildingOccupantInterface, dyn Object } }
}
impl FakeOccupantInterface for Building {
    fn as_building_occupant(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn BuildingOccupantInterface>)
    }
    fn get_type(&self) -> u32 {
        OCCUPANT_BUILDING
    }
    fn is_occupant_group(&self, group: u32) -> bool {
        self.groups.contains(&group)
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
}
impl FakeBuildingOccupantInterface for Building {
    fn get_building_type(&self) -> i32 {
        self.building_type
    }
}
fn building(groups: &[u32], building_type: i32) -> Rc<dyn Object> {
    let made: Rc<Building> =
        Rc::new_cyclic(|me| Building { me: me.clone(), groups: groups.to_vec(), building_type, holder: Rc::default() });
    let occ: Rc<dyn OccupantInterface> = made.clone();
    framework::concrete_slot::publish_role(&occ);
    made
}

/// `GetBuildingKeyFromType`: the key's instance is ten times the type.
struct Development;
impl Object for Development {}
impl FakeBuildingDevelopmentSimulatorInterface for Development {
    fn get_building_key_from_type(&self, building_type: u32, out_key: &mut PersistResourceKey) -> bool {
        out_key.instance_id = building_type * 10;
        true
    }
}

/// The city-planning advisor counts buildings (+1 when inserted, -1 when removed), parks and landmarks. Parks are counted twice: both counters test occupant group 0x1006, and this duplication is intentional and must be preserved. Landmarks use occupant group 0x150a. Buildings are keyed by building key instance in a map. A removed landmark decrements its entry only when the entry exists, and the entry stays at 0.
/// The counts are saved after the base advisor: the three counters, the map size, then (instance, count) pairs.
/// Why: the landmark and park advice ("your city needs parks") reads these counts. `HasLandmark` answers true for a demolished landmark because its entry stays.
#[test]
fn city_planning_counts_parks_twice_and_keeps_demolished_landmarks() {
    let sys = FakeAdvisorSystem::rc();
    let w = World::builder()
        .classes(av_advisors::CLASSES)
        .bus()
        .advisor_system(sys)
        .building_development_sim(Rc::new(Development))
        .build();
    let fact = original!("cSC4AdvisorCityPlanning::DoMessage", "the second counter also tests 0x1006");
    let save = original!("cSC4AdvisorCityPlanning::Write", "base, then counters, map size and pairs");
    let a = w.create::<dyn AdvisorInterface>(CLSID_ADVISOR_CITY_PLANNING).expect("cSC4AdvisorCityPlanning");
    let base_len = saved(&w, &w.create::<dyn AdvisorInterface>(CLSID_ADVISOR_BASE).unwrap(), 1).len();

    deliver(&a, MSG_OCCUPANT_INSERTED, Msg::new().unknown(building(&[], 1)));
    deliver(&a, MSG_OCCUPANT_INSERTED, Msg::new().unknown(building(&[0x1006], 2)));
    deliver(&a, MSG_OCCUPANT_INSERTED, Msg::new().unknown(building(&[0x150a], 7)));
    deliver(&a, MSG_OCCUPANT_INSERTED, Msg::new().unknown(building(&[0x150a], 7)));
    deliver(&a, MSG_OCCUPANT_REMOVED, Msg::new().unknown(building(&[0x150a], 9)));
    deliver(&a, MSG_OCCUPANT_INSERTED, Msg::new().unknown(building(&[0x150a], 3)));
    deliver(&a, MSG_OCCUPANT_REMOVED, Msg::new().unknown(building(&[0x150a], 3)));

    let b = saved(&w, &a, 2);
    let at = 2 + base_len;
    let counters = (le_i32(&b, at), le_i32(&b, at + 4), le_i32(&b, at + 8));
    assert_eq!(counters, (5 - 2, 1, 1), "{fact}: buildings 5 in 2 out; one park in both counters");
    let n = le_i32(&b, at + 12).wrap::<usize>();
    let pairs: Vec<(i32, i32)> = (0..n).map(|i| (le_i32(&b, at + 16 + 8 * i), le_i32(&b, at + 20 + 8 * i))).collect();
    assert_eq!(pairs, vec![(30, 0), (70, 2)], "{save}: landmark 70 twice, 30 back to 0 and kept, 90 never added");
    assert_eq!(b.len(), at + 16 + 8 * n, "{save}");

    // Reads the version, then the base advisor state, the counters and (for version 3 and later) the map, so a loaded advisor saves the same bytes.
    let read = original!("cSC4AdvisorCityPlanning::Read", "the base, the counters, then the map from version 3");
    let seg = RamSegment::new();
    seg.set_record(0x1234, 0, 3, b.clone());
    let c = w.create::<dyn AdvisorInterface>(CLSID_ADVISOR_CITY_PLANNING).unwrap();
    assert!(seg.read(&*w.role::<dyn Serializable, _>(&c).unwrap(), 0x1234, 0, 3), "{read}");
    assert_eq!(saved(&w, &c, 4), b, "{read}: the counters and the landmarks come back");
}

/// The health/education (HQ) advisor coalesces only building changes (messages `0x99ef1142` and `0x99ef1143` of type `0x278128a0`) into one self-update. Networks are ignored, unlike the utility and transport advisors.
/// The update is posted only when none is already pending, and it sets update flag 1.
/// Why: schools and hospitals are buildings; a road should not re-walk every civic building.
#[test]
fn the_hq_advisor_coalesces_buildings_only() {
    let (w, _sys) = world();
    let fact = original!("cSC4AdvisorHQ::DoMessage", "buildings only, one self-update per burst");
    let a = w.create::<dyn AdvisorInterface>(CLSID_ADVISOR_HQ).expect("cSC4AdvisorHQ");
    let occ = |ty: u32| Msg::new().unknown(FakeOccupant::at_cell(ty, 0, 0).occupant());
    let posts = |w: &World| w.sent().iter().filter(|s| s.id == MSG_ADVISOR_SELF_UPDATE).count();
    deliver(&a, MSG_OCCUPANT_INSERTED, occ(OCCUPANT_NETWORK));
    assert_eq!(posts(&w), 0, "{fact}: networks are ignored");
    deliver(&a, MSG_OCCUPANT_INSERTED, occ(OCCUPANT_BUILDING));
    deliver(&a, MSG_OCCUPANT_REMOVED, occ(OCCUPANT_BUILDING));
    assert_eq!(posts(&w), 1, "{fact}");
}
