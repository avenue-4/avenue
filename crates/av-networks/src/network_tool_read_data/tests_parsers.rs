//! Behaviour tests of the bridge type file loop: bridge blocks, lengths and the stop keyword.

use super::*;

/// Runs the bridge type file loop over `text` and returns the parser with its scopes.
fn run_types(text: &str, per: i32, types: &mut [NetworkBridgeTypeInfo]) -> BridgeSpecializationParser {
    let mut ps = BridgeSpecializationParser::new(text.as_bytes(), per);
    parse_bridge_types(&mut ps, types);
    ps
}

fn bridge(id: u32, min: u32, max: u32) -> NetworkBridgeTypeInfo {
    let mut b = NetworkBridgeTypeInfo::new_zeroed();
    b.id = id;
    b.min_length = min;
    b.max_length = max;
    b
}

/// Behaviour: a bridge block fills the specialization of each listed length.
/// Why: `bridge <id>` selects the type and `length <n>` parses a specialization stored under n.
#[test]
fn bridge_block_fills_length_specialization() {
    let mut types = vec![bridge(7, 1, 10)];
    run_types("bridge 7\nlength 3\npiece <1,0>\nend\nend\n", 10, &mut types);
    assert_eq!(types[0].specializations.get(&3).unwrap().pieces.len(), 1);
}

/// Behaviour: a length outside the bridge's minimum and maximum stops the loading.
/// Why: lengths are checked against the type's bounds before the specialization is created.
#[test]
fn length_out_of_bounds_is_rejected() {
    let mut types = vec![bridge(7, 2, 10)];
    run_types("bridge 7\nlength 11\npiece <1,0>\nend\nend\n", 10, &mut types);
    assert!(types[0].specializations.is_empty());
    run_types("bridge 7\nlength 1\npiece <1,0>\nend\nend\n", 10, &mut types);
    assert!(types[0].specializations.is_empty());
}

/// Behaviour: defining the same length twice keeps the first definition and stops.
/// Why: a length already in the map ends the parse so a later block cannot overwrite it.
#[test]
fn duplicate_length_keeps_first_definition() {
    let mut types = vec![bridge(7, 1, 10)];
    let text = "bridge 7\nlength 3\npiece <1,0>\nend\nlength 3\npiece <2,0>\nend\nend\n";
    run_types(text, 10, &mut types);
    let spec = types[0].specializations.get(&3).unwrap();
    assert_eq!(spec.pieces.len(), 1);
    assert_eq!(spec.pieces[0].a, 1);
}

/// Behaviour: a bridge block for an id that no type has stops the loading.
/// Why: the type is found by a linear search on the id and a miss ends the parse.
#[test]
fn unknown_bridge_id_stops_loading() {
    let mut types = vec![bridge(7, 1, 10)];
    run_types("bridge 9\nlength 3\npiece <1,0>\nend\nend\n", 10, &mut types);
    assert!(types[0].specializations.is_empty());
}

/// Behaviour: a later length can reuse an earlier one with `length(n)`.
/// Why: inside a bridge block `length(n)` names the specialization stored under n.
#[test]
fn length_reference_reuses_earlier_length() {
    let mut types = vec![bridge(7, 1, 10)];
    let text = "bridge 7\nlength 3\npiece <1,0>\nend\nlength 4\npiece 2*length(3)\nend\nend\n";
    run_types(text, 10, &mut types);
    assert_eq!(types[0].specializations.get(&4).unwrap().pieces.len(), 2);
}

/// Behaviour: the `stop` keyword ends the file before later content.
/// Why: the loader leaves the token loop on `stop`.
#[test]
fn stop_ends_the_file() {
    let mut types = vec![bridge(7, 1, 10)];
    run_types("stop\nbridge 7\nlength 3\npiece <1,0>\nend\nend\n", 10, &mut types);
    assert!(types[0].specializations.is_empty());
}
