//! The plain values of the API (`types.rs`): rectangle bounds, the calendar's month, the tile sides in the game's
//! order, the screen scopes as `mod.toml` names them, the two ways an answer stops the game, opaque object handles
//! and how money prints.

use std::collections::HashSet;

use avenue_mod_api::wire::{self, WireError};
use avenue_mod_api::{
    BuildingTypeId, CellRect, CellXZ, Date, Edge, EventAction, Flow, JobId, JobKind, LotConfigId, Money, NetworkType,
    ObjRef, Scope, SystemId, Tgi, VehicleId, VehicleType, ZoneType,
};

/// A handle built and read in a constant: both conversions are `const`.
const AT_COMPILE_TIME: u64 = ObjRef::from_raw(7).raw();

fn cell(x: i32, z: i32) -> CellXZ {
    CellXZ { x, z }
}

/// Both corners are inclusive, so a rectangle holds its four corners and its edges and nothing one cell past them.
#[test]
fn a_rectangle_holds_its_corners_and_edges_but_not_one_cell_past_them() {
    let rect = CellRect { x0: 2, z0: 3, x1: 5, z1: 7 };
    for corner in [cell(2, 3), cell(5, 3), cell(2, 7), cell(5, 7)] {
        assert!(rect.contains(corner), "{corner:?}");
    }
    assert!(rect.contains(cell(4, 3)), "a cell on the top edge");
    assert!(rect.contains(cell(3, 5)), "a cell inside");
    for outside in [cell(1, 3), cell(6, 3), cell(2, 2), cell(2, 8), cell(6, 8), cell(1, 2)] {
        assert!(!rect.contains(outside), "{outside:?}");
    }
}

/// A one-cell rectangle holds that cell only; an inverted one (x0 > x1 or z0 > z1) holds nothing, not even its
/// corners: the bounds are compared, never swapped.
#[test]
fn a_single_cell_rectangle_holds_one_cell_and_an_inverted_one_holds_none() {
    let single = CellRect { x0: 4, z0: 4, x1: 4, z1: 4 };
    assert!(single.contains(cell(4, 4)));
    assert!(!single.contains(cell(4, 5)) && !single.contains(cell(3, 4)));
    let inverted_x = CellRect { x0: 5, z0: 0, x1: 2, z1: 9 };
    let inverted_z = CellRect { x0: 0, z0: 9, x1: 9, z1: 0 };
    for probe in [cell(5, 0), cell(2, 9), cell(3, 4), cell(0, 9), cell(9, 0), cell(4, 4)] {
        assert!(!inverted_x.contains(probe), "{probe:?}");
        assert!(!inverted_z.contains(probe), "{probe:?}");
    }
}

/// Bounds at the edge of `i32` do not overflow: the comparison is direct, with no arithmetic on the corners.
#[test]
fn a_rectangle_at_the_integer_limits_compares_without_overflow() {
    let all = CellRect { x0: i32::MIN, z0: i32::MIN, x1: i32::MAX, z1: i32::MAX };
    assert!(all.contains(cell(i32::MIN, i32::MAX)));
    assert!(all.contains(cell(0, 0)));
    let empty_default = CellRect::default();
    assert!(empty_default.contains(cell(0, 0)), "the default rectangle is the cell at the origin");
    assert!(!empty_default.contains(cell(1, 0)));
}

/// The month keeps the game's 0-based numbering: January is 0 and December 11, whatever the day number says.
#[test]
fn the_month_is_the_zero_based_field_as_the_game_keeps_it() {
    let january = Date { day_number: 0, day: 1, month: 0, year: 2000 };
    let december = Date { day_number: 334, day: 31, month: 11, year: 2000 };
    assert_eq!(january.month(), 0);
    assert_eq!(december.month(), 11);
    assert_eq!(Date::default().month(), 0);
    assert_ne!(january, december);
}

/// The sides follow the game's order: west, north, east, south are 0..=3, and the index comes back as the side.
#[test]
fn every_side_round_trips_through_its_index_in_the_games_order() {
    let sides = [Edge::West, Edge::North, Edge::East, Edge::South];
    for (index, side) in sides.into_iter().enumerate() {
        assert_eq!(side.index(), index);
        assert_eq!(Edge::from_index(index), Some(side));
        assert_eq!(wire::to_bytes(&side), [u8::try_from(index).expect("small")], "the wire byte is the index");
    }
}

/// An index past the four sides names none: a mod's bad number is `None`, never a wrapped side.
#[test]
fn an_index_past_the_four_sides_names_none() {
    for index in [4, 5, 255, usize::MAX] {
        assert_eq!(Edge::from_index(index), None, "{index}");
    }
}

/// `mod.toml` writes the scopes as `city` and `region`; the name comes back as the scope, and the city view is what a
/// mod gets when its manifest says nothing.
#[test]
fn the_scopes_round_trip_through_their_manifest_names_and_the_default_is_the_city() {
    for scope in [Scope::City, Scope::Region] {
        assert_eq!(Scope::from_name(scope.name()), Some(scope));
    }
    assert_eq!(Scope::City.name(), "city");
    assert_eq!(Scope::Region.name(), "region");
    assert_eq!(Scope::default(), Scope::City);
}

/// A scope name is matched exactly: another case, padding, a plural or an empty name is no scope.
#[test]
fn a_scope_name_is_matched_exactly() {
    for name in ["City", "REGION", " city", "city ", "regions", "", "world"] {
        assert_eq!(Scope::from_name(name), None, "{name:?}");
    }
}

/// On the wire and in the host's loop an input answer is a `Flow`: `Consume` is `Cancel` and `Pass` is `Continue`,
/// both ways, and the default answer lets the game act.
#[test]
fn an_input_answer_and_a_flow_convert_both_ways() {
    assert_eq!(Flow::from(EventAction::Pass), Flow::Continue);
    assert_eq!(Flow::from(EventAction::Consume), Flow::Cancel);
    assert_eq!(EventAction::from(Flow::Continue), EventAction::Pass);
    assert_eq!(EventAction::from(Flow::Cancel), EventAction::Consume);
    for action in [EventAction::Pass, EventAction::Consume] {
        assert_eq!(EventAction::from(Flow::from(action)), action);
    }
    assert_eq!(EventAction::default(), EventAction::Pass);
    assert_eq!(wire::to_bytes(&Flow::from(EventAction::Consume)), [1]);
    assert_eq!(wire::from_bytes::<Flow>(&[2]), Err(WireError::BadTag(2)));
}

/// An object handle is opaque to the mod but carries its raw value whole, including both ends of `u64`, and two
/// handles are equal exactly when their raw values are.
#[test]
fn an_object_handle_keeps_its_raw_value_whole() {
    for raw in [0, 1, u64::from(u32::MAX) + 1, u64::MAX] {
        let handle = ObjRef::from_raw(raw);
        assert_eq!(handle.raw(), raw);
        assert_eq!(wire::from_bytes::<ObjRef>(&wire::to_bytes(&handle)), Ok(handle));
    }
    assert_ne!(ObjRef::from_raw(1), ObjRef::from_raw(2));
    assert_eq!(AT_COMPILE_TIME, 7, "the handle is usable in a constant");
}

/// Money prints with the simoleon sign and its sign, and orders as the amount does.
#[test]
fn money_prints_with_the_simoleon_sign_and_orders_by_amount() {
    assert_eq!(Money(1_500).to_string(), "§1500");
    assert_eq!(Money(-25).to_string(), "§-25");
    assert_eq!(Money::default().to_string(), "§0");
    assert_eq!(Money(i64::MIN).to_string(), format!("§{}", i64::MIN));
    let mut amounts = [Money(5), Money(-3), Money(0)];
    amounts.sort();
    assert_eq!(amounts, [Money(-3), Money(0), Money(5)]);
}

/// A resource key orders by type, then group, then instance: the order the game's index sorts by.
#[test]
fn a_resource_key_orders_by_type_then_group_then_instance() {
    let key = |type_id, group_id, instance_id| Tgi { type_id, group_id, instance_id };
    let mut keys = [key(2, 0, 0), key(1, 9, 9), key(1, 2, 3), key(1, 2, 1)];
    keys.sort();
    assert_eq!(keys, [key(1, 2, 1), key(1, 2, 3), key(1, 9, 9), key(2, 0, 0)]);
    assert_eq!(Tgi::default(), key(0, 0, 0));
}

/// The numbered ids are told apart by their number alone; equal numbers hash alike, so they key maps and sets.
#[test]
fn numbered_ids_are_equal_and_hash_alike_exactly_when_their_numbers_are() {
    let zones: HashSet<ZoneType> = [ZoneType(1), ZoneType(1), ZoneType(2)].into_iter().collect();
    assert_eq!(zones.len(), 2);
    assert_eq!(SystemId(3), SystemId(3));
    assert_ne!(JobKind(1), JobKind(2));
    assert_ne!(JobId(0), JobId(1));
    assert_eq!(VehicleId(u64::MAX).0, u64::MAX);
    assert_eq!(LotConfigId(0x6534_284A).0, 0x6534_284A);
    assert_eq!(BuildingTypeId(9), BuildingTypeId(9));
    assert_ne!(VehicleType(1), VehicleType(2));
    assert_ne!(NetworkType(0), NetworkType(1));
    let mut cells: HashSet<CellXZ> = HashSet::new();
    assert!(cells.insert(cell(1, 2)));
    assert!(!cells.insert(cell(1, 2)), "the same cell twice is one key");
    assert!(cells.insert(cell(2, 1)), "the axes are not interchangeable");
}
