//! Constants of the port checked against their known values.

use av_automata::automata_scripts::AUTOMATA_SCRIPT_PACKAGE_GROUP;

/// Loads the automata scripts from group `0x4a5e8f3f`, the group ID passed to the package loader.
/// Why: a wrong group ID of `0x4a5e093f` found no package. Every Import* call then popped below the Lua stack base, and the pushes that followed corrupted the heap.
#[test]
fn automata_script_group_is_the_immediate_execute_scripts_passes() {
    assert_eq!(AUTOMATA_SCRIPT_PACKAGE_GROUP, 0x4a5e_8f3f);
}
