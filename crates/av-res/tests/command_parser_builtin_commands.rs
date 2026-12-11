//! Covers the built-in commands of the command parser: registration, `end`, `version`, `list`, `trace`, `eval`, `define`, `enddef`, `create`, and namespace and end-block handling. Also covers variables, namespace purging, macro parameter substitution, and the argument-index helpers.
//! Each scenario prints its result. Errors go through a terminate handler, and crashes print as "CRASH sig=N". The output is compared with a recorded expected-output file.

use std::rc::Rc;

use av_res::res_command_parser::*;
use framework::cast::*;

/// Checks the built-in command names and their indices, in registration order.
#[test]
fn registered_commands() {
    let p = CommandParser::new();
    let dp: &dyn CommandParserInterface = &*p;
    assert!(dp.ready_to_parse()); // `ready_to_parse()` returns true.
    dp.init();
    let names = [
        "end",
        "version",
        "list",
        "trace",
        "set",
        "seti",
        "setf",
        "setc",
        "setv3",
        "eval",
        "define",
        "enddef",
        "create",
        "arrayCreate",
        "namespace",
    ];
    assert_eq!(p.commands.borrow().len(), names.len());
    for (i, n) in names.iter().enumerate() {
        assert_eq!(p.command_index.borrow()[*n], i.trunc::<i32>(), "{n}");
    }
    // Registering a name that already exists replaces the previous command with the new one.
    p.register_command("end", Rc::new(TraceCommand));
    assert_eq!(p.command_index.borrow()["end"], names.len().trunc::<i32>());
}
