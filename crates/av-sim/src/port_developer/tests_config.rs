//! Loading a port type from an exemplar's properties.
use super::*;
use ::av_lib::property::{PropertyHelp, PropertyHolder};

fn holder() -> Rc<dyn PropertyHolderInterface> {
    PropertyHolder::new().into_rc()
}

/// A holder with two rules and nothing else.
fn two_rules() -> Rc<dyn PropertyHolderInterface> {
    let h = holder();
    PropertyHelp::set_property_value_uint32(&*h, PROP_PORT_RULE_COUNT, 2);
    PropertyHelp::set_property_value_uint32_array(&*h, PROP_PORT_RULE_LOT_CONFIGURATIONS, &[0x11, 0x22]);
    PropertyHelp::set_property_value_sint64_array(&*h, PROP_PORT_RULE_COSTS, &[500, -600]);
    PropertyHelp::set_property_value_uint32_array(&*h, PROP_PORT_RULE_TRIPS, &[1000, 2500]);
    PropertyHelp::set_property_value_sint64_array(&*h, PROP_PORT_RULE_UPGRADE_COSTS, &[70_000, 80_000]);
    h
}

fn load(h: &Rc<dyn PropertyHolderInterface>) -> (bool, PortTypeConfig) {
    let mut c = PortTypeConfig::default();
    let ok = c.load_configuration(4, Some(h));
    (ok, c)
}

/// Behaviour: without the rule count property the load fails but the type index is already stored. Why: the original stores the index first and returns false when the rule count is missing.
#[test]
fn missing_rule_count_fails() {
    let (ok, c) = load(&holder());
    assert!(!ok);
    assert_eq!(c.index, 4);
    assert!(c.rules.is_empty());
}

/// Behaviour: the four rule arrays become one growth rule per stage, numbered from 0. Why: the original builds rule i from entry i of the lot configurations, costs, trips and upgrade costs.
#[test]
fn rules_come_from_the_four_arrays() {
    let (ok, c) = load(&two_rules());
    assert!(ok);
    assert_eq!(c.rule_count, 2);
    assert_eq!(
        c.rules,
        vec![
            PortGrowthRule { index: 0, lot_configuration_id: 0x11, cost: 500, trips: 1000, upgrade_cost: 70_000 },
            PortGrowthRule { index: 1, lot_configuration_id: 0x22, cost: -600, trips: 2500, upgrade_cost: 80_000 },
        ]
    );
}

/// Behaviour: when one of the four arrays is missing the load fails and no rule is built. Why: the original only builds the rules when all four properties exist.
#[test]
fn a_missing_array_fails_the_load() {
    let h = holder();
    PropertyHelp::set_property_value_uint32(&*h, PROP_PORT_RULE_COUNT, 2);
    PropertyHelp::set_property_value_uint32_array(&*h, PROP_PORT_RULE_LOT_CONFIGURATIONS, &[1, 2]);
    PropertyHelp::set_property_value_sint64_array(&*h, PROP_PORT_RULE_COSTS, &[1, 2]);
    PropertyHelp::set_property_value_uint32_array(&*h, PROP_PORT_RULE_TRIPS, &[1, 2]);
    let (ok, c) = load(&h);
    assert!(!ok);
    assert_eq!(c.rule_count, 2, "the count was read before the arrays were checked");
    assert!(c.rules.is_empty());
}

/// Behaviour: a rule count of zero is a valid, empty type. Why: the rule loop is skipped for a count of zero and the result is true when the arrays exist.
#[test]
fn zero_rules_load_empty() {
    let h = two_rules();
    PropertyHelp::set_property_value_uint32(&*h, PROP_PORT_RULE_COUNT, 0);
    let (ok, c) = load(&h);
    assert!(ok);
    assert!(c.rules.is_empty());
}

/// Behaviour: the efficiency threshold is stored as a fraction of the percentage in the exemplar. Why: the original multiplies the value by 0.01.
#[test]
fn threshold_is_a_percentage() {
    let h = two_rules();
    PropertyHelp::set_property_value_float32(&*h, PROP_PORT_EFFICIENCY_THRESHOLD, 85.0);
    let (_, c) = load(&h);
    assert!((c.efficiency_threshold - 0.85).abs() < 1e-6);
    let (_, none) = load(&two_rules());
    assert_eq!(none.efficiency_threshold, 0.0, "without the property it stays at its default");
}

/// Behaviour: the size class comes from the size property's byte. Why: the original reads a single byte into the size field.
#[test]
fn size_class_is_read() {
    let h = two_rules();
    PropertyHelp::set_property_value_uint8(&*h, PROP_PORT_SIZE, 3);
    assert_eq!(load(&h).1.size, 3);
}

/// Behaviour: the altitude table is filled row by row when its size matches rows times columns. Why: the original resizes the table to the row count and copies column-count floats into each row.
#[test]
fn table_is_filled_row_by_row() {
    let h = two_rules();
    PropertyHelp::set_property_value_uint8(&*h, PROP_PORT_TABLE_ROWS, 2);
    PropertyHelp::set_property_value_uint8(&*h, PROP_PORT_TABLE_COLUMNS, 3);
    PropertyHelp::set_property_value_float32_array(&*h, PROP_PORT_TABLE, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    let (ok, c) = load(&h);
    assert!(ok);
    assert_eq!(c.table, vec![vec![1.0, 2.0, 3.0], vec![4.0, 5.0, 6.0]]);
}

/// Behaviour: a table whose float count does not match rows times columns is ignored. Why: the original compares the two and returns without filling it.
#[test]
fn a_table_of_the_wrong_size_is_ignored() {
    let h = two_rules();
    PropertyHelp::set_property_value_uint8(&*h, PROP_PORT_TABLE_ROWS, 2);
    PropertyHelp::set_property_value_uint8(&*h, PROP_PORT_TABLE_COLUMNS, 3);
    PropertyHelp::set_property_value_float32_array(&*h, PROP_PORT_TABLE, &[1.0, 2.0, 3.0, 4.0, 5.0]);
    let (ok, c) = load(&h);
    assert!(ok, "the rules still loaded");
    assert!(c.table.is_empty());
}

/// Behaviour: a table with zero rows or zero columns is ignored. Why: the original returns before reading the table when either count is zero.
#[test]
fn a_table_without_rows_is_ignored() {
    let h = two_rules();
    PropertyHelp::set_property_value_uint8(&*h, PROP_PORT_TABLE_ROWS, 0);
    PropertyHelp::set_property_value_uint8(&*h, PROP_PORT_TABLE_COLUMNS, 2);
    PropertyHelp::set_property_value_float32_array(&*h, PROP_PORT_TABLE, &[1.0, 2.0]);
    assert!(load(&h).1.table.is_empty());
}
