//! Command parser for the resource scripts (effects, rules): [`CommandParser`] plus the support helpers it uses.
//! Parse errors are the `Err` of a `Result` returned by every `Parse`, not exceptions, so they reach whoever catches them the same way.
//! [`CommandParserInterface`] has no separate definition: it is defined here, with the [`CommandParser`] behaviour as default methods. A derived parser embeds a [`CommandParser`] and returns it from `base()`.
//! [`EngineString`] is UTF-8. Every split point is an ASCII byte, so slices always fall on char boundaries.

use framework::object::RoleLookup;
use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use av_iface::EngineString;
use av_iface::types::{Vector2, Vector3};
use framework::Object;
use framework::object::IID_OBJECT;

/// Interface ID of [`CommandParserInterface`]; `query_interface` answers to it.
pub const IID_ICOMMAND_PARSER: u32 = 0x095035f4;

const NPOS: usize = usize::MAX;

// Characters that mark an unprocessed switch: `-`.
const K_UNPROCESSED_SWITCH_CHARS: &[u8] = b"-";
/// `nSCRes::kComment`: "#" (`movw $0x2302`).
const K_COMMENT: &[u8] = b"#";
/// `nSCRes::kWhiteSpace`: " \t\n\r" (`movl $0xd0a0920`).
const K_WHITE_SPACE: &[u8] = b" \t\n\r";
/// `nSCRes::kQuotes`: "'\"" (`movw $0x2227`).
const K_QUOTES: &[u8] = b"'\"";
/// `nSCRes::kOpenBrackets`: "[({" (`movl $0x7b285b`).
const K_OPEN_BRACKETS: &[u8] = b"[({";
/// `nSCRes::kCloseBrackets`: "])}" (`movl $0x7d295d`).
const K_CLOSE_BRACKETS: &[u8] = b"])}";
/// `nSCRes::kVariableStart`: "$" (`movw $0x2402`).
const K_VARIABLE_START: &[u8] = b"$";
/// Stop characters: whitespace plus open brackets.
const K_STOP_CHARS: &[u8] = b" \t\n\r[({";
/// Stop characters plus quote characters.
const K_STOP_CHARS_PLUS_QUOTES: &[u8] = b" \t\n\r[({'\"";

/// `std::string::find(char)` over a constant.
fn find_byte(set: &[u8], c: u8) -> usize {
    set.iter().position(|&b| b == c).unwrap_or(NPOS)
}

/// `std::string::find(char, pos)`.
fn find_from(s: &[u8], c: u8, pos: usize) -> usize {
    if pos >= s.len() {
        return NPOS;
    }
    s[pos..].iter().position(|&b| b == c).map_or(NPOS, |i| i + pos)
}

/// `std::string::find_first_of(set, pos)`.
fn find_first_of(s: &[u8], set: &[u8], pos: usize) -> usize {
    if pos >= s.len() || set.is_empty() {
        return NPOS;
    }
    s[pos..].iter().position(|b| set.contains(b)).map_or(NPOS, |i| i + pos)
}

/// `std::string::substr(pos, n)` as text (positions are ASCII split points).
fn substr(s: &str, pos: usize, n: usize) -> &str {
    let end = if n > s.len() - pos { s.len() } else { pos + n };
    &s[pos..end]
}

/// `isalpha` of the "C" `_DefaultRuneLocale` (bit 0x100); a negative `char` goes through
/// `__maskrune` and is never alpha.
fn is_alpha(c: u8) -> bool {
    c.is_ascii_alphabetic()
}

/// Nothing to do at start-up: the header constants are plain data here.
pub fn static_init() {}

// ---------------------------------------------------------------------------------------------
// cParseError

/// A parse error: a numeric code and a text message. Dropping it frees the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// 1 from the format-string constructor, the explicit code from the other one.
    pub code: u32,
    /// The formatted text.
    pub message: String,
}

impl ParseError {
    /// Creates an error with code 1 and the given text, which the caller has already formatted.
    pub fn new(message: impl Into<String>) -> Self {
        Self::with_code(1, message)
    }

    /// Creates an error with the given code and text.
    pub fn with_code(code: u32, message: impl Into<String>) -> Self {
        let mut message = message.into();
        // vsnprintf(buffer, 2048, ...): at most 2047 bytes survive (cut on a char boundary).
        if message.len() > 2047 {
            let mut n = 2047;
            while !message.is_char_boundary(n) {
                n -= 1;
            }
            message.truncate(n);
        }
        Self { code, message }
    }

    /// The error message text.
    pub fn what(&self) -> &str {
        &self.message
    }
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

// ---------------------------------------------------------------------------------------------
// Commands

/// `nSCRes::cSimpleCommand` (abstract): slot 0/1 dtors, slot 2 Parse, slot 3 `RegisterCommands`;
/// cBlockCommand adds slot 4 `StartBlock` and slot 5 `EndBlock`.
pub trait SimpleCommand: Any {
    /// slot 2 `Parse(std::vector`<EngineString>&, cICommandParser*) (pure in cSimpleCommand).
    fn parse(&self, args: &mut Vec<EngineString>, parser: &dyn CommandParserInterface) -> Result<(), ParseError>;
    /// Simple commands register no sub-commands, so there is nothing to do.
    fn register_commands(&self) {}
    /// The cBlockCommand part (sub-command map, `StartBlock`), `None` for a plain command.
    fn block(&self) -> Option<&BlockCommand> {
        None
    }
    /// Default end-of-block handling does nothing.
    fn end_block(&self, _parser: &dyn CommandParserInterface) -> Result<(), ParseError> {
        Ok(())
    }
}

/// How a typed command finds its parser type from the `cICommandParser*` it gets: the original
/// calls `State()` (slot 13, the derived `this`) and casts. A derived parser implements it with
/// [`with_state_face`] (the typed face its `state()` hands out); [`CommandParser`] itself uses
/// `base()`.
pub trait FromState {
    /// Runs `f` on the parser `State()` names.
    fn with_state<R>(parser: &dyn CommandParserInterface, f: impl FnOnce(&Self) -> R) -> R;
}

impl FromState for CommandParser {
    fn with_state<R>(parser: &dyn CommandParserInterface, f: impl FnOnce(&Self) -> R) -> R {
        f(parser.base())
    }
}

/// Passes the parser's state, viewed as the derived parser type `P`, to `f`. Panics if the parser is not a `P`, since a command must only be registered on its own parser type.
pub fn with_state_face<P: framework::object::InterfaceId, R>(
    parser: &dyn CommandParserInterface,
    f: impl FnOnce(&P) -> R,
) -> R {
    let p = parser
        .state()
        .and_then(|s| s.role::<P>())
        .unwrap_or_else(|| panic!("State() is not a {}", std::any::type_name::<P>()));
    f(&p)
}

/// `nSCRes::cSimpleCommandT`<P> / cBlockCommandT<P>: a command whose typed slots take the parser `P`
/// (simple: slot 4 Parse(args, P*); block: slot 6 Parse(args, P*), slot 7 EndBlock(P*)).
pub trait SimpleCommandT: 'static {
    type Parser: FromState + ?Sized;
    /// Typed Parse (slot 4 of cSimpleCommandT, slot 6 of cBlockCommandT).
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &Self::Parser) -> Result<(), ParseError>;
    /// Simple commands register no sub-commands, so there is nothing to do.
    fn register_commands(&self) {}
    /// `Some` for a cBlockCommandT.
    fn block(&self) -> Option<&BlockCommand> {
        None
    }
    /// Typed `EndBlock` (slot 7 of cBlockCommandT).
    fn end_block_t(&self, _parser: &Self::Parser) -> Result<(), ParseError> {
        Ok(())
    }
}

impl<T: SimpleCommandT> SimpleCommand for T {
    /// Fetches the parser's state, then runs the typed parse with the arguments. Its result is returned unchanged. Used by both the rule and effects parsers.
    fn parse(&self, args: &mut Vec<EngineString>, parser: &dyn CommandParserInterface) -> Result<(), ParseError> {
        T::Parser::with_state(parser, |p| self.parse_t(args, p))
    }

    fn register_commands(&self) {
        SimpleCommandT::register_commands(self);
    }

    fn block(&self) -> Option<&BlockCommand> {
        SimpleCommandT::block(self)
    }

    /// Fetches the parser's state, then forwards the end-of-block to the typed handler. Used by both the rule and effects parsers.
    fn end_block(&self, parser: &dyn CommandParserInterface) -> Result<(), ParseError> {
        T::Parser::with_state(parser, |p| self.end_block_t(p))
    }
}

/// A block command: its sub-commands, kept by name in key order. Dropping the block drops them in that order.
/// Returned by [`SimpleCommand::block`] for the owning block command.
pub struct BlockCommand {
    /// The block command itself (`this` of `StartBlock`).
    me: Weak<dyn SimpleCommand>,
    /// Sub-commands by name.
    pub commands: RefCell<BTreeMap<String, Rc<dyn SimpleCommand>>>,
}

impl BlockCommand {
    /// Creates a block command with no sub-commands. `me` is a weak reference to the owning command, taken from `Rc::new_cyclic`.
    pub fn new(me: Weak<dyn SimpleCommand>) -> Self {
        Self { me, commands: RefCell::new(BTreeMap::new()) }
    }

    /// Starts the block by pushing it onto the parser's block stack.
    pub fn start_block(&self, parser: &dyn CommandParserInterface) {
        let me = self.me.upgrade().expect("cBlockCommand::StartBlock: command dropped");
        parser.base().block_stack.borrow_mut().push(me);
    }

    /// Registers a sub-command under `name`, replacing any earlier one with that name, then lets it register its own sub-commands.
    // The callers hand over their reference; changing the signature would touch other crates.
    #[allow(clippy::needless_pass_by_value, reason = "the command table keeps the Rc; callers pass a fresh one")]
    pub fn register_command(&self, name: &str, command: Rc<dyn SimpleCommand>) {
        self.commands.borrow_mut().insert(name.to_string(), command.clone());
        command.register_commands();
    }
}

// ---------------------------------------------------------------------------------------------
// cMacroDefinition

/// A macro definition.
/// Its identifier is a string, its parameters are a list of strings,
/// and its recorded commands are a list of lists of strings.
#[derive(Default)]
pub struct MacroDefinition {
    pub name: String,
    pub params: Vec<EngineString>,
    pub commands: Vec<Vec<EngineString>>,
}

fn clone_args(args: &[EngineString]) -> Vec<EngineString> {
    args.iter().map(|a| EngineString::from_str(a.as_str())).collect()
}

impl MacroDefinition {
    /// Adds a command to a macro body. A nested `define` is an error; anything else is appended to the command list.
    pub fn add_command(&mut self, args: &[EngineString]) -> Result<(), ParseError> {
        if args[0].as_str() == "define" {
            return Err(ParseError::new("Nested definitions not allowed"));
        }
        self.commands.push(clone_args(args));
        Ok(())
    }

    /// Substitutes macro parameters: each `%name` or `%{name` becomes the argument at that parameter's position. An unknown name, or a macro with no parameters, is an error and the string is left unchanged.
    /// Other `%` variables are substituted too: a `}` right after a name is consumed even without an opening `{`. A value preceded by whitespace (or the start) and followed by whitespace (or the end) is wrapped in parentheses unless it is the whole string.
    pub fn substitute_params(&self, s: &mut EngineString, args: &[EngineString]) -> Result<(), ParseError> {
        let text = s.as_str().to_string();
        let b = text.as_bytes();
        let size = b.len();
        let mut out = String::new();
        let mut pos: usize = 0;
        while pos < size {
            let pct = find_from(b, b'%', pos);
            // append(data + pos, min(size - pos, int(pct - pos))): npos gives the rest.
            out.push_str(substr(&text, pos, pct.wrapping_sub(pos)));
            if pct == NPOS {
                break;
            }
            let mut var = pct;
            let mut name_start = pct + 1;
            if size > pct + 1 && b[pct + 1] == b'{' {
                var = pct + 1;
                name_start = pct + 2;
            }
            let mut n = 0;
            while name_start + n < size && is_name_char(b[name_start + n]) {
                n += 1;
            }
            let end = name_start + n;
            let name = &text[name_start..end];
            let found = if self.params.is_empty() { None } else { self.params.iter().position(|p| p.as_str() == name) };
            let Some(i) = found else {
                return Err(ParseError::new(format!("Unknown parameter: '{name}'")));
            };
            let space_before = var == 0 || find_byte(K_WHITE_SPACE, b[var - 1]) != NPOS;
            let paren = if var == 0 && end == size {
                false
            } else if space_before {
                end == size || find_byte(K_WHITE_SPACE, b[end]) != NPOS
            } else {
                false
            };
            if paren {
                out.push('(');
            }
            out.push_str(args[i].as_str());
            if paren {
                out.push(')');
            }
            pos = if size > end { end + usize::from(b[end] == b'}') } else { end };
        }
        *s = EngineString::from_str(&out);
        Ok(())
    }
}

/// Whether a byte may appear in a `%name`: an ASCII letter, a digit, `_` or `:`.
fn is_name_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b':'
}

// ---------------------------------------------------------------------------------------------
// cCommandParser

/// The plain-data state of [`CommandParser`].
#[derive(Clone, Copy)]
struct ParserState {
    /// Reference count.
    ref_count: u32,
    /// 1 from the constructor, 0 when parsing begins.
    version: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<ParserState>();
};

/// Base command parser: a registry of commands and macros, plus the namespace and variable state.
/// Dropping the parser frees its macros, commands and variables. No shutdown runs on drop, because the struct is built with `..` update syntax, which a `Drop` type forbids. Shutdown has no other effect, so the field drops leave the same state.
pub struct CommandParser {
    /// Plain-data state; never borrowed across a call out of this object.
    st: RefCell<ParserState>,
    /// A map from command name to its index in `commands`.
    pub command_index: RefCell<BTreeMap<String, i32>>,
    /// A list of simple commands.
    pub commands: RefCell<Vec<Rc<dyn SimpleCommand>>>,
    /// A list of block commands, the open blocks (`StartBlock` pushes).
    pub block_stack: RefCell<Vec<Rc<dyn SimpleCommand>>>,
    /// A map from string to string, the variables (keyed by namespace-qualified name).
    pub variables: RefCell<BTreeMap<String, String>>,
    /// A list of integers, the namespace length before each `PushNamespace`.
    pub namespace_stack: RefCell<Vec<i32>>,
    /// A string, the current namespace prefix ("a:b:").
    pub namespace: RefCell<EngineString>,
    /// The macro being defined.
    /// In the original it does not own the macro; it points into `macros`.
    pub current_macro: RefCell<Option<Rc<RefCell<MacroDefinition>>>>,
    /// A map from macro name to index in `macros`.
    pub macro_index: RefCell<BTreeMap<String, i32>>,
    /// A list of macro definitions.
    pub macros: RefCell<Vec<Rc<RefCell<MacroDefinition>>>>,
}

impl CommandParser {
    /// Empty state with a count of 0 and a second counter set to 1. For a parser embedded in a derived one.
    pub fn new_base() -> Self {
        Self {
            st: RefCell::new(ParserState { ref_count: 0, version: 1 }),
            command_index: RefCell::new(BTreeMap::new()),
            commands: RefCell::new(Vec::new()),
            block_stack: RefCell::new(Vec::new()),
            variables: RefCell::new(BTreeMap::new()),
            namespace_stack: RefCell::new(Vec::new()),
            namespace: RefCell::new(EngineString::new()),
            current_macro: RefCell::new(None),
            macro_index: RefCell::new(BTreeMap::new()),
            macros: RefCell::new(Vec::new()),
        }
    }

    /// Creates a standalone parser behind a shared pointer.
    pub fn new() -> Rc<Self> {
        Rc::new(Self::new_base())
    }

    /// Whether this object answers to the base or command-parser interface ID.
    pub fn accepts_iid(iid: u32) -> bool {
        iid == IID_OBJECT || iid == IID_ICOMMAND_PARSER
    }

    /// Increments the reference count.
    pub fn add_ref_base(&self) -> u32 {
        let mut st = self.st.borrow_mut();
        st.ref_count = st.ref_count.wrapping_add(1);
        st.ref_count
    }

    /// The current reference count.
    pub fn ref_count(&self) -> u32 {
        self.st.borrow().ref_count
    }

    /// The version counter: 1 from the constructor, 0 once parsing begins.
    pub fn version(&self) -> u32 {
        self.st.borrow().version
    }

    /// Sets the version counter.
    pub fn set_version(&self, v: u32) {
        self.st.borrow_mut().version = v;
    }

    /// Releases a reference. At the last one nothing is decremented and 0 is returned; otherwise the count drops.
    /// Nothing is freed here: the object goes away when its last `Rc` is dropped.
    pub fn release_base(&self) -> u32 {
        let mut st = self.st.borrow_mut();
        if st.ref_count < 2 {
            return 0;
        }
        st.ref_count -= 1;
        st.ref_count
    }

    /// Empties the macro map and frees the macros. The current macro pointer is not cleared, so it keeps its macro alive.
    pub fn clear_macros(&self) {
        self.macro_index.borrow_mut().clear();
        let macros = std::mem::take(&mut *self.macros.borrow_mut());
        drop(macros);
    }

    /// Shuts the parser down: clears macros, empties the command map, frees the commands in registration order, and empties the command list.
    pub fn shutdown_base(&self) {
        self.clear_macros();
        self.command_index.borrow_mut().clear();
        let cmds = std::mem::take(&mut *self.commands.borrow_mut());
        drop(cmds);
    }

    /// Begins a parse: resets the counter to 0, clears the namespace and its stack, and clears macros.
    pub fn parse_begin_base(&self) {
        self.set_version(0);
        *self.namespace.borrow_mut() = EngineString::new();
        self.namespace_stack.borrow_mut().clear();
        self.clear_macros();
    }

    /// Ends a parse by clearing the current macro.
    pub fn parse_end_base(&self) {
        *self.current_macro.borrow_mut() = None;
    }

    /// Sets a variable under the current namespace plus `name`.
    pub fn set_variable_base(&self, name: &str, value: &str) {
        let mut key = self.namespace.borrow().as_str().to_string();
        key.push_str(name);
        self.variables.borrow_mut().insert(key, value.to_string());
    }

    /// Enters a namespace: records the current namespace length, then appends `name` and `:`.
    pub fn push_namespace_base(&self, name: &str) {
        let mut ns = self.namespace.borrow_mut();
        self.namespace_stack.borrow_mut().push(ns.as_str().len().trunc::<i32>());
        ns.append(name);
        ns.append(":");
    }

    /// Leaves the current namespace, restoring the length saved when it was entered. Panics if no namespace was entered.
    pub fn pop_namespace_base(&self) {
        let len = (*self.namespace_stack.borrow().last().expect("PopNamespace: empty namespace stack")).wrap::<usize>();
        let mut ns = self.namespace.borrow_mut();
        assert!(len <= ns.as_str().len(), "PopNamespace: std::out_of_range");
        let kept = ns.as_str()[..len].to_string();
        *ns = EngineString::from_str(&kept);
        drop(ns);
        self.namespace_stack.borrow_mut().pop();
    }

    /// Removes every variable whose name starts with the given prefix (all of them for an empty prefix). The prefix is used as given; the current namespace is not prepended.
    pub fn purge_namespace_base(&self, name: &str) {
        let prefix = name.as_bytes();
        self.variables.borrow_mut().retain(|k, _| !k.as_bytes().starts_with(prefix));
    }

    /// Looks up a variable: tries the current namespace plus `name`, then drops one namespace level at a time, innermost first, until it is found. Returns `None` if no level has it.
    pub fn variable_base(&self, name: &str) -> Option<String> {
        let ns = self.namespace.borrow().as_str().to_string();
        let stack = self.namespace_stack.borrow();
        let vars = self.variables.borrow();
        let mut key = ns.clone();
        // ((end - begin) << 30) - 2^32 >> 32: the element count minus one, as a signed int.
        let mut level = stack.len().wrap::<i64>() - 1;
        loop {
            key.push_str(name);
            let found = vars.get(&key);
            if level < 0 || found.is_some() {
                return found.cloned();
            }
            // assign(data, min(size, stack[level])): the int is widened to size_t.
            let keep = (i64::from(stack[level.wrap::<usize>()]).cast_unsigned()).min(ns.len() as u64).wrap::<usize>();
            key = ns[..keep].to_string();
            level -= 1;
        }
    }

    /// Registers a command under `name`, so the name points at the new command even if it was used before, then lets the command register its own sub-commands.
    // The callers hand over their reference; changing the signature would touch other crates.
    #[allow(clippy::needless_pass_by_value, reason = "the command list keeps the Rc; callers pass a fresh one")]
    pub fn register_command(&self, name: &str, command: Rc<dyn SimpleCommand>) {
        let n = self.commands.borrow().len().trunc::<i32>();
        self.command_index.borrow_mut().insert(name.to_string(), n);
        self.commands.borrow_mut().push(command.clone());
        command.register_commands();
    }

    /// Registers the built-in commands. Each of the five `set*` names gets its own set command.
    pub fn register_commands_base(&self) {
        self.register_command("end", Rc::new(EndBlockCommand));
        self.register_command("version", Rc::new(VersionCommand));
        self.register_command("list", Rc::new(ListCommandsCommand));
        self.register_command("trace", Rc::new(TraceCommand));
        self.register_command("set", Rc::new(SetCommand));
        self.register_command("seti", Rc::new(SetCommand));
        self.register_command("setf", Rc::new(SetCommand));
        self.register_command("setc", Rc::new(SetCommand));
        self.register_command("setv3", Rc::new(SetCommand));
        self.register_command("eval", Rc::new(EvalCommand));
        self.register_command("define", Rc::new(DefineCommand));
        self.register_command("enddef", Rc::new(EndDefCommand));
        self.register_command("create", Rc::new(CreateCommand));
        self.register_command("arrayCreate", Rc::new(ArrayCreateCommand));
        self.register_command("namespace", NamespaceCommand::new());
    }
}

/// `nSCRes::cICommandParser` (IID 0x095035f4): the parser interface. The default bodies are the
/// cCommandParser ones; a derived parser overrides what its vtable overrides.
pub trait CommandParserInterface: Object {
    /// The cCommandParser part of the object.
    fn base(&self) -> &CommandParser;
    /// `this` as the interface (the `cICommandParser*` passed to the commands).
    fn as_parser(&self) -> &dyn CommandParserInterface;

    /// Initialises the parser by registering the built-in commands.
    fn init(&self) {
        self.register_commands();
    }
    fn shutdown(&self) {
        self.base().shutdown_base();
    }
    fn parse_begin(&self) {
        self.base().parse_begin_base();
    }
    /// Does nothing on a successful parse end.
    fn parse_end_success(&self) {}
    fn parse_end(&self) {
        self.base().parse_end_base();
    }
    fn parse_command(&self, command: &str) -> Result<(), ParseError> {
        self.as_parser().parse_command_base(command)
    }
    fn set_variable(&self, name: &str, value: &str) {
        self.base().set_variable_base(name, value);
    }
    fn push_namespace(&self, name: &str) {
        self.base().push_namespace_base(name);
    }
    fn pop_namespace(&self) {
        self.base().pop_namespace_base();
    }
    fn purge_namespace(&self, name: &str) {
        self.base().purge_namespace_base(name);
    }
    /// Returns the derived parser as a typed face of its own `Rc`, which [`with_state_face`] reads. A parser whose commands take only the base returns `None` (they use `base()`).
    fn state(&self) -> Option<framework::DynObj> {
        None
    }
    /// Always ready to parse.
    fn ready_to_parse(&self) -> bool {
        true
    }
    /// Returns the value of the named variable, or `None` if it is not set.
    fn variable(&self, name: &str) -> Option<String> {
        self.base().variable_base(name)
    }
    /// Registers the built-in commands with the parser.
    fn register_commands(&self) {
        self.base().register_commands_base();
    }
}
framework::interface_id!(dyn CommandParserInterface = IID_ICOMMAND_PARSER);

impl dyn CommandParserInterface + '_ {
    /// Splits the command line into arguments and, if there is at least one, runs them through `parse_command_arguments`.
    pub fn parse_command_base(&self, command: &str) -> Result<(), ParseError> {
        let mut args = Vec::new();
        split_into_arguments(&mut args, command)?;
        if !args.is_empty() {
            self.parse_command_arguments(&mut args)?;
        }
        Ok(())
    }

    /// While a macro is being defined, everything except `enddef` is recorded. Otherwise the variables are substituted, the open blocks are searched from the innermost (a block command must leave no `-x` switch behind: "Unexpected switch: %s"), then the top-level commands ("Unknown command '%s'").
    /// The `bool` is false on every normal return. The macro path returns the result of adding the command, which no caller reads.
    pub fn parse_command_arguments(&self, args: &mut Vec<EngineString>) -> Result<bool, ParseError> {
        let base = self.base();
        let current = base.current_macro.borrow().clone();
        if let Some(m) = current
            && args[0].as_str() != "enddef"
        {
            m.borrow_mut().add_command(args)?;
            return Ok(false);
        }
        let mut i = 0;
        while i < args.len() {
            self.substitute_variables(&mut args[i])?;
            i += 1;
        }
        let mut b = base.block_stack.borrow().len().trunc::<i32>() - 1;
        while b >= 0 {
            let block = base.block_stack.borrow()[b.wrap::<usize>()].clone();
            if let Some(bc) = block.block() {
                let found = {
                    let map = bc.commands.borrow();
                    if map.is_empty() { None } else { map.get(args[0].as_str()).cloned() }
                };
                if let Some(cmd) = found {
                    cmd.parse(args, self)?;
                    if !unhandled_switches_are_present(args) {
                        return Ok(false);
                    }
                    let mut idx = Vec::new();
                    find_unhandled_switch_indices(&mut idx, args);
                    return Err(ParseError::new(format!(
                        "Unexpected switch: {}",
                        args[idx[0].wrap::<usize>()].as_str()
                    )));
                }
            }
            b -= 1;
        }
        let index = base.command_index.borrow().get(args[0].as_str()).copied();
        match index {
            Some(index) => {
                let cmd = base.commands.borrow()[index.wrap::<usize>()].clone();
                cmd.parse(args, self)?;
                Ok(false)
            }
            None => Err(ParseError::new(format!("Unknown command '{}'", args[0].as_str()))),
        }
    }

    /// Replaces every `$name` or `${name` (name made of alphanumerics, `_` and `:`) with the variable's value, failing with "Unknown variable: '%s'" if it is unset. A `}` right after the name is consumed even without a `{`.
    /// Outside braces, a variable preceded by whitespace (or the start) and followed by whitespace (or the end) is wrapped in "(...)", unless it is the whole string.
    pub fn substitute_variables(&self, s: &mut EngineString) -> Result<(), ParseError> {
        let text = s.as_str().to_string();
        let b = text.as_bytes();
        let size = b.len();
        let mut out = String::new();
        let mut pos: usize = 0;
        while pos < size {
            let mut var = find_first_of(b, K_VARIABLE_START, pos);
            out.push_str(substr(&text, pos, var.wrapping_sub(pos)));
            if var == NPOS {
                break;
            }
            let mut name_start = var + 1;
            if size > var + 1 && b[var + 1] == b'{' {
                name_start = var + 2;
                var += 1;
            }
            let mut n = 0;
            while name_start + n < size {
                let c = b[name_start + n];
                if !(c.is_ascii_alphanumeric() || c == b'_' || c == b':') {
                    break;
                }
                n += 1;
            }
            let end = name_start + n;
            let name = &text[name_start..end];
            let Some(value) = self.variable(name) else {
                return Err(ParseError::new(format!("Unknown variable: '{name}'")));
            };
            let space_before = var == 0 || find_byte(K_WHITE_SPACE, b[var - 1]) != NPOS;
            let paren = if var == 0 && end == size {
                false
            } else if space_before {
                end == size || find_byte(K_WHITE_SPACE, b[end]) != NPOS
            } else {
                false
            };
            if paren {
                out.push('(');
            }
            out.push_str(&value);
            if paren {
                out.push(')');
            }
            pos = if size > end { end + usize::from(b[end] == b'}') } else { end };
        }
        *s = EngineString::from_str(&out);
        Ok(())
    }
}

impl Object for CommandParser {
    // Interface queries for the base interface ids return this object with an added reference.
    framework::interfaces! { CommandParser {
        dyn Object,
        dyn CommandParserInterface,
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.add_ref_base(),
            framework::refcount::Op::Release => self.release_base(),
            framework::refcount::Op::Get => self.ref_count(),
        }
    }
}

impl CommandParserInterface for CommandParser {
    fn base(&self) -> &CommandParser {
        self
    }
    fn as_parser(&self) -> &dyn CommandParserInterface {
        self
    }
}

// Helper functions used by the parser.

/// Everything from the first `#` on is a comment. Arguments are split on whitespace. An argument starting with an open bracket runs to its matching close bracket (same kind; "Missing end bracket", code 6) and keeps only the inside. Quotes inside an argument are removed and their contents kept ("Missing end quote", code 5). Returns the argument count.
/// Known bug kept for compatibility: a character's index in the bracket, stop and quote tables is compared with the comment position rather than `npos`. So when a `#` appears early in the line, a bracket or quote can be treated as plain and its stop character skipped.
pub fn split_into_arguments(out: &mut Vec<EngineString>, line: &str) -> Result<usize, ParseError> {
    let s = line.as_bytes();
    let len = s.len();
    let end = find_first_of(s, K_COMMENT, 0); // kComment is one char: find == find_first_of
    // The old elements are destroyed from the back.
    while out.pop().is_some() {}
    let mut pos: usize = 0;
    'outer: while pos < end {
        while pos < len && find_byte(K_WHITE_SPACE, s[pos]) != NPOS {
            pos += 1;
        }
        if pos >= len {
            break;
        }
        let mut tok = pos;
        if tok >= end {
            return Ok(out.len());
        }
        out.push(EngineString::new());
        let bi = find_byte(K_OPEN_BRACKETS, s[tok]);
        if bi < end {
            let open = s[tok];
            let close = K_CLOSE_BRACKETS[bi];
            let mut c = tok;
            let mut o = tok;
            loop {
                c = find_from(s, close, c.wrapping_add(1));
                o = find_from(s, open, o.wrapping_add(1));
                if c >= end {
                    return Err(ParseError::with_code(6, "Missing end bracket"));
                }
                if o >= c {
                    break;
                }
            }
            out.last_mut().unwrap().append(substr(line, tok + 1, c - tok - 1));
            pos = c + 1;
            continue 'outer;
        }
        loop {
            let stop = find_first_of(s, K_STOP_CHARS_PLUS_QUOTES, tok);
            out.last_mut().unwrap().append(substr(line, tok, stop.wrapping_sub(tok)));
            if stop >= end {
                return Ok(out.len());
            }
            if find_byte(K_STOP_CHARS, s[stop]) < end {
                pos = stop;
                continue 'outer;
            }
            let mut next = stop;
            if find_byte(K_QUOTES, s[stop]) < end {
                let q = find_from(s, s[stop], stop + 1);
                if q >= end {
                    return Err(ParseError::with_code(5, "Missing end quote"));
                }
                out.last_mut().unwrap().append(substr(line, stop + 1, q - stop - 1));
                next = q;
            }
            tok = next + 1;
        }
    }
    Ok(out.len())
}

/// An argument after the first that looks like an unprocessed switch: at least 2 chars, the
/// first in kUnprocessedSwitchChars, the second alpha.
fn is_unhandled_switch(a: &EngineString) -> bool {
    let b = a.as_str().as_bytes();
    b.len() >= 2 && find_byte(K_UNPROCESSED_SWITCH_CHARS, b[0]) != NPOS && is_alpha(b[1])
}

/// Returns true if any argument from index 1 on is an unprocessed switch ("-x").
pub fn unhandled_switches_are_present(args: &[EngineString]) -> bool {
    args.iter().skip(1).any(is_unhandled_switch)
}

/// Clears `out`, collects the indices (from 1) of the unprocessed switches, and returns whether there is any.
pub fn find_unhandled_switch_indices(out: &mut Vec<i32>, args: &[EngineString]) -> bool {
    out.clear();
    if args.len() >= 2 {
        for (i, a) in args.iter().enumerate().skip(1) {
            if is_unhandled_switch(a) {
                out.push(i.trunc::<i32>());
            }
        }
    }
    !out.is_empty()
}

// The built-in commands take the parser itself as their context. Their parse goes through the parser's `state()`, which is the object itself, and the command bodies call the parser's methods (argument parsing substitutes through `variable`, namespace commands call `push_namespace`). So they implement [`SimpleCommand`] directly and keep the [`ICommandParser`]. Dropping one just releases its `Rc`.

/// Simple and block commands fetch the parser's `state()` and pass it to the typed `parse` or `end_block` method.
fn state_of(parser: &dyn CommandParserInterface) -> &dyn CommandParserInterface {
    parser.as_parser()
}

/// The `end` command.
pub struct EndBlockCommand;

impl SimpleCommand for EndBlockCommand {
    /// Ends the innermost open block: its `end_block` runs before it is popped. Fails with "Not inside a block!" when no block is open.
    fn parse(&self, _args: &mut Vec<EngineString>, parser: &dyn CommandParserInterface) -> Result<(), ParseError> {
        let p = state_of(parser);
        let base = p.base();
        let back = base.block_stack.borrow().last().cloned();
        let Some(block) = back else {
            return Err(ParseError::new("Not inside a block!"));
        };
        block.end_block(p)?;
        base.block_stack.borrow_mut().pop();
        Ok(())
    }
}

/// The `version` command.
pub struct VersionCommand;

impl SimpleCommand for VersionCommand {
    /// Requires exactly one argument, parsed with `atoi` into the stored version number.
    fn parse(&self, args: &mut Vec<EngineString>, parser: &dyn CommandParserInterface) -> Result<(), ParseError> {
        let p = state_of(parser);
        if args.len() != 2 {
            return Err(ParseError::new("wrong number of arguments"));
        }
        p.base().set_version(c_atoi(args[1].as_str()).cast_unsigned());
        Ok(())
    }
}

/// The `list` command.
pub struct ListCommandsCommand;

impl SimpleCommand for ListCommandsCommand {
    /// Always fails with "unimplemented".
    fn parse(&self, _args: &mut Vec<EngineString>, _parser: &dyn CommandParserInterface) -> Result<(), ParseError> {
        Err(ParseError::new("unimplemented"))
    }
}

/// The `trace` command.
pub struct TraceCommand;

impl SimpleCommand for TraceCommand {
    /// Checks that exactly one argument is given.
    fn parse(&self, args: &mut Vec<EngineString>, _parser: &dyn CommandParserInterface) -> Result<(), ParseError> {
        if args.len() != 2 {
            return Err(ParseError::new("wrong number of arguments"));
        }
        Ok(())
    }
}

/// The `set`, `seti`, `setf`, `setc` and `setv3` commands.
pub struct SetCommand;

impl SimpleCommand for SetCommand {
    /// Handles `set <name> <value>`, failing with "not enough arguments" below three words. The value is copied from the third argument.
    /// Behaviour depends on the command name. `seti` parses an int and formats it as `%d`. `setf` parses a float and formats it with `DToStrEnglish`. `setc` parses a colour with alpha: `-scale` applies to lanes 1..3, `-mult` to all four lanes, `-add` adds, and `-alpha` to lane 0. It is written back as lanes 1..3, and lane 0 only when it is below 1.0. `setv3` parses a vector3 with `-scale`, `-mult` and `-add`, written as "x y z".
    /// Finally the variable is set on the parser passed in.
    fn parse(&self, args: &mut Vec<EngineString>, parser: &dyn CommandParserInterface) -> Result<(), ParseError> {
        if args.len() <= 2 {
            return Err(ParseError::new("not enough arguments"));
        }
        let raw = String::from_utf8_lossy(c_str_bytes(args[2].as_str())).into_owned();
        let mut value = EngineString::from_str(&raw);
        let mut idx: Vec<i32> = Vec::new();
        let cmd = args[0].as_str().to_string();
        match cmd.as_str() {
            "seti" => {
                let i = parse_int(&value)?;
                value = EngineString::from_str(&format!("{i}"));
            }
            "setf" => {
                let f = parse_float(&value)?;
                d_to_str_english(f64::from(f), &mut value);
            }
            "setc" => {
                let mut c = parse_color_alpha(&value)?;
                if find_switch_argument_indices(&mut idx, args, "scale", 1)? {
                    let s = parse_float(&args[idx[0].wrap::<usize>()])?;
                    c[1] *= s;
                    c[2] *= s;
                    c[3] *= s;
                }
                if find_switch_argument_indices(&mut idx, args, "mult", 1)? {
                    let m = parse_color_alpha(&args[idx[0].wrap::<usize>()])?;
                    for k in 0..4 {
                        c[k] *= m[k];
                    }
                }
                if find_switch_argument_indices(&mut idx, args, "add", 1)? {
                    let m = parse_color_alpha(&args[idx[0].wrap::<usize>()])?;
                    for k in 0..4 {
                        c[k] += m[k];
                    }
                }
                if find_switch_argument_indices(&mut idx, args, "alpha", 1)? {
                    c[0] = parse_float(&args[idx[0].wrap::<usize>()])?;
                }
                let mut out = String::new();
                let mut tmp = EngineString::new();
                // The range starts at 1, so it is not a plain walk over `c`.
                #[allow(clippy::needless_range_loop, reason = "the range starts at 1 and indexes c; not a plain walk")]
                for k in 1..4 {
                    if k != 1 {
                        out.push(' ');
                    }
                    d_to_str_english(f64::from(c[k]), &mut tmp);
                    out.push_str(tmp.as_str());
                }
                if 1.0f32 > c[0] {
                    out.push(' ');
                    d_to_str_english(f64::from(c[0]), &mut tmp);
                    out.push_str(tmp.as_str());
                }
                value = EngineString::from_str(&out);
            }
            "setv3" => {
                let mut v = parse_vector3(&value)?;
                if find_switch_argument_indices(&mut idx, args, "scale", 1)? {
                    let s = parse_float(&args[idx[0].wrap::<usize>()])?;
                    v.x *= s;
                    v.y *= s;
                    v.z *= s;
                }
                if find_switch_argument_indices(&mut idx, args, "mult", 1)? {
                    let m = parse_vector3(&args[idx[0].wrap::<usize>()])?;
                    v.x *= m.x;
                    v.y *= m.y;
                    v.z *= m.z;
                }
                if find_switch_argument_indices(&mut idx, args, "add", 1)? {
                    let m = parse_vector3(&args[idx[0].wrap::<usize>()])?;
                    v.x += m.x;
                    v.y += m.y;
                    v.z += m.z;
                }
                let mut tmp = EngineString::new();
                let mut out = String::new();
                for (k, f) in [v.x, v.y, v.z].into_iter().enumerate() {
                    if k != 0 {
                        out.push(' ');
                    }
                    d_to_str_english(f64::from(f), &mut tmp);
                    out.push_str(tmp.as_str());
                }
                value = EngineString::from_str(&out);
            }
            _ => {}
        }
        let name = String::from_utf8_lossy(c_str_bytes(args[1].as_str())).into_owned();
        let val = String::from_utf8_lossy(c_str_bytes(value.as_str())).into_owned();
        parser.set_variable(&name, &val);
        Ok(())
    }
}

/// The `eval` command.
pub struct EvalCommand;

impl SimpleCommand for EvalCommand {
    /// Requires exactly one argument ("Wrong number of arguments"), splits it with `split_into_arguments`, and runs the result through `parse_command_arguments`. An argument with no words yields an empty vector, and indexing its first entry panics here.
    fn parse(&self, args: &mut Vec<EngineString>, parser: &dyn CommandParserInterface) -> Result<(), ParseError> {
        let p = state_of(parser);
        if args.len() != 2 {
            return Err(ParseError::new("Wrong number of arguments"));
        }
        let mut words = Vec::new();
        split_into_arguments(&mut words, args[1].as_str())?;
        p.parse_command_arguments(&mut words)?;
        Ok(())
    }
}

/// The `define` command.
pub struct DefineCommand;

impl SimpleCommand for DefineCommand {
    /// Fails with "Can't nest definitions!" while a macro is open. Otherwise a new macro becomes the current one before anything else, named after the first plain argument, with its parameters split from the second. If splitting fails, the half-built macro stays current.
    fn parse(&self, args: &mut Vec<EngineString>, parser: &dyn CommandParserInterface) -> Result<(), ParseError> {
        let base = state_of(parser).base();
        if base.current_macro.borrow().is_some() {
            return Err(ParseError::new("Can't nest definitions!"));
        }
        let mut idx = Vec::new();
        find_non_switch_indices(&mut idx, args, 2)?;
        let m = Rc::new(RefCell::new(MacroDefinition::default()));
        *base.current_macro.borrow_mut() = Some(m.clone());
        let mut md = m.borrow_mut();
        md.name = args[idx[0].wrap::<usize>()].as_str().to_string();
        split_into_arguments(&mut md.params, args[idx[1].wrap::<usize>()].as_str())?;
        Ok(())
    }
}

/// The `enddef` command.
pub struct EndDefCommand;

impl SimpleCommand for EndDefCommand {
    /// Fails with "Found enddef without matching define" when no macro is open. Otherwise the macro is recorded under its name (a redefinition points at the new one), pushed, and no macro is left open.
    fn parse(&self, _args: &mut Vec<EngineString>, parser: &dyn CommandParserInterface) -> Result<(), ParseError> {
        let base = state_of(parser).base();
        let current = base.current_macro.borrow().clone();
        let Some(m) = current else {
            return Err(ParseError::new("Found enddef without matching define"));
        };
        let n = base.macros.borrow().len().trunc::<i32>();
        base.macro_index.borrow_mut().insert(m.borrow().name.clone(), n);
        base.macros.borrow_mut().push(m);
        *base.current_macro.borrow_mut() = None;
        Ok(())
    }
}

/// The `create` command.
pub struct CreateCommand;

impl SimpleCommand for CreateCommand {
    /// Parses `create <macro> <values>`. The values are split first. Errors are reported for an unknown definition and for a value count that does not match the macro's parameters. Each recorded command has its words substituted with the parameter values one by one, then goes to `ParseCommandArguments`. The command count is re-read after each one.
    fn parse(&self, args: &mut Vec<EngineString>, parser: &dyn CommandParserInterface) -> Result<(), ParseError> {
        let p = state_of(parser);
        let base = p.base();
        if args.len() != 3 {
            return Err(ParseError::new("wrong number of arguments"));
        }
        let mut values = Vec::new();
        split_into_arguments(&mut values, args[2].as_str())?;
        let name = args[1].as_str();
        let index = base.macro_index.borrow().get(name).copied();
        let Some(index) = index else {
            return Err(ParseError::new(format!("Unknown definition: '{name}'")));
        };
        let m = base.macros.borrow()[index.wrap::<usize>()].clone();
        if m.borrow().params.len() != values.len() {
            return Err(ParseError::new("Wrong number of arguments"));
        }
        let mut k = 0;
        while k < m.borrow().commands.len() {
            let mut words = clone_args(&m.borrow().commands[k]);
            for w in &mut words {
                m.borrow().substitute_params(w, &values)?;
            }
            p.parse_command_arguments(&mut words)?;
            k += 1;
        }
        Ok(())
    }
}

/// The `arrayCreate` command.
pub struct ArrayCreateCommand;

impl SimpleCommand for ArrayCreateCommand {
    /// Parses `arrayCreate <macro> <count>`, which must have exactly 3 words. The count is parsed as an integer and compared as unsigned. One `create` argument vector is reused for every index: its third word is set to `"i count"` before each call to `ParseCommandArguments`, which substitutes into it in place.
    fn parse(&self, args: &mut Vec<EngineString>, parser: &dyn CommandParserInterface) -> Result<(), ParseError> {
        let p = state_of(parser);
        if args.len() != 3 {
            return Err(ParseError::new("Wrong number of arguments"));
        }
        let n = parse_int(&args[2])?.cast_unsigned();
        let mut words = vec![
            EngineString::from_str("create"),
            EngineString::from_str(args[1].as_str()),
            EngineString::from_str("0 0"),
        ];
        let mut i: u32 = 0;
        while i < n {
            words[2] = EngineString::from_str(&format!("{} {}", i.cast_signed(), n.cast_signed()));
            p.parse_command_arguments(&mut words)?;
            i += 1;
        }
        Ok(())
    }
}

/// The `namespace` command, a block command. Dropping it releases its block's sub-command map, which is empty.
pub struct NamespaceCommand {
    pub block: BlockCommand,
}

impl NamespaceCommand {
    /// Creates a registry with an empty command map.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| Self { block: BlockCommand::new(me.clone()) })
    }
}

impl SimpleCommand for NamespaceCommand {
    /// Requires exactly one argument, the namespace name, and otherwise fails with "Expected (one) namespace name". Otherwise it starts the block and pushes the name onto the parser's namespace stack.
    fn parse(&self, args: &mut Vec<EngineString>, parser: &dyn CommandParserInterface) -> Result<(), ParseError> {
        let p = state_of(parser);
        if args.len() != 2 {
            return Err(ParseError::new("Expected (one) namespace name"));
        }
        self.block.start_block(p);
        p.push_namespace(args[1].as_str());
        Ok(())
    }

    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }

    /// Ends the block by popping the current namespace from the parser.
    fn end_block(&self, parser: &dyn CommandParserInterface) -> Result<(), ParseError> {
        state_of(parser).pop_namespace();
        Ok(())
    }
}

/// libc `atoi` (`cVersionCommand::Parse` calls it): the text up to the first NUL.
fn c_atoi(s: &str) -> i32 {
    av_core::cstr::atoi(s.as_bytes())
}

// Argument helpers.

/// The characters that mark a switch: `-` and `+`.
const K_SWITCH_CHARS: &[u8] = b"-+";

/// An argument that looks like a switch: at least 2 chars, the first in kSwitchChars, the second
/// alpha.
fn is_switch(a: &EngineString) -> bool {
    let b = a.as_str().as_bytes();
    b.len() >= 2 && find_byte(K_SWITCH_CHARS, b[0]) != NPOS && is_alpha(b[1])
}

/// Clears `out` and collects the indices of arguments from index 1 up to the first switch (`-x` or `+x`). Fails with "Expecting at least %d arguments" if fewer than `min` are found. `min` is treated as unsigned, so a negative `min` always fails. Returns the count.
pub fn find_non_switch_indices(out: &mut Vec<i32>, args: &[EngineString], min: i32) -> Result<i32, ParseError> {
    out.clear();
    if args.len() >= 2 {
        for (i, a) in args.iter().enumerate().skip(1) {
            if is_switch(a) {
                break;
            }
            out.push(i.trunc::<i32>());
        }
    }
    if out.len() as u64 >= i64::from(min).cast_unsigned() {
        return Ok(out.len().trunc::<i32>());
    }
    Err(ParseError::new(format!("Expecting at least {min} arguments")))
}

/// Returns the index of the first argument (from index 0) that is `-` followed by exactly `name`, or -1 when there is none.
pub fn find_switch_index(args: &[EngineString], name: &str) -> i32 {
    let n = name.as_bytes();
    for (i, a) in args.iter().enumerate() {
        let b = a.as_str().as_bytes();
        // size == strlen + 1, b[0] in kUnprocessedSwitchChars, and the only place `find(name, 1)`
        // may hit is 1.
        if b.len() == n.len() + 1 && find_byte(K_UNPROCESSED_SWITCH_CHARS, b[0]) != NPOS && &b[1..] == n {
            return i.trunc::<i32>();
        }
    }
    -1
}

/// Finds `-name` with the switch lookup, marks it as handled by changing its `-` to `+`, and collects the indices after it up to the next switch. Returns `false` with `out` empty when the switch is absent. Fails with "Expecting at least %d arguments for -%s" when fewer than `min` follow.
pub fn find_switch_argument_indices(
    out: &mut Vec<i32>,
    args: &mut [EngineString],
    name: &str,
    min: i32,
) -> Result<bool, ParseError> {
    let index = find_switch_index(args, name);
    out.clear();
    if index < 0 {
        return Ok(false);
    }
    let s = args[index.wrap::<usize>()].as_str();
    let marked = format!("+{}", &s[1..]);
    args[index.wrap::<usize>()] = EngineString::from_str(&marked);
    let mut i = index.wrap::<usize>() + 1;
    while i < args.len() {
        if is_switch(&args[i]) {
            break;
        }
        out.push(i.trunc::<i32>());
        i += 1;
    }
    if out.len() as u64 >= i64::from(min).cast_unsigned() {
        return Ok(true);
    }
    Err(ParseError::new(format!("Expecting at least {min} arguments for -{name}")))
}

/// Counts the arguments the argument splitter would produce, without building them. Fails with "Missing end bracket" (code 6) or "Missing end quote" (code 5).
/// The bracket test uses 32-bit arithmetic: the index into the open-bracket table and the bracket positions are truncated to 32 bits before being compared with the comment position. With no `#` in the line the position is treated as npos. A word that does not start with a bracket then takes the bracket path and indexes the close-bracket table at 0xffffffff, which panics here. An unclosed bracket with no `#` would loop back to 0 forever; this code panics instead of hanging.
pub fn count_arguments(s: &EngineString) -> Result<i32, ParseError> {
    let b = s.as_str().as_bytes();
    let size = b.len();
    let end = find_from(b, K_COMMENT[0], 0);
    if end == 0 {
        return Ok(0);
    }
    let mut count: i32 = 0;
    let mut pos: usize = 0;
    loop {
        while pos < size && find_byte(K_WHITE_SPACE, b[pos]) != NPOS {
            pos += 1;
        }
        if pos >= size {
            return Ok(count);
        }
        let tok = pos;
        if tok >= end {
            return Ok(count);
        }
        count = count.wrapping_add(1);
        let bi = find_byte(K_OPEN_BRACKETS, b[tok]).trunc::<u32>() as usize;
        if bi < end {
            let close = *K_CLOSE_BRACKETS.get(bi).unwrap_or_else(|| {
                panic!("CountArguments: kCloseBrackets[{bi:#x}] (the original reads out of bounds)")
            });
            let open = b[tok];
            let mut c = tok;
            let mut o = tok;
            loop {
                c = find_from(b, close, (c.trunc::<u32>()).wrapping_add(1) as usize);
                o = find_from(b, open, (o.trunc::<u32>()).wrapping_add(1) as usize);
                if c.trunc::<u32>() as usize >= end {
                    return Err(ParseError::with_code(6, "Missing end bracket"));
                }
                if (o.trunc::<u32>()) >= (c.trunc::<u32>()) {
                    break;
                }
            }
            assert!(c != NPOS, "CountArguments: unclosed bracket, the original loops forever");
            pos = (c.trunc::<u32>()).wrapping_add(1) as usize;
            if pos >= end {
                return Ok(count);
            }
            continue;
        }
        let mut at = tok;
        loop {
            if size <= at {
                return Ok(count);
            }
            let stop = find_first_of(b, K_STOP_CHARS_PLUS_QUOTES, at);
            if stop >= end {
                return Ok(count);
            }
            if find_byte(K_STOP_CHARS, b[stop]) < end {
                pos = stop;
                break;
            }
            let mut next = stop;
            if find_byte(K_QUOTES, b[stop]) < end {
                next = find_from(b, b[stop], stop + 1);
                if next >= end {
                    return Err(ParseError::with_code(5, "Missing end quote"));
                }
            }
            at = next + 1;
        }
    }
}

// Tokens, enums and numbers.

/// Returns everything before the first char of `s` that is in `delims`, and leaves in `s` what follows that char. With no delimiter found, or `delims` NULL/empty, the whole of `s` is returned and `s` is left empty.
pub fn next_token(s: &mut EngineString, delims: Option<&str>) -> EngineString {
    let all = s.as_str().to_string();
    *s = EngineString::new();
    let d = match delims {
        Some(d) if !d.is_empty() => d.as_bytes(),
        _ => return EngineString::from_str(&all),
    };
    let b = all.as_bytes();
    // The outer loop runs over the string, the inner over the delimiters: the first position wins.
    match b.iter().position(|c| d.contains(c)) {
        Some(i) => {
            // The remainder is the part after the delimiter at `i`, and the token is the part before it. Both are cut from a copy of the string.
            *s = EngineString::from_str(&all[i + 1..]);
            EngineString::from_str(&all[..i])
        }
        None => EngineString::from_str(&all),
    }
}

/// An enum parse table entry: a name (NULL ends a table) and an integer value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnumParseInfo {
    pub name: Option<&'static str>,
    pub value: i32,
}

/// The entries of a NULL-terminated cEnumParseInfo table (the slice end also ends it).
fn enum_entries(table: &[EnumParseInfo]) -> impl Iterator<Item = (&'static str, i32)> + '_ {
    table.iter().map_while(|e| e.name.map(|n| (n, e.value)))
}

/// Returns the value of the first entry whose name matches `s` exactly (case-sensitive), searching `table` and then `extra` if given. Fails with "Unknown enum '<name>'" (code 4) otherwise.
pub fn parse_enum(
    s: &EngineString,
    table: &[EnumParseInfo],
    extra: Option<&[EnumParseInfo]>,
) -> Result<i32, ParseError> {
    let text = s.as_str();
    if let Some((_, v)) = enum_entries(table).find(|(n, _)| *n == text) {
        return Ok(v);
    }
    if let Some(extra) = extra
        && let Some((_, v)) = enum_entries(extra).find(|(n, _)| *n == text)
    {
        return Ok(v);
    }
    Err(ParseError::with_code(4, format!("Unknown enum '{text}'")))
}

/// Returns the name of the first entry with `value`, searching `table` and then `extra`; `None` when there is none.
pub fn enum_to_string(value: i32, table: &[EnumParseInfo], extra: Option<&[EnumParseInfo]>) -> Option<&'static str> {
    if let Some((n, _)) = enum_entries(table).find(|(_, v)| *v == value) {
        return Some(n);
    }
    enum_entries(extra?).find(|(_, v)| *v == value).map(|(n, _)| n)
}

/// Parses a number and returns its value along with the index in `s` where parsing stopped. The scan accepts an optional sign, then digits and dots in any order, then, after an `e` or `E`, an optional sign and digits. An `e` with no digits after it is still consumed ("1e" stops at 2, "1e+" at 3). A non-ASCII byte stops the scan where it is.
pub fn str_to_d_english(s: &str) -> (f64, usize) {
    let value = framework::xglobal::parse_float_english(s.as_bytes());
    let b = s.as_bytes();
    let at = |i: usize| b.get(i).copied().unwrap_or(0).cast_signed();
    // `_DefaultRuneLocale` bit 0x400 for 0..127: the ASCII digits.
    let digit = |c: i8| c >= 0 && (c.cast_unsigned()).is_ascii_digit();
    let mut i = 0;
    if matches!(at(0).cast_unsigned(), b'+' | b'-') {
        i = 1;
    }
    let mut c = at(i);
    if c >= 0 {
        i += 1;
        while c == (b'.').cast_signed() || digit(c) {
            c = at(i);
            i += 1;
            if c < 0 {
                return (value, i - 1);
            }
        }
        if (c.cast_unsigned() | 0x20) == b'e' {
            let mut e = at(i);
            if matches!(e.cast_unsigned(), b'+' | b'-') {
                e = at(i + 1);
                i += 1;
            }
            while digit(e) {
                e = at(i + 1);
                i += 1;
            }
        } else {
            i -= 1;
        }
    }
    (value, i)
}

/// Formats `x` the way C's `%g` does.
fn c_format_g(x: f64) -> String {
    let mut buf = [0 as std::ffi::c_char; 64];
    // SAFETY: the buffer is 64 bytes, "%g" of a double is at most 13 chars plus the NUL.
    unsafe { framework::string::c_locale::snprintf_f64(buf.as_mut_ptr(), buf.len(), c"%g".as_ptr(), x) };
    // SAFETY: snprintf NUL-terminates inside the buffer.
    unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned()
}

/// Formats `x` with `%g` into `out`, then turns the first ',' into '.'. Only a non-"C" decimal point would produce a comma.
pub fn d_to_str_english(x: f64, out: &mut EngineString) {
    let mut s = c_format_g(x).into_bytes();
    if let Some(i) = s.iter().position(|&c| c == b',') {
        s[i] = b'.';
    }
    *out = EngineString::from_str(&String::from_utf8_lossy(&s));
}

// The value parsers.

/// `c_str()` of an EngineString as the C side sees it: everything before the first NUL.
fn c_str_bytes(s: &str) -> &[u8] {
    let b = s.as_bytes();
    &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]
}

/// Parses an expression from the start of `s`, which ends at its first NUL. Fails with "empty expression" if it starts with NUL, and with "Garbage at end of expression" unless evaluation stopped at the NUL. Returns the value and the offset where it stopped.
fn parse_expression(s: &[u8]) -> Result<(f64, usize), ParseError> {
    if s.first().copied().unwrap_or(0) == 0 {
        return Err(ParseError::new("empty expression"));
    }
    let mut p = s;
    let v = crate::misc::eval_expression(&mut p)?;
    if p.first().copied().unwrap_or(0) != 0 {
        return Err(ParseError::new("Garbage at end of expression"));
    }
    Ok((v, s.len() - p.len()))
}

/// The common head of ParseFloat/ParseInt/ParseUint: `ParseExpression` on `c_str()`, and the
/// message unless the expression ended at `c_str() + size()` (an embedded NUL fails here).
fn parse_whole(s: &EngineString, message: &str) -> Result<f64, ParseError> {
    let full = s.as_str().as_bytes();
    let (v, end) = parse_expression(c_str_bytes(s.as_str()))?;
    if end == full.len() { Ok(v) } else { Err(ParseError::new(message)) }
}

/// Parses the expression as a float, rounding the result to `f32`. Fails with "Bad real number".
pub fn parse_float(s: &EngineString) -> Result<f32, ParseError> {
    Ok(parse_whole(s, "Bad real number")?.to_f32_lossy())
}

/// Parses an integer. Fails with "Bad integer". The value is converted to `f32` and rounded using the 1.5 * 2^23 magic-number trick.
pub fn parse_int(s: &EngineString) -> Result<i32, ParseError> {
    let v = parse_whole(s, "Bad integer")?.to_f32_lossy();
    Ok((v + 12582912.0f32).to_bits().wrapping_add(0xb4c0_0000).cast_signed())
}

use framework::cast::*;
use framework::x86::cvttsd2si64;

/// Parses an unsigned integer. Fails with "Bad unsigned integer". The value is truncated to 64 bits and the low 32 bits are returned.
pub fn parse_uint(s: &EngineString) -> Result<u32, ParseError> {
    Ok(cvttsd2si64(parse_whole(s, "Bad unsigned integer")?).trunc::<u32>())
}

/// Compares a lowercased copy of `s` as a whole against "true"/"on" (true) and "false"/"off"/"" (false). Anything else is parsed as an unsigned integer from the original string and is true when non-zero.
pub fn parse_bool(s: &EngineString) -> Result<bool, ParseError> {
    let mut lower = EngineString::from_str(s.as_str());
    lower.make_lower();
    match lower.as_str() {
        "true" | "on" => Ok(true),
        "false" | "off" | "" => Ok(false),
        _ => Ok(parse_uint(s)? != 0),
    }
}

/// Splits `s` into arguments, which must be exactly 3, or fails with "Wrong number of color components". Each is parsed with `parse_float`.
pub fn parse_color(s: &EngineString) -> Result<[f32; 3], ParseError> {
    let mut words = Vec::new();
    split_into_arguments(&mut words, s.as_str())?;
    if words.len() != 3 {
        return Err(ParseError::new("Wrong number of color components"));
    }
    Ok([parse_float(&words[0])?, parse_float(&words[1])?, parse_float(&words[2])?])
}

/// Accepts 3 or 4 arguments, otherwise fails with "Wrong number of color components". Alpha defaults to 1.0 when missing.
pub fn parse_color_alpha(s: &EngineString) -> Result<[f32; 4], ParseError> {
    let mut words = Vec::new();
    split_into_arguments(&mut words, s.as_str())?;
    if words.len().wrapping_sub(3) >= 2 {
        return Err(ParseError::new("Wrong number of color components"));
    }
    let r = parse_float(&words[0])?;
    let g = parse_float(&words[1])?;
    let b = parse_float(&words[2])?;
    let a = if words.len() == 4 { parse_float(&words[3])? } else { 1.0 };
    Ok([r, g, b, a])
}

/// Accepts at most 2 components, failing with "Too many components for a Vector2". Missing components stay zero.
pub fn parse_vector2(s: &EngineString) -> Result<Vector2, ParseError> {
    let mut words = Vec::new();
    split_into_arguments(&mut words, s.as_str())?;
    if words.len() >= 3 {
        return Err(ParseError::new("Too many components for a Vector2"));
    }
    let mut v = Vector2::default();
    if !words.is_empty() {
        v.x = parse_float(&words[0])?;
    }
    if words.len() >= 2 {
        v.y = parse_float(&words[1])?;
    }
    Ok(v)
}

/// Accepts at most 3 components, failing with "Too many components for a Vector3". Missing components stay zero.
pub fn parse_vector3(s: &EngineString) -> Result<Vector3, ParseError> {
    let mut words = Vec::new();
    split_into_arguments(&mut words, s.as_str())?;
    if words.len() >= 4 {
        return Err(ParseError::new("Too many components for a Vector3"));
    }
    let mut v = Vector3::default();
    if !words.is_empty() {
        v.x = parse_float(&words[0])?;
    }
    if words.len() >= 2 {
        v.y = parse_float(&words[1])?;
    }
    if words.len() >= 3 {
        v.z = parse_float(&words[2])?;
    }
    Ok(v)
}

// File parser.
// Intentional differences:
// - The interface ID is not in av_iface. Its methods are the inherent methods of [`FileParser`], and `query_rc` hands out the `Rc<FileParser>` for that ID.
// - Each file is timed, but the elapsed time is never read, so there is no timer here.
// - The directory watcher is created through `ctx().create`, which this crate cannot reach directly. No definition of the watcher is available, so [`PersistDirectoryWatcher`] declares only the four methods the file parser calls.
// - Parse errors are returned as the `Err` of `do_parse_file`. The error handling in `do_parse_file` and `parse_files` is written as `match` instead of catch blocks.

/// Interface ID of the file parser interface.
pub const IID_IFILE_PARSER: u32 = 0x1cf94583;

/// `nSCRes::cIFileParser` has no definition of its own (its slots are cFileParser's): the IID is
/// answered with the class itself, the concrete face of ARCHITECTURE.md "Type-safe seams" (C).
impl framework::object::InterfaceId for FileParser {
    const IID: u32 = IID_IFILE_PARSER;
}
framework::role_slot!(FileParser);
/// Class ID used to create the directory watcher when an input file path is added.
pub const CLSID_GZ_PERSIST_DIRECTORY_WATCHER: u32 = 0xe953da68;
/// IID of PersistDirectoryWatcher (`AddInputFilePath`: -380380572).
pub const IID_IGZ_PERSIST_DIRECTORY_WATCHER: u32 = 0xe953da64;
/// Message ID for the watcher's "directory changed" notification.
pub const K_MSG_DIRECTORY_CHANGED: u32 = 0x6ae76406;

/// PersistDirectoryWatcher: only the slots `cFileParser::AddInputFilePath` calls, in its order
/// (names by use; the interface has no definition in the original).
pub trait PersistDirectoryWatcher: Object {
    /// Initialises the watcher.
    fn init(&self) -> bool;
    /// The target to notify.
    fn set_notification_target(&self, target: Rc<dyn framework::message2::MessageTarget2Interface>);
    /// The directory to watch (a string), with 24 and `true`.
    fn add_directory(&self, dir: &EngineString, flags: u32, recursive: bool);
    /// Starts watching.
    fn start(&self);
}

framework::interface_id!(dyn PersistDirectoryWatcher = IID_IGZ_PERSIST_DIRECTORY_WATCHER);

/// An input file spec.
/// The directory, a string, then the path, a string.
/// Bit 0 of the `AddInputFilePath` flags; errors count as failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputFileSpec {
    pub dir: String,
    pub path: String,
    pub required: bool,
}

/// Returns `path` up to and including its last `\` or `/`, or `./` when there is none.
pub fn find_parent_dir(path: &str) -> String {
    let b = path.as_bytes();
    let sep = crate::res_file_parser::K_SEPARATORS.as_bytes();
    match b.iter().rposition(|c| sep.contains(c)) {
        // erase((int)i + 1, npos)
        Some(i) => path[..=i].to_string(),
        None => "./".to_string(),
    }
}

/// The plain-data state of [`FileParser`].
#[derive(Clone, Copy, Default)]
struct FileParserState {
    /// Set by `AddInputFilePath` and by the watcher's message, cleared by `ParseFiles`.
    parse_files_modified: bool,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<FileParserState>();
};

/// A file parser. It implements the file parser interface, the message target
/// interface, and the reference-counted base.
pub struct FileParser {
    me: Weak<FileParser>,
    // The base object's count is not kept here; see the Object impl.
    /// A reference-counted pointer to a command parser.
    parser: RefCell<Option<Rc<dyn CommandParserInterface>>>,
    /// A list of input file specs.
    input_files: RefCell<Vec<InputFileSpec>>,
    /// A string, "none" from the constructor.
    error_string: RefCell<EngineString>,
    /// Plain-data state; never borrowed across a call out of this object.
    st: RefCell<FileParserState>,
    /// A map from directory string to reference-counted directory watcher, keyed by directory.
    watchers: RefCell<BTreeMap<String, Rc<dyn PersistDirectoryWatcher>>>,
}

impl FileParser {
    /// Creates a parser with no parser set, no files, the error string "none", the flag false, and an empty map.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            parser: RefCell::new(None),
            input_files: RefCell::new(Vec::new()),
            error_string: RefCell::new(EngineString::from_str("none")),
            st: RefCell::new(FileParserState::default()),
            watchers: RefCell::new(BTreeMap::new()),
        })
    }

    /// Always returns `true`.
    pub fn init(&self) -> bool {
        true
    }

    /// Clears the watcher map and returns `true`.
    pub fn shutdown(&self) -> bool {
        let old = std::mem::take(&mut *self.watchers.borrow_mut());
        drop(old);
        true
    }

    /// Swaps in a new command parser: shuts down the old one, moves the reference from the old parser to the new one, then initialises the new parser.
    // The callers hand over their reference; changing the signature would touch other crates.
    pub fn set_parser(&self, parser: Option<&Rc<dyn CommandParserInterface>>) {
        let old = self.parser.borrow().clone();
        if let Some(old) = &old {
            old.shutdown();
        }
        let same = match (&old, parser) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if !same {
            if let Some(p) = parser {
                framework::refcount::add_ref(&**p); // Adds a reference to the new parser.
            }
            if let Some(o) = &old {
                framework::refcount::release(&**o); // Releases the old parser's reference.
            }
            *self.parser.borrow_mut() = parser.cloned();
        }
        drop(old);
        let cur = self.parser.borrow().clone();
        if let Some(p) = cur {
            p.init();
        }
    }

    /// Appends an input spec holding the file's parent directory, the path, and flag bit 0. With flag bit 1 set and no watcher yet for that directory, creates one that watches the directory and keeps it in the map. Always sets the parse-files-modified flag.
    pub fn add_input_file_path(&self, path: &str, flags: u16) {
        let spec = InputFileSpec { dir: find_parent_dir(path), path: path.to_string(), required: flags & 1 != 0 };
        let dir = spec.dir.clone();
        self.input_files.borrow_mut().push(spec);
        if flags & 2 != 0 && !self.watchers.borrow().contains_key(&dir) {
            // COM()->CreateInstance(0xe953da68, 0xe953da64): no class of the port registers it,
            // so the watcher is the original's null and AddInputFilePath goes on without one
            if let Some(w) =
                av_iface::prelude::ctx().create::<dyn PersistDirectoryWatcher>(CLSID_GZ_PERSIST_DIRECTORY_WATCHER)
            {
                w.init();
                if let Some(me) = self.me.upgrade() {
                    w.set_notification_target(me);
                }
                w.add_directory(&EngineString::from_str(&dir), 24, true);
                w.start();
                self.watchers.borrow_mut().insert(dir, w);
            }
        }
        self.st.borrow_mut().parse_files_modified = true;
    }

    /// Parses all input files.
    pub fn parse_files(&self) -> bool {
        self.parse_files_range(0, self.num_input_files())
    }

    /// If the parser is ready, clears the modified flag, begins a parse, then parses `count` input specs starting at `first`. A parse error from a spec without bit 0 is ignored for code 2 (missing file), leaving the error string unchanged; other codes store their message. With bit 0 set, the message is stored and the run fails. If nothing failed, ends the parse successfully and records "Successfully parsed %d lines". Always ends the parse.
    /// Quirk kept deliberately: with no parser, or one not ready, the error string is "Not ready to parse" and the result is `true`.
    pub fn parse_files_range(&self, first: i32, count: i32) -> bool {
        let parser = self.parser.borrow().clone();
        let parser = match parser {
            Some(p) if p.ready_to_parse() => p,
            _ => {
                *self.error_string.borrow_mut() = EngineString::from_str("Not ready to parse");
                return true;
            }
        };
        self.st.borrow_mut().parse_files_modified = false;
        parser.parse_begin();
        let mut total: i32 = 0;
        let mut failed = false;
        let mut i: i64 = 0;
        while i < i64::from(count) {
            let spec = self.input_files.borrow()[(i64::from(first) + i).wrap::<usize>()].clone();
            let ok = match self.do_parse_file(&spec.path, &spec.dir) {
                Ok(n) => {
                    total = total.wrapping_add(n);
                    true
                }
                Err(e) if !spec.required && e.code == 2 => true,
                Err(e) => {
                    *self.error_string.borrow_mut() = EngineString::from_str(e.what());
                    !spec.required
                }
            };
            failed = failed || !ok;
            i += 1;
        }
        if !failed {
            parser.parse_end_success();
            *self.error_string.borrow_mut() = EngineString::from_str(&format!("Successfully parsed {total} lines"));
        }
        parser.parse_end();
        !failed
    }

    /// Parses a file line by line. "#<" cuts the line there and starts a block comment that runs through the next "#>" (text before "#<" is dropped unless the rest of the line contains "#>"). A line whose first argument is "include" or "sinclude", with exactly one argument, parses that file, resolved relative to `dir` unless it is absolute (leading separator or drive letter). Other lines go to the parser's command handler. Returns the lines read here plus those in includes.
    /// Errors: "Couldn't open file '%s'\n" (code 2). Inside the loop, parse errors are reformatted as "%s at %s:%d" (message, file name without directories, line number), keeping their code. An include that cannot be opened is skipped for "sinclude" and is error code 3 for "include".
    pub fn do_parse_file(&self, file: &str, dir: &str) -> Result<i32, ParseError> {
        let mut tf = framework::stream::TextFile::with_path(file);
        if tf.open(framework::stream::FileAccess::Read, framework::stream::CreateDisposition::OpenExisting).is_err() {
            return Err(ParseError::with_code(2, format!("Couldn't open file '{file}'\n")));
        }
        // The name without directories (memchr "/\\" from the end, erase(0, i + 1)).
        let base = match file.as_bytes().iter().rposition(|c| b"/\\".contains(c)) {
            Some(i) => &file[i + 1..],
            None => file,
        };
        let mut lines: i32 = 0;
        let mut included: i32 = 0;
        let r = self.parse_lines(&mut tf, dir, &mut lines, &mut included);
        let _ = tf.close();
        match r {
            Ok(()) => Ok(lines.wrapping_add(included)),
            Err(e) => Err(ParseError::with_code(e.code, format!("{} at {}:{}", e.what(), base, lines))),
        }
    }

    /// The `try` body of `DoParseFile`.
    fn parse_lines(
        &self,
        tf: &mut framework::stream::TextFile,
        dir: &str,
        lines: &mut i32,
        included: &mut i32,
    ) -> Result<(), ParseError> {
        let mut in_comment = false;
        'read: loop {
            let Ok(Some(mut line)) = tf.read_line() else { return Ok(()) };
            *lines = lines.wrapping_add(1);
            if let Some(p) = line.find("#<") {
                line.truncate(p);
                in_comment = true;
            }
            if in_comment {
                match line.find("#>") {
                    Some(p) => {
                        in_comment = false;
                        line.drain(..p + 2);
                    }
                    None => continue 'read,
                }
            }
            let mut args = Vec::new();
            split_into_arguments(&mut args, &line)?;
            if let Some(first) = args.first() {
                let cmd = first.as_str();
                if cmd == crate::res_file_parser::K_INCLUDE_FILE_TOKEN
                    || cmd == crate::res_file_parser::K_SILENT_INCLUDE_FILE_TOKEN
                {
                    if args.len() != 2 {
                        return Err(ParseError::new(format!("\"{cmd}\" takes a single argument")));
                    }
                    let mut inc = args[1].as_str().to_string();
                    let b = inc.as_bytes();
                    let drive = b.len() >= 2 && b[1] == b':' && is_alpha(b[0]);
                    if !drive
                        && (b.is_empty() || find_byte(crate::res_file_parser::K_SEPARATORS.as_bytes(), b[0]) == NPOS)
                    {
                        inc.insert_str(0, dir);
                    }
                    let inc_dir = find_parent_dir(&inc);
                    match self.do_parse_file(&inc, &inc_dir) {
                        Ok(n) => *included = included.wrapping_add(n),
                        Err(e) if e.code == 2 && cmd == crate::res_file_parser::K_SILENT_INCLUDE_FILE_TOKEN => {}
                        Err(e) if e.code != 2 => return Err(e),
                        // cParseError(3, e.What()): the message is the format string.
                        Err(e) => return Err(ParseError::with_code(3, e.what())),
                    }
                    continue 'read;
                }
            }
            let parser = self.parser.borrow().clone().expect("cFileParser::DoParseFile: no parser (NULL +0x20)");
            parser.parse_command(&line)?;
        }
    }

    /// Sets the parse-files-modified flag.
    pub fn set_parse_files_modified(&self, v: bool) {
        self.st.borrow_mut().parse_files_modified = v;
    }

    /// Returns the current error string.
    pub fn error_string(&self) -> String {
        self.error_string.borrow().as_str().to_string()
    }

    /// Returns the current command parser.
    pub fn parser(&self) -> Option<Rc<dyn CommandParserInterface>> {
        self.parser.borrow().clone()
    }

    /// Returns the number of input file specs.
    pub fn num_input_files(&self) -> i32 {
        self.input_files.borrow().len().trunc::<i32>()
    }

    /// Returns the path of input spec `i`.
    pub fn input_file_path(&self, i: i32) -> String {
        self.input_files.borrow()[i64::from(i).wrap::<usize>()].path.clone()
    }

    /// The input specs.
    pub fn input_files(&self) -> Vec<InputFileSpec> {
        self.input_files.borrow().clone()
    }

    /// Returns the parse-files-modified flag.
    pub fn parse_files_modified(&self) -> bool {
        self.st.borrow().parse_files_modified
    }

    /// If the message is the watcher's message type, sets the modified flag and returns true; otherwise returns false.
    pub fn do_message_type(&self, msg_type: u32) -> bool {
        if msg_type != K_MSG_DIRECTORY_CHANGED {
            return false;
        }
        self.st.borrow_mut().parse_files_modified = true;
        true
    }
}

impl framework::message2::MessageTarget2Interface for FileParser {
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        self.do_message_type(msg.get_type())
    }
}

impl Object for FileParser {
    // Answers queries for this object's own interface ID and the class ID (no separate interface type exists), adding a reference to `this`. Any other ID goes to the base unknown object, which answers only the base ID. AddRef and Release are the base object's defaults, deleting the object on last release.
    framework::interfaces! { FileParser {
        struct FileParser,
        dyn Object,
    } }
}

impl Drop for FileParser {
    /// Shuts down the parser, then drops the map, error string and specs, and releases the parser.
    fn drop(&mut self) {
        let parser = self.parser.borrow_mut().take();
        if let Some(p) = &parser {
            p.shutdown();
        }
        self.watchers.borrow_mut().clear();
        if let Some(p) = &parser {
            framework::refcount::release(&**p); // Releases the parser's reference.
        }
    }
}
