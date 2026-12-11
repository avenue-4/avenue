//! Night lights, power changes, lot state props and the notifications that drive them.
use super::tests_support::*;
use super::*;
use ::av_lib::property::PropertyHelp;
use av_testkit::{Msg, World};

fn night_developer(props: &[Rc<Prop>], powered: &[(i32, i32)]) -> Rc<PropDeveloper> {
    let d = developer();
    d.night_light_props.borrow_mut().extend(props.iter().map(|p| Some(p.face())));
    *d.power_sim.borrow_mut() = Some(Power::of(powered));
    d
}

fn city_world() -> World {
    World::builder().city(City::of(64)).build()
}

fn two() -> [Rc<Prop>; 2] {
    [Prop::at(8.0, 8.0), Prop::at(40.0, 8.0)]
}

/// Behaviour: at nightfall only lights standing on powered cells turn on. Why: the original sets each light's state to whether its cell is powered.
#[test]
fn switching_to_night_lights_only_powered_cells() {
    let _w = city_world();
    let p = two();
    let d = night_developer(&p, &[(2, 0)]);
    p[0].state.set(1);
    d.put_batch_mode(1);
    d.put_batch_start_index(7);
    d.switch_night_change_props(1);
    assert_eq!((p[0].state.get(), p[1].state.get()), (0, 1));
    assert_eq!((d.batch_mode(), d.batch_start_index()), (0, 0));
}

/// Behaviour: at daybreak every light goes out, and dead entries are dropped. Why: the original writes the argument to each light and erases null entries.
#[test]
fn switching_to_day_turns_every_light_off() {
    let _w = city_world();
    let p = two();
    for p in &p {
        p.state.set(1);
    }
    let d = night_developer(&p, &[(0, 0), (2, 0)]);
    d.night_light_props.borrow_mut().insert(1, None);
    d.switch_night_change_props(0);
    assert_eq!((p[0].state.get(), p[1].state.get()), (0, 0));
    assert_eq!(d.night_light_props.borrow().len(), 2);
}

fn nine() -> Vec<Rc<Prop>> {
    (0..9).map(|_| Prop::new()).collect()
}

/// Behaviour: dusk and dawn switch the lights in eight batches. Why: the original sets the night flag, the pass mode (1 dusk, 2 dawn) and a batch of the count divided by 8 rounded up.
#[test]
fn dusk_and_dawn_start_a_batched_pass() {
    for (n, batch) in [(0, 0), (8, 1), (9, 2)] {
        let p = nine();
        let d = night_developer(&p[..n], &[]);
        d.put_batch_start_index(3);
        d.do_message(&Msg::new().message(0xc9da_96e9));
        assert!(d.is_night());
        assert_eq!((d.batch_mode(), d.batch_size(), d.batch_start_index()), (1, batch, 0), "{n}");
        d.do_message(&Msg::new().message(0xc9da_96e8));
        assert!(!d.is_night());
        assert_eq!(d.batch_mode(), 2);
    }
}

/// Behaviour: a batch runs only after more than 200 ms of animation time. Why: the original accumulates the ticks and acts once they exceed 200.
#[test]
fn a_batch_waits_for_enough_time() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    let _w = city_world();
    let p = two();
    let d = night_developer(&p, &[(0, 0), (2, 0)]);
    d.put_batch_mode(1);
    d.put_batch_size(1);
    d.do_animation_tick(200);
    assert_eq!(d.batch_start_index(), 0);
    d.do_animation_tick(1);
    assert_eq!((d.batch_start_index(), d.tick_accumulator()), (1, 0));
}

/// Behaviour: in deterministic mode, after nightfall while the sim is paused, the very next animation tick lights a batch of
/// powered night lights, and a night light built afterwards comes up lit. Why: the original runs one batch on each paused
/// frame after NightStarted (its paused frames last longer than the 200 ms threshold: the 1y round trip lights two batches of
/// 122 in two frames); deterministic mode cannot use frame time, so it runs one batch per tick.
#[test]
fn deterministic_paused_night_lights_a_batch_per_tick() {
    let _det = framework::clock::deterministic_on_this_thread(true);
    let _w = city_world();
    let p = two();
    let d = night_developer(&p, &[(0, 0), (2, 0)]);
    d.do_message(&Msg::new().message(0xc9da_96e9));
    // The smallest tick the animation tick manager sends: 2000 microseconds.
    assert!(d.do_message(&Msg::new().data(2, 2000).message(0x86ad_10ee)));
    assert_eq!(p.iter().filter(|p| p.state.get() == 1).count(), 1);
    assert_eq!(d.batch_start_index(), 1);
    let lamp = Prop::at(40.0, 8.0);
    PropertyHelp::set_property_value_uint8(lamp.props(), PROP_NIGHT_LIGHT, 1);
    d.handle_insert_occupant(&*lamp.occ());
    assert_eq!(lamp.state.get(), 1);
}

/// Behaviour: the pass ends once a batch reaches past the last light. Why: the original clears the mode when the batch end exceeds the count.
#[test]
fn the_pass_ends_after_the_last_batch() {
    let _w = city_world();
    let p = two();
    let d = night_developer(&p, &[(0, 0), (2, 0)]);
    d.put_batch_mode(1);
    d.put_batch_size(1);
    d.do_animation_tick(201);
    d.do_animation_tick(201);
    assert_eq!(d.batch_mode(), 1);
    d.do_animation_tick(201);
    assert_eq!(d.batch_mode(), 0);
    assert_eq!((p[0].state.get(), p[1].state.get()), (1, 1));
}

/// Behaviour: the dawn pass turns lights off whatever the power. Why: the original writes state 0 when the mode is not the dusk mode.
#[test]
fn the_dawn_pass_turns_lights_off() {
    let _w = city_world();
    let p = two();
    for p in &p {
        p.state.set(1);
    }
    let d = night_developer(&p, &[(0, 0), (2, 0)]);
    d.put_batch_mode(2);
    d.put_batch_size(2);
    d.do_animation_tick(500);
    assert_eq!((p[0].state.get(), p[1].state.get()), (0, 0));
}

/// Behaviour: animation ticks are refused while no pass is running, and arrive in microseconds. Why: the original returns false in mode 0 and divides the message value by 1000.
#[test]
fn animation_message_needs_a_running_pass() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    let d = developer();
    let tick = Msg::new().data(2, 150_000).message(0x86ad_10ee);
    assert!(!d.do_message(&tick));
    let _w = city_world();
    d.put_batch_mode(1);
    assert!(d.do_message(&tick));
    assert_eq!(d.tick_accumulator(), 150);
}

fn street_light(state: u32) -> Rc<Prop> {
    let p = Prop::at(8.0, 8.0);
    p.state.set(state);
    PropertyHelp::set_property_value_uint8(p.props(), PROP_NIGHT_LIGHT, 1);
    p
}

fn power_change(state: u32, powered: bool, night: bool) -> u32 {
    let _w = city_world();
    let p = street_light(state);
    let props = Rc::new(Props::default());
    props.streets.borrow_mut().push(p.clone());
    let d = developer();
    *d.prop_manager.borrow_mut() = Some(props);
    *d.power_sim.borrow_mut() = Some(Power::of(if powered { &[(0, 0)] } else { &[] }));
    d.put_is_night(night);
    d.do_power_changed(&GridRect { x1: 0, y1: 0, x2: 3, y2: 3 });
    p.state.get()
}

/// Behaviour: a street light goes out when its cell loses power. Why: the original turns a lit light off when the cell is not powered.
#[test]
fn losing_power_darkens_street_lights() {
    assert_eq!(power_change(1, false, true), 0);
}

/// Behaviour: restored power relights street lights only at night. Why: the original turns an unlit light on only while the night flag is set.
#[test]
fn restored_power_relights_only_at_night() {
    assert_eq!(power_change(0, true, true), 1);
    assert_eq!(power_change(0, true, false), 0);
}

/// Behaviour: power dependent props inside the changed rectangle learn the new power, those outside are left alone. Why: the original sets timer bit 8 for props whose cell lies in the rectangle, borders included.
#[test]
fn power_dependent_props_follow_the_changed_rectangle() {
    let _w = city_world();
    let inside = Prop::at(48.0, 48.0);
    let outside = Prop::at(64.0, 48.0);
    let d = developer();
    *d.prop_manager.borrow_mut() = Some(Rc::new(Props::default()));
    *d.power_sim.borrow_mut() = Some(Power::of(&[(3, 3)]));
    d.power_dependent_props.borrow_mut().extend([inside.face(), outside.face()]);
    d.do_message(&Msg::new().data(1, 0).data(2, 0).data(3, 3).data(4, 3).message(0x8a07_ae00));
    assert_eq!(*inside.timers.borrow(), vec![(8, true)]);
    assert!(outside.timers.borrow().is_empty());
}

/// Behaviour: a lot's state props show whether the lot differs from the state they are tied to. Why: the original sets state 1 when the property differs from the lot state and 0 when equal.
#[test]
fn lot_state_props_compare_with_the_lot_state() {
    let same = Prop::new();
    let other = Prop::new();
    let plain = Prop::new();
    plain.state.set(9);
    PropertyHelp::set_property_value_uint8(same.props(), PROP_LOT_STATE, 3);
    PropertyHelp::set_property_value_uint8(other.props(), PROP_LOT_STATE, 2);
    other.state.set(0);
    same.state.set(1);
    let props = Rc::new(Props::default());
    props.lots.borrow_mut().extend([same.clone(), other.clone(), plain.clone()]);
    let d = developer();
    *d.prop_manager.borrow_mut() = Some(props);
    let lot: Rc<dyn LotInterface> = Rc::new(Lot { state: 3, ..Default::default() });
    d.update_lot_state_props(&lot);
    assert_eq!((same.state.get(), other.state.get(), plain.state.get()), (0, 1, 9));
}

/// Behaviour: when a lot loses its occupants only the optional props are taken away. Why: the original removes props whose configuration object has the optional bit.
#[test]
fn only_optional_lot_props_are_removed() {
    let optional = Prop::new();
    let fixed = Prop::new();
    let untagged = Prop::new();
    optional.lot_tag.set(Some(7));
    fixed.lot_tag.set(Some(8));
    let props = Rc::new(Props::default());
    props.lots.borrow_mut().extend([optional.clone(), fixed.clone(), untagged.clone()]);
    let d = developer();
    *d.prop_manager.borrow_mut() = Some(props.clone());
    let lot: Rc<dyn LotInterface> =
        Rc::new(Lot { objects: vec![place(1, 1, 7, &[]), place(1, 0, 8, &[])], ..Default::default() });
    d.remove_optional_props_in_lot(Some(&lot));
    assert!(props.was_removed(&optional));
    assert!(!props.was_removed(&fixed) && !props.was_removed(&untagged));
}

/// Behaviour: a global effect switches exactly the props waiting for that effect. Why: the original sets timer bit 4 on the list stored under the effect key.
#[test]
fn effect_triggers_reach_their_own_props() {
    let a = Prop::new();
    let b = Prop::new();
    let d = developer();
    d.effect_trigger_props.borrow_mut().insert(5, vec![a.face()]);
    d.effect_trigger_props.borrow_mut().insert(6, vec![b.face()]);
    d.do_message(&Msg::new().data(1, 5).data(2, 1).message(0xaa37_5fe8));
    assert_eq!(*a.timers.borrow(), vec![(4, true)]);
    assert!(b.timers.borrow().is_empty());
}

/// Behaviour: a power change whose rectangle holds none of the city's power dependent props makes no
/// heap allocation, however many such props there are; one whose rectangle holds some updates
/// exactly those. Why: the power simulator reports every changed rectangle, and a large city holds
/// tens of thousands of power dependent props (lit signs, billboards), so copying the whole list on
/// each report was a top entry of its live profile.
#[test]
fn power_change_reads_the_dependent_props_in_place() {
    let _w = city_world();
    let props: Vec<Rc<Prop>> =
        (0..512u16).map(|i| Prop::at(f32::from(i % 32) * 16.0 + 8.0, f32::from(i / 32) * 16.0 + 8.0)).collect();
    let d = developer();
    *d.prop_manager.borrow_mut() = Some(Rc::new(Props::default()));
    *d.power_sim.borrow_mut() = Some(Power::of(&[(3, 3)]));
    d.power_dependent_props.borrow_mut().extend(props.iter().map(Prop::face));
    let far = GridRect { x1: 40, y1: 40, x2: 63, y2: 63 };
    let ((), n) = crate::test_alloc::allocations_during(|| d.do_power_changed(&far));
    assert_eq!(n, 0, "no prop in the rectangle");
    assert!(props.iter().all(|p| p.timers.borrow().is_empty()));
    d.do_power_changed(&GridRect { x1: 3, y1: 3, x2: 4, y2: 3 });
    let touched: Vec<(usize, Vec<(u32, bool)>)> = props
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.timers.borrow().is_empty())
        .map(|(i, p)| (i, p.timers.borrow().clone()))
        .collect();
    assert_eq!(touched, vec![(99, vec![(8, true)]), (100, vec![(8, false)])]);
}
