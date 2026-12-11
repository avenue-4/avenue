//! Checks the argument splitter, unhandled-switch detection, variable substitution and parse-error reporting against a recorded reference output. The reference driver's printed results are compared with the output of this port, which prints the same cases.

use std::cell::RefCell;
use std::rc::Rc;

use av_iface::EngineString;
use av_res::res_command_parser::*;
use framework::Object;

/// A parser whose Variable (slot 15) answers from the same table as the C driver.
struct VarParser {
    base: CommandParser,
}

impl Object for VarParser {
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref_base(),
            framework::refcount::Op::Release => self.base.release_base(),
            framework::refcount::Op::Get => self.base.ref_count(),
        }
    }
}

impl CommandParserInterface for VarParser {
    fn base(&self) -> &CommandParser {
        &self.base
    }
    fn as_parser(&self) -> &dyn CommandParserInterface {
        self
    }
    fn variable(&self, name: &str) -> Option<String> {
        let t = [("x", "1+2"), ("a:b", "7"), ("_", "u"), ("long", "0123456789012345678901234567890")];
        t.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string())
    }
}

fn args(a: &[&str]) -> Vec<EngineString> {
    a.iter().map(|s| EngineString::from_str(s)).collect()
}

/// The error-returning paths throw rather than return, so the reference driver cannot catch them. Error messages and codes: splitting reports "Missing end bracket" (code 6) and "Missing end quote" (code 5). Variable substitution reports "Unknown variable: '%s'". Adding a command reports "Nested definitions not allowed". Parsing reports "Unknown command '%s'" and "Unexpected switch: %s".
#[test]
fn parse_errors() {
    let mut v = Vec::new();
    assert_eq!(split_into_arguments(&mut v, "a [b c").unwrap_err(), ParseError::with_code(6, "Missing end bracket"));
    assert_eq!(split_into_arguments(&mut v, "a 'b c").unwrap_err(), ParseError::with_code(5, "Missing end quote"));
    // The close bracket after the comment does not count.
    assert_eq!(split_into_arguments(&mut v, "a [b # ]").unwrap_err().code, 6);

    let p = VarParser { base: CommandParser::new_base() };
    let dp: &dyn CommandParserInterface = &p;
    let mut r = EngineString::from_str("a $nope b");
    assert_eq!(dp.substitute_variables(&mut r).unwrap_err().what(), "Unknown variable: 'nope'");

    let mut m = MacroDefinition::default();
    assert_eq!(m.add_command(&args(&["define", "x"])).unwrap_err().what(), "Nested definitions not allowed");
    m.add_command(&args(&["set", "a", "1"])).unwrap();
    assert_eq!(m.commands.len(), 1);

    let mut a = args(&["frob", "1"]);
    assert_eq!(dp.parse_command_arguments(&mut a).unwrap_err().what(), "Unknown command 'frob'");
}

/// A test command that records the arguments it receives, to check dispatch from `ParseCommandArguments`.
struct Rec {
    seen: RefCell<Vec<String>>,
    eat_switch: bool,
}

impl SimpleCommandT for Rec {
    type Parser = CommandParser;
    fn parse_t(&self, args: &mut Vec<EngineString>, _p: &CommandParser) -> Result<(), ParseError> {
        self.seen.borrow_mut().push(args.iter().map(framework::EngineString::as_str).collect::<Vec<_>>().join(" "));
        if self.eat_switch {
            args.retain(|a| !a.as_str().starts_with('-'));
        }
        Ok(())
    }
}

/// A block command with one sub-command.
struct Blk {
    block: BlockCommand,
}

impl SimpleCommandT for Blk {
    type Parser = CommandParser;
    fn parse_t(&self, _args: &mut Vec<EngineString>, _p: &CommandParser) -> Result<(), ParseError> {
        Ok(())
    }
    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }
}

#[test]
fn dispatch_blocks_macros_namespaces() {
    let p = VarParser { base: CommandParser::new_base() };
    let dp: &dyn CommandParserInterface = &p;
    assert_eq!(p.base.version(), 1); // The constructor starts the version counter at 1.
    let top = Rc::new(Rec { seen: RefCell::new(vec![]), eat_switch: false });
    p.base.commands.borrow_mut().push(top.clone());
    p.base.command_index.borrow_mut().insert("top".into(), 0);
    dp.parse_command("top $x # c").unwrap();
    assert_eq!(*top.seen.borrow(), vec!["top 1+2".to_string()]);

    // Block: innermost first, and a switch left behind is an error.
    let sub = Rc::new(Rec { seen: RefCell::new(vec![]), eat_switch: false });
    let eat = Rc::new(Rec { seen: RefCell::new(vec![]), eat_switch: true });
    let blk: Rc<Blk> = Rc::new_cyclic(|me: &std::rc::Weak<Blk>| Blk { block: BlockCommand::new(me.clone()) });
    blk.block.register_command("top", sub.clone());
    blk.block.register_command("eat", eat.clone());
    blk.block.start_block(dp);
    dp.parse_command("top a").unwrap();
    assert_eq!(sub.seen.borrow().len(), 1);
    assert_eq!(top.seen.borrow().len(), 1);
    assert_eq!(dp.parse_command("top -q").unwrap_err().what(), "Unexpected switch: -q");
    dp.parse_command("eat -q").unwrap();

    // Macro being defined: everything but enddef is recorded.
    let m = Rc::new(RefCell::new(MacroDefinition::default()));
    *p.base.current_macro.borrow_mut() = Some(m.clone());
    dp.parse_command("anything at all").unwrap();
    assert_eq!(m.borrow().commands.len(), 1);
    dp.parse_end();
    assert!(p.base.current_macro.borrow().is_none());

    // Covers namespace handling and variable setting via `SetVariable`.
    dp.push_namespace("a");
    dp.push_namespace("b");
    dp.set_variable("v", "1");
    dp.pop_namespace();
    dp.set_variable("w", "2");
    let vars: Vec<(String, String)> = p.base.variables.borrow().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    assert_eq!(vars, vec![("a:b:v".into(), "1".into()), ("a:w".into(), "2".into())]);
    dp.parse_begin();
    assert_eq!(p.base.version(), 0);
    assert_eq!(p.base.namespace.borrow().as_str(), "");
    assert!(p.base.namespace_stack.borrow().is_empty());
    dp.shutdown();
    assert!(p.base.commands.borrow().is_empty() && p.base.command_index.borrow().is_empty());
}

/// Covers the interface lookup for IIDs 1 and 0x095035f4, `AddRef`, and `Release`. When the count is below 2, `Release` does not decrement it and returns 0.
#[test]
fn com_refcount() {
    let p = CommandParser::new();
    assert!(framework::refcount::lookup(&p, 0x095035f4));
    assert_eq!(framework::refcount::get(&*p), 1);
    assert!(!framework::refcount::lookup(&p, 2));
    assert!(framework::Object::by_id(p.clone(), IID_ICOMMAND_PARSER).is_some());
    assert_eq!(framework::refcount::add_ref(&*p), 2);
    assert_eq!(framework::refcount::release(&*p), 1);
    assert_eq!(framework::refcount::release(&*p), 0);
    assert_eq!(framework::refcount::get(&*p), 1);
}
