//! Behaviour of the flora simulator around its occupants and messages: the blocking occupant
//! filter, number parsing for the cheat, the flora cheat and seeding messages, killing and
//! burning flora, clearing flora under new buildings and roads, demolition, and how an existing
//! plant grows, dies of age or of a bad spot.
use super::*;
use ::av_networks::fakes::FakeTerrainInterface;
use av_testkit::api::{FakeNetworkOccupantInterface, FakeOccupantInterface, FakeOccupantManagerInterface};
use av_testkit::{FakeOccupant, FakeOccupantManager, Msg, RamSegment, World};

/// Empties the shared flora tables before and after a test, so tests do not see each other's types.
struct Clean;

fn reset() {
    global_init();
    STATIC_FLORA_DATA_MAP.with(|m| m.borrow_mut().clear());
    STATIC_INITIALIZED.with(|b| b.set(false));
}

impl Clean {
    fn new() -> Clean {
        reset();
        Clean
    }
}

impl Drop for Clean {
    fn drop(&mut self) {
        reset();
    }
}

/// A network piece with the given network flags.
struct Net {
    flags: u32,
    me: Weak<Net>,
}
impl Object for Net {}
impl FakeOccupantInterface for Net {
    fn get_type(&self) -> u32 {
        OCCUPANT_TYPE_NETWORK
    }
    fn as_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn NetworkOccupantInterface>)
    }
    fn get_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        *lo = [16.0, 0.0, 16.0];
        *hi = [32.0, 1.0, 32.0];
    }
}
impl FakeNetworkOccupantInterface for Net {
    fn get_network_flag(&self) -> u32 {
        self.flags
    }
}

fn net(flags: u32) -> Rc<dyn OccupantInterface> {
    Rc::new_cyclic(|me| Net { flags, me: me.clone() })
}

/// An occupant manager that lists fixed occupants for box and cell queries and records every query and removal.
#[derive(Default)]
struct Om {
    listed: RefCell<Vec<Rc<dyn OccupantInterface>>>,
    nothing_found: Cell<bool>,
    refuse_removal: Cell<bool>,
    boxes: RefCell<Vec<([f32; 3], [f32; 3], u32)>>,
    cells: RefCell<Vec<(Option<[i32; 2]>, Option<[i32; 2]>, u32)>>,
    removed: RefCell<Vec<(*const (), bool, u32)>>,
}
impl Object for Om {}
impl FakeOccupantManagerInterface for Om {
    fn get_occupants_by_b_box(
        &self,
        out: &mut Vec<Rc<dyn OccupantInterface>>,
        lo: Option<&[f32; 3]>,
        hi: Option<&[f32; 3]>,
        ty: u32,
        _max: u32,
    ) -> bool {
        self.boxes.borrow_mut().push((*lo.unwrap(), *hi.unwrap(), ty));
        out.extend(self.listed.borrow().iter().cloned());
        !self.nothing_found.get()
    }
    fn get_occupants_by_standard_city_cells(
        &self,
        out: &mut Vec<Rc<dyn OccupantInterface>>,
        min: Option<&[i32; 2]>,
        max: Option<&[i32; 2]>,
        ty: u32,
        _max: u32,
    ) -> bool {
        self.cells.borrow_mut().push((min.copied(), max.copied(), ty));
        out.extend(self.listed.borrow().iter().cloned());
        !self.nothing_found.get()
    }
    fn remove_occupant(&self, o: Option<&Rc<dyn OccupantInterface>>, destroy: bool, value: u32) -> bool {
        self.removed.borrow_mut().push((Rc::as_ptr(o.unwrap()).cast::<()>(), destroy, value));
        !self.refuse_removal.get()
    }
}

/// A flora simulator holding the given occupant manager.
fn with_manager(om: &Rc<Om>) -> Rc<FloraSimulator> {
    let s = FloraSimulator::new();
    *s.occupant_manager.borrow_mut() = Some(om.clone());
    s
}

fn addr(o: &Rc<dyn OccupantInterface>) -> *const () {
    Rc::as_ptr(o).cast::<()>()
}

fn cheat(s: &FloraSimulator, text: &str) {
    let m = Msg::new().data(1, u64::from(CHEAT_MAKE_FLORA_AVAILABLE)).string(text).message(MSG_CHEAT);
    assert!(MessageTarget2Interface::do_message(s, &m));
}

// ------------------------------------------------------------------------------------------------
// Blocking filter

/// Behaviour: buildings, landfill tiles, flora and one more blocking type are always included; other types are not.
/// Why: the original's IsOccupantIncluded accepts its four blocking types outright, so new flora never grows on them.
#[test]
fn blocking_filter_includes_the_blocking_types() {
    let f = FloraBlockingOccupantFilter::new();
    for t in BLOCKING_TYPES {
        assert!(f.is_occupant_included(Some(&FakeOccupant::at_cell(t, 0, 0).occupant())), "{t:#x}");
    }
    for t in [0, 0x1234_5678, OCCUPANT_TYPE_FLORA + 1] {
        assert!(!f.is_occupant_included(Some(&FakeOccupant::at_cell(t, 0, 0).occupant())), "{t:#x}");
    }
    assert!(f.is_occupant_type_included(0xdead_beef));
    assert!(f.is_property_holder_included(None));
}

/// Behaviour: a network piece blocks flora only when its network flags meet 0x1f4f; a network-typed occupant that is not a network piece does not.
/// Why: the original asks the occupant for its network interface and tests the low 16 flag bits against the mask.
#[test]
fn blocking_filter_tests_network_flags() {
    let f = FloraBlockingOccupantFilter::new();
    for (flags, included) in [
        (0x0001, true),
        (0x1000, true),
        (0x0040, true),
        (0x00b0, false),
        (0x2000, false),
        (0x1_0000, false),
        (0, false),
    ] {
        assert_eq!(f.is_occupant_included(Some(&net(flags))), included, "flags {flags:#x}");
    }
    let plain = FakeOccupant::at_cell(OCCUPANT_TYPE_NETWORK, 0, 0).occupant();
    assert!(!f.is_occupant_included(Some(&plain)));
}

/// Behaviour: the filter never saves itself, and loads only a version-3 record.
/// Why: the original's Write returns false; Read checks a leading u16 of 3 and the stream's error state.
#[test]
fn blocking_filter_serialization() {
    let f = FloraBlockingOccupantFilter::new();
    assert_eq!(Serializable::get_gzclsid(&*f), 0xa9c7_4dc9);
    let seg = RamSegment::new();
    assert!(!seg.write(&*f, 1, 2, 3));
    for (bytes, ok) in
        [(vec![3, 0], true), (vec![3, 0, 9, 9], true), (vec![2, 0], false), (vec![3], false), (vec![], false)]
    {
        seg.set_record(1, 2, 3, bytes.clone());
        assert_eq!(seg.read(&*f, 1, 2, 3), ok, "{bytes:?}");
    }
}

// ------------------------------------------------------------------------------------------------
// Number parsing

/// Behaviour: cheat numbers parse as decimal, or as hex after "0x" or when a hex letter comes before the first non-digit; parsing stops at the first bad character.
/// Why: the original's ConvertToUint picks the base that way and hands the text to strtoul.
#[test]
fn cheat_numbers_parse_like_strtoul() {
    for (text, want) in [
        ("123", 123u64),
        ("0x1F", 0x1f),
        ("0X10", 16),
        ("1f", 0x1f),
        ("9a", 0x9a),
        ("abc", 0xabc),
        ("12z", 12),
        ("  42", 42),
        ("", 0),
        ("0x", 0),
        ("zz", 0),
        ("-1", u64::MAX),
        ("18446744073709551616", u64::MAX),
    ] {
        assert_eq!(convert_to_uint(text), want, "{text:?}");
    }
}

// ------------------------------------------------------------------------------------------------
// Cheat and seeding messages

/// Behaviour: "Flora preserve" and "Flora propogation" switch their flags on, and the "off" forms switch them off again; the words are case-insensitive.
/// Why: the original's cheat handler compares the arguments without case and sets or clears the preserve and seeding flags.
#[test]
fn cheat_toggles_preserve_and_propagation() {
    let s = FloraSimulator::new();
    cheat(&s, "Flora PRESERVE");
    assert_eq!(s.preserve_flora(), 1);
    cheat(&s, "flora preserve off");
    assert_eq!(s.preserve_flora(), 0);
    cheat(&s, "Flora propogation");
    assert_eq!((s.seeding_enabled(), s.seeding_cheat()), (1, 1));
    cheat(&s, "Flora propogation OFF");
    assert_eq!((s.seeding_enabled(), s.seeding_cheat()), (0, 0));
}

/// Behaviour: "Flora on" switches flora on without touching any occupant; "Flora off" switches it off and demolishes every flora occupant in the city.
/// Why: the original sets the flag directly for "on" and calls EnableFlora(false) for "off".
#[test]
fn cheat_switches_flora() {
    let om = Rc::new(Om::default());
    let trees = [
        FakeOccupant::at_cell(OCCUPANT_TYPE_FLORA, 1, 1).occupant(),
        FakeOccupant::at_cell(OCCUPANT_TYPE_FLORA, 2, 2).occupant(),
    ];
    om.listed.borrow_mut().extend(trees.iter().cloned());
    let s = with_manager(&om);
    s.set_flora_enabled(0);
    cheat(&s, "Flora on");
    assert_eq!(s.flora_enabled(), 1);
    assert!(om.cells.borrow().is_empty());
    cheat(&s, "Flora off");
    assert_eq!(s.flora_enabled(), 0);
    assert_eq!(*om.cells.borrow(), vec![(None, None, OCCUPANT_TYPE_FLORA)]);
    assert_eq!(*om.removed.borrow(), vec![(addr(&trees[0]), true, 0), (addr(&trees[1]), true, 0)]);
    cheat(&s, "Flora off");
    assert_eq!(om.cells.borrow().len(), 1, "already off: nothing is demolished again");
}

/// Behaviour: an unknown flora word, a bare "Flora" and another cheat change nothing.
/// Why: the original only acts on its known words, and a short or foreign cheat falls through to the reload check, which finds no flora type.
#[test]
fn other_cheats_change_nothing() {
    let _c = Clean::new();
    let s = FloraSimulator::new();
    let before = (s.flora_enabled(), s.preserve_flora(), s.seeding_enabled(), s.seeding_cheat());
    cheat(&s, "Flora dance");
    cheat(&s, "Flora");
    let m = Msg::new().data(1, 0x1234).string("Flora preserve").message(MSG_CHEAT);
    assert!(MessageTarget2Interface::do_message(&*s, &m));
    assert_eq!((s.flora_enabled(), s.preserve_flora(), s.seeding_enabled(), s.seeding_cheat()), before);
}

/// Behaviour: the seeding-on message enables seeding; the reset message puts seeding back to what the cheat chose.
/// Why: the original sets the seeding flag to 1 on 0x26d31ec5 and copies the cheat flag into it on 0x26d31ec4.
#[test]
fn seeding_messages() {
    let s = FloraSimulator::new();
    s.set_seeding_cheat(0);
    assert!(MessageTarget2Interface::do_message(&*s, &Msg::new().message(MSG_SEEDING_ON)));
    assert_eq!(s.seeding_enabled(), 1);
    assert!(MessageTarget2Interface::do_message(&*s, &Msg::new().message(MSG_SEEDING_RESET)));
    assert_eq!(s.seeding_enabled(), 0);
    s.set_seeding_cheat(1);
    assert!(MessageTarget2Interface::do_message(&*s, &Msg::new().message(MSG_SEEDING_RESET)));
    assert_eq!(s.seeding_enabled(), 1);
}

// ------------------------------------------------------------------------------------------------
// Killing and burning

/// Behaviour: killing a placed flora occupant burns it once: state 3, the burnt type, a state message, and one entry in the burnt list; killing it again only answers true.
/// Why: the original's KillFloraOccupant converts a living plant to burnt flora and queues it for removal.
#[test]
fn killing_burns_a_plant_once() {
    let _c = Clean::new();
    let w = World::builder().bus().build();
    let s = FloraSimulator::new();
    let tree = crate::flora_occupant::FloraOccupant::new();
    let occ: Rc<dyn OccupantInterface> = tree.clone();
    occ.set_flag(1);
    tree.set_flora_type(0x100);
    tree.set_state(2);
    assert!(s.kill_flora_occupant(Some(&occ)));
    assert_eq!((tree.get_state(), tree.get_flora_type().cast_unsigned()), (FLORA_STATE_BURNT, FLORA_TYPE_BURNT));
    assert_eq!(w.sent().iter().filter(|m| m.id == MSG_FLORA_OCCUPANT_STATE).count(), 1);
    assert!(s.kill_flora_occupant(Some(&occ)));
    assert_eq!(s.burnt.borrow().len(), 1);
    assert_eq!(w.sent().iter().filter(|m| m.id == MSG_FLORA_OCCUPANT_STATE).count(), 1);
}

/// Behaviour: a plant not in the city, or an occupant that is not flora, cannot be killed.
/// Why: the original needs the flora interface and the in-city flag (1) before it burns anything.
#[test]
fn killing_needs_a_placed_plant() {
    let s = FloraSimulator::new();
    let tree = crate::flora_occupant::FloraOccupant::new();
    tree.set_state(1);
    let occ: Rc<dyn OccupantInterface> = tree.clone();
    assert!(!s.kill_flora_occupant(Some(&occ)));
    assert_eq!(tree.get_state(), 1);
    assert!(!s.kill_flora_occupant(Some(&FakeOccupant::at_cell(OCCUPANT_TYPE_FLORA, 0, 0).occupant())));
    assert!(s.burnt.borrow().is_empty());
}

/// Behaviour: a burnt plant that leaves the city leaves the burnt list; other removals keep it.
/// Why: the original's occupant-removed handler only looks for flora occupants in that list.
#[test]
fn removed_burnt_plants_leave_the_list() {
    let s = FloraSimulator::new();
    let a = FakeOccupant::at_cell(OCCUPANT_TYPE_FLORA, 0, 0).occupant();
    let b = FakeOccupant::at_cell(OCCUPANT_TYPE_FLORA, 1, 0).occupant();
    s.burnt.borrow_mut().extend([Some(a.clone()), Some(b.clone())]);
    s.do_occupant_removed(Some(&a), OCCUPANT_TYPE_BUILDING);
    assert_eq!(s.burnt.borrow().len(), 2, "not a flora removal");
    s.do_occupant_removed(Some(&a), OCCUPANT_TYPE_FLORA);
    let left = s.burnt.borrow();
    assert_eq!(left.len(), 1);
    assert_eq!(addr(left[0].as_ref().unwrap()), addr(&b));
}

// ------------------------------------------------------------------------------------------------
// Clearing flora

/// Behaviour: a new building clears the flora in its box grown by 2 m on every side, from 2 m below ground to the sky.
/// Why: the original's occupant-inserted handler demolishes flora in the building's box with a 2 m margin.
#[test]
fn a_new_building_clears_flora_around_it() {
    let om = Rc::new(Om::default());
    let tree = FakeOccupant::at_cell(OCCUPANT_TYPE_FLORA, 2, 3).occupant();
    om.listed.borrow_mut().push(tree.clone());
    let s = with_manager(&om);
    s.do_occupant_inserted(&FakeOccupant::at_cell(OCCUPANT_TYPE_BUILDING, 2, 3).occupant(), OCCUPANT_TYPE_BUILDING);
    let sky = f32::from_bits(0x7eff_ffff) + 2.0;
    assert_eq!(*om.boxes.borrow(), vec![([30.0, -2.0, 46.0], [50.0, sky, 66.0], OCCUPANT_TYPE_FLORA)]);
    assert_eq!(*om.removed.borrow(), vec![(addr(&tree), true, 0)]);
}

/// Behaviour: a blocking network piece clears the flora in its exact box; a non-blocking one and other occupant types clear nothing.
/// Why: the original drops the margin for networks the blocking filter includes and returns for everything else.
#[test]
fn only_blocking_networks_clear_flora() {
    let om = Rc::new(Om::default());
    let s = with_manager(&om);
    *s.blocking_filter.borrow_mut() = Some(FloraBlockingOccupantFilter::new());
    s.do_occupant_inserted(&net(0x0001), OCCUPANT_TYPE_NETWORK);
    assert_eq!(om.boxes.borrow().len(), 1);
    let (lo, hi, _) = om.boxes.borrow()[0];
    assert_eq!((lo, [hi[0], hi[2]]), ([16.0, 0.0, 16.0], [32.0, 32.0]));
    s.do_occupant_inserted(&net(0x0080), OCCUPANT_TYPE_NETWORK);
    s.do_occupant_inserted(&FakeOccupant::at_cell(OCCUPANT_TYPE_FLORA, 0, 0).occupant(), OCCUPANT_TYPE_FLORA);
    assert_eq!(om.boxes.borrow().len(), 1);
}

/// Behaviour: demolishing in a cell area removes every flora occupant listed there and succeeds only when every removal did; an empty query succeeds.
/// Why: the original removes each listed occupant (destroy, value 0) and ANDs the results.
#[test]
fn demolishing_a_cell_area() {
    let om = Rc::new(Om::default());
    let trees = [
        FakeOccupant::at_cell(OCCUPANT_TYPE_FLORA, 1, 1).occupant(),
        FakeOccupant::at_cell(OCCUPANT_TYPE_FLORA, 1, 2).occupant(),
    ];
    om.listed.borrow_mut().extend(trees.iter().cloned());
    let s = with_manager(&om);
    let r = GridRect { x1: 1, y1: 1, x2: 3, y2: 4 };
    assert!(FloraSimulatorInterface::demolish_flora_in_cell_area(&*s, &r, 0));
    assert_eq!(*om.cells.borrow(), vec![(Some([1, 1]), Some([3, 4]), OCCUPANT_TYPE_FLORA)]);
    assert_eq!(om.removed.borrow().len(), 2);
    om.refuse_removal.set(true);
    assert!(!FloraSimulatorInterface::demolish_flora_in_cell_area(&*s, &r, 0));
    assert_eq!(om.removed.borrow().len(), 4, "every occupant is still tried");
    om.nothing_found.set(true);
    assert!(FloraSimulatorInterface::demolish_flora_in_bounding_box(&*s, &[0.0; 3], &[1.0; 3], 0));
    assert_eq!(om.removed.borrow().len(), 4);
}

/// Behaviour: demolishing flora is free, and adding a ready-made flora occupant goes through the occupant manager, failing without one.
/// Why: the original's GetCostOfOccupantDemolition returns 0, and AddNewFloraOccupant inserts with flag 0 when the manager exists.
#[test]
fn demolition_is_free_and_adding_needs_a_manager() {
    let s = FloraSimulator::new();
    let tree = FakeOccupant::at_cell(OCCUPANT_TYPE_FLORA, 0, 0).occupant();
    assert_eq!(FloraSimulatorInterface::get_cost_of_occupant_demolition(&*s, Some(&tree), 1), 0);
    assert!(!FloraSimulatorInterface::add_new_flora_occupant(&*s, Some(&tree)));
    let om = FakeOccupantManager::new().rc();
    *s.occupant_manager.borrow_mut() = Some(om.clone());
    assert!(FloraSimulatorInterface::add_new_flora_occupant(&*s, Some(&tree)));
    assert_eq!(om.inserted.borrow().len(), 1);
}

// ------------------------------------------------------------------------------------------------
// Growth

/// A simulator over flat land 3.5 m above the sea where (20, 20) is moisture type 12, with an
/// occupant manager, and type 0x100 that scores 0.8 there: maturity at 10 days, old at 100.
fn grove(min_score: f32, flags: u32) -> (Rc<FloraSimulator>, Rc<Om>) {
    let om = Rc::new(Om::default());
    let s = with_manager(&om);
    let t = FakeTerrainInterface::new("terrain");
    t.ret("GetSeaLevel", 10.0f32);
    t.ret("GetAltitude", 13.5f32);
    t.quiet("GetSeaLevel");
    t.quiet("GetAltitude");
    *s.terrain.borrow_mut() = Some(t as Rc<dyn TerrainInterface>);
    s.set_elevation_scale(1.0);
    let w = crate::weather_simulator::WeatherSimulator::new();
    w.set_initialized(true);
    w.set_city_size_x(64.0);
    w.set_city_size_z(64.0);
    w.set_inv_cell_width_x(0.0625);
    w.set_inv_cell_width_z(0.0625);
    *w.moisture_map.borrow_mut() = vec![vec![0; 4]; 4];
    w.moisture_map.borrow_mut()[1][1] = 200;
    *s.weather_sim.borrow_mut() = Some(w as Rc<dyn WeatherSimulatorInterface>);
    let mut d = StaticFloraData::new();
    d.flora_type = 0x100;
    d.table[3][12] = 204;
    d.maturity_age = 10.0;
    d.max_age_24 = 100.0;
    d.max_age_28 = 100.0;
    d.seeding_start_age = 1000.0;
    d.min_propagation_score = min_score;
    d.flags = flags;
    s.add_static_flora_data_rc(&Rc::new(d));
    (s, om)
}

/// A plant of type `t` at (20, 20) born on day 0 in `state`.
fn plant(t: u32, state: i32) -> Rc<crate::flora_occupant::FloraOccupant> {
    let p = crate::flora_occupant::FloraOccupant::new();
    p.set_flora_type(t);
    p.set_state(state);
    p.set_birth_date(0);
    FloraOccupantInterface::set_static_flora_data(&*p, static_flora_data(t).as_ref());
    OccupantInterface::set_position(&*p, &[20.0, 0.0, 20.0]);
    p
}

fn state_messages(w: &World) -> usize {
    w.sent().iter().filter(|m| m.id == MSG_FLORA_OCCUPANT_STATE).count()
}

/// Behaviour: a plant on a good spot is a sapling until half its maturity age, then young, then mature; each change sends a state message.
/// Why: the original's SimulateExistingFloraOccupant picks state 0, 1 or 2 from the age against the type's maturity age.
#[test]
fn plants_grow_with_age() {
    let _c = Clean::new();
    let w = World::builder().bus().build();
    let (s, om) = grove(0.5, 0);
    let p = plant(0x100, 0);
    for (day, state, messages) in [(4, 0, 0), (5, 1, 1), (9, 1, 1), (10, 2, 2), (99, 2, 2)] {
        s.set_sim_day(day);
        s.simulate_existing_flora_occupant(&*p);
        assert_eq!((p.get_state(), state_messages(&w)), (state, messages), "day {day}");
    }
    assert!(om.removed.borrow().is_empty());
}

/// Behaviour: a plant past its maximum age, or one in a state above 2, is reborn: birth today, state 0, and a state message.
/// Why: the original restarts old and burnt plants instead of removing them here.
#[test]
fn old_and_burnt_plants_are_reborn() {
    let _c = Clean::new();
    let w = World::builder().bus().build();
    let (s, _om) = grove(0.5, 0);
    for (day, state) in [(100, 2), (40, FLORA_STATE_BURNT), (1, 4)] {
        let p = plant(0x100, state);
        s.set_sim_day(day);
        s.simulate_existing_flora_occupant(&*p);
        assert_eq!((p.get_state(), p.get_birth_date()), (0, day.cast_signed()), "day {day}, state {state}");
    }
    assert_eq!(state_messages(&w), 3);
}

/// Behaviour: a plant on a spot scoring below its type's minimum dies and is removed from the city.
/// Why: the original sets state 4 and removes the occupant (destroy, value 0) when the score falls short.
#[test]
fn plants_on_a_bad_spot_die() {
    let _c = Clean::new();
    let _w = World::builder().bus().build();
    let (s, om) = grove(0.9, 0);
    let p = plant(0x100, 1);
    s.set_sim_day(3);
    s.simulate_existing_flora_occupant(&*p);
    assert_eq!(p.get_state(), 4);
    let occ: Rc<dyn OccupantInterface> = p.clone();
    assert_eq!(*om.removed.borrow(), vec![(addr(&occ), true, 0)]);
}

/// Behaviour: with seeding off, a type with flag 2 ignores the spot's score and only ages.
/// Why: the original skips the score test entirely when seeding is disabled and the type has flag 2.
#[test]
fn hardy_types_ignore_the_score_without_seeding() {
    let _c = Clean::new();
    let _w = World::builder().bus().build();
    let (s, om) = grove(0.9, 2);
    s.set_seeding_enabled(0);
    let p = plant(0x100, 0);
    s.set_sim_day(6);
    s.simulate_existing_flora_occupant(&*p);
    assert_eq!(p.get_state(), 1);
    assert!(om.removed.borrow().is_empty());
    s.set_seeding_enabled(1);
    s.set_sim_day(7);
    s.simulate_existing_flora_occupant(&*p);
    assert_eq!(p.get_state(), 4, "with seeding on the score counts again");
}

/// Behaviour: a plant of an unknown type is left alone.
/// Why: the original returns when the static data lookup fails.
#[test]
fn unknown_plants_are_left_alone() {
    let _c = Clean::new();
    let (s, om) = grove(0.5, 0);
    let p = plant(0x999, 1);
    s.set_sim_day(500);
    s.simulate_existing_flora_occupant(&*p);
    assert_eq!((p.get_state(), p.get_birth_date()), (1, 0));
    assert!(om.removed.borrow().is_empty());
}
