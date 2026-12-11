//! Tracking inserted and removed prop occupants, signs and signposts.
use super::tests_support::*;
use super::*;
use ::av_lib::property::PropertyHelp;
use av_testkit::World;
use av_testkit::api::{FakeOccupantManagerInterface, FakeTerrainInterface, FakeTerrainMapInterface};
use framework::message2::make;
use std::cell::Cell;

fn insert(d: &PropDeveloper, p: &Rc<Prop>) {
    d.handle_insert_occupant(&*p.occ());
}

fn powered(cells: &[(i32, i32)]) -> Rc<PropDeveloper> {
    let d = developer();
    *d.power_sim.borrow_mut() = Some(Power::of(cells));
    d
}

fn lamp(state: u32) -> Rc<Prop> {
    let p = Prop::at(24.0, 8.0);
    p.state.set(state);
    PropertyHelp::set_property_value_uint8(p.props(), PROP_NIGHT_LIGHT, 1);
    p
}

/// Behaviour: a lamp built by day starts dark. Why: the original sets state 0 when it is not night and the lamp differs.
#[test]
fn a_lamp_built_by_day_is_dark() {
    let d = powered(&[(1, 0)]);
    let p = lamp(1);
    insert(&d, &p);
    assert_eq!(p.state.get(), 0);
    assert_eq!(d.night_light_props.borrow().len(), 1);
}

/// Behaviour: a lamp built at night lights only on a powered cell. Why: the original asks the power simulator for the cell at the position divided by 16.
#[test]
fn a_lamp_built_at_night_needs_power() {
    for (cells, want) in [(vec![(1, 0)], 1), (vec![], 0)] {
        let d = powered(&cells);
        d.put_is_night(true);
        let p = lamp(0);
        insert(&d, &p);
        assert_eq!(p.state.get(), want);
    }
}

/// Behaviour: props marked to be ignored are not tracked at all. Why: the original returns when the holder has the ignore property.
#[test]
fn ignored_occupants_are_not_tracked() {
    let d = developer();
    let p = lamp(1);
    PropertyHelp::set_property_value_bool(p.props(), PROP_IGNORE_OCCUPANT, true);
    insert(&d, &p);
    assert!(d.night_light_props.borrow().is_empty());
    assert_eq!(p.state.get(), 1);
}

/// Behaviour: a conditional prop starts enabled with every missing condition already met. Why: the original sets state 1, chance 100 and each absent timer bit to true.
#[test]
fn absent_conditions_count_as_met() {
    let d = developer();
    let p = Prop::new();
    PropertyHelp::set_property_value_bool(p.props(), PROP_POWER_DEPENDENT, false);
    insert(&d, &p);
    assert_eq!((p.state.get(), p.chance.get()), (1, Some(100)));
    assert_eq!(*p.timers.borrow(), vec![(4, true), (1, true), (2, true), (8, true)]);
    assert!(d.power_dependent_props.borrow().is_empty());
}

/// Behaviour: a prop with a time window and a spawn chance is registered for the clock. Why: the original stores the range when the two times differ.
#[test]
fn a_time_window_is_registered() {
    let d = developer();
    let p = Prop::new();
    PropertyHelp::set_property_value_float32_array(p.props(), PROP_TIME_OF_DAY, &[6.0, 18.0]);
    PropertyHelp::set_property_value_uint8(p.props(), PROP_RANDOM_CHANCE, 40);
    insert(&d, &p);
    assert_eq!((p.time_range.get(), p.chance.get()), (Some((6.0, 18.0)), Some(40)));
    assert_eq!(d.time_of_day_props.borrow().len(), 1);
    assert!(!p.timers.borrow().iter().any(|t| t.0 == 1));
}

/// Behaviour: a window with equal times is no window. Why: the original skips registration and sets no time bit.
#[test]
fn an_empty_time_window_is_not_registered() {
    let d = developer();
    let p = Prop::new();
    PropertyHelp::set_property_value_float32_array(p.props(), PROP_TIME_OF_DAY, &[6.0, 6.0]);
    insert(&d, &p);
    assert!(d.time_of_day_props.borrow().is_empty());
    assert_eq!(p.time_range.get(), None);
}

/// Behaviour: a seasonal prop gets its start date, duration, month and day. Why: the original reads the two month/day bytes and defaults the duration to 1.
#[test]
fn a_seasonal_prop_gets_its_date_range() {
    let d = developer();
    let p = Prop::new();
    PropertyHelp::set_property_value_uint32(p.props(), PROP_SIM_DATE, 2000);
    insert(&d, &p);
    assert_eq!(p.date_range.get(), Some((2000, 1, 0, 0)));
    let q = Prop::new();
    PropertyHelp::set_property_value_uint32(q.props(), PROP_SIM_DATE, 2000);
    PropertyHelp::set_property_value_uint32(q.props(), PROP_SIM_DATE_DURATION, 30);
    PropertyHelp::set_property_value_uint8_array(q.props(), PROP_SIM_DATE_FLAGS, &[12, 20]);
    insert(&d, &q);
    assert_eq!(q.date_range.get(), Some((2000, 30, 12, 20)));
    assert_eq!(d.sim_date_props.borrow().len(), 2);
}

/// Behaviour: a power dependent prop learns at once whether its cell is powered. Why: the original sets timer bit 8 from the power simulator and lists the prop.
#[test]
fn a_power_dependent_prop_reads_the_power() {
    let d = powered(&[]);
    let p = Prop::new();
    PropertyHelp::set_property_value_bool(p.props(), PROP_POWER_DEPENDENT, true);
    insert(&d, &p);
    assert!(p.timers.borrow().contains(&(8, false)));
    assert_eq!(d.power_dependent_props.borrow().len(), 1);
}

fn same(list: &[PropOccupantRef], want: &[&Rc<Prop>]) -> bool {
    list.len() == want.len() && list.iter().zip(want).all(|(a, b)| same_prop(a, &b.face()))
}

/// Behaviour: removing a conditional prop takes it off its lists. Why: the original swaps the last entry into the hole.
#[test]
fn removal_swaps_the_last_prop_into_place() {
    let d = developer();
    let p: Vec<_> = (0..3)
        .map(|_| {
            let p = Prop::new();
            PropertyHelp::set_property_value_uint32(p.props(), PROP_SIM_DATE, 1);
            insert(&d, &p);
            p
        })
        .collect();
    d.handle_remove_occupant(&*p[0].occ());
    assert!(same(&d.sim_date_props.borrow(), &[&p[2], &p[1]]));
}

/// Behaviour: removing a lamp keeps the order of the other lamps. Why: the original erases from the lamp vector, shifting the rest down.
#[test]
fn removing_a_lamp_keeps_the_order() {
    let d = powered(&[]);
    let p = [lamp(0), lamp(0), lamp(0)];
    for p in &p {
        insert(&d, p);
    }
    d.handle_remove_occupant(&*p[0].occ());
    let left: Vec<PropOccupantRef> = d.night_light_props.borrow().iter().flatten().cloned().collect();
    assert!(same(&left, &[&p[1], &p[2]]));
}

fn sign(prop_type: u32, x: f32, z: f32) -> Rc<Prop> {
    let p = Prop::at(x, z);
    p.kind.set(prop_type);
    p
}

/// Behaviour: signposts and street labels are tracked for the visibility switch until removed. Why: the original lists props of those two types and removes them again.
#[test]
fn signs_and_labels_are_tracked() {
    let d = developer();
    let post = sign(PROP_TYPE_SIGNPOST, 0.0, 0.0);
    let label = sign(PROP_TYPE_NETWORK_LABEL, 0.0, 0.0);
    insert(&d, &post);
    insert(&d, &label);
    insert(&d, &Prop::new());
    assert_eq!(d.sign_label_props.borrow().len(), 2);
    d.handle_remove_occupant(&*post.occ());
    assert!(same(&d.sign_label_props.borrow(), &[&label]));
}

/// Behaviour: an inserted-prop notification starts tracking the prop. Why: the original handles the insert message only for the prop kind.
#[test]
fn insert_notification_tracks_props_only() {
    let d = developer();
    let p = sign(PROP_TYPE_SIGNPOST, 0.0, 0.0);
    for (kind, want) in [(OCCUPANT_KIND_NETWORK, 0), (OCCUPANT_KIND_PROP, 1)] {
        d.do_message(&make::<av_iface::msg::OccupantInserted>(&av_iface::msg::OccupantInserted {
            occupant_ptr: 0,
            occupant: Some(p.occ()),
            flag4: false,
            occupant_type: kind.trunc::<u32>(),
            data: 0,
        }));
        assert_eq!(d.sign_label_props.borrow().len(), want);
    }
}

/// Behaviour: demolishing a street removes the labels standing on its cell, but not signposts or other cells' labels. Why: the original compares each label's cell with the street's first cell.
#[test]
fn removing_a_street_removes_its_labels() {
    let props = Rc::new(Props::default());
    let _w = World::builder().city(City::of(64)).prop_manager(props.clone()).build();
    let here = sign(PROP_TYPE_NETWORK_LABEL, 20.0, 36.0);
    let there = sign(PROP_TYPE_NETWORK_LABEL, 40.0, 36.0);
    let post = sign(PROP_TYPE_SIGNPOST, 20.0, 36.0);
    let d = developer();
    d.sign_label_props.borrow_mut().extend([here.face(), there.face(), post.face()]);
    d.handle_remove_network_occupant(&*Prop::at(17.0, 33.0).occ());
    assert!(props.was_removed(&here));
    assert!(!props.was_removed(&there) && !props.was_removed(&post));
}

struct Ground;
impl Object for Ground {}
impl FakeTerrainMapInterface for Ground {
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        10.0
    }
    fn get_water_level_xz(&self, x: f32, _z: f32) -> f32 {
        if x > 100.0 { 12.0 } else { 0.0 }
    }
}
impl FakeTerrainInterface for Ground {}

#[derive(Default)]
struct Mover(Cell<u32>);
impl Object for Mover {}
impl FakeOccupantManagerInterface for Mover {
    fn move_occupant(&self, _occupant: Option<&Rc<dyn OccupantInterface>>, _post_message: bool) -> bool {
        self.0.set(self.0.get() + 1);
        true
    }
}

/// Behaviour: signposts follow edited terrain and float on water. Why: the original moves a signpost to the higher of ground and water when it is more than 0.01 off.
#[test]
fn signposts_follow_the_ground_or_water() {
    let mover = Rc::new(Mover::default());
    let _w = World::builder().terrain(Rc::new(Ground)).occupant_manager(mover.clone()).build();
    let dry = sign(PROP_TYPE_SIGNPOST, 0.0, 0.0);
    let wet = sign(PROP_TYPE_SIGNPOST, 200.0, 0.0);
    let close = sign(PROP_TYPE_SIGNPOST, 0.0, 0.0);
    close.position.set([0.0, 10.005, 0.0]);
    let label = sign(PROP_TYPE_NETWORK_LABEL, 0.0, 0.0);
    let d = developer();
    d.sign_label_props.borrow_mut().extend([dry.face(), wet.face(), close.face(), label.face()]);
    d.update_signpost_heights(&GridRect::<f32>::default());
    let y = |p: &Rc<Prop>| p.position.get()[1];
    assert_eq!((y(&dry), y(&wet), y(&close), y(&label)), (10.0, 12.0, 10.005, 0.0));
    assert_eq!(mover.0.get(), 2);
}
