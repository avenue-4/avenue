//! Choosing a crime for a lot, what it triggers, and the crime props.

use super::tests_support::*;
use super::*;
use av_testkit::api::{
    FakeDisasterLayerInterface, FakeDisasterManagerFireInterface, FakeDisasterManagerInterface,
    FakePropManagerInterface,
};
use av_testkit::{FakeCity, FakeOccupant, FakeValue, World};
use std::cell::RefCell;

fn commit(types: Vec<CrimeType>, zone: i32, l: Lot) -> (u8, Vec<u32>) {
    let _w = World::builder().zone_manager(zones(zone)).build();
    set_crime_types(types);
    seed_random(1);
    let s = sim();
    let amount = s.add_crime_event(&lot(l));
    let ids = s.crime_events.borrow().iter().map(|e| e.crime_type).collect();
    (amount, ids)
}

/// Behaviour: the lot's zone, building and condition become one bit each. Why: the original maps zones 1-9 and conditions 0-6 through tables and shifts the two building profile values, giving 256 without a purpose.
#[test]
fn lot_bits_follow_the_original_tables() {
    let _w = World::builder().zone_manager(zones(5)).build();
    let b = sim().lot_bits(&*lot(Lot { condition: 4, building: Some((5, 2)), ..Lot::default() }));
    assert_eq!((b.zone, b.building_34, b.building_38, b.condition), (2, 2, 16, 4));
    let b = sim().lot_bits(&*lot(Lot { condition: 7, building: Some((0, 3)), ..Lot::default() }));
    assert_eq!((b.building_34, b.building_38, b.condition), (4, 256, 0x8000_0000));
    let b = sim().lot_bits(&*lot(Lot { building: None, ..Lot::default() }));
    assert_eq!((b.building_34, b.building_38), (0x8000_0000, 256));
}

/// Behaviour: unzoned land has no zone bit of its own. Why: zone 0 is outside the table so the default stays.
#[test]
fn unzoned_lots_keep_the_default_zone_bit() {
    let _w = World::builder().zone_manager(zones(0)).build();
    assert_eq!(sim().lot_bits(&*lot(Lot::default())).zone, 0x8000_0000);
}

/// Behaviour: only crimes allowed in the zone happen. Why: all four filter masks must share a bit with the lot.
#[test]
fn zone_filter_selects_the_crime() {
    let mut residential = kind(1, 10, 1.0);
    residential.zone_bits = 1;
    let mut commercial = kind(2, 20, 1.0);
    commercial.zone_bits = 2;
    assert_eq!(commit(vec![residential, commercial], 5, Lot::default()), (20, vec![2]));
}

/// Behaviour: building condition filters crimes. Why: a type whose condition mask misses the lot's condition bit is skipped.
#[test]
fn condition_filter_selects_the_crime() {
    let mut a = kind(1, 10, 1.0);
    a.condition_bits = 1;
    let mut b = kind(2, 20, 1.0);
    b.condition_bits = 4;
    assert_eq!(commit(vec![a, b], 1, Lot { condition: 4, ..Lot::default() }), (20, vec![2]));
}

/// Behaviour: when nothing matches, or nothing is defined, no crime happens. Why: the original returns 0 without creating an event.
#[test]
fn no_matching_type_means_no_crime() {
    let mut t = kind(1, 10, 1.0);
    t.zone_bits = 4;
    assert_eq!(commit(vec![t], 1, Lot::default()), (0, vec![]));
    assert_eq!(commit(Vec::new(), 1, Lot::default()), (0, vec![]));
}

/// Behaviour: the weights drive the choice, so a zero weight is never chosen over a positive one. Why: the original subtracts weights from a draw over their total until it goes negative.
#[test]
fn weights_drive_the_choice() {
    assert_eq!(commit(vec![kind(1, 10, 0.0), kind(2, 20, 5.0)], 1, Lot::default()), (20, vec![2]));
    assert_eq!(commit(vec![kind(1, 10, 5.0), kind(2, 20, 0.0)], 1, Lot::default()), (10, vec![1]));
}

/// Picks a crime among three types weighted 1, 2 and 3 (total 6) with the generator seeded to `seed`.
fn weighted_pick(seed: u32) -> (u8, Vec<u32>) {
    let _w = World::builder().zone_manager(zones(1)).build();
    set_crime_types(vec![kind(1, 10, 1.0), kind(2, 20, 2.0), kind(3, 30, 3.0)]);
    seed_random(seed);
    let s = sim();
    let amount = s.add_crime_event(&lot(Lot::default()));
    let ids = s.crime_events.borrow().iter().map(|e| e.crime_type).collect();
    (amount, ids)
}

/// Behaviour: the draw over the total of the weights selects the first, middle or last type. Why: the original draws a double in [0, 6] and subtracts weights 1, 2, 3 until it goes negative. Seeds 17, 1 and 5 draw 0.53, 1.97 and 5.88, which land in the first, second and third type.
#[test]
fn weighted_draw_picks_each_of_three_types() {
    assert_eq!(weighted_pick(17), (10, vec![1]));
    assert_eq!(weighted_pick(1), (20, vec![2]));
    assert_eq!(weighted_pick(5), (30, vec![3]));
}

/// Behaviour: a seed holds for the thread that set it, whatever another thread seeds meanwhile.
/// Why: the simulation draws on the game thread only; the unit tests seed and draw in parallel
/// threads of one process, and a generator shared between them made the edge-draw tests pick
/// another type at random (B0612). Seed 17 draws 0.53 over the weights 1, 2, 3 (first type, 10);
/// seed 5 would draw 5.88 (third type, 30).
#[test]
fn another_threads_seed_does_not_move_this_threads_draw() {
    let _w = World::builder().zone_manager(zones(1)).build();
    set_crime_types(vec![kind(1, 10, 1.0), kind(2, 20, 2.0), kind(3, 30, 3.0)]);
    seed_random(17);
    std::thread::spawn(|| seed_random(5)).join().unwrap();
    let s = sim();
    assert_eq!(s.add_crime_event(&lot(Lot::default())), 10);
}

/// Behaviour: a draw landing exactly on a weight edge belongs to the next type. Why: the original keeps going while the remainder is not negative, so a float draw of exactly 1.0 (seed 297568369) leaves 0 after the first weight and picks the second type, while the float just below 1.0 (seed 287497611) picks the first.
#[test]
fn draw_on_the_first_edge_goes_to_the_next_type() {
    assert_eq!(weighted_pick(297_568_369), (20, vec![2]));
    assert_eq!(weighted_pick(287_497_611), (10, vec![1]));
}

/// Behaviour: the same holds at the second edge, where the cumulative weight is 3. Why: a float draw of exactly 3.0 (seed 10620717) leaves 0 after the first two weights and picks the third type, while the float just below 3.0 (seed 76004595) picks the second.
#[test]
fn draw_on_the_second_edge_goes_to_the_next_type() {
    assert_eq!(weighted_pick(10_620_717), (30, vec![3]));
    assert_eq!(weighted_pick(76_004_595), (20, vec![2]));
}

/// Behaviour: each crime is announced on the message bus. Why: the original posts message 0x0a159d95 for the new event.
#[test]
fn each_crime_is_announced() {
    let w = World::builder().zone_manager(zones(1)).bus().build();
    set_crime_types(vec![kind(9, 10, 1.0)]);
    let s = sim();
    *s.ms2.borrow_mut() = Some(w.ms2());
    s.add_crime_event(&lot(Lot::default()));
    assert_eq!(w.sent().iter().filter(|m| m.id == 0x0a15_9d95).count(), 1);
}

#[derive(Default)]
struct Fires(RefCell<Vec<u32>>);
impl Object for Fires {}
impl FakeDisasterManagerFireInterface for Fires {
    fn ignite_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        assert!(occupant.is_some());
        self.0.borrow_mut().push(0);
        true
    }
    fn set_cause(&self, cause: u32) -> i32 {
        self.0.borrow_mut().push(cause);
        0
    }
}
struct Manager(Rc<Fires>);
impl Object for Manager {}
impl FakeDisasterManagerInterface for Manager {
    fn as_fire_manager(&self) -> Option<Rc<dyn DisasterManagerFireInterface>> {
        Some(self.0.clone())
    }
}
struct Layer(Rc<Fires>);
impl Object for Layer {}
impl FakeDisasterLayerInterface for Layer {
    fn get_disaster_manager(&self, id: u32) -> Option<Rc<dyn DisasterManagerInterface>> {
        assert_eq!(id, 0x621c_da33);
        Some(Rc::new(Manager(self.0.clone())))
    }
}

/// Behaviour: arson sets the building on fire with the crime cause. Why: for a type with the fire flag the original ignites the lot's building and sets fire cause 2.
#[test]
fn arson_ignites_the_building() {
    let fires = Rc::new(Fires::default());
    let city = FakeCity::new().with_disaster_layer(Rc::new(Layer(fires.clone()))).rc();
    let _w = World::builder().city(city).zone_manager(zones(1)).build();
    let mut t = kind(3, 10, 1.0);
    t.starts_fire = 1;
    set_crime_types(vec![t]);
    sim().add_crime_event(&lot(Lot::default()));
    assert_eq!(*fires.0.borrow(), vec![0, 2]);
}

struct Props;
impl Object for Props {}
impl FakePropManagerInterface for Props {
    fn get_prop_profile(&self, id: u32) -> PropOccupant_PropProfile {
        PropOccupant_PropProfile { prop_m1968675627: if id < 100 { 0 } else { id / 100 }, ..Default::default() }
    }
}

fn select(candidates: &[u32], events: &[(u32, bool)], x: i32) -> u32 {
    let l = lot(Lot::default());
    let _w = World::builder().prop_manager(Rc::new(Props)).lot_manager(Rc::new(Lots(Some(l.clone())))).build();
    seed_random(1);
    let s = sim();
    for &(ty, here) in events {
        let at = if here { l.clone() } else { lot(Lot::default()) };
        s.crime_events.borrow_mut().push(CrimeEvent { lot: Some(at), crime_type: ty, ..CrimeEvent::default() });
    }
    PropRequester::select_prop(&*s, candidates, x, 0)
}

/// Behaviour: a lot shows the prop of a crime committed on it. Why: the original prefers props whose crime type matches an event on that lot over generic props.
#[test]
fn crime_props_show_where_the_crime_happened() {
    assert_eq!(select(&[5, 200, 300], &[(2, true)], 0), 200);
}

/// Behaviour: otherwise only generic props are used. Why: a typed prop with no event on this lot is left out, even if the same crime happened elsewhere.
#[test]
fn other_lots_crimes_do_not_count() {
    assert_eq!(select(&[200, 5], &[(2, false)], 0), 5);
    assert_eq!(select(&[200, 300], &[], 0), 0);
    assert_eq!(select(&[], &[(2, true)], 0), 0);
}

/// Behaviour: each filter byte selects one bit; a zero byte means everything. Why: the original ORs 1 << (byte - 1) and stores -1 on a zero byte.
#[test]
fn filter_bytes_become_bit_masks() {
    let mut m = 99;
    parse_filter_data(&[1, 3], &mut m);
    assert_eq!(m, 0b101);
    parse_filter_data(&[2, 0, 5], &mut m);
    assert_eq!(m, u32::MAX);
    parse_filter_data(&[], &mut m);
    assert_eq!(m, 0);
}

/// Behaviour: only the right occupants count as crime props and crime sims. Why: the original checks the occupant type, then the crime property for props and group 0x4102 for sims.
#[test]
fn occupant_filters_check_type_and_marker() {
    let prop = FakeOccupant::at_cell(0xa823_821e, 0, 0);
    let f = CrimePropOccupantFilter::new();
    assert!(!f.is_occupant_included(Some(&prop.occupant())));
    prop.holder.set(0x8aa8_64d5, FakeValue::Uint32(1));
    assert!(f.is_occupant_included(Some(&prop.occupant())));
    let walker = FakeOccupant::at_cell(0x496e_5783, 0, 0);
    let s = CrimeSimOccupantFilter::new();
    assert!(!s.is_occupant_included(Some(&walker.occupant())));
    let walker = walker.in_groups(&[0x4102]);
    assert!(s.is_occupant_included(Some(&walker.occupant())));
    assert!(!s.is_occupant_included(Some(&prop.occupant())));
}
