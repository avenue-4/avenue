//! Behaviour of the commercial simulator: construction, the proximity map lookup, the save record,
//! the idle flood-fill cycle, the occupant notifications, and Init/Shutdown against fake services.
use super::*;
use av_testkit::api::{
    FakeBuildingDevelopmentSimulatorInterface, FakeBuildingOccupantInterface, FakeCityInterface, FakeDemandInterface,
    FakeDemandSimulatorInterface, FakeOccupantInterface, FakeSimulatorInterface,
};
use av_testkit::{FakeCity, Msg, RamSegment, World};

/// Record key used for the save tests.
const KEY: (u32, u32, u32) = (COMMERCIAL_SIMULATOR_CLSID, 0, 1);

/// A 4 x 4 cell grid (one cell per tract) built on a fake city of 64 m by 64 m.
fn grid() -> Rc<dyn SimGridInterface<u8>> {
    let g = SimGrid::<u8>::new();
    let city: Rc<dyn CityInterface> = FakeCity::new().with_size(64.0, 64.0).rc();
    g.set_tract_size_on(1, &*city);
    g
}

fn segment() -> Rc<RamSegment> {
    let seg = RamSegment::new();
    let id = Serializable::get_gzclsid(&*SimGrid::<u8>::new());
    seg.register_class(id, || SimGrid::<u8>::new() as Rc<dyn Serializable>);
    seg
}

/// The building development simulator: a fixed building map and a key that encodes the
/// requested purpose and wealth as `purpose * 16 + wealth`.
struct Bds {
    map: Option<Rc<dyn SimGridInterface<u8>>>,
    asked: RefCell<Vec<(u32, u32)>>,
}
impl Object for Bds {}
impl FakeBuildingDevelopmentSimulatorInterface for Bds {
    fn get_building_map(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        self.map.clone()
    }
    fn get_building_map_key_by_type(
        &self,
        purpose: BuildingOccupant_PurposeType,
        wealth: BuildingOccupant_WealthType,
    ) -> i32 {
        self.asked.borrow_mut().push((purpose.0, wealth.0));
        (purpose.0 * 16 + wealth.0).cast_signed()
    }
}

/// A simulator that records the agents registered with it.
#[derive(Default)]
struct Sim {
    agents: RefCell<Vec<(i32, String, u32)>>,
    removed: Cell<u32>,
}
impl Object for Sim {}
impl FakeSimulatorInterface for Sim {
    fn add_agent(&self, _t: Option<&TargetRef>, index: i32, name: &EngineString, flags: u32) -> bool {
        self.agents.borrow_mut().push((index, name.as_str().to_string(), flags));
        true
    }
    fn remove_agent_by_target(&self, _t: Option<&TargetRef>) -> bool {
        self.removed.set(self.removed.get() + 1);
        true
    }
}

struct Demand;
impl Object for Demand {}
impl FakeDemandInterface for Demand {}

/// The demand simulator; it answers the purposes listed in `known` and records the requests.
struct DemandSim {
    known: Vec<u32>,
    asked: RefCell<Vec<(u32, u32)>>,
}
impl Object for DemandSim {}
impl FakeDemandSimulatorInterface for DemandSim {
    fn get_demand(&self, id: u32, region: u32) -> Option<Rc<dyn DemandInterface>> {
        self.asked.borrow_mut().push((id, region));
        self.known.contains(&id).then(|| Rc::new(Demand) as Rc<dyn DemandInterface>)
    }
}

/// A 4 x 4 city of 16 m cells with an optional demand simulator and the recording simulator.
struct City {
    demand: Option<Rc<DemandSim>>,
    sim: Rc<Sim>,
}
impl Object for City {}
impl FakeCityInterface for City {
    fn get_demand_simulator(&self) -> Option<Rc<dyn DemandSimulatorInterface>> {
        self.demand.clone().map(|d| d as Rc<dyn DemandSimulatorInterface>)
    }
    fn get_simulator(&self) -> Option<Rc<dyn SimulatorInterface>> {
        Some(self.sim.clone())
    }
    fn cell_count_x(&self) -> i32 {
        4
    }
    fn cell_count_z(&self) -> i32 {
        4
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

struct Rig {
    w: World,
    sim: Rc<Sim>,
    demand: Option<Rc<DemandSim>>,
}

/// A world with the bus, the city, the simulator and a building development simulator. `demands`
/// lists the purposes the demand simulator knows; `None` gives a city without one.
fn rig(demands: Option<&[u32]>) -> Rig {
    let sim = Rc::new(Sim::default());
    let demand = demands.map(|k| Rc::new(DemandSim { known: k.to_vec(), asked: RefCell::default() }));
    let city = Rc::new(City { demand: demand.clone(), sim: sim.clone() });
    let bds = Rc::new(Bds { map: None, asked: RefCell::default() });
    let w =
        World::builder().bus().city(city).simulator(sim.clone()).building_development_sim(bds).no_resources().build();
    Rig { w, sim, demand }
}

/// A simulator in the given idle state, initialised, with its own proximity grids and a building
/// development simulator over `map`.
fn idle_sim(state: i32, map: Option<Rc<dyn SimGridInterface<u8>>>) -> (Rc<CommercialSimulator>, Rc<Bds>) {
    let s = CommercialSimulator::new(1);
    s.initialized.set(true);
    s.idle_state.set(state);
    *s.proximity_a.borrow_mut() = Some(grid());
    *s.proximity_b.borrow_mut() = Some(grid());
    let bds = Rc::new(Bds { map, asked: RefCell::default() });
    *s.building_development_sim.borrow_mut() = Some(bds.clone());
    (s, bds)
}

/// A building occupant whose profile has the given purpose.
struct Building(u32);
impl Object for Building {}
impl FakeBuildingOccupantInterface for Building {
    fn get_building_profile(&self) -> Rc<BuildingOccupant_BuildingProfile> {
        Rc::new(BuildingOccupant_BuildingProfile { purpose: self.0, ..Default::default() })
    }
}

/// An occupant that is a building of the given purpose, or not a building at all.
struct Occ(Option<u32>);
impl Object for Occ {
    framework::interfaces! { Occ { dyn OccupantInterface, dyn Object } }
}
impl FakeOccupantInterface for Occ {
    fn as_building_occupant(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        self.0.map(|p| Rc::new(Building(p)) as Rc<dyn BuildingOccupantInterface>)
    }
}

fn occupant_message(id: u32, occupant_type: u32, purpose: Option<u32>) -> MessageRef {
    let o: Rc<dyn OccupantInterface> = Rc::new(Occ(purpose));
    framework::concrete_slot::publish_role(&o);
    Msg::new().data(3, u64::from(occupant_type)).unknown(o as Rc<dyn Object>).message(id)
}

/// Behaviour: the default constructor starts dirty, in state 3, with tract size 1 and no grids.
/// Why: the original's constructor zeroes the object, then sets the dirty flag, the state 3 and the tract size 1, so the first idle pass rebuilds both maps.
#[test]
fn default_constructor_starts_dirty_in_state_three() {
    let s = CommercialSimulator::new_default();
    assert!(s.dirty.get());
    assert_eq!(s.idle_state.get(), 3);
    assert_eq!(s.tract_size.get(), 1);
    assert!(!s.initialized.get());
    assert!(s.proximity_a.borrow().is_none() && s.proximity_b.borrow().is_none());
}

/// Behaviour: the plain constructor is clean and in state 0 with the given tract size.
/// Why: it is the zeroed object the factory makes before the default values are applied.
#[test]
fn plain_constructor_is_clean() {
    let s = CommercialSimulator::new(4);
    assert!(!s.dirty.get());
    assert_eq!(s.idle_state.get(), 0);
    assert_eq!(s.tract_size.get(), 4);
}

/// Behaviour: the proximity map lookup answers the 0x3320 grid and the 0x3330 grid, and nothing for any other developer type.
/// Why: the original's `GetProximityMap` switches on the two commercial developer types and returns null otherwise.
#[test]
fn proximity_map_is_keyed_by_developer_type() {
    let s = CommercialSimulator::new(1);
    let a = grid();
    let b = grid();
    *s.proximity_a.borrow_mut() = Some(a.clone());
    *s.proximity_b.borrow_mut() = Some(b.clone());
    assert!(Rc::ptr_eq(&s.proximity_map(DEVELOPER_TYPE_A).unwrap(), &a));
    assert!(Rc::ptr_eq(&s.proximity_map(DEVELOPER_TYPE_B).unwrap(), &b));
    for other in [0, 0x3310, 0x3110, 0x3321, u32::MAX] {
        assert!(s.proximity_map(other).is_none(), "{other:#x}");
    }
    let face: &dyn CommercialSimulatorInterface = &*s;
    let got = face.get_proximity_map(BuildingDevelopmentSimulator_DeveloperType(DEVELOPER_TYPE_B)).unwrap();
    assert!(Rc::ptr_eq(&got, &b));
    assert!(face.get_proximity_map(BuildingDevelopmentSimulator_DeveloperType(0x1010)).is_none());
}

/// Behaviour: before Init the proximity lookup is empty even for the commercial types.
/// Why: the grids are created only by Init.
#[test]
fn proximity_map_before_init_is_empty() {
    let s = CommercialSimulator::new_default();
    assert!(s.proximity_map(DEVELOPER_TYPE_A).is_none());
    assert!(s.proximity_map(DEVELOPER_TYPE_B).is_none());
}

/// Behaviour: the class id is 0x8990c080.
/// Why: the original's `GetCLSID` returns that constant, which is the save record's type.
#[test]
fn class_id_is_the_commercial_simulator_id() {
    let s = CommercialSimulator::new(1);
    assert_eq!(Serializable::get_gzclsid(&*s), 0x8990_c080);
}

/// Behaviour: the save record starts with version 1 and a byte that is 1 when a rebuild is pending.
/// Why: the original writes the flag as `dirty || state != 3`, so a save taken mid-cycle reloads with a rebuild scheduled.
#[test]
fn write_flags_a_pending_rebuild() {
    let cases = [(true, 3, 1u8), (false, 3, 0), (false, 0, 1), (false, 1, 1), (false, 2, 1), (true, 0, 1)];
    for (dirty, state, flag) in cases {
        let s = CommercialSimulator::new(1);
        s.dirty.set(dirty);
        s.idle_state.set(state);
        let seg = segment();
        assert!(seg.write(&*s, KEY.0, KEY.1, KEY.2));
        let bytes = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
        assert_eq!(&bytes[..2], &1u16.to_le_bytes());
        assert_eq!(bytes[2], flag, "dirty {dirty}, state {state}");
    }
}

/// Behaviour: a simulator with no grids saves two null objects after the flag.
/// Why: the original writes each grid through the serializable writer, which stores a zero id for a null object.
#[test]
fn write_without_grids_stores_two_null_objects() {
    let s = CommercialSimulator::new(1);
    s.idle_state.set(3);
    let seg = segment();
    assert!(seg.write(&*s, KEY.0, KEY.1, KEY.2));
    let bytes = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    let mut expect = 1u16.to_le_bytes().to_vec();
    expect.push(0);
    expect.extend_from_slice(&0u32.to_le_bytes());
    expect.extend_from_slice(&0u32.to_le_bytes());
    assert_eq!(bytes, expect);
}

/// Behaviour: a saved simulator loads back with its flag and both proximity grids, cell for cell.
/// Why: the original reads the version, the flag and the two grids in the order it writes them.
#[test]
fn save_round_trip_keeps_the_grids_and_flag() {
    let _w = World::builder().no_resources().build();
    let s = CommercialSimulator::new(1);
    s.dirty.set(true);
    let a = grid();
    let b = grid();
    a.set_tract_value(1, 2, 7);
    a.set_tract_value(3, 3, 200);
    b.set_tract_value(0, 1, 42);
    *s.proximity_a.borrow_mut() = Some(a);
    *s.proximity_b.borrow_mut() = Some(b);
    let seg = segment();
    assert!(seg.write(&*s, KEY.0, KEY.1, KEY.2));

    let r = CommercialSimulator::new(1);
    assert!(seg.read(&*r, KEY.0, KEY.1, KEY.2));
    assert!(r.dirty.get());
    let ra = r.proximity_map(DEVELOPER_TYPE_A).expect("grid a");
    let rb = r.proximity_map(DEVELOPER_TYPE_B).expect("grid b");
    assert_eq!(ra.get_tract_value(1, 2), 7);
    assert_eq!(ra.get_tract_value(3, 3), 200);
    assert_eq!(ra.get_tract_value(0, 0), 0);
    assert_eq!(rb.get_tract_value(0, 1), 42);
    assert_eq!(rb.get_tract_value(1, 2), 0);
}

/// Behaviour: write, read and write again gives the same bytes.
/// Why: every field the original writes is read back into the same place.
#[test]
fn save_load_save_is_byte_identical() {
    let _w = World::builder().no_resources().build();
    let s = CommercialSimulator::new(1);
    s.idle_state.set(1);
    let a = grid();
    a.set_tract_value(2, 2, 9);
    *s.proximity_a.borrow_mut() = Some(a);
    *s.proximity_b.borrow_mut() = Some(grid());
    let seg = segment();
    assert!(seg.write(&*s, KEY.0, KEY.1, KEY.2));
    let first = seg.records();

    let r = CommercialSimulator::new(1);
    assert!(seg.read(&*r, KEY.0, KEY.1, KEY.2));
    let seg2 = segment();
    assert!(seg2.write(&*r, KEY.0, KEY.1, KEY.2));
    assert_eq!(seg2.records(), first);
}

/// Behaviour: a record of another version is refused and leaves the simulator untouched.
/// Why: the original returns false as soon as the 16-bit version is not 1.
#[test]
fn read_refuses_other_versions() {
    for version in [0u16, 2, 0xffff] {
        let s = CommercialSimulator::new_default();
        let g = grid();
        *s.proximity_a.borrow_mut() = Some(g.clone());
        let seg = segment();
        let mut bytes = version.to_le_bytes().to_vec();
        bytes.push(0);
        seg.set_record(KEY.0, KEY.1, KEY.2, bytes);
        assert!(!seg.read(&*s, KEY.0, KEY.1, KEY.2), "version {version}");
        assert!(s.dirty.get(), "the flag is not read");
        assert!(Rc::ptr_eq(&s.proximity_map(DEVELOPER_TYPE_A).unwrap(), &g));
    }
}

/// Behaviour: any non-zero flag byte reloads as dirty, and zero as clean; null grids load as none.
/// Why: the original stores `flag != 0` and reads each grid with the serializable reader, which gives null for a zero id.
#[test]
fn read_flag_is_any_non_zero_byte() {
    for (flag, dirty) in [(0u8, false), (1, true), (2, true), (0xff, true)] {
        let s = CommercialSimulator::new(1);
        s.dirty.set(!dirty);
        *s.proximity_b.borrow_mut() = Some(grid());
        let seg = segment();
        let mut bytes = 1u16.to_le_bytes().to_vec();
        bytes.push(flag);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        seg.set_record(KEY.0, KEY.1, KEY.2, bytes);
        assert!(seg.read(&*s, KEY.0, KEY.1, KEY.2), "flag {flag}");
        assert_eq!(s.dirty.get(), dirty, "flag {flag}");
        assert!(s.proximity_map(DEVELOPER_TYPE_A).is_none());
        assert!(s.proximity_map(DEVELOPER_TYPE_B).is_none(), "the old grid is replaced");
    }
}

/// Behaviour: an empty record is refused.
/// Why: the version cannot be read, so it stays 0 and is not 1.
#[test]
fn read_of_an_empty_record_fails() {
    let s = CommercialSimulator::new(1);
    let seg = segment();
    seg.set_record(KEY.0, KEY.1, KEY.2, Vec::new());
    assert!(!seg.read(&*s, KEY.0, KEY.1, KEY.2));
    assert!(!s.dirty.get());
}

/// Behaviour: a record cut off after the version reports a failed load.
/// Why: the original returns the stream's error state after the reads, and the missing flag sets it.
#[test]
fn read_of_a_truncated_record_fails() {
    let s = CommercialSimulator::new(1);
    let seg = segment();
    seg.set_record(KEY.0, KEY.1, KEY.2, 1u16.to_le_bytes().to_vec());
    assert!(!seg.read(&*s, KEY.0, KEY.1, KEY.2));
}

/// Behaviour: idle does nothing before Init, whatever the state.
/// Why: the original's `DoIdle` returns at once when the initialised flag is clear.
#[test]
fn idle_before_init_does_nothing() {
    let (s, bds) = idle_sim(0, Some(grid()));
    s.initialized.set(false);
    s.do_idle();
    assert_eq!(s.idle_state.get(), 0);
    assert!(bds.asked.borrow().is_empty());
}

/// Behaviour: state 0 moves straight to the first fill: the 0x3320 map is built from the building map key for purpose 3, wealth 2, and the state becomes 2.
/// Why: the original's state 0 sets 1 and falls through into state 1 in the same call. The destination starts at a far distance (200) and the commercial buildings sit on the first column, so the result is the plain city-block distance to the nearest one.
#[test]
fn idle_state_zero_fills_the_first_map() {
    let map = grid();
    map.set_tract_value(1, 0, 3 * 16 + 2);
    map.set_tract_value(3, 0, 3 * 16 + 3);
    let (s, bds) = idle_sim(0, Some(map));
    s.proximity_a.borrow().as_ref().unwrap().set_tract_values(200);
    s.proximity_b.borrow().as_ref().unwrap().set_tract_values(200);
    s.do_idle();
    assert_eq!(s.idle_state.get(), 2);
    assert_eq!(*bds.asked.borrow(), vec![(3, 2)]);
    let a = s.proximity_map(DEVELOPER_TYPE_A).unwrap();
    assert_eq!(a.get_tract_value(1, 0), 0, "the building's own cell");
    assert_eq!(a.get_tract_value(1, 1), 1, "one step away");
    assert_eq!(a.get_tract_value(0, 0), 1, "one step away");
    assert_eq!(a.get_tract_value(3, 3), 5, "two plus three steps away");
    assert_eq!(a.get_tract_value(3, 0), 2, "the wealth-3 building is not a source");
    let b = s.proximity_map(DEVELOPER_TYPE_B).unwrap();
    assert_eq!(b.get_tract_value(3, 0), 200, "the second map is untouched");
}

/// Behaviour: state 2 fills the 0x3330 map from the key for purpose 3, wealth 3, and moves to 3.
/// Why: the original runs the second flood fill in its state 2 with wealth 3.
#[test]
fn idle_state_two_fills_the_second_map() {
    let map = grid();
    map.set_tract_value(3, 0, 3 * 16 + 3);
    let (s, bds) = idle_sim(2, Some(map));
    s.proximity_b.borrow().as_ref().unwrap().set_tract_values(200);
    s.do_idle();
    assert_eq!(s.idle_state.get(), 3);
    assert_eq!(*bds.asked.borrow(), vec![(3, 3)]);
    let b = s.proximity_map(DEVELOPER_TYPE_B).unwrap();
    assert_eq!(b.get_tract_value(3, 0), 0);
    assert_eq!(b.get_tract_value(2, 0), 1);
    assert_eq!(b.get_tract_value(0, 3), 6);
}

/// Behaviour: a whole cycle visits 0, 2, 3, then waits in 3 until a building marks it dirty.
/// Why: state 3 only returns to 0, clearing the flag, when the dirty flag is set.
#[test]
fn idle_cycle_waits_in_state_three_until_dirty() {
    let (s, bds) = idle_sim(0, Some(grid()));
    s.do_idle();
    s.do_idle();
    assert_eq!(s.idle_state.get(), 3);
    s.do_idle();
    s.do_idle();
    assert_eq!(s.idle_state.get(), 3, "clean: stays");
    assert_eq!(bds.asked.borrow().len(), 2);
    s.dirty.set(true);
    s.do_idle();
    assert_eq!(s.idle_state.get(), 0);
    assert!(!s.dirty.get());
    s.do_idle();
    assert_eq!(s.idle_state.get(), 2);
    assert_eq!(bds.asked.borrow().len(), 3);
}

/// Behaviour: without the building development simulator the fill step waits in its state.
/// Why: there is no building map to read, so the state is not advanced.
#[test]
fn idle_without_building_simulator_stays_put() {
    let (s, _bds) = idle_sim(1, Some(grid()));
    *s.building_development_sim.borrow_mut() = None;
    s.do_idle();
    assert_eq!(s.idle_state.get(), 1);
    s.idle_state.set(0);
    s.do_idle();
    assert_eq!(s.idle_state.get(), 1, "state 0 still moves to 1 first");
}

/// Behaviour: with no building map the fill is skipped but the state still advances.
/// Why: the flood fill does nothing when either grid is null, and the state change follows it unconditionally.
#[test]
fn idle_without_building_map_still_advances() {
    let (s, _bds) = idle_sim(1, None);
    s.proximity_a.borrow().as_ref().unwrap().set_tract_value(0, 0, 77);
    s.do_idle();
    assert_eq!(s.idle_state.get(), 2);
    assert_eq!(s.proximity_map(DEVELOPER_TYPE_A).unwrap().get_tract_value(0, 0), 77);
}

/// Behaviour: an unknown state is left alone.
/// Why: the original's switch has no case for it.
#[test]
fn idle_unknown_state_is_ignored() {
    let (s, bds) = idle_sim(7, Some(grid()));
    s.dirty.set(true);
    s.do_idle();
    assert_eq!(s.idle_state.get(), 7);
    assert!(s.dirty.get());
    assert!(bds.asked.borrow().is_empty());
}

/// Behaviour: inserting or removing a commercial building (purpose 3) marks the maps dirty.
/// Why: the original checks the occupant is a building and its profile's first int is 3.
#[test]
fn commercial_building_notifications_mark_dirty() {
    for id in [MSG_OCCUPANT_INSERTED, MSG_OCCUPANT_REMOVED] {
        let s = CommercialSimulator::new(1);
        let m = occupant_message(id, OCCUPANT_TYPE_BUILDING, Some(3));
        assert!(s.do_message_impl(&*m));
        assert!(s.dirty.get(), "{id:#x}");
    }
}

/// Behaviour: buildings of other purposes, non-building occupants and occupants without a building interface leave the flag clear.
/// Why: the original filters on the occupant type, then on the building interface, then on purpose 3.
#[test]
fn other_occupants_do_not_mark_dirty() {
    let cases = [
        (OCCUPANT_TYPE_BUILDING, Some(1)),
        (OCCUPANT_TYPE_BUILDING, Some(2)),
        (OCCUPANT_TYPE_BUILDING, Some(4)),
        (OCCUPANT_TYPE_BUILDING, None),
        (0x7475_8926, Some(3)),
        (0, Some(3)),
    ];
    for (ty, purpose) in cases {
        let s = CommercialSimulator::new(1);
        let m = occupant_message(MSG_OCCUPANT_INSERTED, ty, purpose);
        assert!(s.do_message_impl(&*m));
        assert!(!s.dirty.get(), "type {ty:#x}, purpose {purpose:?}");
    }
}

/// Behaviour: both idle messages run the idle step; any other message is ignored and answers true.
/// Why: the original's `DoMessage` routes the two idle ids to `DoIdle` and returns true for everything.
#[test]
fn idle_messages_run_the_idle_step() {
    for id in [MSG_IDLE_A, MSG_IDLE_B] {
        let (s, _bds) = idle_sim(0, Some(grid()));
        assert!(s.do_message_impl(&*Msg::new().data(3, 5).message(id)));
        assert_eq!(s.idle_state.get(), 2, "{id:#x}");
    }
    let (s, bds) = idle_sim(0, Some(grid()));
    assert!(s.do_message_impl(&*Msg::new().message(0x1234_5678)));
    assert_eq!(s.idle_state.get(), 0);
    assert!(bds.asked.borrow().is_empty());
}

/// Behaviour: Init without a message server fails and leaves the simulator uninitialised.
/// Why: the original needs the message server before anything else.
#[test]
fn init_without_message_server_fails() {
    let _w = World::builder().no_resources().build();
    let s = CommercialSimulator::new_default();
    assert!(!s.init());
    assert!(!s.initialized.get());
    assert!(s.ms2.borrow().is_none());
}

/// Behaviour: Init succeeds with every service: it subscribes to the two occupant notifications, takes both demands, creates both grids with their instance ids and the city's size, and registers four agents.
/// Why: the original's Init registers the agent at 0, 10, 4 and 6 with flag 2 and builds the grids inline.
#[test]
fn init_wires_services_grids_and_agents() {
    let r = rig(Some(&[DEMAND_COMMERCIAL_A, DEMAND_COMMERCIAL_B]));
    let s = CommercialSimulator::new_default();
    assert!(s.init());
    assert!(s.initialized.get());
    let agents = r.sim.agents.borrow().clone();
    let indices: Vec<i32> = agents.iter().map(|a| a.0).collect();
    assert_eq!(indices, vec![0, 10, 4, 6]);
    assert!(agents.iter().all(|a| a.1 == AGENT_NAME && a.2 == 2));
    let asked = r.demand.as_ref().unwrap().asked.borrow().clone();
    assert_eq!(asked, vec![(DEMAND_COMMERCIAL_A, 0), (DEMAND_COMMERCIAL_B, 0)]);
    assert!(s.demand_a.borrow().is_some() && s.demand_b.borrow().is_some());
    let a = s.proximity_map(DEVELOPER_TYPE_A).unwrap();
    let b = s.proximity_map(DEVELOPER_TYPE_B).unwrap();
    assert_eq!(a.get_instance_id(), PROXIMITY_MAP_A_INSTANCE);
    assert_eq!(b.get_instance_id(), PROXIMITY_MAP_B_INSTANCE);
    assert_eq!((a.get_tract_count_x(), a.get_tract_count_z()), (4, 4));
    assert_eq!(b.get_tract_size(), 1);
    let subs = r.w.subscriptions(&s);
    assert!(subs.contains(&MSG_OCCUPANT_INSERTED) && subs.contains(&MSG_OCCUPANT_REMOVED), "{subs:x?}");
}

/// Behaviour: a second Init is a no-op that answers true.
/// Why: the original returns at once when already initialised.
#[test]
fn init_twice_registers_once() {
    let r = rig(Some(&[DEMAND_COMMERCIAL_A, DEMAND_COMMERCIAL_B]));
    let s = CommercialSimulator::new_default();
    assert!(s.init());
    let a = s.proximity_map(DEVELOPER_TYPE_A).unwrap();
    assert!(s.init());
    assert_eq!(r.sim.agents.borrow().len(), 4);
    assert!(Rc::ptr_eq(&a, &s.proximity_map(DEVELOPER_TYPE_A).unwrap()));
}

/// Behaviour: a city without a demand simulator, or one missing either commercial demand, fails Init and creates no grid nor agent.
/// Why: the original returns false when the demand simulator or a demand is null, before the grids.
#[test]
fn init_fails_without_the_commercial_demands() {
    for known in [None, Some(&[][..]), Some(&[DEMAND_COMMERCIAL_A][..]), Some(&[DEMAND_COMMERCIAL_B][..])] {
        let r = rig(known);
        let s = CommercialSimulator::new_default();
        assert!(!s.init(), "{known:x?}");
        assert!(!s.initialized.get());
        assert!(s.proximity_map(DEVELOPER_TYPE_A).is_none());
        assert!(s.proximity_map(DEVELOPER_TYPE_B).is_none());
        assert!(r.sim.agents.borrow().is_empty());
    }
}

/// Behaviour: a missing first demand stops Init before the second is asked for.
/// Why: the original tests each demand right after asking for it.
#[test]
fn init_stops_at_the_first_missing_demand() {
    let r = rig(Some(&[DEMAND_COMMERCIAL_B]));
    let s = CommercialSimulator::new_default();
    assert!(!s.init());
    let asked = r.demand.as_ref().unwrap().asked.borrow().clone();
    assert_eq!(asked, vec![(DEMAND_COMMERCIAL_A, 0)]);
}

/// Behaviour: Init keeps grids that a load already supplied.
/// Why: the original creates each grid only when its pointer is still null.
#[test]
fn init_keeps_loaded_grids() {
    let _r = rig(Some(&[DEMAND_COMMERCIAL_A, DEMAND_COMMERCIAL_B]));
    let s = CommercialSimulator::new_default();
    let loaded = grid();
    loaded.set_tract_value(2, 1, 55);
    *s.proximity_a.borrow_mut() = Some(loaded.clone());
    assert!(s.init());
    assert!(Rc::ptr_eq(&s.proximity_map(DEVELOPER_TYPE_A).unwrap(), &loaded));
    assert_eq!(s.proximity_map(DEVELOPER_TYPE_A).unwrap().get_tract_value(2, 1), 55);
    assert_eq!(s.proximity_map(DEVELOPER_TYPE_B).unwrap().get_instance_id(), PROXIMITY_MAP_B_INSTANCE);
}

/// Behaviour: Shutdown after Init releases the grids, the demands and the services, unsubscribes and removes the agent; it answers true.
/// Why: the original's Shutdown releases everything Init took and removes the agent from the city's simulator.
#[test]
fn shutdown_releases_everything_init_took() {
    let r = rig(Some(&[DEMAND_COMMERCIAL_A, DEMAND_COMMERCIAL_B]));
    let s = CommercialSimulator::new_default();
    assert!(s.init());
    assert!(s.shutdown());
    assert!(!s.initialized.get());
    assert!(s.proximity_map(DEVELOPER_TYPE_A).is_none() && s.proximity_map(DEVELOPER_TYPE_B).is_none());
    assert!(s.city.borrow().is_none() && s.building_development_sim.borrow().is_none());
    assert!(s.ms2.borrow().is_none());
    assert!(s.demand_a.borrow().is_none() && s.demand_b.borrow().is_none());
    assert_eq!(r.sim.removed.get(), 1);
    let subs = r.w.subscriptions(&s);
    assert!(!subs.contains(&MSG_OCCUPANT_INSERTED) && !subs.contains(&MSG_OCCUPANT_REMOVED), "{subs:x?}");
}

/// Behaviour: Shutdown of a simulator that was never initialised does nothing and answers true.
/// Why: with no flag and no service held there is nothing to release.
#[test]
fn shutdown_without_init_is_a_no_op() {
    let s = CommercialSimulator::new_default();
    let g = grid();
    *s.proximity_a.borrow_mut() = Some(g.clone());
    assert!(s.shutdown());
    assert!(Rc::ptr_eq(&s.proximity_map(DEVELOPER_TYPE_A).unwrap(), &g));
}

/// Behaviour: a failed Init that already took the message server and city is still undone by Shutdown.
/// Why: Shutdown also runs when only some services are held, so a partial Init leaks nothing.
#[test]
fn shutdown_after_a_failed_init_releases_the_partial_state() {
    let r = rig(None);
    let s = CommercialSimulator::new_default();
    assert!(!s.init());
    assert!(s.ms2.borrow().is_some() && s.city.borrow().is_some());
    assert!(s.shutdown());
    assert!(s.ms2.borrow().is_none() && s.city.borrow().is_none());
    assert_eq!(r.sim.removed.get(), 1);
}
