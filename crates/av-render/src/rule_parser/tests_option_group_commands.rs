//! Test harness: runs the option-group commands against a stub rule parser whose option-adding step is replaced by a hook.
//! The same cases are replayed through `parse_t`/`end_block_t` (and `parse_with` for the hooked option-adding step), printing lines that can be compared against a recorded reference run.
use super::*;

/// `RegisterCommands` registers the "option" and "property" commands.
#[test]
fn r6_o1_01_register_commands() {
    let cmd = OptionGroupCommand::new();
    SimpleCommandT::register_commands(&*cmd);
    let names: Vec<String> = cmd.block.commands.borrow().keys().cloned().collect();
    assert_eq!(names, vec!["option".to_string(), "property".to_string()]);
}
