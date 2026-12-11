//! Checks the option-adding routine and the vendor command parser against hand-built inputs. Each case runs on a stub parser and prints the same lines as the reference harness, so the output can be compared directly.
use super::*;

/// `RegisterCommands` registers the "card" command; `EndBlock` does nothing.
#[test]
fn t21_vendor_register_and_end_block() {
    let cmd = VendorCommand::new();
    SimpleCommandT::register_commands(&*cmd);
    let names: Vec<String> = cmd.block.commands.borrow().keys().cloned().collect();
    assert_eq!(names, vec!["card".to_string()]);
    let p = RuleParser::blank();
    assert!(cmd.end_block_t(&p).is_ok());
}
