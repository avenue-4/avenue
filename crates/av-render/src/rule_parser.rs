// Every Parse goes through the av_res command-parser helpers (`::av_res::res_command_parser`: FindNonSwitchIndices, ParseUint, ParseEnum, ParseFloat, and the simple and block command machinery). The commands write into RuleParser (its rules, rule stack and string fields) and into ConfigRule.
// The rule, option, has, hasNo, stringMatch, stringNotMatch, atLeast, atMost and card commands are ported. The other commands here have their bodies as `todo!`.
// The header constants and the k* strings, which are av_res `const`s, are not yet ported.
// The option-group commands and the property command write only into the RuleParser members declared in [`RuleParser`]. The rest of the class, its constructor, Init and the ICommandParser impl are handled elsewhere.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_res::res_command_parser::find_switch_argument_indices;
use ::av_res::res_command_parser::{
    BlockCommand, CommandParser, CommandParserInterface, FromState, ParseError, SimpleCommand, SimpleCommandT,
    find_non_switch_indices, parse_uint,
};
use ::av_res::res_command_parser::{EnumParseInfo, parse_bool, parse_enum, parse_float, parse_int};
use av_iface::EngineString;
use av_iface::RenderPropertiesInterface;
use framework::Object;
use framework::cast::*;

use crate::config_rule_manager::{ConfigRule, OptionGroup, PropertySet};
use crate::config_rule_manager::{K_PARSE_CONFIG_FLAGS, K_PARSE_CONFIG_NUMBERS, K_PARSE_CONFIG_STRINGS};

/// The parser is the command-parser base followed by the fields below.
/// Dropping the parser frees its two strings, releases the render-properties handle, destroys the option groups, frees the rule stack and destroys the rules, then drops the command-parser base.
/// Some fields are not initialised by the constructor and are set by `ParseBegin`. They start at 0 here.
pub struct RuleParser {
    /// Self handle: `ICommandParser::state` (`cCommandParser::State`, called through `&dyn`) hands out
    /// `this`, and no `Rc` reaches it. Empty for [`Self::blank`].
    me: Weak<RuleParser>,
    /// `nSCRes::cCommandParser` base (`StartBlock` pushes on its block stack).
    pub base: CommandParser,
    /// Depth of the open rule blocks. The rule command's parse step increments it, the end-of-block
    /// step decrements it, and `ParseBegin` sets it to 0.
    pub rule_depth: Cell<u32>,
    /// A list of `ConfigRule` values.
    pub rules: RefCell<Vec<ConfigRule>>,
    /// The stack of open rules, as indices into the rules list. The last entry is the current rule.
    pub rule_stack: RefCell<Vec<i32>>,
    /// A list of `OptionGroup` values.
    pub option_groups: RefCell<Vec<OptionGroup>>,
    /// The current option group (-1 outside an optionGroup block).
    pub option_group: Cell<i32>,
    /// The current option of that group.
    pub option: Cell<i32>,
    /// The render properties object. `AddOptionToSet` looks property names up in it.
    /// It is taken from the game's render properties accessor in `ParseBegin`.
    pub render_properties: RefCell<Option<Rc<dyn RenderPropertiesInterface>>>,
    /// Zeroed by the constructor.
    pub vendor_id_148: Cell<u32>,
    /// Zeroed by the constructor.
    pub card_id_14c: Cell<u32>,
    /// 0 from `ParseBegin`.
    pub card_found: Cell<u8>,
    /// A string.
    pub vendor_name: RefCell<EngineString>,
    /// A string.
    pub card_name: RefCell<EngineString>,
}

impl RuleParser {
    /// Returns a parser with every member empty, including the command-parser base. This is not the regular constructor.
    pub fn blank() -> Self {
        RuleParser {
            me: Weak::new(),
            base: CommandParser::new_base(),
            rule_depth: Cell::new(0),
            rules: RefCell::new(Vec::new()),
            rule_stack: RefCell::new(Vec::new()),
            option_groups: RefCell::new(Vec::new()),
            option_group: Cell::new(0),
            option: Cell::new(0),
            render_properties: RefCell::new(None),
            vendor_id_148: Cell::new(0),
            card_id_14c: Cell::new(0),
            card_found: Cell::new(0),
            vendor_name: RefCell::new(EngineString::new()),
            card_name: RefCell::new(EngineString::new()),
        }
    }

    /// Constructs an empty parser: the command-parser base, the three vectors, the zeroed numeric fields, and both strings start empty.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| {
            let mut p = Self::blank();
            p.me = me.clone();
            p
        })
    }

    /// The `ICommandParser` interface that a block command's `StartBlock` receives, obtained through the virtual-base adjustment.
    pub fn as_command_parser(&self) -> &dyn CommandParserInterface {
        &self.base
    }
}

/// cBlockCommandT<RuleParser> / cSimpleCommandT<RuleParser>: `parser->State()` is the
/// RuleParser (its `ICommandParser` impl, sheet R6-O2-01, hands itself out as the state).
impl FromState for RuleParser {
    fn with_state<R>(parser: &dyn CommandParserInterface, f: impl FnOnce(&Self) -> R) -> R {
        ::av_res::res_command_parser::with_state_face::<RuleParser, R>(parser, f)
    }
}

/// The parser's concrete face, returned by `State()`. It has no CLSID, since it is built with `new` and uses the command parser's the interface lookup. The face is keyed by the parser's primary vtable address (low 32 bits), which no interface uses.
impl framework::object::InterfaceId for RuleParser {
    const IID: u32 = 0x00ac_d0c0;
}
framework::role_slot!(RuleParser);

/// Looks up the option name among the render properties' bool, then int, then float properties, in that order. The first non-negative id found wins. The value is parsed with the matching parser and pushed onto that kind's vector in the property set, and the function returns true.
/// If no property has that name, it returns false and parses nothing. A parse error is propagated. The render-properties value is not null-checked, so a missing one panics.
pub fn add_option_to_set(
    render: Option<&Rc<dyn RenderPropertiesInterface>>,
    set: &mut PropertySet,
    name: &EngineString,
    value: &EngineString,
) -> Result<bool, ParseError> {
    let render = render.expect("AddOptionToSet: null cISC4RenderProperties (the original dereferences it)");
    let id = render.bool_property_id_from_name(name.as_str());
    if id >= 0 {
        let v = parse_bool(value)?;
        set.bools.push((id, v));
        return Ok(true);
    }
    let id = render.int_property_id_from_name(name.as_str());
    if id >= 0 {
        let v = parse_int(value)?;
        set.ints.push((id, v));
        return Ok(true);
    }
    let id = render.float_property_id_from_name(name.as_str());
    if id >= 0 {
        let v = parse_float(value)?;
        set.floats.push((id, v));
        return Ok(true);
    }
    Ok(false)
}

/// The `AddOptionToSet` signature, for the `_with` variants the tests drive.
pub type AddOptionFn<'a> = dyn FnMut(
        Option<&Rc<dyn RenderPropertiesInterface>>,
        &mut PropertySet,
        &EngineString,
        &EngineString,
    ) -> Result<bool, ParseError>
    + 'a;

/// The error both property commands raise when `add_option_to_set` reports that the name is unknown (error code 1).
fn unknown_render_property() -> ParseError {
    ParseError::new("Unknown render property")
}

/// Computes the element count for resizing a vector to hold `index`: `index + 1` as an i32, widened to usize. An index of -1 (what `ParseUint` gives for "-1", i.e. 0xffffffff) yields 0. Indices below -1 yield an enormous count that panics as a capacity overflow.
fn resize_count(index: i32) -> usize {
    i64::from(index.wrapping_add(1)).wrap::<usize>()
}

/// The `property` command inside a rule block. It has no fields, and dropping it just frees it.
pub struct PropertyCommand;

impl PropertyCommand {
    pub fn new() -> Rc<Self> {
        Rc::new(PropertyCommand)
    }

    /// Parses `property <name> <value>` inside a rule. It requires at least 2 plain arguments and adds the name and value to the current rule's property set using the render properties. If the name is unknown, it fails with "Unknown render property".
    pub fn parse_with(
        &self,
        args: &mut [EngineString],
        parser: &RuleParser,
        add: &mut AddOptionFn<'_>,
    ) -> Result<(), ParseError> {
        let mut idx = Vec::new();
        find_non_switch_indices(&mut idx, args, 2)?;
        let render = parser.render_properties.borrow().clone();
        let current = *parser
            .rule_stack
            .borrow()
            .last()
            .expect("cPropertyCommand::Parse: no open rule (original reads before the stack)");
        let mut rules = parser.rules.borrow_mut();
        let set = &mut rules[(current as isize).cast_unsigned()].property_set;
        if add(render.as_ref(), set, &args[idx[0].wrap::<usize>()], &args[idx[1].wrap::<usize>()])? {
            Ok(())
        } else {
            Err(unknown_render_property())
        }
    }
}

impl SimpleCommandT for PropertyCommand {
    type Parser = RuleParser;

    /// Entry point for the property command's parse, delegating to [`PropertyCommand::parse_with`].
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &RuleParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, &mut |r, s, n, v| add_option_to_set(r, s, n, v))
    }
}

/// The `optionGroup <n>` command, which opens a block containing the `option` and `property` sub-commands. Dropping it drops the block it owns.
pub struct OptionGroupCommand {
    block: BlockCommand,
}

impl OptionGroupCommand {
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| {
            let me: Weak<dyn SimpleCommand> = me.clone();
            OptionGroupCommand { block: BlockCommand::new(me) }
        })
    }
}

impl SimpleCommandT for OptionGroupCommand {
    type Parser = RuleParser;

    /// Parses `optionGroup <n>`. It starts the block first, then requires at least 1 plain argument. The parsed unsigned integer of that argument becomes the current group index. If the number of groups is not greater than that index (compared as unsigned), the groups are resized to index + 1, with new entries as empty option groups.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &RuleParser) -> Result<(), ParseError> {
        self.block.start_block(parser.as_command_parser());
        let mut idx = Vec::new();
        find_non_switch_indices(&mut idx, args, 1)?;
        let group = parse_uint(&args[idx[0].wrap::<usize>()])?.cast_signed();
        parser.option_group.set(group);
        let mut groups = parser.option_groups.borrow_mut();
        if groups.len() as u64 <= i64::from(group).cast_unsigned() {
            groups.resize_with(resize_count(group), OptionGroup::new);
        }
        Ok(())
    }

    /// Registers the `option` and `property` sub-commands for this block, each as a new command instance.
    fn register_commands(&self) {
        self.block.register_command("option", OptionGroupOptionCommand::new());
        self.block.register_command("property", OptionGroupPropertyCommand::new());
    }

    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }

    /// Ends the block by resetting the current group index to -1.
    fn end_block_t(&self, parser: &RuleParser) -> Result<(), ParseError> {
        parser.option_group.set(-1);
        Ok(())
    }
}

/// The `option <n>` command inside an optionGroup block. It has no fields.
pub struct OptionGroupOptionCommand;

impl OptionGroupOptionCommand {
    pub fn new() -> Rc<Self> {
        Rc::new(OptionGroupOptionCommand)
    }
}

impl SimpleCommandT for OptionGroupOptionCommand {
    type Parser = RuleParser;

    /// Parses `option <n>`. It requires at least 1 plain argument and stores the parsed unsigned integer as the current option index. In the current group, if there are not more property sets than that index, the sets are resized to index + 1 with empty sets.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &RuleParser) -> Result<(), ParseError> {
        let mut idx = Vec::new();
        find_non_switch_indices(&mut idx, args, 1)?;
        let option = parse_uint(&args[idx[0].wrap::<usize>()])?.cast_signed();
        parser.option.set(option);
        let mut groups = parser.option_groups.borrow_mut();
        let group = &mut groups[(parser.option_group.get() as isize).cast_unsigned()];
        if group.sets.len() as u64 <= i64::from(option).cast_unsigned() {
            group.sets.resize_with(resize_count(option), PropertySet::default);
        }
        Ok(())
    }
}

/// The `property <name> <value>` command inside an optionGroup block. It has no fields.
pub struct OptionGroupPropertyCommand;

impl OptionGroupPropertyCommand {
    pub fn new() -> Rc<Self> {
        Rc::new(OptionGroupPropertyCommand)
    }

    /// Parses `property <name> <value>` in an optionGroup. It requires at least 2 plain arguments and adds the name and value to the current option's property set in the current group. If the name is unknown, it fails with "Unknown render property".
    pub fn parse_with(
        &self,
        args: &mut [EngineString],
        parser: &RuleParser,
        add: &mut AddOptionFn<'_>,
    ) -> Result<(), ParseError> {
        let mut idx = Vec::new();
        find_non_switch_indices(&mut idx, args, 2)?;
        let render = parser.render_properties.borrow().clone();
        let mut groups = parser.option_groups.borrow_mut();
        let group = &mut groups[(parser.option_group.get() as isize).cast_unsigned()];
        let set = &mut group.sets[(parser.option.get() as isize).cast_unsigned()];
        if add(render.as_ref(), set, &args[idx[0].wrap::<usize>()], &args[idx[1].wrap::<usize>()])? {
            Ok(())
        } else {
            Err(unknown_render_property())
        }
    }
}

impl SimpleCommandT for OptionGroupPropertyCommand {
    type Parser = RuleParser;

    /// Entry point delegating to [`OptionGroupPropertyCommand::parse_with`].
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &RuleParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, &mut |r, s, n, v| add_option_to_set(r, s, n, v))
    }
}

// ---------------------------------------------------------------------------------------------
// RuleParser slots and cRuleCommand (sheet R6-O2-01)

impl RuleParser {
    /// Starts a parse. It runs the command-parser's begin step, then fetches the current render properties from the global game state and stores them, releasing the previous handle only when it changes. It sets the depth to 0, clears the rules and option groups (their drops have no other effect), sets the current option group to -1 and sets a further counter to 0. The rule stack is left unchanged.
    fn parse_begin_rules(&self) {
        self.base.parse_begin_base();
        let app = ctx().sc4();
        let rp = app.get_render_properties();
        let same = match (&rp, &*self.render_properties.borrow()) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = self.render_properties.replace(rp);
            drop(old);
        }
        self.rule_depth.set(0);
        self.rules.borrow_mut().clear();
        self.option_groups.borrow_mut().clear();
        self.option_group.set(-1);
        self.card_found.set(0);
    }

    /// Ends a parse. It releases and clears the render-properties handle, then runs the command-parser's end step.
    fn parse_end_rules(&self) {
        let old = self.render_properties.borrow_mut().take();
        drop(old);
        self.base.parse_end_base();
    }

    /// Registers the base command-parser commands, then `rule` and `partialRule` (each a new rule command), then `optionGroup` and `vendor`.
    fn register_commands_rules(&self) {
        self.base.register_commands_base();
        self.base.register_command("rule", RuleCommand::new());
        self.base.register_command("partialRule", RuleCommand::new());
        self.base.register_command("optionGroup", OptionGroupCommand::new());
        self.base.register_command("vendor", VendorCommand::new());
    }
}

impl Object for RuleParser {
    // Answers interface queries by delegating to the command-parser base's interface lookup. That accepts interface IDs 1 and 0x095035f4 and adds a reference on success.
    framework::interfaces! { RuleParser {
        dyn Object,
        dyn CommandParserInterface,
    } }
    // AddRef / Release: cCommandParser's count, no last-release action: the `Rc` counts.
}

impl CommandParserInterface for RuleParser {
    fn base(&self) -> &CommandParser {
        &self.base
    }
    fn as_parser(&self) -> &dyn CommandParserInterface {
        self
    }
    /// Returns this parser, which is the object the commands receive.
    fn state(&self) -> Option<framework::DynObj> {
        self.me.upgrade().map(|o| framework::answer!(RuleParser, o))
    }
    /// Begins a parse.
    fn parse_begin(&self) {
        self.parse_begin_rules();
    }
    /// Completes a successful parse. The command-parser base's hook does nothing, so this does nothing either.
    fn parse_end_success(&self) {}
    /// Ends a parse.
    fn parse_end(&self) {
        self.parse_end_rules();
    }
    /// Always reports ready to parse.
    fn ready_to_parse(&self) -> bool {
        true
    }
    /// Registers this parser's commands.
    fn register_commands(&self) {
        self.register_commands_rules();
    }
}

/// A stateless simple command for the parser. It has no fields, and dropping it just frees it.
macro_rules! rule_command {
    ($name:ident) => {
        pub struct $name;

        impl $name {
            pub fn new() -> Rc<Self> {
                Rc::new(Self)
            }
        }
    };
}

/// Name-to-index table for rule flags: seven entries plus a terminator. Each index is a bit in the rule's 7-bit bitsets.
static K_RULE_PARSE_CONFIG_FLAGS: [EnumParseInfo; 8] = enum_table(&K_PARSE_CONFIG_FLAGS);
/// Name-to-index table for the config strings: 16 entries plus a terminator. The value is each entry's index.
static K_RULE_PARSE_CONFIG_STRINGS: [EnumParseInfo; 17] = enum_table(&K_PARSE_CONFIG_STRINGS);
/// Name-to-index table for the config numbers: 11 entries plus a terminator. The value is each entry's index.
static K_RULE_PARSE_CONFIG_NUMBERS: [EnumParseInfo; 12] = enum_table(&K_PARSE_CONFIG_NUMBERS);

/// A cEnumParseInfo table whose values are the indices of `names`, NULL-terminated.
// const fn: `as` is the only conversion available in a const context.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
const fn enum_table<const N: usize, const M: usize>(names: &[&'static str; N]) -> [EnumParseInfo; M] {
    let mut t = [EnumParseInfo { name: None, value: 0 }; M];
    let mut i = 0;
    while i < N {
        t[i] = EnumParseInfo { name: Some(names[i]), value: i as i32 };
        i += 1;
    }
    t
}

/// The rule on top of the rule stack (`rules[rule_stack[-1]]`, `movslq -0x4(end)`): the
/// original does not check an empty stack.
fn current_rule(parser: &RuleParser) -> usize {
    (*parser.rule_stack.borrow().last().expect("rule command outside a rule (the original reads before the stack)")
        as isize)
        .cast_unsigned()
}

rule_command!(OptionCommand);
/// Parses `option <a> <b>` in a rule. It requires at least 2 plain arguments, parses both as unsigned integers and pushes the pair onto the current rule's list of option pairs.
impl SimpleCommandT for OptionCommand {
    type Parser = RuleParser;
    /// Entry point for the option command's parse.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &RuleParser) -> Result<(), ParseError> {
        let mut idx = Vec::new();
        find_non_switch_indices(&mut idx, args, 2)?;
        let group = parse_uint(&args[(idx[0] as isize).cast_unsigned()])?.cast_signed();
        let option = parse_uint(&args[(idx[1] as isize).cast_unsigned()])?.cast_signed();
        let r = current_rule(parser);
        parser.rules.borrow_mut()[r].option_group_settings.push((group, option));
        Ok(())
    }
}

rule_command!(HasCommand);
impl SimpleCommandT for HasCommand {
    type Parser = RuleParser;
    /// Parses `has <flag>`. It requires at least 1 plain argument and maps it to a flag index via the rule flag table. In the current rule, that bit is set in both the value bitset and the mask bitset.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &RuleParser) -> Result<(), ParseError> {
        let mut idx = Vec::new();
        find_non_switch_indices(&mut idx, args, 1)?;
        let bit = parse_enum(&args[(idx[0] as isize).cast_unsigned()], &K_RULE_PARSE_CONFIG_FLAGS, None)?;
        let r = current_rule(parser);
        let mut rules = parser.rules.borrow_mut();
        rules[r].flag_values |= 1u64 << bit;
        rules[r].flag_mask |= 1u64 << bit;
        Ok(())
    }
}

rule_command!(HasNoCommand);
impl SimpleCommandT for HasNoCommand {
    type Parser = RuleParser;
    /// Like the has command, but clears the bit at offset 0x20 and sets the bit at offset 0x28.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &RuleParser) -> Result<(), ParseError> {
        let mut idx = Vec::new();
        find_non_switch_indices(&mut idx, args, 1)?;
        let bit = parse_enum(&args[(idx[0] as isize).cast_unsigned()], &K_RULE_PARSE_CONFIG_FLAGS, None)?;
        let r = current_rule(parser);
        let mut rules = parser.rules.borrow_mut();
        rules[r].flag_values &= !(1u64 << bit);
        rules[r].flag_mask |= 1u64 << bit;
        Ok(())
    }
}

/// Requires at least 2 plain arguments. Pushes a pair onto the rule vector the caller picks (offset 0x30 or 0x48): the enum parsed from args[i0] with config strings, and a copy of args[i1].
/// The enum is parsed before the rule is looked up.
fn parse_string_rule(args: &mut [EngineString], parser: &RuleParser, not_match: bool) -> Result<(), ParseError> {
    let mut idx = Vec::new();
    find_non_switch_indices(&mut idx, args, 2)?;
    let which =
        parse_enum(&args[(idx[0] as isize).cast_unsigned()], &K_RULE_PARSE_CONFIG_STRINGS, None)?.cast_unsigned();
    let r = current_rule(parser);
    let value = EngineString::from_str(args[(idx[1] as isize).cast_unsigned()].as_str());
    let mut rules = parser.rules.borrow_mut();
    let v = if not_match { &mut rules[r].string_mismatches } else { &mut rules[r].string_matches };
    v.push((which, value));
    Ok(())
}

rule_command!(StringMatchCommand);
impl SimpleCommandT for StringMatchCommand {
    type Parser = RuleParser;
    /// Applies [`parse_string_rule`] to the offset 0x30 vector.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &RuleParser) -> Result<(), ParseError> {
        parse_string_rule(args, parser, false)
    }
}

rule_command!(StringNotMatchCommand);
impl SimpleCommandT for StringNotMatchCommand {
    type Parser = RuleParser;
    /// Applies [`parse_string_rule`] to the offset 0x48 vector.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &RuleParser) -> Result<(), ParseError> {
        parse_string_rule(args, parser, true)
    }
}

/// Requires at least 2 plain arguments. Pushes a pair onto the rule vector at offset 0x60 (at least) or 0x78 (at most): the enum parsed from args[i0] with number config, and args[i1] parsed as a float and truncated toward zero to an int.
fn parse_number_rule(args: &mut [EngineString], parser: &RuleParser, at_most: bool) -> Result<(), ParseError> {
    let mut idx = Vec::new();
    find_non_switch_indices(&mut idx, args, 2)?;
    let which =
        parse_enum(&args[(idx[0] as isize).cast_unsigned()], &K_RULE_PARSE_CONFIG_NUMBERS, None)?.cast_unsigned();
    let r = current_rule(parser);
    let value = av_iface::types::cvttss2si(parse_float(&args[(idx[1] as isize).cast_unsigned()])?);
    let mut rules = parser.rules.borrow_mut();
    let v = if at_most { &mut rules[r].max_numbers } else { &mut rules[r].min_numbers };
    v.push((which, value));
    Ok(())
}

rule_command!(AtLeastCommand);
impl SimpleCommandT for AtLeastCommand {
    type Parser = RuleParser;
    /// Applies [`parse_number_rule`] to the offset 0x60 vector.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &RuleParser) -> Result<(), ParseError> {
        parse_number_rule(args, parser, false)
    }
}

rule_command!(AtMostCommand);
impl SimpleCommandT for AtMostCommand {
    type Parser = RuleParser;
    /// Applies [`parse_number_rule`] to the offset 0x78 vector.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &RuleParser) -> Result<(), ParseError> {
        parse_number_rule(args, parser, true)
    }
}

rule_command!(CardCommand);
impl SimpleCommandT for CardCommand {
    type Parser = RuleParser;
    /// Requires at least 2 plain arguments. If the vendor string at offset 0x158 is non-empty, the flag at offset 0x150 is clear, and ParseUint(args[i0]) equals the value at offset 0x14c, sets the flag at 0x150 to 1 and stores args[i1] in the string at offset 0x180.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &RuleParser) -> Result<(), ParseError> {
        let mut idx = Vec::new();
        find_non_switch_indices(&mut idx, args, 2)?;
        if !parser.vendor_name.borrow().as_str().is_empty()
            && parser.card_found.get() == 0
            && parse_uint(&args[(idx[0] as isize).cast_unsigned()])? == parser.card_id_14c.get()
        {
            parser.card_found.set(1);
            *parser.card_name.borrow_mut() = EngineString::from_str(args[(idx[1] as isize).cast_unsigned()].as_str());
        }
        Ok(())
    }
}

/// (anonymous `namespace)::cVendorCommand` (cBlockCommandT<RuleParser>), "vendor" with its
/// "card" sub-command.
pub struct VendorCommand {
    block: BlockCommand,
}

impl VendorCommand {
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| {
            let me: Weak<dyn SimpleCommand> = me.clone();
            VendorCommand { block: BlockCommand::new(me) }
        })
    }
}

impl SimpleCommandT for VendorCommand {
    type Parser = RuleParser;
    /// Starts the block via `StartBlock`. Requires at least 2 plain arguments.
    /// When the flag at offset 0x150 is clear, clears the vendor string at 0x158. Then, for each plain argument after the first whose `ParseUint` equals the value at offset 0x148, assigns the first argument to that string (every match assigns again).
    /// A bad number throws with the string already cleared.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &RuleParser) -> Result<(), ParseError> {
        self.block.start_block(parser);
        let mut idx: Vec<i32> = Vec::new();
        find_non_switch_indices(&mut idx, args, 2)?;
        if parser.card_found.get() == 0 {
            *parser.vendor_name.borrow_mut() = EngineString::new();
            let mut i = 1usize;
            while i < idx.len() {
                if parse_uint(&args[(idx[i] as isize).cast_unsigned()])? == parser.vendor_id_148.get() {
                    *parser.vendor_name.borrow_mut() =
                        EngineString::from_str(args[(idx[0] as isize).cast_unsigned()].as_str());
                }
                i += 1;
            }
        }
        Ok(())
    }
    /// Registers a card command under the name "card".
    fn register_commands(&self) {
        self.block.register_command("card", CardCommand::new());
    }
    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }
    /// Nothing to do when the block ends.
    fn end_block_t(&self, _parser: &RuleParser) -> Result<(), ParseError> {
        Ok(())
    }
}

/// Block command handling the "rule" and "partialRule" commands.
/// Dropping it releases the wrapped block command and its storage.
pub struct RuleCommand {
    block: BlockCommand,
}

impl RuleCommand {
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| {
            let me: Weak<dyn SimpleCommand> = me.clone();
            RuleCommand { block: BlockCommand::new(me) }
        })
    }
}

/// The name of a rule given without one: the previous rule's name plus this suffix.
const PARTIAL_NAME_SUFFIX: &str = ">";

impl SimpleCommandT for RuleCommand {
    type Parser = RuleParser;

    /// Starts the block via `StartBlock`, then creates a new rule named "unknown".
    /// The rule is named after the first non-switch argument. If there is none, it is named as the last rule's name plus ">"; with no earlier rule it stays "unknown".
    /// The rule is partial (flag at offset 0x1c set to 1) when the command is "partialRule". When the command is not "partialRule", a `-partial` switch also makes it partial. A `-any` switch sets the flag at offset 0x1d.
    /// The rule's depth (offset 0x18) is set from the parser's depth (offset 0xe8). Its index is pushed onto the rule stack, a copy is added to the rules, and the depth is incremented.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &RuleParser) -> Result<(), ParseError> {
        self.block.start_block(parser);
        let mut rule = ConfigRule::new();
        let mut indices: Vec<i32> = Vec::new();
        find_non_switch_indices(&mut indices, args, 0)?;
        if let Some(&first) = indices.first() {
            rule.name = args[first.wrap::<usize>()].as_str().to_string();
        } else if let Some(last) = parser.rules.borrow().last() {
            rule.name = format!("{}{}", last.name, PARTIAL_NAME_SUFFIX);
        }
        if args[0].as_str() == "partialRule" || find_switch_argument_indices(&mut indices, args, "partial", 0)? {
            rule.continue_flag = 1;
        }
        if find_switch_argument_indices(&mut indices, args, "any", 0)? {
            rule.match_any = 1;
        }
        rule.depth = parser.rule_depth.get();
        // (end - begin) >> 4 times 0xeeeeeeef (the inverse of 15): the rule count as an int.
        let index = parser.rules.borrow().len().trunc::<i32>();
        parser.rule_stack.borrow_mut().push(index);
        parser.rules.borrow_mut().push(rule.clone());
        parser.rule_depth.set(parser.rule_depth.get().wrapping_add(1));
        Ok(())
    }

    /// Registers simple commands "property", "option", "has", "hasNo", "stringMatch", "stringNotMatch", "atLeast" and "atMost", in that order.
    fn register_commands(&self) {
        self.block.register_command("property", PropertyCommand::new());
        self.block.register_command("option", OptionCommand::new());
        self.block.register_command("has", HasCommand::new());
        self.block.register_command("hasNo", HasNoCommand::new());
        self.block.register_command("stringMatch", StringMatchCommand::new());
        self.block.register_command("stringNotMatch", StringNotMatchCommand::new());
        self.block.register_command("atLeast", AtLeastCommand::new());
        self.block.register_command("atMost", AtMostCommand::new());
    }

    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }

    /// Decrements the depth (offset 0xe8) and pops one entry from the rule stack.
    /// On an empty stack the stack is left empty rather than underflowing.
    fn end_block_t(&self, parser: &RuleParser) -> Result<(), ParseError> {
        parser.rule_depth.set(parser.rule_depth.get().wrapping_sub(1));
        parser.rule_stack.borrow_mut().pop();
        Ok(())
    }
}

#[cfg(test)]
mod tests_option_group_commands;

#[cfg(test)]
pub(crate) mod tests_parser_ctor_and_register;

#[cfg(test)]
mod tests_add_option_and_vendor;
