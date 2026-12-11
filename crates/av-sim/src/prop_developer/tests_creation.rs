//! Choosing and creating props, the wealth requester, and the tract rebalancing.
use super::tests_support::*;
use super::*;
use ::av_lib::property::PropertyHelp;
use av_testkit::World;

fn select(world_wealth: u32, zone: i32, lot: Option<u32>) -> u32 {
    let lots = match lot {
        Some(wealth) => Lots::one(0, 0, Lot { wealth, ..Default::default() }),
        None => Rc::new(Lots::default()),
    };
    let props = Props::default().with(11, 0, 1).with(12, 0, 2).with(13, 0, 3);
    let network = Rc::new(Network { wealth: world_wealth, ..Default::default() });
    let _w = World::builder()
        .lot_manager(lots)
        .zone_manager(Rc::new(Zones(zone)))
        .prop_manager(Rc::new(props))
        .city(Rc::new(City { cells: 64, network: Some(network) }))
        .build();
    new_wealth_requester().select_prop(&[11, 12, 13], 0, 0)
}

/// Behaviour: on a lot, props match the wealth of its occupants. Why: the original keeps the ids whose profile wealth equals the occupant wealth.
#[test]
fn wealth_requester_matches_the_lot_wealth() {
    assert_eq!(select(3, 1, Some(1)), 11);
}

/// Behaviour: the farm-like zones 11, 12 and 15 always use middle wealth. Why: the original replaces the wealth with 2 for those zone types.
#[test]
fn wealth_requester_uses_middle_wealth_in_special_zones() {
    for zone in [11, 12, 15] {
        assert_eq!(select(3, zone, Some(1)), 12, "zone {zone}");
    }
}

/// Behaviour: along streets the network's wealth decides. Why: the original asks the network lot manager when the cell has no lot.
#[test]
fn wealth_requester_uses_the_network_wealth_without_a_lot() {
    assert_eq!(select(3, 11, None), 13);
}

/// Behaviour: with no prop of the right wealth nothing is chosen. Why: the original returns id 0 for an empty candidate list.
#[test]
fn wealth_requester_with_no_match_chooses_nothing() {
    assert_eq!(select(0, 1, None), 0);
}

/// Behaviour: the wealth requester asks for a share of 10 and picks props itself. Why: these are the constants the original returns.
#[test]
fn wealth_requester_constants() {
    let r = new_wealth_requester();
    assert_eq!(r.get_requested_share(&GridRect { x1: 0, y1: 0, x2: 7, y2: 7 }), 10);
    assert_eq!(r.get_requester_satisfaction_id(), 0x49a1_e995);
    assert!(r.uses_custom_prop_selector());
}

fn slot(ids: &[u32]) -> PropSlot {
    PropSlot { x: 0, z: 0, index: 4, entry_prop_ids: ids.to_vec(), ..Default::default() }
}

fn candidates() -> Props {
    let mut p = Props::default().with(100, 77, 0).with(101, 1, 0).with(201, 77, 0).with(202, 1, 0);
    p.families.insert(900, vec![201, 202]);
    p
}

fn chooser(pick: u32) -> Rc<Requester> {
    Rc::new(Requester { share: 1, satisfaction: 77, pick: Some(pick), ..Default::default() })
}

/// Behaviour: only props that satisfy the requester are offered, with families expanded to their matching members. Why: the original filters single ids and family members by the satisfaction id.
#[test]
fn candidates_are_filtered_by_satisfaction_and_expand_families() {
    let r = chooser(0);
    let d = developer();
    *d.prop_manager.borrow_mut() = Some(Rc::new(candidates()));
    d.add_prop_requester(Some(&requester(&r)));
    assert!(!d.select_and_create_prop(&slot(&[100, 101, 900]), 0));
    assert_eq!(*r.offered.borrow(), vec![vec![100, 201]]);
}

/// Behaviour: a place with no prop ids creates nothing and asks nobody. Why: the original returns false for an empty id list.
#[test]
fn an_empty_place_creates_nothing() {
    let r = chooser(100);
    let d = developer();
    d.add_prop_requester(Some(&requester(&r)));
    assert!(!d.select_and_create_prop(&slot(&[]), 0));
    assert!(r.offered.borrow().is_empty());
}

/// Behaviour: on a lot the chosen prop is built into the slot by the lot developer and remembers which requester asked. Why: the original calls `CreateLotProp` and stamps the requester index property.
#[test]
fn a_lot_prop_is_created_and_stamped() {
    let made = Prop::new();
    let dev = Rc::new(LotDeveloper { result: made.clone(), created: RefCell::default() });
    let _w = World::builder().building_development_sim(Rc::new(Bds(dev.clone()))).build();
    let d = developer();
    *d.prop_manager.borrow_mut() = Some(Rc::new(candidates()));
    *d.lot_manager.borrow_mut() = Some(Lots::one(0, 0, Lot::default()));
    d.add_prop_requester(Some(&requester(&Rc::new(Requester::default()))));
    d.add_prop_requester(Some(&requester(&chooser(201))));
    assert!(d.select_and_create_prop(&slot(&[900]), 1));
    assert_eq!(*dev.created.borrow(), vec![(4, 201)]);
    let mut index = 0u32;
    assert!(av_iface::get_property_value(made.props(), PROP_REQUESTER_INDEX_PROPERTY, &mut index));
    assert_eq!(index, 1);
}

/// Behaviour: off lots, the prop comes from the street's network lot. Why: the original falls back to the network lot manager when the cell has no lot.
#[test]
fn a_street_prop_comes_from_the_network_lot() {
    let net = Rc::new(Network { has_lot: true, result: Some(Prop::new()), ..Default::default() });
    let d = developer();
    *d.prop_manager.borrow_mut() = Some(Rc::new(candidates()));
    *d.lot_manager.borrow_mut() = Some(Rc::new(Lots::default()));
    *d.network_lot_manager.borrow_mut() = Some(net.clone());
    d.add_prop_requester(Some(&requester(&chooser(100))));
    assert!(d.select_and_create_prop(&slot(&[100]), 0));
    assert_eq!(*net.created.borrow(), vec![(4, 100)]);
}

/// Behaviour: a cell with neither lot nor street gets no prop. Why: the original returns false when there is no network lot.
#[test]
fn an_empty_cell_gets_no_prop() {
    let net = Rc::new(Network::default());
    let d = developer();
    *d.prop_manager.borrow_mut() = Some(Rc::new(candidates()));
    *d.lot_manager.borrow_mut() = Some(Rc::new(Lots::default()));
    *d.network_lot_manager.borrow_mut() = Some(net.clone());
    d.add_prop_requester(Some(&requester(&chooser(100))));
    assert!(!d.select_and_create_prop(&slot(&[100]), 0));
    assert!(net.created.borrow().is_empty());
}

/// A developer over one occupied lot at cell (0, 0) with `places` free prop places.
fn tract(occupancy: f32, places: u32, props: Rc<Props>) -> Rc<PropDeveloper> {
    let objects = (0..places).map(|i| place(1, 1, 10 + i, &[100])).collect();
    let d = developer();
    *d.lot_manager.borrow_mut() =
        Some(Lots::one(0, 0, Lot { livable: true, occupancy, objects, ..Default::default() }));
    *d.prop_manager.borrow_mut() = Some(props);
    *d.network_lot_manager.borrow_mut() = Some(Rc::new(Network::default()));
    d.add_prop_requester(Some(&requester(&Rc::new(Requester { share: 10, ..Default::default() }))));
    d
}

fn creations(d: &PropDeveloper) -> u32 {
    let mut n = 0;
    d.update_tract_with(0, 0, |_, _| {
        n += 1;
        true
    });
    n
}

/// Behaviour: the number of optional props follows how full the buildings are. Why: the original targets the floor of free places times the average occupancy.
#[test]
fn prop_count_follows_occupancy() {
    for (occupancy, want) in [(1.0, 4), (0.5, 2), (0.6, 2), (0.0, 0)] {
        let d = tract(occupancy, 4, Rc::new(Props::default()));
        assert_eq!(creations(&d), want, "occupancy {occupancy}");
    }
}

/// Behaviour: places that are not optional prop places get nothing. Why: the original counts only objects of type 1 with the optional bit.
#[test]
fn only_optional_prop_objects_are_places() {
    let d = tract(1.0, 0, Rc::new(Props::default()));
    *d.lot_manager.borrow_mut() = Some(Lots::one(
        0,
        0,
        Lot {
            livable: true,
            occupancy: 1.0,
            objects: vec![place(1, 0, 1, &[100]), place(0, 1, 2, &[100])],
            ..Default::default()
        },
    ));
    assert_eq!(creations(&d), 0);
}

/// Behaviour: when buildings empty out, surplus props disappear. Why: the original removes random props of a requester holding more than its target.
#[test]
fn surplus_props_are_removed() {
    let p = Prop::new();
    p.lot_tag.set(Some(10));
    PropertyHelp::set_property_value_uint32(p.props(), PROP_REQUESTER_INDEX_PROPERTY, 0);
    let props = Rc::new(Props::default());
    props.lots.borrow_mut().push(p.clone());
    let d = tract(0.0, 1, props.clone());
    assert_eq!(creations(&d), 0);
    assert!(props.was_removed(&p));
}

/// Behaviour: a prop already filling its place counts toward the target and stays. Why: the original keeps it and only creates the missing number.
#[test]
fn existing_props_count_toward_the_target() {
    let p = Prop::new();
    p.lot_tag.set(Some(10));
    PropertyHelp::set_property_value_uint32(p.props(), PROP_REQUESTER_INDEX_PROPERTY, 0);
    let props = Rc::new(Props::default());
    props.lots.borrow_mut().push(p.clone());
    let d = tract(1.0, 3, props.clone());
    assert_eq!(creations(&d), 2);
    assert!(!props.was_removed(&p));
}

/// Behaviour: a prop on a giant-city cell (350, 420) is built on the lot at that cell, not on its byte-wrapped neighbour (94, 164). Why: cell coordinates used to be stored in a byte.
#[test]
fn a_large_city_cell_keeps_its_coordinates() {
    let made = Prop::new();
    let dev = Rc::new(LotDeveloper { result: made.clone(), created: RefCell::default() });
    let _w = World::builder().building_development_sim(Rc::new(Bds(dev.clone()))).build();
    let d = developer();
    *d.prop_manager.borrow_mut() = Some(Rc::new(candidates()));
    *d.lot_manager.borrow_mut() = Some(Lots::one(350, 420, Lot::default()));
    d.add_prop_requester(Some(&requester(&chooser(201))));
    let s = PropSlot { x: 350, z: 420, ..slot(&[900]) };
    assert_eq!((s.x, s.z), (350, 420));
    assert!(d.select_and_create_prop(&s, 0));
    assert_eq!(*dev.created.borrow(), vec![(4, 201)]);
}
