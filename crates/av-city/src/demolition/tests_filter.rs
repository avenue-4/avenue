//! The demolition occupant filter decides what a demolition may remove, and the immovability filter
//! keeps occupants the exemplar marks immovable out of a move.
use super::tests_support::*;
use super::*;
use av_testkit::{FakeValue, World};

fn filter() -> DemolitionOccupantFilter {
    DemolitionOccupantFilter::default()
}

fn included(f: &DemolitionOccupantFilter, o: Occ) -> bool {
    f.is_occupant_included(&dynocc(&o.rc()))
}

/// Behaviour: buildings, 2890d4de occupants, props, networks (with no network face), 096e763c occupants and flora pass a plain filter.
/// Why: the original lets exactly these six occupant types through its type switch when nothing else is configured.
#[test]
fn the_six_demolishable_types_pass_a_plain_filter() {
    let _w = World::builder().view3d(Rc::new(View(0))).build();
    for ty in [K_TYPE_BUILDING, K_TYPE_2890D4DE, K_TYPE_PROP, K_TYPE_NETWORK, K_TYPE_096E763C, K_TYPE_FLORA] {
        assert!(included(&filter(), Occ::new(ty)), "type {ty:#x}");
    }
}

/// Behaviour: an occupant of any other type is rejected.
/// Why: the type switch of the original falls through to "not included" for every other type.
#[test]
fn an_unknown_type_is_rejected() {
    assert!(!included(&filter(), Occ::new(UNKNOWN_TYPE)));
}

/// Behaviour: a lot base texture is rejected even though the realistic filter lets it through.
/// Why: its type is not among the six the demolition switch accepts.
#[test]
fn a_lot_base_texture_is_rejected() {
    assert!(!included(&filter(), Occ::new(0x497f_6d9d)));
}

/// Behaviour: an occupant in the realistic group 0x5001 is dropped unless the realistic filter allows that group.
/// Why: the realistic filter rejects the group while the default filter accepts the occupant, and that combination is the one case that drops it.
#[test]
fn the_realistic_group_is_dropped_unless_allowed() {
    let blocked = Occ::new(K_TYPE_BUILDING);
    blocked.groups.borrow_mut().push(0x5001);
    assert!(!included(&filter(), blocked));
    let mut allowed = filter();
    allowed.realistic_flag_15 = 1;
    let o = Occ::new(K_TYPE_BUILDING);
    o.groups.borrow_mut().push(0x5001);
    assert!(included(&allowed, o));
}

/// Behaviour: an occupant in a group the default filter excludes (0x4217) is still demolishable.
/// Why: the original only drops an occupant when the realistic test fails and the default test passes; when both fail it carries on.
#[test]
fn a_default_excluded_group_does_not_drop_the_occupant() {
    let o = Occ::new(K_TYPE_BUILDING);
    o.groups.borrow_mut().push(0x4217);
    assert!(included(&filter(), o));
}

/// Behaviour: the first filter can veto an occupant, and is asked once per occupant.
/// Why: the original asks it before the bounds and returns false the moment it refuses.
#[test]
fn the_first_filter_can_veto() {
    let veto = Verdict::new(false);
    let mut f = filter();
    f.filter30 = Some(veto.clone());
    assert!(!included(&f, Occ::new(K_TYPE_BUILDING)));
    assert_eq!(veto.asked.get(), 1);
}

/// Behaviour: a first filter that accepts changes nothing.
/// Why: its answer only matters when it refuses.
#[test]
fn an_accepting_first_filter_passes() {
    let ok = Verdict::new(true);
    let mut f = filter();
    f.filter30 = Some(ok.clone());
    assert!(included(&f, Occ::new(K_TYPE_BUILDING)));
    assert_eq!(ok.asked.get(), 1);
}

/// Behaviour: the bounds are ignored while the bounds switch is off.
/// Why: the original reads the rectangle only when the switch is set.
#[test]
fn bounds_are_ignored_while_switched_off() {
    let mut f = filter();
    f.bounds = [1000.0, 1000.0, 2000.0, 2000.0];
    assert!(included(&f, Occ::new(K_TYPE_BUILDING)));
}

/// Behaviour: an occupant inside the bounds passes, one on the minimum or maximum edge passes too, and one outside on any side is rejected.
/// Why: the original compares with "at least the minimum" and "at most the maximum" on both axes, so the edges belong to the rectangle.
#[test]
fn bounds_include_their_edges_and_exclude_the_outside() {
    let mut f = filter();
    f.use_bounds = true;
    f.bounds = [10.0, 20.0, 30.0, 40.0];
    for (x, z, want) in [
        (20.0, 30.0, true),
        (10.0, 30.0, true),
        (30.0, 30.0, true),
        (20.0, 20.0, true),
        (20.0, 40.0, true),
        (9.9, 30.0, false),
        (30.1, 30.0, false),
        (20.0, 19.9, false),
        (20.0, 40.1, false),
    ] {
        let o = Occ::new(K_TYPE_BUILDING);
        o.position.set([x, 0.0, z]);
        assert_eq!(included(&f, o), want, "position ({x}, {z})");
    }
}

/// Behaviour: with the removal check on, an occupant that cannot be removed is rejected and the check receives the configured argument.
/// Why: the original calls the occupant's removal test with the filter's argument and refuses on a negative answer.
#[test]
fn the_removal_check_asks_the_occupant() {
    let mut f = filter();
    f.check_can_remove = true;
    f.can_remove_arg = 7;
    let o = Occ::new(K_TYPE_BUILDING).rc();
    o.removable.set(false);
    assert!(!f.is_occupant_included(&dynocc(&o)));
    assert_eq!(*o.remove_args.borrow(), vec![7]);
    o.removable.set(true);
    assert!(f.is_occupant_included(&dynocc(&o)));
}

/// Behaviour: without the removal check the occupant is never asked whether it can be removed.
/// Why: the original skips the call unless the flag is set.
#[test]
fn the_removal_check_is_skipped_when_off() {
    let o = Occ::new(K_TYPE_BUILDING).rc();
    o.removable.set(false);
    assert!(filter().is_occupant_included(&dynocc(&o)));
    assert!(o.remove_args.borrow().is_empty());
}

/// Behaviour: a foundation is demolishable only when its usage is 1.
/// Why: the original queries the foundation face and answers whether its usage equals 1.
#[test]
fn a_foundation_is_included_only_for_usage_one() {
    for (usage, want) in [(1, true), (0, false), (2, false)] {
        let mut o = Occ::new(K_TYPE_FOUNDATION);
        o.foundation = Some(Rc::new(Foundation(usage)));
        assert_eq!(included(&filter(), o), want, "usage {usage}");
    }
}

/// Behaviour: the type filter is not consulted for a foundation.
/// Why: the foundation branch of the original answers before the type filter is asked.
#[test]
fn the_type_filter_is_not_asked_for_a_foundation() {
    let veto = Verdict::new(false);
    let mut f = filter();
    f.filter38 = Some(veto.clone());
    let mut o = Occ::new(K_TYPE_FOUNDATION);
    o.foundation = Some(Rc::new(Foundation(1)));
    assert!(included(&f, o));
    assert_eq!(veto.asked.get(), 0);
}

/// Behaviour: the type filter can reject a building, and a missing one accepts.
/// Why: the original asks the second filter for the six passing types and treats a missing one as "yes".
#[test]
fn the_type_filter_decides_for_a_building() {
    let mut f = filter();
    f.filter38 = Some(Verdict::new(false));
    assert!(!included(&f, Occ::new(K_TYPE_BUILDING)));
    f.filter38 = Some(Verdict::new(true));
    assert!(included(&f, Occ::new(K_TYPE_BUILDING)));
    f.filter38 = None;
    assert!(included(&f, Occ::new(K_TYPE_BUILDING)));
}

/// Behaviour: a network piece marked not demolishable (flag mask 0x1f4f) is rejected in a normal view, and the mask asked is exactly 0x1f4f.
/// Why: outside view level 1 the original asks the network face whether any of those flags is set and refuses the piece if so.
#[test]
fn a_network_piece_with_a_protecting_flag_is_rejected() {
    let _w = World::builder().view3d(Rc::new(View(0))).build();
    let net = Rc::new(Net::default());
    net.blocked.set(true);
    let mut o = Occ::new(K_TYPE_NETWORK);
    o.net = Some(net.clone());
    assert!(!included(&filter(), o));
    assert_eq!(*net.asked.borrow(), vec![0x1f4f]);
}

/// Behaviour: a network piece without those flags is included.
/// Why: only a set flag from the mask makes the original refuse it.
#[test]
fn a_network_piece_without_the_flag_is_included() {
    let _w = World::builder().view3d(Rc::new(View(0))).build();
    let mut o = Occ::new(K_TYPE_NETWORK);
    o.net = Some(Rc::new(Net::default()));
    assert!(included(&filter(), o));
}

/// Behaviour: in view level 1 (the underground view) a network piece is included without looking at its flags.
/// Why: the original returns as soon as it sees that view level.
#[test]
fn the_underground_view_skips_the_flag_check() {
    let _w = World::builder().view3d(Rc::new(View(1))).build();
    let net = Rc::new(Net::default());
    net.blocked.set(true);
    let mut o = Occ::new(K_TYPE_NETWORK);
    o.net = Some(net.clone());
    assert!(included(&filter(), o));
    assert!(net.asked.borrow().is_empty());
}

/// Behaviour: a network piece that has no network face is included in a normal view.
/// Why: the original treats a failed face lookup as "nothing protects it".
#[test]
fn a_network_piece_without_a_network_face_is_included() {
    let _w = World::builder().view3d(Rc::new(View(0))).build();
    assert!(included(&filter(), Occ::new(K_TYPE_NETWORK)));
}

/// Behaviour: when the type filter refuses a network piece the answer is false and the network flags are not examined.
/// Why: the original only runs the view and flag checks when the type filter said yes.
#[test]
fn a_refused_network_piece_skips_the_flag_check() {
    let _w = World::builder().view3d(Rc::new(View(0))).build();
    let net = Rc::new(Net::default());
    let mut f = filter();
    f.filter38 = Some(Verdict::new(false));
    let mut o = Occ::new(K_TYPE_NETWORK);
    o.net = Some(net.clone());
    assert!(!included(&f, o));
    assert!(net.asked.borrow().is_empty());
}

/// Behaviour: a protecting network flag has no effect on a building.
/// Why: the flag check belongs to the network type only.
#[test]
fn network_flags_do_not_matter_for_buildings() {
    let net = Rc::new(Net::default());
    net.blocked.set(true);
    let mut o = Occ::new(K_TYPE_BUILDING);
    o.net = Some(net);
    assert!(included(&filter(), o));
}

/// Behaviour: the outside-bounds test comes before the removal check, so an occupant outside the bounds is never asked whether it can be removed.
/// Why: the original orders its tests first filter, then bounds, then removal.
#[test]
fn bounds_are_tested_before_the_removal_check() {
    let mut f = filter();
    f.use_bounds = true;
    f.bounds = [100.0, 100.0, 200.0, 200.0];
    f.check_can_remove = true;
    let o = Occ::new(K_TYPE_BUILDING).rc();
    assert!(!f.is_occupant_included(&dynocc(&o)));
    assert!(o.remove_args.borrow().is_empty());
}

/// Behaviour: the immovability filter includes props, networks, buildings and 2890d4de occupants whose immovable property is absent.
/// Why: the original answers "not immovable" when it finds no value for property 0x29f013e6.
#[test]
fn movable_occupants_are_included() {
    for ty in [K_TYPE_PROP, K_TYPE_NETWORK, K_TYPE_BUILDING, K_TYPE_2890D4DE] {
        assert!(OccupantImmovabilityFilter.is_occupant_included(&*Occ::new(ty).rc()), "type {ty:#x}");
    }
}

/// Behaviour: an occupant whose immovable property is true is excluded.
/// Why: the original returns the negation of that boolean.
#[test]
fn an_immovable_occupant_is_excluded() {
    let o = Occ::new(K_TYPE_BUILDING).rc();
    o.holder.set(K_IMMOVABLE_PROPERTY, FakeValue::Bool(true));
    assert!(!OccupantImmovabilityFilter.is_occupant_included(&*o));
}

/// Behaviour: an occupant whose immovable property is false is included.
/// Why: only a true value excludes.
#[test]
fn an_explicitly_movable_occupant_is_included() {
    let o = Occ::new(K_TYPE_PROP).rc();
    o.holder.set(K_IMMOVABLE_PROPERTY, FakeValue::Bool(false));
    assert!(OccupantImmovabilityFilter.is_occupant_included(&*o));
}

/// Behaviour: the immovability filter ignores every other type, whatever its property says.
/// Why: the original's type switch lists only prop, network, building and 2890d4de.
#[test]
fn the_immovability_filter_rejects_other_types() {
    for ty in [K_TYPE_FOUNDATION, K_TYPE_FLORA, K_TYPE_096E763C, UNKNOWN_TYPE] {
        assert!(!OccupantImmovabilityFilter.is_occupant_included(&*Occ::new(ty).rc()), "type {ty:#x}");
    }
}
