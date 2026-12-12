//! One provider instance: its store, the imports it may use, and the one call it is ever given.
//!
//! The provider linker is its own. It defines `log` (kept in the session's diagnostics, never sent to the game
//! thread) and the registration imports `declare`, `subscribe` and `share` (accepted only while `mod_register`
//! runs). Every other import the host offers a hook instance traps with "<name> is not allowed in a provider",
//! however many rights the module has on the game thread. An import the host does not offer at all refuses the
//! module.

use std::collections::VecDeque;

use avenue_mod_api::ApiLine;
use avenue_mod_api::Hook;
use avenue_mod_api::abi::{ABI_V2, EXPORT_ABI, EXPORT_CALL2, EXPORT_INBOX, INBOX_BYTES, revision, unpack};
use avenue_mod_api::provider::schema::{MAX_FRAME, MAX_REPLY_PAGES, ProviderDecl};
use avenue_mod_api::wire::from_bytes;
use wasmtime::{
    Caller, Error, ExternType, Linker, Memory, Result, Store, StoreLimits, StoreLimitsBuilder, Trap, TypedFunc, Val,
};

use super::engine::ProviderModule;
use super::session::ProviderFault;
use crate::manifest::SERVED;
use crate::names::{EXPORT_API, EXPORT_MEMORY, EXPORT_REGISTER, IMPORT_MODULE};
use crate::runtime::limits::{
    DECLARATION_BYTES, EPOCH_DEADLINE_TICKS, LOG_LINE_BYTES, LOG_LINES, MEMORY_LIMIT, TABLE_ELEMENTS_LIMIT, Timing,
};

/// The host imports a hook instance may use that a provider may not: a world query, entropy, a command, a job, a
/// car or a job output is a side effect or an input a solver must never have.
const FORBIDDEN: [&str; 10] =
    ["command", "rand", "spawn_job", "view", "view_into", "query", "view_read", "car", "cars", "job_output"];

/// The declaration kind of a provider declaration (`DECLARE_PROVIDER`, API 1.3).
const DECLARE_PROVIDER: u32 = 6;

/// The most bytes one reply may span: [`MAX_REPLY_PAGES`] whole frames.
pub(super) const MAX_REPLY_BYTES: usize = MAX_REPLY_PAGES as usize * MAX_FRAME;

/// What a provider's store holds.
pub(crate) struct PState {
    limits: StoreLimits,
    /// Set only while `mod_register` runs.
    registering: bool,
    /// The provider declarations (kind 6) the module made while registering.
    pub(super) declared: Vec<ProviderDecl>,
    /// The forbidden import the guest called, which is why its call trapped.
    forbidden: Option<&'static str>,
    /// The lines the guest logged, oldest first, at most [`LOG_LINES`].
    pub(super) log: VecDeque<String>,
    memory: Option<Memory>,
}

impl PState {
    fn new(store_bytes: usize) -> PState {
        PState {
            limits: StoreLimitsBuilder::new()
                .memory_size(store_bytes.min(MEMORY_LIMIT))
                .table_elements(TABLE_ELEMENTS_LIMIT)
                .instances(1)
                .build(),
            registering: false,
            declared: Vec::new(),
            forbidden: None,
            log: VecDeque::new(),
            memory: None,
        }
    }
}

/// `length` bytes of the guest's memory at `pointer`, copied out; at most `cap`.
fn guest_bytes(caller: &mut Caller<'_, PState>, pointer: u32, length: u32, cap: usize) -> Result<Vec<u8>> {
    let length = usize::try_from(length)?;
    if length > cap {
        return Err(Error::msg(format!("{length} bytes are over the cap of {cap}")));
    }
    let memory = caller.data().memory.ok_or_else(|| Error::msg("the provider has no memory"))?;
    let start = usize::try_from(pointer)?;
    start
        .checked_add(length)
        .and_then(|end| memory.data(&*caller).get(start..end))
        .map(<[u8]>::to_vec)
        .ok_or_else(|| Error::msg("the guest's bytes are outside its memory"))
}

/// Traps the call: `name` is a host import a provider may not use.
fn forbid(caller: &mut Caller<'_, PState>, name: &'static str) -> Error {
    caller.data_mut().forbidden = Some(name);
    Error::msg(format!("{name} is not allowed in a provider"))
}

/// The linker of one provider module: the allowed imports, and a trapping stand-in for each forbidden one it asks
/// for (with the signature it asks for, so it links).
pub(super) fn linker(engine: &wasmtime::Engine, module: &wasmtime::Module) -> Result<Linker<PState>> {
    let mut linker = Linker::new(engine);
    linker.func_wrap(IMPORT_MODULE, "log", |mut caller: Caller<'_, PState>, pointer: u32, length: u32| {
        let length = length.min(u32::try_from(LOG_LINE_BYTES)?);
        let bytes = guest_bytes(&mut caller, pointer, length, LOG_LINE_BYTES)?;
        let log = &mut caller.data_mut().log;
        if log.len() == LOG_LINES {
            log.pop_front();
        }
        log.push_back(String::from_utf8_lossy(&bytes).into_owned());
        Ok(())
    })?;
    linker.func_wrap(
        IMPORT_MODULE,
        "declare",
        |mut caller: Caller<'_, PState>, what: u32, pointer: u32, len: u32| {
            if !caller.data().registering {
                return Err(forbid(&mut caller, "declare"));
            }
            let bytes = guest_bytes(&mut caller, pointer, len, DECLARATION_BYTES)?;
            // The hook instance reads every other declaration; the provider instance needs only its own.
            if what == DECLARE_PROVIDER {
                let decl = from_bytes::<ProviderDecl>(&bytes)
                    .map_err(|e| Error::msg(format!("the provider declaration does not decode: {e}")))?;
                caller.data_mut().declared.push(decl);
            }
            Ok(())
        },
    )?;
    linker.func_wrap(IMPORT_MODULE, "subscribe", |mut caller: Caller<'_, PState>, _hook: u32| {
        if caller.data().registering { Ok(()) } else { Err(forbid(&mut caller, "subscribe")) }
    })?;
    linker.func_wrap(IMPORT_MODULE, "share", |mut caller: Caller<'_, PState>, _fraction: f32| {
        if caller.data().registering { Ok(()) } else { Err(forbid(&mut caller, "share")) }
    })?;
    for import in module.imports() {
        let ExternType::Func(ty) = import.ty() else { continue };
        let Some(&name) = FORBIDDEN.iter().find(|&&name| import.module() == IMPORT_MODULE && name == import.name())
        else {
            continue;
        };
        linker.func_new(IMPORT_MODULE, name, ty, move |mut caller, _args: &[Val], _results: &mut [Val]| {
            Err(forbid(&mut caller, name))
        })?;
    }
    Ok(linker)
}

/// The guest's exports a provider instance uses.
struct Exports {
    call2: TypedFunc<(u32, u32), u64>,
    memory: Memory,
    /// Where the inbox starts in the guest's memory; it holds [`MAX_FRAME`] bytes.
    inbox: u32,
}

/// Why one call into the guest did not give a reply.
pub(super) enum CallFault {
    Fuel,
    Watchdog,
    Forbidden(&'static str),
    Trap(String),
    /// The reply is over [`MAX_REPLY_BYTES`] or outside the guest's memory.
    Reply(&'static str),
}

/// A running provider instance.
pub(crate) struct ProviderInstance {
    store: Store<PState>,
    exports: Exports,
    deadline: u64,
}

fn start(error: impl std::fmt::Display) -> ProviderFault {
    ProviderFault::Start(error.to_string())
}

impl ProviderInstance {
    /// Instantiates `module` in a fresh store holding at most `store_bytes`, checks the API line, runs
    /// `mod_register` (the only time the registration imports are allowed) and requires ABI v2 with a full
    /// [`INBOX_BYTES`] inbox: a provider frame never takes the allocating legacy path.
    pub(super) fn open(module: &ProviderModule, store_bytes: usize) -> Result<ProviderInstance, ProviderFault> {
        let mut store = Store::new(module.engine.wasmtime(), PState::new(store_bytes));
        store.limiter(|state| &mut state.limits);
        let deadline = match module.engine.timing() {
            Timing::Play => EPOCH_DEADLINE_TICKS,
            Timing::Deterministic => u64::MAX / 2,
        };
        store.set_epoch_deadline(deadline);
        store.set_fuel(super::session::REGISTER_FUEL).map_err(start)?;
        let instance = module.pre.instantiate(&mut store).map_err(start)?;
        let memory = instance
            .get_memory(&mut store, EXPORT_MEMORY)
            .ok_or_else(|| start(format!("the module exports no {EXPORT_MEMORY}")))?;
        store.data_mut().memory = Some(memory);
        let api = instance.get_typed_func::<(), u32>(&mut store, EXPORT_API).map_err(start)?;
        let found = api.call(&mut store, ()).map_err(start)?;
        if !SERVED.serves(ApiLine::from_packed(found)) {
            return Err(start(format!("the module was built for API {found:#x}, which this host does not serve")));
        }
        let register = instance.get_typed_func::<(), ()>(&mut store, EXPORT_REGISTER).map_err(start)?;
        store.data_mut().registering = true;
        let registered = register.call(&mut store, ());
        store.data_mut().registering = false;
        if let Err(error) = registered {
            return Err(match store.data().forbidden {
                Some(name) => ProviderFault::ForbiddenImport(name.to_owned()),
                None => start(format!("its registration trapped: {error}")),
            });
        }
        let abi = match instance.get_typed_func::<(), u32>(&mut store, EXPORT_ABI) {
            Ok(abi) => abi.call(&mut store, ()).map_err(start)?,
            Err(_) => 1,
        };
        let call2 = instance.get_typed_func::<(u32, u32), u64>(&mut store, EXPORT_CALL2).ok();
        let inbox = match instance.get_typed_func::<(), u64>(&mut store, EXPORT_INBOX) {
            Ok(inbox) => Some(unpack(inbox.call(&mut store, ()).map_err(start)?)),
            Err(_) => None,
        };
        match (revision(abi), call2, inbox) {
            (ABI_V2, Some(call2), Some((inbox, capacity))) if capacity >= INBOX_BYTES => {
                Ok(ProviderInstance { store, exports: Exports { call2, memory, inbox }, deadline })
            }
            _ => Err(ProviderFault::NeedsAbiV2 { found: revision(abi) }),
        }
    }

    /// What the guest declared while registering.
    pub(super) fn declared(&self) -> &[ProviderDecl] {
        &self.store.data().declared
    }

    /// The lines the guest logged since the last call to this, oldest first.
    pub(super) fn take_log(&mut self) -> VecDeque<String> {
        std::mem::take(&mut self.store.data_mut().log)
    }

    /// One provider frame through `mod_call2(Hook::Provider, length)` with `fuel` and the per-call deadline (play),
    /// the reply copied into `reply` (cleared first, never grown past [`MAX_REPLY_BYTES`]). Answers the fuel used. A
    /// frame larger than the inbox is a host bug and is never sent.
    pub(super) fn call(&mut self, frame: &[u8], fuel: u64, reply: &mut Vec<u8>) -> Result<u64, (CallFault, u64)> {
        reply.clear();
        let store = &mut self.store;
        store.data_mut().forbidden = None;
        let given = fuel.max(1);
        if store.set_fuel(given).is_err() {
            return Err((CallFault::Trap("the provider store refused its fuel".to_owned()), 0));
        }
        store.set_epoch_deadline(self.deadline);
        let exports = &self.exports;
        let run = |store: &mut Store<PState>| -> Result<u64> {
            if frame.len() > MAX_FRAME {
                return Err(Error::msg("a provider frame is over the inbox"));
            }
            exports.memory.write(&mut *store, usize::try_from(exports.inbox)?, frame).map_err(Error::new)?;
            exports.call2.call(&mut *store, (Hook::Provider.wire_id(), u32::try_from(frame.len())?))
        };
        let result = run(store);
        let used = given.saturating_sub(store.get_fuel().unwrap_or(0));
        let packed = match result {
            Ok(packed) => packed,
            Err(error) => {
                let fault = match (store.data().forbidden, error.downcast_ref::<Trap>()) {
                    (Some(name), _) => CallFault::Forbidden(name),
                    (None, Some(Trap::OutOfFuel)) => CallFault::Fuel,
                    (None, Some(Trap::Interrupt)) => CallFault::Watchdog,
                    (None, _) => CallFault::Trap(error.to_string()),
                };
                return Err((fault, used));
            }
        };
        if packed == 0 {
            return Ok(used);
        }
        let (pointer, length) = unpack(packed);
        let length = usize::try_from(length).unwrap_or(usize::MAX);
        if length > MAX_REPLY_BYTES {
            return Err((CallFault::Reply("the reply is over sixteen frames"), used));
        }
        let start = usize::try_from(pointer).unwrap_or(usize::MAX);
        // The memory may have grown or moved during the call: it is read again here.
        let Some(bytes) = start.checked_add(length).and_then(|end| exports.memory.data(&*store).get(start..end)) else {
            return Err((CallFault::Reply("the reply is outside the guest's memory"), used));
        };
        reply.extend_from_slice(bytes);
        Ok(used)
    }

    /// Sets the per-call epoch deadline, in ticks (play only; a deterministic store has no epoch checks).
    pub(super) fn set_deadline(&mut self, ticks: u64) {
        self.deadline = ticks;
    }
}
