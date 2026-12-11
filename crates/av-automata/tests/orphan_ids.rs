//! B0049: the `LoadPackageScripts` group of `ExecuteScripts` had a wrong ID (0x4a5e093f).

use av_automata::automata_scripts::AUTOMATA_SCRIPT_PACKAGE_GROUP;

/// Loads the automata scripts from the `SimCity_1.dat` package group, which holds 78 scripts, before the package loader is called.
/// Using any other group ID finds no package, and every Import* then pops past the Lua stack base.
#[test]
fn script_package_group_is_the_original_immediate() {
    assert_eq!(AUTOMATA_SCRIPT_PACKAGE_GROUP, 0x4a5e_8f3f);
}
