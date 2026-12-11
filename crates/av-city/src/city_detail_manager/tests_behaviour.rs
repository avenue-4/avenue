//! Behaviour of the city detail manager: its setting and save record, how init compares the
//! stored setting with the preference to choose between reducing and increasing the detail, and
//! what each walk does to the props and flora of every lot before redeveloping the network lots.

use super::*;
use av_api::safe_list::{LotElement, SafeList};
use av_testkit::World;
use std::cell::{Ref, RefCell, RefMut};

const TYPE_BUILDING: u32 = 0x2781_28a0;

thread_local! {
    /// What the fakes were asked to do, in order.
    static EVENTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn log(s: String) {
    EVENTS.with(|e| e.borrow_mut().push(s));
}

fn events() -> Vec<String> {
    EVENTS.with(|e| e.borrow().clone())
}

fn clear_events() {
    EVENTS.with(|e| e.borrow_mut().clear());
}

/// A prop, flora or building occupant with an optional lot tag.
struct Tagged {
    ty: u32,
    tag: Cell<Option<u32>>,
}
impl Tagged {
    fn new(ty: u32, tag: Option<u32>) -> Rc<dyn OccupantInterface> {
        Rc::new(Tagged { ty, tag: Cell::new(tag) })
    }
}
impl Object for Tagged {}
impl av_iface::FakeOccupantInterface for Tagged {
    fn get_type(&self) -> u32 {
        self.ty
    }
    fn get_lot_tag(&self, out: &mut u32) -> bool {
        match self.tag.get() {
            Some(t) => {
                *out = t;
                true
            }
            None => false,
        }
    }
    fn set_lot_tag(&self, t: u32) {
        log(format!("tag {t}"));
        self.tag.set(Some(t));
    }
}

fn tag_of(o: &Rc<dyn OccupantInterface>) -> String {
    let mut t = 0;
    if o.get_lot_tag(&mut t) { t.to_string() } else { "-".into() }
}

fn obj(kind: u8, flags_1: u8, object_id: u32) -> Rc<LotConfigObject> {
    Rc::new(LotConfigObject { kind, flags_1, object_id, ..Default::default() })
}

struct Cfg(Rc<Vec<Rc<LotConfigObject>>>);
impl Object for Cfg {}
impl av_iface::FakeLotConfigurationInterface for Cfg {
    fn get_lot_configuration_object_array(&self) -> Rc<Vec<Rc<LotConfigObject>>> {
        self.0.clone()
    }
}

struct Lot {
    cfg: Option<Rc<dyn LotConfigurationInterface>>,
    occupants: Vec<Rc<dyn OccupantInterface>>,
    rect: [i32; 4],
}
impl Lot {
    fn new(objs: Option<Vec<Rc<LotConfigObject>>>, occupants: Vec<Rc<dyn OccupantInterface>>) -> Lot {
        Lot {
            cfg: objs.map(|o| Rc::new(Cfg(Rc::new(o))) as Rc<dyn LotConfigurationInterface>),
            occupants,
            rect: [0; 4],
        }
    }
}
impl Object for Lot {}
impl av_iface::FakeLotInterface for Lot {
    fn get_lot_configuration(&self) -> Option<Rc<dyn LotConfigurationInterface>> {
        self.cfg.clone()
    }
    fn get_lot_occupants(&self, out: &mut Vec<Rc<dyn OccupantInterface>>) {
        out.extend(self.occupants.iter().cloned());
    }
    fn get_bounding_rect(&self, out: &mut GridRect<i32>) {
        let [x1, y1, x2, y2] = self.rect;
        *out = GridRect { x1, y1, x2, y2 };
    }
}

struct Lots(SafeList<LotElement>);
impl Object for Lots {}
impl av_iface::FakeLotManager for Lots {
    fn get_safe_lot_iterator(&self) -> Rc<SafeListIterator_Lot> {
        self.0.get_iterator()
    }
}

/// The prop manager; `gives` says whether adding a prop hands the new occupant out.
struct Props {
    gives: bool,
}
impl Object for Props {}
impl av_iface::FakePropManagerInterface for Props {
    fn remove_prop_a(&self, o: Option<&Rc<dyn OccupantInterface>>) -> bool {
        log(format!("remove prop {}", tag_of(o.unwrap())));
        true
    }
    fn add_lot_prop_rc(&self, id: u32, pos: &[f32; 3], rotation: i32) -> Option<Rc<dyn OccupantInterface>> {
        log(format!("add prop {id} {pos:?} {rotation}"));
        self.gives.then(|| Tagged::new(K_TYPE_PROP, None))
    }
}

struct Flora;
impl Object for Flora {}
impl av_iface::FakeFloraSimulatorInterface for Flora {
    fn demolish_flora_occupant(&self, o: Option<&Rc<dyn OccupantInterface>>, value: i32) -> bool {
        log(format!("demolish flora {} {value}", tag_of(o.unwrap())));
        true
    }
    fn add_new_flora_occupant_at(&self, ty: u32, pos: &mut [f32; 3], skip: bool) -> Option<Rc<dyn OccupantInterface>> {
        log(format!("add flora {ty} {pos:?} {skip}"));
        Some(Tagged::new(K_TYPE_FLORA, None))
    }
}

/// Places every object at (1, 2, 3) with the rotation `id % 4`.
struct Developer;
impl Object for Developer {}
impl av_iface::FakeLotDeveloperInterface for Developer {
    fn get_position_for_lot_configuration_object(
        &self,
        lot: Option<&Rc<dyn LotInterface>>,
        cfg: Option<&Rc<dyn LotConfigurationInterface>>,
        o: &LotConfigObject,
        pos: &mut [f32; 3],
        rotation: &mut i32,
    ) {
        assert!(lot.is_some() && cfg.is_some(), "the walk passes its lot and configuration");
        log(format!("position {}", o.object_id));
        *pos = [1.0, 2.0, 3.0];
        *rotation = i32::try_from(o.object_id % 4).unwrap();
    }
}

/// The family (candidate ids) of each object id.
struct Configurations(Vec<(u32, Vec<u32>)>);
impl Object for Configurations {}
impl av_iface::FakeLotConfigurationManagerInterface for Configurations {
    fn get_object_id_array(&self, o: Option<&LotConfigObject>, out: &mut Vec<u32>) {
        out.clear();
        let id = o.unwrap().object_id;
        log(format!("family {id}"));
        if let Some((_, f)) = self.0.iter().find(|(k, _)| *k == id) {
            out.extend_from_slice(f);
        }
    }
}

/// The occupants found in any cell range.
struct Occupants(Vec<Rc<dyn OccupantInterface>>);
impl Object for Occupants {}
impl av_iface::FakeOccupantManagerInterface for Occupants {
    fn iterate_occupants_by_standard_city_cell(
        &self,
        callback: fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool,
        data: *mut c_void,
        cell: Option<&[i32; 2]>,
        cell2: Option<&[i32; 2]>,
        ty: u32,
    ) -> bool {
        log(format!("cells {cell:?} {cell2:?} {ty}"));
        for o in &self.0 {
            callback(o, data);
        }
        true
    }
}

struct NetLot;
impl Object for NetLot {}
impl av_iface::FakeNetworkLotInterface for NetLot {}

/// Network lots at the given (x, z) cells; the walk stops when the callback answers false.
struct NetLots(Vec<(u32, u32)>);
impl Object for NetLots {}
impl av_iface::FakeNetworkLotManagerInterface for NetLots {
    fn iterate_all_network_lots(
        &self,
        callback: fn(u32, u32, &Rc<dyn NetworkLotInterface>, *mut c_void) -> bool,
        data: *mut c_void,
    ) -> bool {
        for &(x, z) in &self.0 {
            let lot: Rc<dyn NetworkLotInterface> = Rc::new(NetLot);
            if !callback(x, z, &lot, data) {
                return false;
            }
        }
        true
    }
    fn redevelop_lot(&self, x: u32, z: u32, lot: Option<&Rc<dyn NetworkLotInterface>>) {
        log(format!("redevelop {x},{z} {}", lot.is_some()));
    }
}

struct City {
    lots: Rc<Lots>,
    occupants: Rc<Occupants>,
    props: Rc<Props>,
    configurations: Rc<Configurations>,
    asked: RefCell<Vec<&'static str>>,
}
impl City {
    fn ask(&self, what: &'static str) {
        self.asked.borrow_mut().push(what);
    }
    fn was_asked(&self, what: &str) -> bool {
        self.asked.borrow().contains(&what)
    }
}
impl Object for City {}
impl av_iface::FakeCityInterface for City {
    fn get_lot_manager(&self) -> Option<Rc<dyn LotManager>> {
        self.ask("lots");
        Some(self.lots.clone())
    }
    fn get_occupant_manager(&self) -> Option<Rc<dyn OccupantManagerInterface>> {
        self.ask("occupants");
        Some(self.occupants.clone())
    }
    fn get_prop_manager(&self) -> Option<Rc<dyn PropManagerInterface>> {
        self.ask("props");
        Some(self.props.clone())
    }
    fn get_lot_configuration_manager(&self) -> Option<Rc<dyn LotConfigurationManagerInterface>> {
        self.ask("configurations");
        Some(self.configurations.clone())
    }
    fn get_flora_simulator(&self) -> Option<Rc<dyn FloraSimulatorInterface>> {
        self.ask("flora");
        Some(Rc::new(Flora))
    }
    fn get_lot_developer(&self) -> Option<Rc<dyn LotDeveloperInterface>> {
        self.ask("developer");
        Some(Rc::new(Developer))
    }
}

/// The preferences block with the city detail byte.
struct Prefs(RefCell<Vec<u8>>);
impl PreferencesBytesInterface for Prefs {
    fn bytes_mut(&self) -> RefMut<'_, [u8]> {
        RefMut::map(self.0.borrow_mut(), Vec::as_mut_slice)
    }
    fn bytes(&self) -> Ref<'_, [u8]> {
        Ref::map(self.0.borrow(), Vec::as_slice)
    }
}

#[derive(Default)]
struct Rig {
    lots: Vec<Lot>,
    cell_occupants: Vec<Rc<dyn OccupantInterface>>,
    families: Vec<(u32, Vec<u32>)>,
    net_lots: Vec<(u32, u32)>,
    pref: u8,
    props_give_no_occupant: bool,
}

/// Installs the city, the network lot manager and the preferences of `r` in a fresh world.
fn install(r: Rig) -> (World, Rc<City>) {
    let w = World::builder().build();
    clear_events();
    let list = SafeList::new();
    for l in r.lots {
        list.push_back_node(framework::libcxx::ByAddress(Rc::new(l) as Rc<dyn LotInterface>));
    }
    let city = Rc::new(City {
        lots: Rc::new(Lots(list)),
        occupants: Rc::new(Occupants(r.cell_occupants)),
        props: Rc::new(Props { gives: !r.props_give_no_occupant }),
        configurations: Rc::new(Configurations(r.families)),
        asked: RefCell::new(Vec::new()),
    });
    let c = ctx();
    c.set_city(Some(city.clone() as Rc<dyn CityInterface>));
    c.set_network_lot_manager(Some(Rc::new(NetLots(r.net_lots)) as Rc<dyn NetworkLotManagerInterface>));
    let mut block = vec![0u8; 0x1734];
    block[K_PREFERENCES_CITY_DETAIL_OFFSET] = r.pref;
    c.set_preferences(Some(Rc::new(Prefs(RefCell::new(block))) as Rc<Preferences>));
    (w, city)
}

/// In-memory little-endian streams for the save tests. Reads past the end leave the target as it was.
struct Out(RefCell<Vec<u32>>);
impl Object for Out {}
impl av_iface::FakeOStream for Out {
    fn set_uint32(&self, v: u32) -> bool {
        self.0.borrow_mut().push(v);
        true
    }
}
struct In(RefCell<Vec<u32>>);
impl Object for In {}
impl av_iface::FakeIStream for In {
    fn get_uint32(&self, v: &mut u32) -> bool {
        let mut words = self.0.borrow_mut();
        if words.is_empty() {
            return false;
        }
        *v = words.remove(0);
        true
    }
}

fn save(m: &CityDetailManager) -> Vec<u32> {
    let s = Out(RefCell::new(Vec::new()));
    assert!(Serializable::write(m, &s));
    s.0.into_inner()
}

fn load(m: &CityDetailManager, words: &[u32]) -> bool {
    Serializable::read(m, &In(RefCell::new(words.to_vec())))
}

/// Behaviour: a new manager has no setting yet (-1); `new_with` stores the given one.
/// Why: -1 tells init that no city detail was chosen for this city.
#[test]
fn new_manager_has_no_setting() {
    assert_eq!(CityDetailManager::new().get_detail_setting(), -1);
    for v in [0, 4, -7, i32::MAX] {
        assert_eq!(CityDetailManager::new_with(v).get_detail_setting(), v);
    }
}

/// Behaviour: shutdown answers true and keeps the setting.
/// Why: the manager has nothing to tear down; its setting is saved with the city.
#[test]
fn shutdown_keeps_the_setting() {
    let m = CityDetailManager::new_with(3);
    assert!(m.shutdown());
    assert!(m.shutdown());
    assert_eq!(m.get_detail_setting(), 3);
}

/// Behaviour: the save record is two words: version 0, then the setting as unsigned.
/// Why: the record layout must stay byte-identical to the original's for `.sc4` compatibility.
#[test]
fn save_record_layout() {
    assert_eq!(save(&CityDetailManager::new_with(2)), vec![0, 2]);
    assert_eq!(save(&CityDetailManager::new()), vec![0, u32::MAX]);
    assert_eq!(save(&CityDetailManager::new_with(i32::MIN)), vec![0, 0x8000_0000]);
}

/// Behaviour: saving and loading gives back the same setting for any value.
/// Why: the city detail chosen for a city must survive a save.
#[test]
fn save_load_round_trip() {
    for v in [-1, 0, 1, 4, 255, i32::MIN, i32::MAX] {
        let words = save(&CityDetailManager::new_with(v));
        let m = CityDetailManager::new_with(9);
        assert!(load(&m, &words));
        assert_eq!(m.get_detail_setting(), v);
    }
}

/// Behaviour: a record with a version other than 0 fails and leaves the setting untouched.
/// Why: only version 0 exists; an unknown record must not be half-read.
#[test]
fn load_rejects_unknown_versions() {
    for version in [1, 2, u32::MAX] {
        let m = CityDetailManager::new_with(5);
        assert!(!load(&m, &[version, 3]));
        assert_eq!(m.get_detail_setting(), 5);
    }
}

/// Behaviour: a record that ends after the version keeps the current setting; an empty record reads as version 0 too.
/// Why: the setting word starts from the current value, so a short read does not leave garbage.
#[test]
fn load_of_a_short_record_keeps_the_setting() {
    let m = CityDetailManager::new_with(6);
    assert!(load(&m, &[0]));
    assert_eq!(m.get_detail_setting(), 6);
    assert!(load(&m, &[]));
    assert_eq!(m.get_detail_setting(), 6);
}

/// Behaviour: the manager reports its class id and answers its interfaces through the object lookup.
/// Why: the save game finds the manager by class id and the city by interface id.
#[test]
fn class_id_and_interfaces() {
    let m = CityDetailManager::new_with(1);
    assert_eq!(Serializable::get_gzclsid(&*m), CLSID_CITY_DETAIL_MANAGER);
    let face = framework::object::role::<dyn CityDetailManagerInterface, _>(&m).expect("detail face");
    assert_eq!(face.get_detail_setting(), 1);
    assert!(framework::object::role::<dyn Serializable, _>(&m).is_some());
}

/// Behaviour: the detail ids are those of prop (1) and flora (4) objects; with the skip flag, objects with bit 0 of their flags are left out; duplicates collapse.
/// Why: buildings, bases and foundations are never detail, and flagged objects are not restored.
#[test]
fn detail_object_ids_pick_props_and_flora() {
    let objs = vec![
        obj(0, 0, 1),
        obj(1, 0, 2),
        obj(2, 0, 3),
        obj(3, 0, 4),
        obj(4, 0, 5),
        obj(5, 0, 6),
        obj(1, 1, 7),
        obj(4, 3, 8),
    ];
    let objs = [objs, vec![obj(4, 2, 9), obj(1, 0, 2)]].concat();
    let mut all: Vec<u32> = detail_object_ids(&objs, false).iter().copied().collect();
    all.sort_unstable();
    assert_eq!(all, vec![2, 5, 7, 8, 9]);
    let mut kept: Vec<u32> = detail_object_ids(&objs, true).iter().copied().collect();
    kept.sort_unstable();
    assert_eq!(kept, vec![2, 5, 9]);
    assert!(detail_object_ids(&[], true).is_empty());
}

/// Behaviour: the cell callback removes the tag of a prop or flora from the set; untagged occupants, other types and unknown tags change nothing; it always continues.
/// Why: whatever is already standing in the lot's cells is not planted again.
#[test]
fn iteration_callback_removes_present_tags() {
    let mut set: UnorderedSet<u32> = UnorderedSet::new();
    for v in [1, 2, 3, 4] {
        set.insert(v);
    }
    let data = (&raw mut set).cast::<c_void>();
    for o in [
        Tagged::new(K_TYPE_PROP, Some(1)),
        Tagged::new(K_TYPE_FLORA, Some(2)),
        Tagged::new(TYPE_BUILDING, Some(3)),
        Tagged::new(K_TYPE_PROP, None),
        Tagged::new(K_TYPE_FLORA, Some(99)),
        Tagged::new(K_TYPE_PROP, Some(1)),
    ] {
        assert!(increase_city_detail_iteration_function(&o, data));
    }
    let mut left: Vec<u32> = set.iter().copied().collect();
    left.sort_unstable();
    assert_eq!(left, vec![3, 4]);
}

/// Behaviour: the network lot callback redevelops the lot it is given, at its cell, and always continues.
/// Why: network lots rebuild their props after the detail changes.
#[test]
fn network_lot_callback_redevelops() {
    let (_w, _city) = install(Rig::default());
    let nlm: Rc<dyn NetworkLotManagerInterface> = Rc::new(NetLots(Vec::new()));
    let lot: Rc<dyn NetworkLotInterface> = Rc::new(NetLot);
    assert!(adjust_network_lot_city_detail(7, 9, &lot, (&raw const nlm).cast_mut().cast::<c_void>()));
    assert!(adjust_network_lot_city_detail(0, u32::MAX, &lot, (&raw const nlm).cast_mut().cast::<c_void>()));
    assert_eq!(events(), vec!["redevelop 7,9 true", format!("redevelop 0,{} true", u32::MAX).as_str()]);
}

/// Behaviour: with no setting yet, init adopts the preference without touching the city.
/// Why: a new city starts at the player's detail level; there is nothing to add or remove.
#[test]
fn first_init_adopts_the_preference() {
    let (_w, city) = install(Rig { pref: 3, net_lots: vec![(1, 1)], ..Rig::default() });
    let m = CityDetailManager::new();
    assert!(m.init());
    assert_eq!(m.get_detail_setting(), 3);
    assert!(city.asked.borrow().is_empty());
    assert!(events().is_empty(), "no walk, no redevelopment");
}

/// Behaviour: when the preference equals the stored setting, init changes nothing.
/// Why: the city was saved at the current detail level.
#[test]
fn init_with_the_same_preference_does_nothing() {
    let (_w, city) = install(Rig { pref: 2, net_lots: vec![(1, 1)], ..Rig::default() });
    let m = CityDetailManager::new_with(2);
    assert!(m.init());
    assert_eq!(m.get_detail_setting(), 2);
    assert!(city.asked.borrow().is_empty());
    assert!(events().is_empty());
}

/// Behaviour: a lower preference runs the reducing walk (which never asks for the configuration manager) and then stores the preference.
/// Why: lowering the detail only removes occupants; it never needs families to pick from.
#[test]
fn lower_preference_reduces() {
    let (_w, city) = install(Rig { pref: 1, net_lots: vec![(5, 6)], ..Rig::default() });
    let m = CityDetailManager::new_with(4);
    assert!(m.init());
    assert_eq!(m.get_detail_setting(), 1);
    assert!(city.was_asked("lots") && !city.was_asked("configurations"));
    assert_eq!(events(), vec!["redevelop 5,6 true"]);
}

/// Behaviour: a higher preference runs the increasing walk (which asks for the configuration manager) and then stores the preference, up to 255.
/// Why: raising the detail plants objects picked from their families.
#[test]
fn higher_preference_increases() {
    let (_w, city) = install(Rig { pref: 255, net_lots: vec![(5, 6)], ..Rig::default() });
    let m = CityDetailManager::new_with(0);
    assert!(m.init());
    assert_eq!(m.get_detail_setting(), 255);
    assert!(city.was_asked("configurations"));
    assert_eq!(events(), vec!["redevelop 5,6 true"]);
}

/// Behaviour: a negative stored setting other than -1 compares as a huge unsigned value, so any preference reduces.
/// Why: the original compares the two as unsigned.
#[test]
fn negative_setting_compares_unsigned() {
    let (_w, city) = install(Rig { pref: 255, ..Rig::default() });
    let m = CityDetailManager::new_with(-2);
    assert!(m.init());
    assert_eq!(m.get_detail_setting(), 255);
    assert!(city.was_asked("lots") && !city.was_asked("configurations"));
}

/// Behaviour: reducing removes tagged props and demolishes tagged flora whose tag is not a detail object of their lot; untagged occupants, buildings and detail-tagged ones stay; the flagged objects still count as detail.
/// Why: lower detail keeps only what the lot configuration lists as props and flora.
#[test]
fn reduce_removes_what_the_lot_does_not_list() {
    let objs = vec![obj(1, 0, 10), obj(4, 0, 20), obj(0, 0, 30), obj(1, 1, 11)];
    let occupants = vec![
        Tagged::new(K_TYPE_PROP, Some(10)),
        Tagged::new(K_TYPE_PROP, Some(12)),
        Tagged::new(K_TYPE_PROP, None),
        Tagged::new(K_TYPE_FLORA, Some(20)),
        Tagged::new(K_TYPE_FLORA, Some(30)),
        Tagged::new(K_TYPE_FLORA, Some(11)),
        Tagged::new(K_TYPE_FLORA, None),
        Tagged::new(K_TYPE_PROP, Some(11)),
        Tagged::new(TYPE_BUILDING, Some(99)),
    ];
    let (_w, _city) =
        install(Rig { lots: vec![Lot::new(Some(objs), occupants)], net_lots: vec![(1, 2), (3, 4)], ..Rig::default() });
    CityDetailManager::new_with(3).reduce_city_detail();
    assert_eq!(events(), vec!["remove prop 12", "demolish flora 30 0", "redevelop 1,2 true", "redevelop 3,4 true"]);
}

/// Behaviour: lots without a configuration are skipped by the reducing walk; every lot with one is visited in list order.
/// Why: a lot without a configuration has no detail list to compare against.
#[test]
fn reduce_skips_lots_without_configuration() {
    let lots = vec![
        Lot::new(None, vec![Tagged::new(K_TYPE_PROP, Some(1))]),
        Lot::new(Some(vec![obj(1, 0, 2)]), vec![Tagged::new(K_TYPE_PROP, Some(3))]),
        Lot::new(Some(Vec::new()), vec![Tagged::new(K_TYPE_FLORA, Some(4))]),
    ];
    let (_w, _city) = install(Rig { lots, ..Rig::default() });
    CityDetailManager::new_with(3).reduce_city_detail();
    assert_eq!(events(), vec!["remove prop 3", "demolish flora 4 0"]);
}

/// Behaviour: increasing queries the lot's bounding cells for any occupant type, then for each missing detail object (props and flora without bit 0) asks for its position and family and plants the pick, tagging it with the object id.
/// Why: higher detail restores exactly the detail objects the lot lists and that are not standing.
#[test]
fn increase_plants_the_missing_objects() {
    let objs = vec![obj(1, 0, 10), obj(4, 0, 20), obj(1, 1, 30), obj(0, 0, 40), obj(4, 2, 50)];
    let mut lot = Lot::new(Some(objs), Vec::new());
    lot.rect = [2, 3, 4, 5];
    let cell_occupants = vec![
        Tagged::new(K_TYPE_PROP, Some(10)),
        Tagged::new(K_TYPE_FLORA, Some(99)),
        Tagged::new(TYPE_BUILDING, Some(20)),
        Tagged::new(K_TYPE_PROP, None),
    ];
    let (_w, _city) = install(Rig {
        lots: vec![lot],
        cell_occupants,
        families: vec![(20, vec![700]), (50, vec![800])],
        net_lots: vec![(8, 8)],
        ..Rig::default()
    });
    CityDetailManager::new_with(0).increase_city_detail();
    assert_eq!(
        events(),
        vec![
            "cells Some([2, 3]) Some([4, 5]) 0",
            "position 20",
            "family 20",
            "add flora 700 [1.0, 2.0, 3.0] false",
            "tag 20",
            "position 50",
            "family 50",
            "add flora 800 [1.0, 2.0, 3.0] false",
            "tag 50",
            "redevelop 8,8 true",
        ]
    );
}

/// Behaviour: a missing prop is added at the developer's position with the developer's rotation and tagged with its object id.
/// Why: restored props must sit where the lot configuration puts them.
#[test]
fn increase_adds_props_where_the_developer_says() {
    let (_w, _city) = install(Rig {
        lots: vec![Lot::new(Some(vec![obj(1, 0, 10)]), Vec::new())],
        families: vec![(10, vec![7])],
        ..Rig::default()
    });
    CityDetailManager::new_with(0).increase_city_detail();
    let e = events();
    assert_eq!(&e[1..], ["position 10", "family 10", "add prop 7 [1.0, 2.0, 3.0] 2", "tag 10"]);
}

/// Behaviour: when the prop manager does not hand the new occupant out, nothing is tagged and the walk goes on.
/// Why: a failed add yields no occupant in the original either.
#[test]
fn increase_tolerates_props_without_occupant() {
    let (_w, _city) = install(Rig {
        lots: vec![Lot::new(Some(vec![obj(1, 0, 10), obj(4, 0, 11)]), Vec::new())],
        families: vec![(10, vec![7]), (11, vec![8])],
        props_give_no_occupant: true,
        ..Rig::default()
    });
    CityDetailManager::new_with(0).increase_city_detail();
    let e = events();
    assert!(e.contains(&"add prop 7 [1.0, 2.0, 3.0] 2".to_string()));
    assert_eq!(e.iter().filter(|s| s.starts_with("tag")).collect::<Vec<_>>(), vec!["tag 11"]);
}

/// Behaviour: an object with an empty family or whose pick is 0 is skipped after its position was asked.
/// Why: there is nothing to plant, but the position lookup comes first in the original.
#[test]
fn increase_skips_empty_families_and_zero_picks() {
    let (_w, _city) = install(Rig {
        lots: vec![Lot::new(Some(vec![obj(1, 0, 10), obj(4, 0, 20)]), Vec::new())],
        families: vec![(10, Vec::new()), (20, vec![0])],
        ..Rig::default()
    });
    CityDetailManager::new_with(0).increase_city_detail();
    assert_eq!(&events()[1..], ["position 10", "family 10", "position 20", "family 20"]);
}

/// Behaviour: every missing object gets exactly one pick, always a member of its own family, placed with its own rotation.
/// Why: the original seeds a fresh random source with -1 (a clock-based seed), so which member is picked varies, but never outside the family.
#[test]
fn increase_picks_one_member_of_each_family() {
    let objs: Vec<_> = (1..=40).map(|i| obj(1, 0, i)).collect();
    let (_w, _city) = install(Rig {
        lots: vec![Lot::new(Some(objs), Vec::new())],
        families: (1..=40).map(|i| (i, (i * 100..i * 100 + 5).collect())).collect(),
        props_give_no_occupant: true,
        ..Rig::default()
    });
    CityDetailManager::new_with(0).increase_city_detail();
    let adds: Vec<String> = events().into_iter().filter(|s| s.starts_with("add prop")).collect();
    assert_eq!(adds.len(), 40);
    for (i, line) in (1..=40u32).zip(&adds) {
        let parts: Vec<&str> = line.split(' ').collect();
        let pick: u32 = parts[2].parse().unwrap();
        assert!((i * 100..i * 100 + 5).contains(&pick), "{line}");
        assert_eq!(parts.last().unwrap().parse::<u32>().unwrap(), i % 4);
    }
}

/// Behaviour: a lot without a configuration is skipped by the increasing walk without querying its cells.
/// Why: there is no detail list to restore from.
#[test]
fn increase_skips_lots_without_configuration() {
    let (_w, _city) = install(Rig { lots: vec![Lot::new(None, Vec::new())], ..Rig::default() });
    CityDetailManager::new_with(0).increase_city_detail();
    assert!(events().is_empty());
}

/// Behaviour: both walks redevelop every network lot, in order, even when the city has no lots.
/// Why: network lots carry their own detail props.
#[test]
fn both_walks_redevelop_every_network_lot() {
    let (_w, _city) = install(Rig { net_lots: vec![(0, 0), (1, 2), (63, 255)], ..Rig::default() });
    let m = CityDetailManager::new_with(1);
    m.reduce_city_detail();
    let once = vec!["redevelop 0,0 true", "redevelop 1,2 true", "redevelop 63,255 true"];
    assert_eq!(events(), once);
    clear_events();
    m.increase_city_detail();
    assert_eq!(events(), once);
}
