//! The command server, dispatcher, string command generator and parameter set live in this crate, the lowest one that holds all of them. The interfaces they implement (`CommandServerInterface`, `CommandParameterSetInterface`, `VariantInterface`) are in av_iface above it, and the variant COM object is `crate::property::VariantCom`. The name-indexed `framework::command` stand-in is unchanged.
//! Objects use `Rc` with `&self` and `Cell`/`RefCell`, because the server is called back from inside a command it dispatched. The `Rc` counts are the COM reference counts.
//! Framework service lookups are replaced by a closure given to [`CommandServerImpl::new`] and a `Weak` reference to the server. These are the same objects, without the framework's service table, which lives in avenue.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::c_char;
use std::rc::{Rc, Weak};

use av_iface::sl::{CommandDispatcher, CommandGeneratorInterface, CommandMessage, CommandServerInterface};
use av_iface::{CommandParameterSetInterface, VariantInterface};
use framework::Object;
use framework::message2::{Message2, MessageRef, MessageServer2Interface, StandardMessage};
use framework::string::EngineString;

use crate::property::VariantCom;
use framework::cast::*;

/// Service ID of the command server, registered with priority -1000000.
pub const SID_GZ_COMMAND_SERVER: u32 = 0xeb90_3a32;
/// Its service priority.
pub const PRIORITY_GZ_COMMAND_SERVER: i32 = -1_000_000;
/// IID of the `CommandServerInterface` interface.
pub const IID_IGZ_COMMAND_SERVER: u32 = 0xcb90_253a;
/// A second IID that the command server also answers to in its interface query, returning the object itself.
pub const IID_GZ_COMMAND_SERVER: u32 = 0xcb90_253b;
/// ID of the status parameter, which the dispatcher reads and [`ParameterSet::set_status_parameter_value`] writes.
pub const STATUS_PARAMETER_ID: u32 = 731_487_531; // 0x2b999d2b
/// IID of the command dispatcher interface.
pub const IID_IGZ_COMMAND_DISPATCHER: u32 = 194_002_116; // 0x0b903cc4
pub const IID_GZ_MESSAGE2_COMMAND_DISPATCHER: u32 = 194_002_115; // 0x0b903cc3

/// What the dispatcher's Init gets from `GetFramework()->GetSystemService(0x4fa845b,
/// 0x652294c7)`.
pub type Ms2Lookup = Rc<dyn Fn() -> Option<Rc<dyn MessageServer2Interface>>>;

/// Parameters are stored by ID in the map `params`, and a default variant is kept for IDs that are
/// missing from it. Lookups for a missing ID hand out that default variant.
/// The variants are `Rc`s so `GetParameter` can hand out the stored one (the original returns a
/// reference to the stored value).
pub struct CommandParameterSet {
    me: Weak<CommandParameterSet>,
    params: RefCell<BTreeMap<u32, Rc<VariantCom>>>,
    none: Rc<VariantCom>,
}

impl CommandParameterSet {
    /// A new set starts with no parameters and a default empty variant, which `index` returns for missing IDs.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            params: RefCell::new(BTreeMap::new()),
            none: VariantCom::new().into_rc(),
        })
    }
}

/// IID of the parameter set's own interface. Querying it returns the set itself.
pub const IID_GZ_COMMAND_PARAMETER_SET: u32 = 0x4b8c_39e5;

impl framework::object::InterfaceId for CommandParameterSet {
    const IID: u32 = IID_GZ_COMMAND_PARAMETER_SET;
}
framework::role_slot!(CommandParameterSet);

impl Object for CommandParameterSet {
    // Answers queries for `0x4b8c39e5` and `0x4b8c39e4`, returning 1 and adding a reference.
    framework::interfaces! { CommandParameterSet {
        dyn Object => |o| o.me.upgrade().map(|m| m as Rc<dyn CommandParameterSetInterface> as Rc<dyn Object>),
        struct CommandParameterSet,
        dyn CommandParameterSetInterface,
    } }
    // `AddRef` and `Release` do nothing extra on the last release, since the `Rc` handles the count.
}

impl CommandParameterSetInterface for CommandParameterSet {
    /// Number of stored parameters.
    fn get_parameter_count(&self) -> u32 {
        self.params.borrow().len().trunc::<u32>()
    }
    /// Resizes the parameter list to `n`. It appends empty variants until there are `n` entries, or removes the last entry until there are `n`.
    fn set_parameter_count(&self, n: u32) -> u64 {
        while (self.params.borrow().len().trunc::<u32>()) < n {
            self.append_parameter(&VariantCom::new());
        }
        loop {
            let mut p = self.params.borrow_mut();
            if p.len().trunc::<u32>() <= n {
                break;
            }
            p.pop_last();
        }
        0
    }
    /// Indexing: the variant stored under `id`, or the default empty variant if none is stored.
    fn index(&self, id: u32) -> Option<Rc<dyn VariantInterface>> {
        let v = self.params.borrow().get(&id).cloned().unwrap_or_else(|| self.none.clone());
        Some(v as Rc<dyn VariantInterface>)
    }
    /// Returns the variant stored under `id`, or nothing if there is none.
    fn get_parameter(&self, id: u32) -> Option<Rc<dyn VariantInterface>> {
        self.params.borrow().get(&id).cloned().map(|v| v as Rc<dyn VariantInterface>)
    }
    /// Stores a copy of `v` under `id`, creating an empty entry first if needed.
    fn set_parameter(&self, id: u32, v: &dyn VariantInterface) -> Option<Rc<dyn VariantInterface>> {
        let slot = self.params.borrow_mut().entry(id).or_insert_with(|| VariantCom::new().into_rc()).clone();
        slot.copy_from(v);
        Some(slot as Rc<dyn VariantInterface>)
    }
    /// Appends `v` at one past the highest stored ID, or at ID 0 when the set is empty.
    fn append_parameter(&self, v: &dyn VariantInterface) -> u64 {
        let id = self.params.borrow().keys().next_back().map_or(0, |k| k.wrapping_add(1));
        self.set_parameter(id, v);
        0
    }
    /// Removes the entry for `id` if present. Returns whether it was present.
    fn remove_parameter(&self, id: u32) -> bool {
        self.params.borrow_mut().remove(&id).is_some()
    }
    /// Stores an int as the status parameter.
    fn set_status_parameter_value(&self, v: i32) -> u32 {
        self.set_parameter(STATUS_PARAMETER_ID, &VariantCom::from_sint32(v));
        0
    }
    /// Compares the string value of parameter `id` with `s`, returning the result in the low byte. An `id` of -2 searches every stored parameter in order and the first match wins. Otherwise the match is exact length and content, ASCII case-insensitive unless `case_sensitive` is set.
    // The trait method takes the original's `char const*`; every caller passes a CStr.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    fn compare_parameter_string(&self, id: u32, s: *const c_char, case_sensitive: bool) -> u32 {
        if id == 0xffff_fffe {
            let ids: Vec<u32> = self.params.borrow().keys().copied().collect();
            return u32::from(ids.into_iter().any(|i| self.compare_parameter_string(i, s, case_sensitive) & 0xff != 0));
        }
        let Some(v) = self.get_parameter(id) else { return 0 };
        let mut val = EngineString::new();
        v.get_val_string(&mut val);
        // SAFETY: the trait takes the original's `char const*`; every caller passes a CStr.
        let want = unsafe { std::ffi::CStr::from_ptr(s) }.to_bytes();
        let have = val.as_str().as_bytes();
        u32::from(if case_sensitive { have == want } else { have.eq_ignore_ascii_case(want) })
    }
    /// True when the parameter is stored and its type is 255.
    fn validate_parameter(&self, id: u32, ty: u32) -> bool {
        self.get_parameter(id).is_some() && ty == 255
    }
    /// ID of the first stored parameter, or -1 when the set is empty.
    fn get_first_parameter_id(&self) -> u32 {
        self.params.borrow().keys().next().copied().unwrap_or(u32::MAX)
    }
    /// ID of the parameter after `id`, or -1 when `id` is absent or is the last.
    fn get_next_parameter_id(&self, id: u32) -> u32 {
        let p = self.params.borrow();
        if !p.contains_key(&id) {
            return u32::MAX;
        }
        p.range(id.wrapping_add(1)..).next().filter(|_| id != u32::MAX).map_or(u32::MAX, |(k, _)| *k)
    }
}

/// A command dispatcher message that holds the message base as `base` and the two parameter sets it
/// keeps, next to the setters for them.
pub struct Message2CommandDispatcherMessage {
    me: Weak<Message2CommandDispatcherMessage>,
    base: Rc<StandardMessage>,
    params: RefCell<Option<Rc<dyn CommandParameterSetInterface>>>,
    output: RefCell<Option<Rc<dyn CommandParameterSetInterface>>>,
}

impl Message2CommandDispatcherMessage {
    /// Creates the reused message as a standard message, with both parameter-set slots null.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            base: StandardMessage::new(),
            params: RefCell::new(None),
            output: RefCell::new(None),
        })
    }

    /// The message as it is filled in before sending: its type is the command ID, the input parameters are in void slot 1 and the output in void slot 2.
    pub fn with_sets(
        id: u32,
        params: Rc<dyn CommandParameterSetInterface>,
        output: Rc<dyn CommandParameterSetInterface>,
    ) -> Rc<Self> {
        let m = Self::new();
        m.set_type(id);
        m.set_data(1, Rc::as_ptr(&params).cast::<()>() as u64);
        *m.params.borrow_mut() = Some(params);
        m.set_data(2, Rc::as_ptr(&output).cast::<()>() as u64);
        *m.output.borrow_mut() = Some(output);
        m
    }

    /// Test seam kept for the M3 tests: same as [`Self::with_sets`].
    #[cfg(test)]
    pub(crate) fn for_test(
        ty: u32,
        params: Rc<dyn CommandParameterSetInterface>,
        output: Rc<dyn CommandParameterSetInterface>,
    ) -> Rc<Self> {
        Self::with_sets(ty, params, output)
    }
}

impl Object for Message2CommandDispatcherMessage {
    framework::interfaces! { Message2CommandDispatcherMessage {
        dyn Message2,
        dyn Object,
        dyn CommandMessage,
    } }
}

impl Message2 for Message2CommandDispatcherMessage {
    framework::delegate! { to self.base;
        fn get_type(&self) -> u32;
        fn set_type(&self, t: u32);
        fn get_has_data(&self, n: usize) -> bool;
        fn get_data(&self, n: usize) -> u64;
        fn set_data(&self, n: usize, v: u64);
        fn get_string(&self) -> Option<String>;
        fn set_string(&self, s: Option<String>);
        fn get_unknown(&self) -> Option<Rc<dyn framework::Object>>;
        fn set_unknown(&self, u: Option<Rc<dyn framework::Object>>);
        fn set_void_object(&self, n: usize, o: Option<Rc<dyn framework::Object>>);
        fn get_void_object(&self, n: usize) -> Option<Rc<dyn framework::Object>>;
    }
    /// Interface query: the dispatcher-object IIDs `0x0b903cc5` and `0x4b99446a` return the object itself. Everything else goes to the standard message.
    fn query_message_face(&self, iid: u32) -> Option<framework::DynObj> {
        match iid {
            av_iface::sl::IID_IGZ_COMMAND_MESSAGE | av_iface::sl::IID_IGZ_COMMAND_DISPATCHER_OBJECT => {
                Some(self.me.upgrade()? as framework::DynObj)
            }
            _ => None,
        }
    }
}

impl CommandMessage for Message2CommandDispatcherMessage {
    /// Returns the input set the dispatcher stored.
    fn command_parameters(&self) -> Rc<dyn CommandParameterSetInterface> {
        self.params.borrow().clone().expect("GetVoid1: no parameter set (the original reads null)")
    }
    /// Returns the output set.
    fn command_output(&self) -> Rc<dyn CommandParameterSetInterface> {
        self.output.borrow().clone().expect("GetVoid2: no parameter set (the original reads null)")
    }
}

/// Message server 2 is held as `ms2_lookup`. It also keeps the reused message, the default input
/// and output sets, and its own string generator.
pub struct Message2CommandDispatcher {
    ms2_lookup: Ms2Lookup,
    server: Weak<CommandServerImpl>,
    ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    message: RefCell<Option<Rc<Message2CommandDispatcherMessage>>>,
    params: RefCell<Option<Rc<CommandParameterSet>>>,
    output: RefCell<Option<Rc<CommandParameterSet>>>,
    string_generator: RefCell<Option<Rc<StringCommandGenerator>>>,
}

impl Message2CommandDispatcher {
    /// Creates the server's state with its fields zeroed. The `Rc` holds the reference count.
    pub fn new(ms2_lookup: Ms2Lookup, server: Weak<CommandServerImpl>) -> Rc<Self> {
        Rc::new(Self {
            ms2_lookup,
            server,
            ms2: RefCell::new(None),
            message: RefCell::new(None),
            params: RefCell::new(None),
            output: RefCell::new(None),
            string_generator: RefCell::new(None),
        })
    }
}

impl CommandDispatcher for Message2CommandDispatcher {
    /// Initialises each member only if it is not already set: the message server 2 (looked up through the framework closure), the message, the two parameter sets, and the string generator, which is then initialised.
    fn init(&self) -> bool {
        if self.ms2.borrow().is_none() {
            *self.ms2.borrow_mut() = (self.ms2_lookup)();
        }
        if self.message.borrow().is_none() {
            *self.message.borrow_mut() = Some(Message2CommandDispatcherMessage::new());
        }
        if self.params.borrow().is_none() {
            *self.params.borrow_mut() = Some(CommandParameterSet::new());
        }
        if self.output.borrow().is_none() {
            *self.output.borrow_mut() = Some(CommandParameterSet::new());
        }
        if self.string_generator.borrow().is_some() {
            return true;
        }
        let g = StringCommandGenerator::new(self.server.clone());
        *self.string_generator.borrow_mut() = Some(g.clone());
        g.init();
        true
    }
    /// Releases the members. The string generator is shut down first.
    fn shutdown(&self) -> bool {
        *self.ms2.borrow_mut() = None;
        *self.message.borrow_mut() = None;
        *self.params.borrow_mut() = None;
        *self.output.borrow_mut() = None;
        let g = self.string_generator.borrow().clone();
        if let Some(g) = g {
            g.shutdown();
            *self.string_generator.borrow_mut() = None;
        }
        true
    }
    /// Returns 2 without a message server. Null parameter sets are replaced by the dispatcher's own sets, emptied. The message gets the command type and both sets, then is sent. The result is the output's status parameter read as an i32. If there is none, the output's status is set to 0 and the result is 0.
    fn execute_command(
        &self,
        id: u32,
        params: Option<Rc<dyn CommandParameterSetInterface>>,
        output: Option<Rc<dyn CommandParameterSetInterface>>,
    ) -> i32 {
        let Some(ms2) = self.ms2.borrow().clone() else { return 2 };
        let p = params.unwrap_or_else(|| {
            let p = self.params.borrow().clone().expect("+0x20 (Init made it)");
            p.set_parameter_count(0);
            p as Rc<dyn CommandParameterSetInterface>
        });
        let o = output.unwrap_or_else(|| {
            let o = self.output.borrow().clone().expect("+0x28 (Init made it)");
            o.set_parameter_count(0);
            o as Rc<dyn CommandParameterSetInterface>
        });
        let msg = self.message.borrow().clone().expect("+0x18 (Init made it)");
        msg.set_type(id);
        msg.set_data(1, Rc::as_ptr(&p).cast::<()>() as u64);
        *msg.params.borrow_mut() = Some(p);
        msg.set_data(2, Rc::as_ptr(&o).cast::<()>() as u64);
        *msg.output.borrow_mut() = Some(o.clone());
        ms2.message_send(&(msg as MessageRef));
        if let Some(v) = o.get_parameter(STATUS_PARAMETER_ID) {
            v.get_val_sint32_2()
        } else {
            o.set_status_parameter_value(0);
            0
        }
    }
}

/// A string command generator. It holds the command server, the argument strings as a list of
/// strings, and a parameter set.
pub struct StringCommandGenerator {
    server_weak: Weak<CommandServerImpl>,
    server: RefCell<Option<Rc<CommandServerImpl>>>,
    args: RefCell<Vec<EngineString>>,
    params: RefCell<Option<Rc<CommandParameterSet>>>,
}

impl StringCommandGenerator {
    /// Creates the generator with its fields zeroed and a new empty parameter set in its slot.
    pub fn new(server: Weak<CommandServerImpl>) -> Rc<Self> {
        Rc::new(Self {
            server_weak: server,
            server: RefCell::new(None),
            args: RefCell::new(Vec::new()),
            params: RefCell::new(Some(CommandParameterSet::new())),
        })
    }

    /// Executes a command given as a string. Returns 2 without a command server. Otherwise parses the string, then passes the command, parameters and `output` to the server's execute.
    pub fn execute_command(&self, s: &str, len: u32, output: Option<Rc<dyn CommandParameterSetInterface>>) -> i32 {
        let Some(server) = self.server.borrow().clone() else { return 2 };
        match self.convert_string_to_command(s, len) {
            Some((id, p)) => server.execute_command_params(id, Some(p), output),
            None => 2,
        }
    }

    /// Parses a string into a command ID and parameter set. Returns nothing without a server. A `len` of -1 means the string's length. Words are split on spaces. The splitting buffer starts with one slot and doubles until the whole text parses or it reaches 512 slots. No words gives nothing. The first word is looked up as the command name, and an unknown name (ID 0) gives nothing. The other words become parameters 0, 1, ... of a new set, each stored as a string variant.
    pub fn convert_string_to_command(&self, s: &str, len: u32) -> Option<(u32, Rc<dyn CommandParameterSetInterface>)> {
        let server = self.server.borrow().clone()?;
        let text = &s.as_bytes()[..(len as usize).min(s.len())];
        let mut args = self.args.borrow_mut();
        args.resize_with(1, EngineString::new);
        let mut count = 1usize;
        loop {
            let n = args.len();
            if n >= 512 {
                break;
            }
            let (toks, done) = av_win::controls::grid::script::parse_delimited_text_ret(text, b' ', n.trunc::<u32>());
            count = toks.len();
            for (slot, t) in args.iter_mut().zip(toks) {
                *slot = EngineString::from_str(&String::from_utf8_lossy(&t));
            }
            args.resize_with(n * 2, EngineString::new);
            if done {
                break;
            }
        }
        if count == 0 {
            return None;
        }
        let id = server.get_command_id(&args[0]);
        if id == 0 {
            return None;
        }
        let p = CommandParameterSet::new();
        framework::refcount::add_ref(&*p); // Takes a reference on the returned set for the caller.
        for i in 1..count {
            let v = VariantCom::new();
            v.set_val_string(&args[i]);
            p.set_parameter(i.trunc::<u32>() - 1, &v);
        }
        Some((id, p as Rc<dyn CommandParameterSetInterface>))
    }

    /// Returns a copy of the string, wrapped in double quotes when it contains a space or tab.
    pub fn convert_string_to_argument_string(src: &str) -> String {
        if src.contains(' ') || src.contains('\t') { format!("\"{src}\"") } else { src.to_string() }
    }

    /// Writes the command as a string into `out`, which is cleared first. The output is the command name followed by each parameter's string, quoted and joined by spaces. Returns false without a server or when the ID has no command name.
    pub fn convert_command_to_string(
        &self,
        id: u32,
        params: Option<&dyn CommandParameterSetInterface>,
        out: &mut EngineString,
    ) -> bool {
        *out = EngineString::new();
        let Some(server) = self.server.borrow().clone() else { return false };
        let mut name = EngineString::new();
        if !server.get_command_info(id, &mut name, None) {
            return false;
        }
        let mut s = Self::convert_string_to_argument_string(name.as_str());
        if let Some(p) = params {
            let mut pid = p.get_first_parameter_id();
            while pid != u32::MAX {
                let mut v = EngineString::new();
                p.index(pid).expect("operator[] never null").get_val_string(&mut v);
                s.push(' ');
                s.push_str(&Self::convert_string_to_argument_string(v.as_str()));
                pid = p.get_next_parameter_id(pid);
            }
        }
        *out = EngineString::from_str(&s);
        true
    }

    /// Writes the parameters as a string into `out`, which is cleared first. The output is each parameter's string, quoted and joined by spaces.
    pub fn convert_command_output_to_string(
        &self,
        p: &dyn CommandParameterSetInterface,
        out: &mut EngineString,
    ) -> bool {
        let first = p.get_first_parameter_id();
        let mut s = String::new();
        let mut pid = first;
        while pid != u32::MAX {
            let mut v = EngineString::new();
            p.index(pid).expect("operator[] never null").get_val_string(&mut v);
            if pid != first {
                s.push(' ');
            }
            s.push_str(&Self::convert_string_to_argument_string(v.as_str()));
            pid = p.get_next_parameter_id(pid);
        }
        *out = EngineString::from_str(&s);
        true
    }
}

impl CommandGeneratorInterface for StringCommandGenerator {
    /// Initialises the command server service (ID `0xeb903a32`), once.
    fn init(&self) -> bool {
        if self.server.borrow().is_some() {
            return true;
        }
        *self.server.borrow_mut() = self.server_weak.upgrade();
        true
    }
    /// Releases the server and the set it holds.
    fn shutdown(&self) -> bool {
        *self.server.borrow_mut() = None;
        *self.params.borrow_mut() = None;
        let _ = self.args.borrow();
        true
    }
    /// Accepts the notification without acting on it and returns `true`.
    fn command_registered(&self, _id: u32, _name: &EngineString, _info: &EngineString) -> bool {
        true
    }
    /// Accepts the notification without acting on it and returns `true`.
    fn command_unregistered(&self, _id: u32, _name: &EngineString, _info: &EngineString) -> bool {
        true
    }
}

/// The entry stored for each command: its ID, name and parameter info.
#[derive(Clone, Debug, Default)]
pub struct CommandInfo {
    pub id: u32,
    pub name: String,
    pub info: String,
}

/// The command server holds the registered commands as a map from ID to command info, the
/// dispatcher, its own message dispatcher and string generator, and a set of command generators
/// ordered by pointer. A setting that makes `RegisterCommandParameterInfo` fill the info of
/// commands that lack one. The constructor sets it to 0 and nothing writes it.
pub struct CommandServerImpl {
    me: Weak<CommandServerImpl>,
    ms2_lookup: Ms2Lookup,
    commands: RefCell<BTreeMap<u32, CommandInfo>>,
    dispatcher: RefCell<Option<Rc<dyn CommandDispatcher>>>,
    own_dispatcher: RefCell<Option<Rc<Message2CommandDispatcher>>>,
    string_generator: RefCell<Option<Rc<StringCommandGenerator>>>,
    generators: RefCell<BTreeMap<usize, Rc<dyn CommandGeneratorInterface>>>,
    describe_empty_info: Cell<bool>,
}

fn gen_key(g: &Rc<dyn CommandGeneratorInterface>) -> usize {
    Rc::as_ptr(g).cast::<()>() as usize
}

impl CommandServerImpl {
    /// Creates the command server as a service with ID `0xeb903a32` and priority `-1000000`, with an empty command map and generator set and everything else unset.
    pub fn new(ms2_lookup: Ms2Lookup) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ms2_lookup,
            commands: RefCell::new(BTreeMap::new()),
            dispatcher: RefCell::new(None),
            own_dispatcher: RefCell::new(None),
            string_generator: RefCell::new(None),
            generators: RefCell::new(BTreeMap::new()),
            describe_empty_info: Cell::new(false),
        })
    }

    /// The registered commands (the map `commands`), for tests and debug views.
    pub fn command(&self, id: u32) -> Option<CommandInfo> {
        self.commands.borrow().get(&id).cloned()
    }

    /// Without a dispatcher, creates a message-to-command dispatcher, initialises it and installs it as the command dispatcher. Then creates a string command generator, initialises it and registers it as a command generator.
    pub fn init(&self) -> bool {
        if self.get_command_dispatcher().is_none() {
            let d = Message2CommandDispatcher::new(self.ms2_lookup.clone(), self.me.clone());
            *self.own_dispatcher.borrow_mut() = Some(d.clone());
            d.init();
            self.set_command_dispatcher(Some(d as Rc<dyn CommandDispatcher>));
        }
        let g = StringCommandGenerator::new(self.me.clone());
        *self.string_generator.borrow_mut() = Some(g.clone());
        g.init();
        self.register_command_generator(Some(g as Rc<dyn CommandGeneratorInterface>));
        true
    }

    /// Empties the command map without sending notifications, clears the dispatcher, shuts down and releases the dispatcher and string generator, and empties the generator set.
    pub fn shutdown(&self) -> bool {
        let old = std::mem::take(&mut *self.commands.borrow_mut());
        drop(old);
        self.set_command_dispatcher(None);
        let d = self.own_dispatcher.borrow_mut().take();
        if let Some(d) = d {
            d.shutdown();
        }
        let g = self.string_generator.borrow_mut().take();
        if let Some(g) = g {
            g.shutdown();
        }
        let old = std::mem::take(&mut *self.generators.borrow_mut());
        drop(old);
        true
    }

    /// Notifies generators of a registration change. With no info, recurses over every command in map order. With a generator, calls its registered or unregistered hook with the ID, name and info. With no generator, recurses over the generator set in pointer order.
    fn notify_command_registration(
        &self,
        info: Option<&CommandInfo>,
        registered: bool,
        g: Option<&Rc<dyn CommandGeneratorInterface>>,
    ) -> bool {
        let Some(info) = info else {
            let all: Vec<CommandInfo> = self.commands.borrow().values().cloned().collect();
            for c in &all {
                self.notify_command_registration(Some(c), registered, g);
            }
            return true;
        };
        if let Some(g) = g {
            let (name, desc) = (EngineString::from_str(&info.name), EngineString::from_str(&info.info));
            if registered {
                g.command_registered(info.id, &name, &desc);
            } else {
                g.command_unregistered(info.id, &name, &desc);
            }
            return true;
        }
        let gens: Vec<Rc<dyn CommandGeneratorInterface>> = self.generators.borrow().values().cloned().collect();
        for g in &gens {
            self.notify_command_registration(Some(info), registered, Some(g));
        }
        true
    }

    /// Returns 2 when no string generator is present, otherwise delegates to the string generator's execute.
    pub fn execute_command_string(
        &self,
        s: &str,
        len: u32,
        output: Option<Rc<dyn CommandParameterSetInterface>>,
    ) -> i32 {
        let g = self.string_generator.borrow().clone();
        match g {
            None => 2,
            Some(g) => g.execute_command(s, len, output),
        }
    }

    /// Returns false when there is no string generator; otherwise delegates the conversion to it.
    pub fn convert_string_to_command(&self, s: &str, len: u32) -> Option<(u32, Rc<dyn CommandParameterSetInterface>)> {
        let g = self.string_generator.borrow().clone()?;
        g.convert_string_to_command(s, len)
    }

    /// Returns false when there is no string generator; otherwise delegates the conversion to it.
    pub fn convert_command_output_to_string(
        &self,
        p: &dyn CommandParameterSetInterface,
        out: &mut EngineString,
    ) -> bool {
        let g = self.string_generator.borrow().clone();
        g.is_some_and(|g| g.convert_command_output_to_string(p, out))
    }

    /// A `len` of -1 means use the string length. The text is parsed with space as the delimiter into a single string. Only if the whole text was taken as one word is its ID looked up; if there are multiple words, the result is 0.
    pub fn get_command_id_from_command_string(&self, s: &str, len: u32) -> u32 {
        let text = &s.as_bytes()[..(len as usize).min(s.len())];
        let (toks, done) = av_win::controls::grid::script::parse_delimited_text_ret(text, b' ', 1);
        if toks.is_empty() || !done {
            return 0;
        }
        self.get_command_id(&EngineString::from_str(&String::from_utf8_lossy(&toks[0])))
    }
}

impl CommandServerInterface for CommandServerImpl {
    /// Creates a new command parameter set and adds a reference to it before returning it.
    fn create_command_parameter_set(&self) -> Rc<dyn CommandParameterSetInterface> {
        let p = CommandParameterSet::new();
        framework::refcount::add_ref(&*p); // Increments the reference count of the new parameter set.
        p
    }
    /// Returns false for ID 0, a null name, or an ID that is already registered. Otherwise stores the ID and name, registers the parameter info, and notifies every generator.
    fn register_command(&self, id: u32, name: &str, description: Option<&str>) -> bool {
        if id == 0 || self.commands.borrow().contains_key(&id) {
            return false;
        }
        self.commands.borrow_mut().insert(id, CommandInfo { id, name: name.to_string(), info: String::new() });
        self.register_command_parameter_info(id, description);
        let info = self.commands.borrow().get(&id).cloned();
        self.notify_command_registration(info.as_ref(), true, None);
        true
    }
    /// Registers each entry through the regular registration path until `count` entries are processed, an ID of 0 is reached, or a name is null or empty.
    fn register_commands(&self, table: &[(u32, &str, Option<&str>)], count: u32) -> bool {
        for &(id, name, desc) in table.iter().take(count as usize) {
            if id == 0 || name.is_empty() {
                break;
            }
            self.register_command(id, name, desc);
        }
        true
    }
    /// Returns false for an unknown ID. A null or empty info string is replaced by the generated text "Format: %s\nOutput: <none>" only when the server's flag is set; otherwise the info string is stored as given.
    fn register_command_parameter_info(&self, id: u32, info: Option<&str>) -> bool {
        let mut cmds = self.commands.borrow_mut();
        let Some(c) = cmds.get_mut(&id) else { return false };
        match info {
            Some(s) if !s.is_empty() => c.info = s.to_string(),
            _ => {
                if self.describe_empty_info.get() {
                    c.info = format!("Format: {}\nOutput: <none>", c.name);
                }
            }
        }
        true
    }
    /// Returns false if the command is not registered. Otherwise notifies every generator that it is unregistered and removes it.
    fn unregister_command(&self, id: u32) -> bool {
        let Some(info) = self.commands.borrow().get(&id).cloned() else { return false };
        self.notify_command_registration(Some(&info), false, None);
        self.commands.borrow_mut().remove(&id);
        true
    }
    /// Unregisters entries in order until an ID of 0 is reached. Callers pass the whole table, so `count` is the table length.
    fn unregister_commands(&self, table: &[(u32, &str)]) {
        for &(id, _) in table {
            if id == 0 {
                break;
            }
            self.unregister_command(id);
        }
    }
    /// Returns false if the command is absent. Otherwise writes the name and, when requested, the info.
    fn get_command_info(&self, id: u32, name: &mut EngineString, description: Option<&mut EngineString>) -> bool {
        let cmds = self.commands.borrow();
        let Some(c) = cmds.get(&id) else { return false };
        *name = EngineString::from_str(&c.name);
        if let Some(d) = description {
            *d = EngineString::from_str(&c.info);
        }
        true
    }
    /// Returns the ID of the first command (in ID order) whose name matches `name`, or 0 if none does.
    fn get_command_id(&self, name: &EngineString) -> u32 {
        for c in self.commands.borrow().values() {
            if EngineString::from_str(&c.name).compare_to(name, false) == std::cmp::Ordering::Equal {
                return c.id;
            }
        }
        0
    }
    /// Appends every registered ID to the output vector.
    fn enumerate_commands(&self, out: &mut Vec<u32>) {
        out.extend(self.commands.borrow().keys().copied());
    }
    /// Adds the generator to the set. If any commands are registered, notifies it of all of them, including when it was already in the set.
    fn register_command_generator(&self, g: Option<Rc<dyn CommandGeneratorInterface>>) -> bool {
        if let Some(g) = &g {
            self.generators.borrow_mut().entry(gen_key(g)).or_insert_with(|| g.clone());
        }
        if !self.commands.borrow().is_empty() {
            self.notify_command_registration(None, true, g.as_ref());
        }
        true
    }
    /// Removes the generator from the set.
    fn unregister_command_generator(&self, g: Option<Rc<dyn CommandGeneratorInterface>>) -> bool {
        if let Some(g) = &g {
            self.generators.borrow_mut().remove(&gen_key(g));
        }
        true
    }
    /// Returns the current command dispatcher.
    fn get_command_dispatcher(&self) -> Option<Rc<dyn CommandDispatcher>> {
        self.dispatcher.borrow().clone()
    }
    /// Installs the new dispatcher, taking a reference to it and releasing the old one.
    fn set_command_dispatcher(&self, d: Option<Rc<dyn CommandDispatcher>>) -> bool {
        let old = std::mem::replace(&mut *self.dispatcher.borrow_mut(), d);
        drop(old);
        true
    }
    /// Returns 2 when no dispatcher is set; otherwise delegates execution to the dispatcher.
    fn execute_command_params(
        &self,
        id: u32,
        params: Option<Rc<dyn CommandParameterSetInterface>>,
        output: Option<Rc<dyn CommandParameterSetInterface>>,
    ) -> i32 {
        let d = self.dispatcher.borrow().clone();
        match d {
            None => 2,
            Some(d) => d.execute_command(id, params, output),
        }
    }
    /// See [`CommandServerImpl::execute_command_string`]. The trait's `params` is the output set.
    fn execute_command(&self, cmd: &str, len: u32, params: Option<&Rc<dyn CommandParameterSetInterface>>) -> i32 {
        // The caller's handle is already the parameter set the generator keeps.
        self.execute_command_string(cmd, len, params.cloned())
    }
    /// Formats the arguments into a buffer of 512 bytes (at most 511 characters). If formatting fails (result <= 0), returns 2. Otherwise runs the formatted text as a command and returns 2 regardless of its result.
    fn execute_command_formatted(
        &self,
        fmt: &str,
        params: Option<&Rc<dyn CommandParameterSetInterface>>,
        args: &[i32],
    ) -> i32 {
        let a: Vec<framework::string::SprintfArg> =
            args.iter().map(|&x| framework::string::SprintfArg::Int(i64::from(x).cast_unsigned())).collect();
        let mut s = EngineString::new();
        s.sprintf(fmt.as_bytes(), &a);
        let text: String = s.as_str().chars().take(511).collect();
        if text.is_empty() {
            return 2;
        }
        self.execute_command(&text, text.len().trunc::<u32>(), params);
        2
    }
    /// Returns false when there is no string generator; otherwise delegates the conversion to it.
    fn convert_command_to_string(
        &self,
        id: u32,
        params: &dyn CommandParameterSetInterface,
        out: &mut EngineString,
    ) -> bool {
        let g = self.string_generator.borrow().clone();
        g.is_some_and(|g| g.convert_command_to_string(id, Some(params), out))
    }
}
