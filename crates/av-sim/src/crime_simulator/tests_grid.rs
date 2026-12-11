//! The crime grid: crimes being added, decay, the average, the hotspot and police effects.

use super::tests_support::*;
use super::*;
use ::av_lib::property::Property;
use av_testkit::{FakeCity, FakeOccupant, FakeValue, Msg, World};

/// Behaviour: last month's crime fades. Why: the original multiplies each non-zero cell by the decay, truncates it, and re-reads the hotspot value from the grid.
#[test]
fn decay_truncates_and_refreshes_the_hotspot() {
    let s = sim();
    let g = crime_grid(&s);
    put(&g, 0, 0, 100);
    put(&g, 1, 0, 1);
    put(&g, 2, 3, 255);
    s.put_hotspot_x(2);
    s.put_hotspot_z(3);
    s.put_hotspot_value(255);
    s.decay_crime_grid();
    assert_eq!((get(&g, 0, 0), get(&g, 1, 0), get(&g, 2, 3)), (50, 0, 127));
    assert_eq!(s.hotspot_value(), 127);
}

/// Behaviour: a zero decay wipes all crime. Why: every cell becomes the truncated product.
#[test]
fn zero_decay_wipes_the_grid() {
    let s = sim();
    let g = crime_grid(&s);
    put(&g, 3, 3, 200);
    s.put_decay(0.0);
    s.decay_crime_grid();
    assert_eq!(get(&g, 3, 3), 0);
}

fn draw(
    rect: GridRect<i32>,
    types: Vec<CrimeType>,
    power: u8,
    effect: u8,
    chance: &[(f32, f32)],
    n: i32,
) -> (i32, Rc<CrimeSimulator>) {
    let _w = World::builder()
        .lot_manager(Rc::new(Lots(Some(lot(Lot { rect, ..Lot::default() })))))
        .zone_manager(zones(1))
        .build();
    set_crime_types(types);
    seed_random(1);
    let s = sim();
    *s.crime_effect_grid.borrow_mut() = Some(grid::<u8>(2, 8, effect));
    *s.police_simulator.borrow_mut() = Some(police(power, 0, 0));
    *s.police_curve.borrow_mut() = curve(chance);
    let added = s.add_crimes(n);
    (added, s)
}

const LOT: GridRect<i32> = GridRect { x1: 2, y1: 4, x2: 3, y2: 5 };

/// Behaviour: each crime raises the tract under the lot and marks the hotspot. Why: the original adds the type's amount to the tracts of the lot rectangle and remembers a strictly higher value.
#[test]
fn crimes_pile_up_on_the_lot_tract() {
    let (n, s) = draw(LOT, vec![kind(1, 64, 1.0)], 0, 0, &[(0.0, 0.0)], 2);
    assert_eq!(n, 2);
    assert_eq!(get(&crime_grid(&s), 1, 2), 128);
    assert_eq!((s.hotspot_x(), s.hotspot_z(), s.hotspot_value()), (1, 2, 128));
    assert_eq!(s.crime_events.borrow().len(), 2);
}

/// Behaviour: crime saturates at 255. Why: the original caps each sum at 255.
#[test]
fn crime_cells_saturate_at_255() {
    let (n, s) = draw(LOT, vec![kind(1, 100, 1.0)], 0, 0, &[(0.0, 0.0)], 4);
    assert_eq!((n, get(&crime_grid(&s), 1, 2), s.hotspot_value()), (4, 255, 255));
}

/// Behaviour: a big lot spreads its crime to every tract; the first one stays the hotspot. Why: the original loops over the shifted rectangle and replaces the hotspot only for a strictly higher value.
#[test]
fn big_lots_spread_crime_over_their_tracts() {
    let rect = GridRect { x1: 2, y1: 2, x2: 5, y2: 5 };
    let (_, s) = draw(rect, vec![kind(1, 10, 1.0)], 0, 0, &[(0.0, 0.0)], 1);
    let g = crime_grid(&s);
    for (x, z) in [(1, 1), (2, 1), (1, 2), (2, 2)] {
        assert_eq!(get(&g, x, z), 10);
    }
    assert_eq!(get(&g, 0, 0), 0);
    assert_eq!((s.hotspot_x(), s.hotspot_z()), (1, 1));
}

/// Behaviour: strong police coverage prevents crime. Why: the original skips the crime when the police curve value is above a uniform draw below 1.
#[test]
fn certain_deterrence_prevents_all_crime() {
    let (n, s) = draw(LOT, vec![kind(1, 64, 1.0)], 200, 0, &[(0.0, 1.0)], 20);
    assert_eq!((n, s.crime_events.borrow().len()), (0, 0));
}

/// Behaviour: occupant crime effects weaken police coverage. Why: the original evaluates the curve at police minus effect, each averaged over the lot.
#[test]
fn crime_effects_subtract_from_police_coverage() {
    let step = [(49.0, 0.0), (50.0, 1.0)];
    assert_eq!(draw(LOT, vec![kind(1, 1, 1.0)], 80, 10, &step, 10).0, 0);
    assert_eq!(draw(LOT, vec![kind(1, 1, 1.0)], 80, 40, &step, 10).0, 10);
}

/// Behaviour: a crime type with no amount leaves the grid alone and is not counted. Why: the original counts a crime only when the event returns a non-zero amount.
#[test]
fn harmless_crimes_are_not_counted() {
    let (n, s) = draw(LOT, vec![kind(1, 0, 1.0)], 0, 0, &[(0.0, 0.0)], 3);
    assert_eq!((n, s.crime_events.borrow().len(), get(&crime_grid(&s), 1, 2)), (0, 3, 0));
}

/// Behaviour: a city without lots has no crime. Why: the original skips a draw that finds no lot.
#[test]
fn no_lot_means_no_crime() {
    let _w = World::builder().lot_manager(Rc::new(Lots(None))).build();
    assert_eq!(sim().add_crimes(10), 0);
}

/// Behaviour: the city average covers only zoned tracts. Why: the original asks the zone at each tract's first cell and divides the sum over zoned ones.
#[test]
fn average_counts_only_zoned_tracts() {
    let _w = World::builder().zone_manager(Rc::new(Zones { zone: 1, zoned: vec![(0, 0), (2, 6)] })).build();
    let s = sim();
    let g = crime_grid(&s);
    put(&g, 0, 0, 10);
    put(&g, 1, 3, 21);
    put(&g, 3, 3, 200);
    s.compute_average_crime();
    assert_eq!(s.average_crime(), 15.5);
    assert_eq!(CrimeSimulatorInterface::get_average_crime(&*s), 15);
}

/// Behaviour: with nothing zoned the average reads as 0. Why: the original divides zero by zero and keeps the low byte of the integer conversion.
#[test]
fn average_of_an_unzoned_city_reads_zero() {
    let _w = World::builder().zone_manager(zones(0)).build();
    let s = sim();
    s.compute_average_crime();
    assert_eq!(CrimeSimulatorInterface::get_average_crime(&*s), 0);
}

/// Behaviour: the hotspot is reported in city cells, or not at all without crime. Why: the original returns false for a value of 0 and scales the tract by the tract size.
#[test]
fn hotspot_is_reported_in_city_cells() {
    let s = sim();
    let (mut v, mut x, mut z) = (9u8, 9, 9);
    assert!(!CrimeSimulatorInterface::get_crime_hotspot(&*s, Some(&mut v), Some(&mut x), Some(&mut z)));
    assert_eq!((v, x, z), (9, 9, 9));
    s.put_hotspot_x(3);
    s.put_hotspot_z(1);
    s.put_hotspot_value(200);
    assert!(CrimeSimulatorInterface::get_crime_hotspot(&*s, Some(&mut v), Some(&mut x), Some(&mut z)));
    assert_eq!((v, x, z), (200, 6, 2));
    assert!(CrimeSimulatorInterface::get_crime_hotspot(&*s, None, None, None));
}

/// Behaviour: the prop share follows the local crime level. Why: the original averages the rectangle of width x2 - x1, scales by 1/255, applies the share curve and rounds to nearest even.
#[test]
fn requested_prop_share_follows_local_crime() {
    let s = sim();
    let g = crime_grid(&s);
    put(&g, 0, 0, 255);
    put(&g, 1, 1, 51);
    *s.curve_128.borrow_mut() = curve(&[(0.0, 0.0), (1.0, 10.0)]);
    let share = |x1, y1| PropRequester::get_requested_share(&*s, &GridRect { x1, y1, x2: x1 + 2, y2: y1 + 2 });
    assert_eq!((share(0, 0), share(2, 2), share(4, 4)), (10, 2, 0));
}

fn effect(o: &Rc<FakeOccupant>, value: u8, radius: u8) {
    let p = Property::new(PROP_CRIME_EFFECT);
    p.get_property_value_mut().set_uint8_values(&[value, radius]);
    let p: Rc<dyn PropertyInterface> = p.into_rc();
    PropertyHolderInterface::add_property(&*o.holder, Some(&p), true);
}

fn total(s: &CrimeSimulator) -> u32 {
    let g = s.crime_effect_grid.borrow().clone().unwrap();
    let mut t = 0;
    for x in 0..4 {
        for z in 0..4 {
            t += u32::from(get(&g, x, z));
        }
    }
    t
}

/// Behaviour: an occupant's crime effect appears when built and disappears when removed. Why: the original adds a radius effect of the first byte at its tract, negated on removal.
#[test]
fn occupant_crime_effect_is_reversible() {
    let s = sim();
    let o = FakeOccupant::at_cell(1, 3, 3);
    effect(&o, 40, 4);
    s.do_occupant_changed(&o.occupant(), true);
    assert!(get(&s.crime_effect_grid.borrow().clone().unwrap(), 1, 1) > 0);
    s.do_occupant_changed(&o.occupant(), false);
    assert_eq!(total(&s), 0);
}

/// Behaviour: occupants without the crime property change nothing. Why: the original returns early without it.
#[test]
fn occupant_without_crime_property_has_no_effect() {
    let s = sim();
    let o = FakeOccupant::at_cell(1, 3, 3);
    s.do_occupant_changed(&o.occupant(), true);
    assert_eq!(total(&s), 0);
}

/// Behaviour: the insert message applies the effect unless the occupant is flagged out. Why: the original ignores holders with property 0x029244db.
#[test]
fn insert_message_skips_flagged_occupants() {
    let s = sim();
    let o = FakeOccupant::at_cell(1, 3, 3);
    effect(&o, 40, 4);
    o.holder.set(PROP_NO_CRIME_EFFECT, FakeValue::Bool(true));
    let _ = o.occupant();
    let insert = (-1_712_385_726_i32).cast_unsigned();
    assert!(MessageTarget2Interface::do_message(&*s, &Msg::new().unknown(o.clone()).message(insert)));
    assert_eq!(total(&s), 0);
    PropertyHolderInterface::remove_property(&*o.holder, PROP_NO_CRIME_EFFECT, true);
    MessageTarget2Interface::do_message(&*s, &Msg::new().unknown(o.clone()).message(insert));
    assert!(total(&s) > 0);
}

/// Behaviour: incidents are listed at their lot's center cell. Why: the original converts the lot center to a city cell and copies the type, key and visual flag; events without a lot stay blank.
#[test]
fn incidents_are_listed_at_the_lot_center() {
    let _w = World::builder().city(FakeCity::new().with_size(256.0, 256.0).rc()).build();
    let s = sim();
    let mut out = Vec::new();
    assert!(!CrimeSimulatorInterface::get_crime_incident_array(&*s, &mut out));
    let key = PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 };
    s.crime_events.borrow_mut().push(CrimeEvent {
        lot: Some(lot(Lot::default())),
        crime_type: 77,
        key,
        ..CrimeEvent::default()
    });
    s.crime_events.borrow_mut().push(CrimeEvent { crime_type: 78, ..CrimeEvent::default() });
    assert!(CrimeSimulatorInterface::get_crime_incident_array(&*s, &mut out));
    assert_eq!(out.len(), 2);
    assert_eq!((out[0].cell_x, out[0].cell_z, out[0].record_value_8), (5, 2, 77));
    assert_eq!((out[0].record_value_10, out[0].record_value_14, out[0].record_value_18, out[0].byte_c), (1, 2, 3, 0));
    assert_eq!(out[1], CrimeSimulatorCrimeIncident::default());
}

/// Behaviour: visuals are marked per incident and bad indices are refused. Why: the original checks the index against the event count.
#[test]
fn visuals_flag_is_per_incident() {
    let s = sim();
    s.crime_events.borrow_mut().push(CrimeEvent::default());
    s.crime_events.borrow_mut().push(CrimeEvent::default());
    assert!(CrimeSimulatorInterface::set_visuals_created(&*s, 1, true));
    assert!(!CrimeSimulatorInterface::get_visuals_created(&*s, 0));
    assert!(CrimeSimulatorInterface::get_visuals_created(&*s, 1));
    assert!(!CrimeSimulatorInterface::set_visuals_created(&*s, 2, true));
    assert!(!CrimeSimulatorInterface::get_visuals_created(&*s, 2));
}
