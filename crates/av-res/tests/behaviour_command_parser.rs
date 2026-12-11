//! Behaviour tests of the resource-script command parser ([`CommandParser`], the base of the effects and rule parsers): how a script line is split, how variables live in namespaces, and how a macro is defined and expanded. Expected values are recorded outputs for the same inputs, kept in the `command_parser_18a.expected` and `command_parser_18b.expected` fixtures; the inventory is in tests/BEHAVIOURS.md.

use std::rc::Rc;

use av_res::res_command_parser::{CommandParser, CommandParserInterface, split_into_arguments};
use av_testkit::original;

/// A parser after initialisation, with the built-in commands registered.
fn parser() -> Rc<CommandParser> {
    let p = CommandParser::new();
    p.init();
    p
}

fn split(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    split_into_arguments(&mut out, line).expect("no parse error");
    out.iter().map(|a| a.as_str().to_string()).collect()
}

fn run(p: &CommandParser, line: &str) {
    let d: &dyn CommandParserInterface = p;
    d.parse_command(line).unwrap_or_else(|e| panic!("{line}: {}", e.what()));
}

fn fails(p: &CommandParser, line: &str) -> String {
    let d: &dyn CommandParserInterface = p;
    d.parse_command(line).expect_err(line).what().to_string()
}

/// Behaviour: a script line splits on whitespace; `#` starts a comment; a bracketed argument ([..], (..), {..}) keeps its inside, nested brackets included; quotes inside an argument are removed and the parts joined.
/// Why: every effects and rules script line goes through this split before its command runs.
#[test]
fn a_script_line_splits_into_arguments() {
    original!("nSCRes::SplitIntoArguments", "whitespace, brackets, quotes, # comments");
    assert_eq!(split("  cmd  -x 1 2  # comment"), ["cmd", "-x", "1", "2"]);
    assert_eq!(split("f [a b] (c (d) e) {x}"), ["f", "a b", "c (d) e", "x"]);
    assert_eq!(split("q 'a b'\"c d\"e"), ["q", "a bc de"]);
    assert_eq!(split("nested [[a] b] c"), ["nested", "[a] b", "c"]);
    assert_eq!(split("w[x]y"), ["w", "x", "y"]);
    assert_eq!(split("p 'it''s' \"q\""), ["p", "its", "q"]);
    assert_eq!(split("# only"), [] as [std::string::String; 0]);
    // The kept bug: a `(` before the `#` makes the `#` plain text (`a#`, `#)`).
    assert_eq!(split("a(#"), ["a#"]);
    assert_eq!(split("(#)"), ["#)"]);
}

/// Behaviour: `namespace n` opens a block whose variables are stored as `n:name`; a lookup tries the current namespace and then each outer one; `end` closes it; an `end` with no block open is the error "Not inside a block!".
/// Why: the effects scripts define their effects inside namespaces; an inner value must not overwrite the outer one, and an inner script still sees the outer variables.
#[test]
fn namespaces_scope_the_script_variables() {
    original!("nSCRes::cCommandParser::Variable", "the current namespace, then each outer one");
    original!("nSCRes::cCommandParser::SetVariable", "vars[namespace + name] = value");
    let p = parser();
    p.set_variable("a", "1");
    run(&p, "namespace foo");
    p.set_variable("a", "2");
    p.set_variable("b", "3");
    assert_eq!(p.variable("a").as_deref(), Some("2"));
    assert_eq!(p.namespace.borrow().as_str(), "foo:");
    assert_eq!(p.block_stack.borrow().len(), 1);
    run(&p, "namespace bar");
    p.set_variable("c", "4");
    assert_eq!(p.variable("a").as_deref(), Some("2"), "from foo:");
    assert_eq!(p.variable("b").as_deref(), Some("3"));
    assert_eq!(p.variable("foo:bar:c").as_deref(), Some("4"));
    assert_eq!(p.variable("zz"), None);
    run(&p, "end");
    assert_eq!(p.namespace.borrow().as_str(), "foo:");
    assert_eq!(p.variable("c"), None);
    assert_eq!(p.variable("bar:c").as_deref(), Some("4"));
    run(&p, "end");
    assert_eq!(p.namespace.borrow().as_str(), "");
    assert_eq!(p.variable("a").as_deref(), Some("1"));
    assert_eq!(p.variable("foo:a").as_deref(), Some("2"));
    assert_eq!(fails(&p, "end"), "Not inside a block!");
}

/// Behaviour: `PurgeNamespace` erases every variable whose key starts with the name, as given. Checked with the variables x, xy, y, n:x and n:q: purging "n:", then "x", then "".
/// Why: the effects manager purges a script's namespace when it reloads it.
#[test]
fn purge_namespace_erases_by_prefix() {
    original!("nSCRes::cCommandParser::PurgeNamespace", "every key that starts with the name");
    let p = parser();
    p.set_variable("x", "1");
    p.set_variable("xy", "2");
    p.set_variable("y", "3");
    run(&p, "namespace n");
    p.set_variable("x", "4");
    p.set_variable("q", "5");
    run(&p, "end");
    p.purge_namespace("n:");
    assert_eq!(p.variable("x").as_deref(), Some("1"));
    assert_eq!((p.variable("n:x"), p.variable("n:q")), (None, None));
    p.purge_namespace("x");
    assert_eq!((p.variable("x"), p.variable("xy")), (None, None));
    assert_eq!(p.variable("y").as_deref(), Some("3"));
    p.purge_namespace("");
    assert_eq!(p.variable("y"), None);
    assert_eq!(fails(&p, "namespace"), "Expected (one) namespace name");
}

/// Behaviour: `define name params` records the lines up to `enddef`; `create name args` runs them with `%param` replaced; a second define of the name replaces it; a `%name` that is not a parameter is the error "Unknown parameter: 'v1'".
/// Why: the shipped effects scripts build their effect families from macros.
#[test]
fn a_macro_expands_its_parameters() {
    original!("nSCRes::cCommandParser::RegisterCommands", "define, enddef, create");
    let p = parser();
    run(&p, "define p v");
    run(&p, "eval [version %v]");
    run(&p, "enddef");
    run(&p, "create p [5]");
    assert_eq!(p.version(), 5);
    run(&p, "version 9");
    run(&p, "create p 8");
    assert_eq!(p.version(), 8);
    run(&p, "define p w");
    run(&p, "version %w}");
    run(&p, "enddef");
    run(&p, "create p 6");
    assert_eq!(p.version(), 6, "the second define replaced the first");
    run(&p, "define q v");
    run(&p, "version %v1");
    run(&p, "enddef");
    assert_eq!(fails(&p, "create q 1"), "Unknown parameter: 'v1'");
}

/// Behaviour: the definition errors of the macro commands.
/// Original: `command_parser_18b.expected` cases 5 and 7..10 (`create` with the wrong argument
/// count, `enddef` alone, an unknown definition, `define` without a name).
/// Why: a broken script stops at its first bad line with this message in the log.
#[test]
fn macro_errors_are_the_originals() {
    original!("nSCRes::cCommandParser::RegisterCommands", "define, enddef, create");
    let p = parser();
    run(&p, "define m a b");
    run(&p, "version %a");
    run(&p, "eval [version %{b}]");
    run(&p, "enddef");
    assert_eq!(p.version(), 1, "recording a macro runs nothing (the constructor's initial 1)");
    assert_eq!(fails(&p, "create m [3 4]"), "Wrong number of arguments");
    assert_eq!(fails(&parser(), "enddef"), "Found enddef without matching define");
    assert_eq!(fails(&parser(), "create nope [1]"), "Unknown definition: 'nope'");
    assert_eq!(fails(&parser(), "define m"), "Expecting at least 2 arguments");
}
