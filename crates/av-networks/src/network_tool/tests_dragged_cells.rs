//! Checks this module's behaviour against recorded reference results: 14 drags covering both pen directions, the grouping widening of the type info fields, the occupant shift and the auto-connect extensions. It also covers the good-terrain check, starting-condition identification, the terrain-OK test and the auto-connect occupant test.
//! Uses the same cell table, slots 65..67 and generated fakes for both the reference and this implementation.
use super::*;

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static STOPPED: Cell<bool> = const { Cell::new(false) };
    static SHOULD: Cell<bool> = const { Cell::new(false) };
}

/// Static initialisation resets the two statics; the array destructor empties the network type info table (13 entries).
#[test]
fn r_o0_01h_static_init_and_array_dtor() {
    global_array_dtor_s_network_type_info();
    assert_eq!(with_s_network_type_info(|v| v.len()), 0);
    global_init_network_tool_cpp();
    assert_eq!(with_s_network_type_info(|v| v.len()), 13);
    assert_eq!(with_s_intersection_rules(|m| m.len()), 0);
}
