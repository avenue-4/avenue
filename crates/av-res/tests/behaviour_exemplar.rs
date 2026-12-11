//! Behaviour tests of the exemplars and cohorts the shipped data contains: binary records of exemplar type `0x6534284a` and cohort type `0x05342861`, with the cohort found through `SL::spRM`.
//! Runs through the test facade (`World` over `SimCity_1.dat`); the inventory is tests/BEHAVIOURS.md.

use std::rc::Rc;

use av_lib::property::VariantCom;
use av_lib::sc_res_exemplar_factory::ResExemplarFactory;
use av_res::res_exemplar::ResExemplarCohortFactory;
use av_testkit::api::*;
use av_testkit::dat::BytesRecord;
use av_testkit::original;

const EXEMPLAR_TYPE: u32 = 0x6534_284a;
const COHORT_TYPE: u32 = 0x0534_2861;

/// "`Up64x80_NuclearPowerPlant_1F3F"`: a building exemplar of `SimCity_1.dat` whose cohort
/// {0x05342861, 0x07bddf1c, 2} ("Park") has a parent {0x05342861, 0x07bddf1c, 1} ("Civic").
const PLANT: (u32, u32) = (0xc8db_ccba, 0x1f3f_0000);
const PARK_COHORT: (u32, u32) = (0x07bd_df1c, 2);
const CIVIC_COHORT: (u32, u32) = (0x07bd_df1c, 1);

/// Exemplar Name, Exemplar Type (the property IDs the game names in its exemplar editor).
const P_NAME: u32 = 0x20;
const P_TYPE: u32 = 0x10;

fn variant() -> Rc<dyn VariantInterface> {
    VariantCom::new().into_rc()
}

fn key(type_id: u32, (group_id, instance_id): (u32, u32)) -> PersistResourceKey {
    PersistResourceKey { type_id, group_id, instance_id }
}

/// Builds the exemplar of a record: `CreateInstance`, then the key, then `SerialRead` of the record's bytes.
fn read_exemplar(key: &PersistResourceKey, bytes: &[u8]) -> Option<Rc<dyn Object>> {
    let f = ResExemplarFactory::new();
    let e = f.create_instance(key.type_id, IID_ISC_RES_EXEMPLAR)?;
    PersistResourceInterface::set_key(&*e, key);
    f.serial_read(&e, &*BytesRecord::with_variants(*key, bytes.to_vec(), variant)).then_some(())?;
    Some(e)
}

/// Builds the cohort of a record: `CreateInstance`, then the key, then `SerialRead` of the record's bytes.
fn read_cohort(key: &PersistResourceKey, bytes: &[u8]) -> Option<Rc<dyn Object>> {
    let f = ResExemplarCohortFactory::new();
    let c = f.create_instance(key.type_id, IID_ISC_RES_EXEMPLAR_COHORT)?;
    PersistResourceInterface::set_key(&*c, key);
    f.serial_read(&c, &*BytesRecord::with_variants(*key, bytes.to_vec(), variant)).then_some(())?;
    Some(c)
}

/// `SimCity_1.dat` loaded as `SL::spRM`, with the exemplar factory (type `0x6534284a`) and the cohort factory (type `0x05342861`) registered.
fn world() -> Option<World> {
    let dat = Dat::File("SimCity_1.dat");
    if !dat.installed() {
        return None;
    }
    Some(
        World::builder()
            .resources(dat)
            .resource_factory(EXEMPLAR_TYPE, read_exemplar)
            .resource_factory(COHORT_TYPE, read_cohort)
            .build(),
    )
}

fn exemplar(w: &World, (g, i): (u32, u32)) -> Rc<dyn ResExemplarInterface> {
    w.get_resource::<dyn ResExemplarInterface>(EXEMPLAR_TYPE, g, i).expect("the shipped exemplar loads")
}

fn cohort(w: &World, (g, i): (u32, u32)) -> Rc<dyn ResExemplarCohortInterface> {
    w.get_resource::<dyn ResExemplarCohortInterface>(COHORT_TYPE, g, i).expect("the shipped cohort loads")
}

fn holder_of(e: &Rc<dyn ResExemplarInterface>) -> Rc<dyn PropertyHolderInterface> {
    e.as_isc_property_holder().expect("AsISCPropertyHolder")
}

fn string(h: &Rc<dyn PropertyHolderInterface>, id: u32) -> Option<String> {
    let mut s = EngineString::default();
    h.get_property_string(id, &mut s).then(|| s.to_char().to_string())
}

/// The values of a uint32 property (one, or the array's).
fn u32s(h: &dyn PropertyHolderInterface, id: u32) -> Option<Vec<u32>> {
    let v = h.get_property(id)?.get_property_value();
    if v.get_type() & 0x8000 == 0 {
        return Some(vec![v.get_val_uint32_2()]);
    }
    Some(v.uint32_values())
}

fn i32s(h: &dyn PropertyHolderInterface, id: u32) -> Option<Vec<i32>> {
    let v = h.get_property(id)?.get_property_value();
    Some(v.sint32_values())
}

/// Behaviour: a building exemplar's own property hides its cohort's, and a property it lacks comes from the cohort, and through the cohort from the cohort's parent.
/// Reading an exemplar with a nonzero cohort key looks the cohort up in `SL::spRM` and sets it, then builds the cached map. The cached map takes the cohort's property list first and the exemplar's own properties over it. A cohort's own map is its parent's list with its own properties over it. `GetProperty` is a `lower_bound` in that map.
/// Why: this is how a lot's building inherits the occupant group, budget and capacity of its family; a lookup that stopped at the exemplar would lose every cohort default.
#[test]
fn a_building_exemplar_inherits_through_its_cohort_chain() {
    original!("cSCResExemplarFactory::SerialRead", "the cohort key through SL::spRM, SetCohort, GenerateCachedMap");
    original!("cSCResExemplarCohort::GenerateCachedMap", "the parent's list, then the own properties over it");
    original!("cSCResExemplar::GetProperty", "lower_bound in the cached map");
    let Some(w) = world() else { return };
    let e = exemplar(&w, PLANT);
    let h = holder_of(&e);
    // Own: the exemplar's name, not the cohort's "Park" or the parent's "Civic".
    assert_eq!(string(&h, P_NAME).as_deref(), Some("Up64x80_NuclearPowerPlant_1F3F"));
    // Own sint64 40000 (0x49cac341) over the cohort's 50.
    let v = h.get_property(0x49ca_c341).expect("own property").get_property_value();
    assert_eq!(v.get_val_sint64_2(), 40000);
    // Only in the cohort: 0x27812850 = [30, 4] (sint32 array) and 0x88fcd877 = 424349696.
    assert_eq!(i32s(&*h, 0x2781_2850), Some(vec![30, 4]));
    assert_eq!(u32s(&*h, 0x88fc_d877), Some(vec![424_349_696]));
    assert_eq!(u32s(&*h, 0x2781_2840), Some(vec![6160, 20, 6176, 20, 6192, 20]));
    // The cohort's key and parent, as read.
    let c = e.get_cohort().expect("SetCohort with the shipped cohort");
    let mut k = key(0, (0, 0));
    assert!(c.get_key(&mut k));
    assert_eq!(k, key(COHORT_TYPE, PARK_COHORT));
    let parent = c.get_parent().expect("the Park cohort's parent");
    assert!(parent.get_key(&mut k));
    assert_eq!(k, key(COHORT_TYPE, CIVIC_COHORT));
}

/// Behaviour: a cohort answers its parent's properties too; `IsPropertyLocal` is only its own.
/// A cohort's cached map is its parent's properties with its own over them. Reading a cohort with a parent key sets that parent from the parent's cohort. `IsPropertyLocal` checks only the cohort's own vector.
/// Why: the "Park" cohort has no Exemplar Type of its own; buildings of the family see 2 (building) from "Civic".
#[test]
fn a_cohort_answers_its_parents_properties() {
    original!("cSCResExemplarCohortFactory::SerialRead", "SetParent of the parent key's cohort");
    original!("cSCResExemplarCohort::IsPropertyLocal", "only the own properties");
    let Some(w) = world() else { return };
    let c = cohort(&w, PARK_COHORT);
    let h = c.as_isc_property_holder().expect("AsISCPropertyHolder");
    assert_eq!(string(&h, P_NAME).as_deref(), Some("Park"), "own over the parent's Civic");
    assert_eq!(u32s(&*h, P_TYPE), Some(vec![2]), "from the parent");
    assert!(!c.is_property_local(P_TYPE));
    assert!(c.is_property_local(P_NAME));
    assert!(h.has_property(P_TYPE));
    let civic = cohort(&w, CIVIC_COHORT);
    assert!(civic.get_parent().is_none(), "a zero parent key: no parent");
}

/// Behaviour: `IsPropertyLocal` of an exemplar sees only its own properties; `HasProperty` sees the cohort's too.
/// `IsPropertyLocal` checks only the exemplar's own property vector. `HasProperty` checks the cached map.
/// Why: the exemplar editor and the lot tools ask which values a building overrides.
#[test]
fn is_property_local_sees_only_the_exemplars_own() {
    original!("cSCResExemplar::IsPropertyLocal", "HasProperty of the own vector");
    original!("cSCResExemplar::HasProperty", "lower_bound in the cached map");
    let Some(w) = world() else { return };
    let e = exemplar(&w, PLANT);
    let h = holder_of(&e);
    assert!(e.is_property_local(P_NAME));
    assert!(!e.is_property_local(0x2781_2850));
    assert!(h.has_property(0x2781_2850));
    assert!(!e.is_property_local(0xdead_beef) && !h.has_property(0xdead_beef));
}

/// The IDs of the elements of a property list, popped from the front as the cached-map build pops them. `typed`: each element is asked for `cISCProperty` through its interface lookup (the test facade's typed query); otherwise `av_lib::property::property_of` is used.
fn list_ids(h: &Rc<dyn PropertyHolderInterface>, typed: bool) -> Vec<u32> {
    let list = h.get_property_list().expect("the list");
    let mut ids = Vec::new();
    while list.size() != 0 {
        let u = list.pop_front(IID_ISC_PROPERTY).expect("an element");
        let p = if typed { u.role::<dyn PropertyInterface>() } else { av_lib::property::property_of(&u) };
        ids.push(p.expect("the element is a cISCProperty").get_property_id());
    }
    ids
}

/// Behaviour: `GetPropertyList` lists the whole cached map (own, cohort and parent, each ID once), in reverse ID order.
/// The list is built by walking the cached map in ID order and pushing each entry to the front, which reverses it. The map has the plant's 41 own IDs and the 3 the Park cohort adds (0x27812840, 0x27812850, 0x88fcd877; Civic's two are already there).
/// Why: the cohort merge walks exactly this list (the cached-map build pops it from the front).
#[test]
fn the_property_list_is_the_merged_map_reversed() {
    original!("cSCResExemplar::GetPropertyList", "each cached entry through Push_Front");
    let Some(w) = world() else { return };
    let ids = list_ids(&holder_of(&exemplar(&w, PLANT)), false);
    assert_eq!(ids.len(), 44);
    assert_eq!(ids.first(), Some(&0xea54_d286));
    assert_eq!(ids.last(), Some(&P_TYPE));
    assert!(ids.windows(2).all(|w| w[0] > w[1]), "descending IDs");
}

/// Behaviour: each element of a property list answers the interface lookup (`cISCProperty`).
/// IID 1 and the `cISCProperty` interface ID (0x452160ec) give the element itself; the cached-map build's `Pop_Front(cISCProperty)` relies on it.
/// Why: any caller of `GetPropertyList` (the exemplar editor, the cohort merge) reads the elements through that face. B0331 (fixed: the property's interfaces are declared with `com_class!`).
#[test]
fn property_list_elements_answer_the_property_face() {
    original!("cSCProperty::InterfaceLookup", "cISCProperty gives this");
    let Some(w) = world() else { return };
    assert_eq!(list_ids(&holder_of(&exemplar(&w, PLANT)), true).len(), 44);
}

/// Behaviour: removing an exemplar's own property uncovers the cohort's value; removing one the cohort lacks drops it.
/// After the own property is removed, the cached entry takes the cohort's value when the cohort has the property; otherwise it is erased.
/// Why: the exemplar editor's "remove" of an override shows the inherited value again.
#[test]
fn removing_an_own_property_uncovers_the_cohorts() {
    original!("cSCResExemplar::RemoveProperty", "the cohort's property replaces the removed one");
    let Some(w) = world() else { return };
    let e = exemplar(&w, PLANT);
    let h = holder_of(&e);
    assert!(h.remove_property(P_NAME, false));
    assert_eq!(string(&h, P_NAME).as_deref(), Some("Park"));
    assert!(h.remove_property(P_TYPE, false));
    assert_eq!(u32s(&*h, P_TYPE), Some(vec![2]), "the cohort's map has Civic's");
    // 0x99afacd (sint64 1800) is the plant's alone.
    assert!(h.remove_property(0x099a_facd, false));
    assert!(!h.has_property(0x099a_facd));
    assert!(!h.remove_property(0x099a_facd, false), "nothing left to remove");
}

/// Behaviour: an exemplar whose cohort key names no record does not load.
/// Reading with a nonzero cohort key that is not found clears the cohort, removes all properties, and fails the read.
/// Why: a plugin pointing at a missing cohort gives no exemplar at all (the game skips it), not an exemplar without its defaults.
#[test]
fn an_exemplar_with_a_missing_cohort_fails_to_load() {
    original!("cSCResExemplarFactory::SerialRead", "a cohort GetResource miss fails the read");
    let Some(w) = world() else { return };
    let k = key(EXEMPLAR_TYPE, PLANT);
    let mut bytes = w.resource(k.type_id, k.group_id, k.instance_id).expect("the record");
    // The cohort key sits after the 8-byte header (type, group, instance).
    assert_eq!(&bytes[..4], b"EQZB");
    assert_eq!(u32::from_le_bytes(bytes[12..16].try_into().unwrap()), PARK_COHORT.0);
    bytes[16..20].copy_from_slice(&0x7e57_0001u32.to_le_bytes());
    assert!(read_exemplar(&k, &bytes).is_none());
    // The unpatched record loads.
    let bytes = w.resource(k.type_id, k.group_id, k.instance_id).unwrap();
    assert!(read_exemplar(&k, &bytes).is_some());
}

/// Behaviour: the factories make only their own type.
/// The exemplar factory creates only type `0x6534284a` and the cohort factory only `0x05342861`; any other type stores null and returns false.
/// Why: the resource manager picks the factory by type; a cohort record never becomes an exemplar.
#[test]
fn each_factory_makes_only_its_type() {
    original!("cSCResExemplarFactory::CreateInstance", "only type 0x6534284a");
    original!("cSCResExemplarCohortFactory::CreateInstance", "only type 0x05342861");
    assert!(ResExemplarFactory::new().create_instance(COHORT_TYPE, IID_ISC_RES_EXEMPLAR).is_none());
    assert!(ResExemplarFactory::new().create_instance(EXEMPLAR_TYPE, IID_ISC_RES_EXEMPLAR).is_some());
    assert!(ResExemplarCohortFactory::new().create_instance(EXEMPLAR_TYPE, IID_ISC_RES_EXEMPLAR_COHORT).is_none());
    assert!(ResExemplarCohortFactory::new().create_instance(COHORT_TYPE, IID_ISC_RES_EXEMPLAR_COHORT).is_some());
}

/// Behaviour: every exemplar and cohort the game ships in `SimCity_1.dat` loads.
/// Every shipped record is binary-format and every cohort key names a shipped cohort (counted from the archive's records).
/// Why: one record that fails is a building or a family the game cannot place.
#[test]
fn every_shipped_exemplar_and_cohort_loads() {
    original!("cSCResExemplarFactory::SerialRead", "the binary branch");
    let Some(w) = world() else { return };
    let cohorts = w.resource_keys(COHORT_TYPE);
    assert_ne!(cohorts, [] as [(u32, u32); 0]);
    for (g, i) in &cohorts {
        assert!(
            w.get_resource::<dyn ResExemplarCohortInterface>(COHORT_TYPE, *g, *i).is_some(),
            "cohort {g:#x} {i:#x}"
        );
    }
    let exemplars = w.resource_keys(EXEMPLAR_TYPE);
    assert!(exemplars.len() > 1000);
    let failed: Vec<_> = exemplars
        .iter()
        .filter(|(g, i)| w.get_resource::<dyn ResExemplarInterface>(EXEMPLAR_TYPE, *g, *i).is_none())
        .collect();
    assert!(failed.is_empty(), "{} exemplars failed, first {:x?}", failed.len(), &failed[..failed.len().min(5)]);
}

/// Behaviour: `AddProperty(id, uint32)` of an exemplar writes only the own vector. A new ID is inserted there and is local, but `GetProperty` does not see it until the cached map is generated again. An existing own ID's shared property object takes the value at once.
/// The exemplar does not override the holder's `AddProperty`. The holder finds the ID with a `lower_bound`, then either inserts a new entry or sets the found property's value.
/// Why: kept as it is, because the game relies on it: it adds the typed properties to fresh exemplars (no cached map yet in use) and uses `AddProperty(cISCProperty*)` elsewhere.
#[test]
fn a_typed_add_property_writes_only_the_own_vector() {
    original!("cSCPropertyHolder::AddProperty", "inline lower_bound on the own vector, no virtual AddProperty");
    let Some(w) = world() else { return };
    let e = exemplar(&w, PLANT);
    let h = holder_of(&e);
    h.add_property_u32(0x7e57_0001, 5, false);
    assert!(e.is_property_local(0x7e57_0001));
    assert!(h.get_property(0x7e57_0001).is_none(), "the cached map does not have it");
    // 0xc8ed2d84 is the plant's own uint32 (900): the same object is in the cached map.
    assert_eq!(u32s(&*h, 0xc8ed_2d84), Some(vec![900]));
    h.add_property_u32(0xc8ed_2d84, 901, false);
    assert_eq!(u32s(&*h, 0xc8ed_2d84), Some(vec![901]));
}

/// Behaviour: `SetCohort` with notify posts `0xc53d10aa` with the exemplar's group and instance. `AddProperty(cISCProperty*, true)` on a cohort posts `0x853d11f1` with the cohort's group and instance.
/// Posted messages carry the group as Data1 and the instance as Data2.
/// Why: the exemplar cache and the exemplar editor listen for these to refresh (`0x853d11f1` makes the cache's cohort-change handler re-attach every exemplar of the cohort).
#[test]
fn changes_with_notify_post_the_change_messages() {
    original!("cSCResExemplar::SetCohort", "SendMessageA(0xc53d10aa, key, this) with notify");
    original!("cSCResExemplarCohort::AddProperty", "SendMessageA(0x853d11f1, key, this) with notify");
    let dat = Dat::File("SimCity_1.dat");
    if !dat.installed() {
        return;
    }
    let w = World::builder()
        .bus()
        .resources(dat)
        .resource_factory(EXEMPLAR_TYPE, read_exemplar)
        .resource_factory(COHORT_TYPE, read_cohort)
        .build();
    let e = exemplar(&w, PLANT);
    let civic = cohort(&w, CIVIC_COHORT);
    w.clear_sent();
    e.set_cohort(Some(&civic), false);
    assert!(w.sent().is_empty(), "no notify: no message");
    let park = cohort(&w, PARK_COHORT);
    e.set_cohort(Some(&park), true);
    let sent = w.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].id, sent[0].posted, sent[0].data(1), sent[0].data(2)),
        (0xc53d_10aa, true, u64::from(PLANT.0), u64::from(PLANT.1))
    );
    w.clear_sent();
    let h = civic.as_isc_property_holder().unwrap();
    let name = h.get_property(P_NAME).expect("Exemplar Name");
    h.add_property(Some(&name), true);
    let sent = w.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].id, sent[0].data(1), sent[0].data(2)),
        (0x853d_11f1, u64::from(CIVIC_COHORT.0), u64::from(CIVIC_COHORT.1))
    );
}

/// Behaviour: the exemplar cache's cohort-change handler gives each exemplar of the cohort the same cohort again, which `SetCohort` ignores. A property added to a cohort after its exemplars were read therefore does not reach their cached maps. This is a known bug, kept on purpose.
/// Why: the cohort editor's changes only show in an exemplar once the exemplar is re-read; this crate must not "fix" it, or a plugin that edits cohorts at load would behave differently.
#[test]
fn a_cohort_change_does_not_regenerate_its_exemplars() {
    original!("cSCExemplarCache::processCohortChange", "SetCohort(cohort, true) of the same cohort");
    original!("cSCResExemplar::SetCohort", "the same pointer returns at once");
    let dat = Dat::File("SimCity_1.dat");
    if !dat.installed() {
        return;
    }
    let w = World::builder()
        .bus()
        .resources(dat)
        .resource_factory(EXEMPLAR_TYPE, read_exemplar)
        .resource_factory(COHORT_TYPE, read_cohort)
        .build();
    let e = exemplar(&w, PLANT);
    let park = cohort(&w, PARK_COHORT);
    let cache = av_res::exemplar_cache::ExemplarCache::new();
    assert!(cache.add_cohort(Some(&park)));
    assert!(cache.add_exemplar(Some(&e), false));
    // A property of the plant's own, added to the Park cohort: the cohort sees it at once.
    let p = holder_of(&e).get_property(0xc8ed_2d84).unwrap();
    let ph = park.as_isc_property_holder().unwrap();
    let id = 0xc8ed_2d84;
    assert!(!ph.has_property(id));
    ph.add_property(Some(&p), false);
    assert!(ph.has_property(id));
    // 0x88fcd877 is the cohort's: remove it from the cohort and tell the cache.
    assert!(ph.remove_property(0x88fc_d877, false));
    assert!(!ph.has_property(0x88fc_d877));
    w.clear_sent();
    assert!(cache.process_cohort_change(PARK_COHORT.0, PARK_COHORT.1));
    assert!(w.sent().is_empty(), "SetCohort returned before its message");
    assert!(holder_of(&e).has_property(0x88fc_d877), "the exemplar's cached map is the old one");
}

/// Behaviour: the exemplar cache, of CLSID `0x252ea0df`, subscribes on Init to the segment message (`0x2537d4ed`) and the cohort change (`0x853d11f1`), and unsubscribes on Shutdown, which also empties it. `AddExemplar` with notify posts the cache change (`0x2537f799`). A delivered cohort change reaches the cohort-change handler; another message type answers false.
/// Shutdown removes the notifications, then clears the map, exemplars, cohorts and set. `AddExemplar` updates the retained queries and sends the change message when notify is set.
/// Why: the cache follows the plugin segments and the cohort editor through the bus, and the views refresh on its change message.
#[test]
fn the_exemplar_cache_follows_the_bus() {
    original!("cSCExemplarCache::Init", "AddNotification 0x2537d4ed, 0x853d11f1");
    original!("cSCExemplarCache::Shutdown", "RemoveNotification of both, then empty");
    original!("cSCExemplarCache::AddExemplar", "notify: sendMessage(0x2537f799), MessagePost");
    let dat = Dat::File("SimCity_1.dat");
    if !dat.installed() {
        return;
    }
    let w = World::builder()
        .bus()
        .classes(av_res::CLASSES)
        .resources(dat)
        .resource_factory(EXEMPLAR_TYPE, read_exemplar)
        .resource_factory(COHORT_TYPE, read_cohort)
        .build();
    let cache = w
        .create::<av_res::exemplar_cache::ExemplarCache>(av_res::res_lib_com_director::CLSID_SC_EXEMPLAR_CACHE)
        .expect("the cache by CLSID");
    assert!(av_base::Service::init(&*cache));
    assert_eq!(w.subscriptions(&cache), vec![0x2537_d4ed, 0x853d_11f1]);

    let e = exemplar(&w, PLANT);
    w.clear_sent();
    assert!(cache.add_exemplar(Some(&e), true));
    let sent: Vec<(u32, bool)> = w.sent().iter().map(|s| (s.id, s.posted)).collect();
    assert_eq!(sent, vec![(0x2537_f799, true)], "the change message, posted");
    assert!(!cache.add_exemplar(Some(&e), true), "a key already in the set");

    let target: Rc<dyn MessageTarget2Interface> = cache.clone();
    let cohort_change = av_testkit::Msg::new().data(1, u64::from(PARK_COHORT.0)).data(2, u64::from(PARK_COHORT.1));
    assert!(target.do_message(&cohort_change.message(0x853d_11f1)));
    assert!(!target.do_message(&av_testkit::Msg::new().message(0x1234_5678)), "another type");

    assert!(av_base::Service::shutdown(&*cache));
    assert_eq!(w.subscriptions(&cache), [] as [u32; 0]);
    assert_eq!((cache.exemplars().len(), cache.key_count()), (0, 0));
}
