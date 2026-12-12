//! A compiled module, a running instance of it and the jobs it runs on workers.

use avenue_mod_api::abi::{
    ABI_FLAG_BATCHED_NOTICES, ABI_V1, ABI_V2, BATCH_HOOK, EXPORT_ABI, EXPORT_CALL2, EXPORT_DECIDE, EXPORT_INBOX,
    INBOX_BYTES, revision, unpack,
};
use avenue_mod_api::{ApiLine, Hook};
use std::time::{Duration, Instant};

use wasmtime::{Instance, InstancePre, Memory, Store, Trap, TypedFunc};

use super::engine::wall_clock_guard;
use super::imports::{Queued, State};
use super::lend::{self, Lend};
use crate::error::WasmError;
use crate::manifest::SERVED;
use crate::names::{EXPORT_ALLOC, EXPORT_API, EXPORT_CALL, EXPORT_FREE, EXPORT_JOB, EXPORT_MEMORY, EXPORT_REGISTER};
use crate::runtime::limits::{
    ANSWER_BYTES, CALL_DEADLINE_US, CALL_FUEL, EPOCH_DEADLINE_TICKS, JOB_BOUNDS, JOB_FUEL, JobBounds, Timing,
};
use crate::runtime::registration::Registration;
use avenue_mod_api::JobKind;

/// In `Deterministic` timing the epoch never fires: the deadline is out of reach.
const NO_DEADLINE: u64 = u64::MAX / 2;

/// A compiled module, ready to be instantiated in any number of stores. Cheap to clone; shared with workers.
#[derive(Clone)]
pub(crate) struct Module {
    engine: wasmtime::Engine,
    timing: Timing,
    /// Whether the engine counts fuel, so a store of it is given fuel and asked how much is left.
    metered: bool,
    pre: InstancePre<State>,
}

impl Module {
    pub(super) fn new(engine: wasmtime::Engine, timing: Timing, metered: bool, pre: InstancePre<State>) -> Module {
        Module { engine, timing, metered, pre }
    }

    /// The settings schema the module declares, read in the sandbox of `describe` (no host function).
    pub(crate) fn describe_settings(&self) -> Result<super::SettingsExtract, super::SettingsExtractError> {
        super::describe::describe_module(&self.engine, self.pre.module())
    }

    /// The hang guard of one call: none in a deterministic run, where only fuel may end it.
    fn deadline(&self) -> Deadline {
        match self.timing {
            Timing::Play => Deadline::Play { ticks: EPOCH_DEADLINE_TICKS, wall_us: u64::from(CALL_DEADLINE_US) },
            Timing::Deterministic => Deadline::None,
        }
    }

    /// The hang guard of a job under `bounds`: none in a deterministic run, where only fuel may end it.
    fn job_deadline(&self, bounds: JobBounds) -> Deadline {
        match self.timing {
            Timing::Play => Deadline::Play {
                ticks: bounds.deadline_ticks(),
                wall_us: u64::try_from(bounds.deadline.as_micros()).unwrap_or(u64::MAX),
            },
            Timing::Deterministic => Deadline::None,
        }
    }
}

/// How long the next call into a store may run.
#[derive(Clone, Copy)]
enum Deadline {
    /// Deterministic timing: the epoch never fires.
    None,
    /// Play: the epoch alarm goes off after `ticks`, and the call is cut once `wall_us` have passed since it began.
    Play { ticks: u64, wall_us: u64 },
}

impl Deadline {
    /// Starts the clock of the next call into `store`.
    fn arm(self, store: &mut Store<State>) {
        match self {
            Deadline::None => {
                store.set_epoch_deadline(NO_DEADLINE);
                store.data_mut().call_ends = None;
            }
            Deadline::Play { ticks, wall_us } => {
                store.set_epoch_deadline(ticks);
                store.data_mut().call_ends = Some(Instant::now() + Duration::from_micros(wall_us));
            }
        }
    }
}

/// `avenue_decide(site, a0, a1, a2, a3, current) -> answer`.
type DecideFunc = TypedFunc<(u32, i64, i64, i64, i64, i64), i64>;

/// The guest's exports, looked up once.
struct Exports {
    api: TypedFunc<(), u32>,
    alloc: TypedFunc<u32, u32>,
    free: TypedFunc<(u32, u32), ()>,
    register: TypedFunc<(), ()>,
    /// `mod_call`: every call of a v1 guest, and a v2 call whose event is larger than the inbox. Required once the
    /// guest registered ([`negotiate`]); a job-only store does not need it.
    call: Option<TypedFunc<(u32, u32, u32), u64>>,
    job: TypedFunc<(u32, u32, u32), ()>,
    memory: Memory,
    /// `mod_abi`, `mod_inbox` and `mod_call2`, when the guest exports them with the right types.
    abi_of: Option<TypedFunc<(), u32>>,
    inbox_of: Option<TypedFunc<(), u64>>,
    call2: Option<TypedFunc<(u32, u32), u64>>,
    /// The calling convention [`negotiate`] settled on: [`ABI_V1`] until then.
    abi: u32,
    /// The flag half of the guest's `mod_abi` answer, kept once the guest settled on [`ABI_V2`]; 0 otherwise.
    flags: u32,
    /// The inbox of a v2 guest: its address and capacity in the guest's memory.
    inbox: Option<(u32, u32)>,
    /// `avenue_decide`, when the guest answers numeric decision sites.
    decide: Option<DecideFunc>,
    /// The instance the exports belong to.
    #[cfg(test)]
    instance: Instance,
}

/// One instance of a module: its store and exports.
pub(crate) struct WasmInstance {
    module: Module,
    store: Store<State>,
    exports: Exports,
}

/// What a hook gave back. Empty bytes mean the hook's default.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Answer {
    pub bytes: Vec<u8>,
    pub fuel_used: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CutCause {
    Fuel,
    Epoch,
    Trap(String),
}

/// A call that did not finish: it is void, only its time counts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Cut {
    pub cause: CutCause,
    pub fuel_used: u64,
}

// Used as a `map_err` function, which hands the error over by value.
#[allow(clippy::needless_pass_by_value, reason = "map_err passes the error by value")]
fn start_error(error: wasmtime::Error) -> WasmError {
    WasmError::Start(error.to_string())
}

/// A fresh store holding `fuel`, with the module instantiated and its exports found.
fn open(module: &Module, fuel: u64) -> Result<(Store<State>, Exports), WasmError> {
    let metered = module.metered;
    let mut store = Store::new(&module.engine, State::new(metered));
    store.limiter(State::limits);
    if metered {
        store.set_fuel(fuel).map_err(start_error)?;
    }
    store.epoch_deadline_callback(|store| Ok(wall_clock_guard(store.data().call_ends)));
    module.deadline().arm(&mut store);
    let instance = module.pre.instantiate(&mut store).map_err(start_error)?;
    let exports = find_exports(&instance, &mut store)?;
    store.data_mut().memory = Some(exports.memory);
    Ok((store, exports))
}

fn find_exports(instance: &Instance, store: &mut Store<State>) -> Result<Exports, WasmError> {
    for name in [EXPORT_API, EXPORT_ALLOC, EXPORT_FREE, EXPORT_REGISTER, EXPORT_JOB, EXPORT_MEMORY] {
        if instance.get_export(&mut *store, name).is_none() {
            return Err(WasmError::MissingExport(name));
        }
    }
    let call = match instance.get_export(&mut *store, EXPORT_CALL) {
        Some(_) => Some(instance.get_typed_func(&mut *store, EXPORT_CALL).map_err(start_error)?),
        None => None,
    };
    Ok(Exports {
        api: instance.get_typed_func(&mut *store, EXPORT_API).map_err(start_error)?,
        alloc: instance.get_typed_func(&mut *store, EXPORT_ALLOC).map_err(start_error)?,
        free: instance.get_typed_func(&mut *store, EXPORT_FREE).map_err(start_error)?,
        register: instance.get_typed_func(&mut *store, EXPORT_REGISTER).map_err(start_error)?,
        call,
        job: instance.get_typed_func(&mut *store, EXPORT_JOB).map_err(start_error)?,
        memory: instance.get_memory(&mut *store, EXPORT_MEMORY).ok_or(WasmError::MissingExport(EXPORT_MEMORY))?,
        abi_of: instance.get_typed_func(&mut *store, EXPORT_ABI).ok(),
        inbox_of: instance.get_typed_func(&mut *store, EXPORT_INBOX).ok(),
        call2: instance.get_typed_func(&mut *store, EXPORT_CALL2).ok(),
        abi: ABI_V1,
        flags: 0,
        inbox: None,
        decide: instance.get_typed_func(&mut *store, EXPORT_DECIDE).ok(),
        #[cfg(test)]
        instance: *instance,
    })
}

/// Settles the calling convention after `mod_register`: v2 when the guest answers revision 2 and has an inbox and
/// `mod_call2`, v1 otherwise. Either way `mod_call` is needed (a v2 guest takes an event larger than its inbox that
/// way); a revision this host does not know without it is refused.
fn negotiate(store: &mut Store<State>, exports: &mut Exports) -> Result<(), WasmError> {
    let abi = match &exports.abi_of {
        Some(abi_of) => abi_of.call(&mut *store, ()).map_err(start_error)?,
        None => ABI_V1,
    };
    let known = matches!(revision(abi), ABI_V1 | ABI_V2);
    if exports.call.is_none() {
        return Err(if known {
            WasmError::MissingExport(EXPORT_CALL)
        } else {
            WasmError::AbiNotServed { found: revision(abi) }
        });
    }
    if revision(abi) != ABI_V2 || exports.call2.is_none() {
        return Ok(());
    }
    let Some(inbox_of) = &exports.inbox_of else { return Ok(()) };
    let (pointer, capacity) = unpack(inbox_of.call(&mut *store, ()).map_err(start_error)?);
    exports.inbox = Some((pointer, capacity.min(INBOX_BYTES)));
    exports.abi = ABI_V2;
    exports.flags = abi & !0xFFFF;
    Ok(())
}

/// Runs the guest's `mod_register`, the only time `declare`, `subscribe` and `share` are allowed.
fn call_register(store: &mut Store<State>, exports: &Exports) -> wasmtime::Result<()> {
    store.data_mut().registering = true;
    let result = exports.register.call(&mut *store, ());
    store.data_mut().registering = false;
    result
}

/// Checks the API line the guest was built for, lets it declare, then settles the calling convention.
fn register(store: &mut Store<State>, exports: &mut Exports) -> Result<Registration, WasmError> {
    register_serving(store, exports, SERVED)
}

/// [`register`] on a host that serves the line `served`.
fn register_serving(
    store: &mut Store<State>,
    exports: &mut Exports,
    served: ApiLine,
) -> Result<Registration, WasmError> {
    let found = exports.api.call(&mut *store, ()).map_err(start_error)?;
    if !served.serves(ApiLine::from_packed(found)) {
        return Err(WasmError::ApiNotServed { found });
    }
    call_register(store, exports).map_err(start_error)?;
    negotiate(store, exports)?;
    Ok(std::mem::take(&mut store.data_mut().registration))
}

/// Decodes, in place in the guest's memory, the answer `packed` points at; no answer decodes as no bytes.
fn read_answer<R>(
    store: &Store<State>,
    memory: Memory,
    packed: u64,
    decode: impl FnOnce(&[u8]) -> R,
) -> wasmtime::Result<R> {
    if packed == 0 {
        return Ok(decode(&[]));
    }
    let (pointer, length) = unpack(packed);
    if usize::try_from(length)? > ANSWER_BYTES {
        return Err(wasmtime::Error::msg("the guest's answer is over the byte cap"));
    }
    let from = usize::try_from(pointer)?;
    from.checked_add(usize::try_from(length)?)
        .and_then(|end| memory.data(store).get(from..end))
        .map(decode)
        .ok_or_else(|| wasmtime::Error::msg("the guest's answer is outside its memory"))
}

impl WasmInstance {
    /// Instantiates the module and reads what the guest declares.
    pub(crate) fn start(module: &Module) -> Result<(WasmInstance, Registration), WasmError> {
        let (mut store, mut exports) = open(module, CALL_FUEL)?;
        let registration = register(&mut store, &mut exports)?;
        Ok((WasmInstance { module: module.clone(), store, exports }, registration))
    }

    /// [`WasmInstance::start`] on a host that serves the line `served`.
    #[cfg(test)]
    pub(super) fn start_serving(module: &Module, served: ApiLine) -> Result<(WasmInstance, Registration), WasmError> {
        let (mut store, mut exports) = open(module, CALL_FUEL)?;
        let registration = register_serving(&mut store, &mut exports, served)?;
        Ok((WasmInstance { module: module.clone(), store, exports }, registration))
    }

    /// The calling convention settled at the start: [`ABI_V1`] or [`ABI_V2`].
    #[cfg(test)]
    pub(super) fn abi(&self) -> u32 {
        self.exports.abi
    }

    /// The lines the guest logged in its last calls under a read-only view lend, which has no log of its own; the
    /// caller hands them to the host it lent the view from.
    pub(crate) fn take_view_log(&mut self) -> Vec<String> {
        self.store.data_mut().take_view_log()
    }

    /// Whether the guest settled on [`ABI_V2`] and asked for its batchable notices gathered into one call. Its inbox
    /// must hold a full [`INBOX_BYTES`], so any batch the host gathers fits it.
    pub(crate) fn batches_notices(&self) -> bool {
        self.exports.abi == ABI_V2
            && self.exports.flags & ABI_FLAG_BATCHED_NOTICES != 0
            && self.exports.inbox.is_some_and(|(_, capacity)| capacity >= INBOX_BYTES)
    }

    /// One batch of notices (a sequence of `BatchHeader` runs) through `mod_call2(BATCH_HOOK, length)`: one crossing,
    /// with the per-call fuel and deadline. The answer is ignored; the fuel used comes back. A batch larger than the
    /// inbox, or a guest that does not take batches, is a cut call: the host never builds one.
    pub(crate) fn call_batch(&mut self, batch: &[u8], lend: Lend<'_>) -> Result<u64, Cut> {
        let mut lent = lend::lend(&mut self.store, lend);
        lent.data_mut().queued = Queued::default();
        let exports = &self.exports;
        let deadline = self.module.deadline();
        let run = |store: &mut Store<State>| -> wasmtime::Result<()> {
            if store.data().metered {
                store.set_fuel(CALL_FUEL)?;
            }
            deadline.arm(store);
            let length = u32::try_from(batch.len())?;
            let (Some(call2), Some((inbox, capacity))) = (&exports.call2, exports.inbox) else {
                return Err(wasmtime::Error::msg("the guest does not take batched notices"));
            };
            if exports.abi != ABI_V2 || length > capacity {
                return Err(wasmtime::Error::msg("the batch does not fit the guest's inbox"));
            }
            exports.memory.write(&mut *store, usize::try_from(inbox)?, batch).map_err(wasmtime::Error::new)?;
            call2.call(&mut *store, (BATCH_HOOK, length))?;
            Ok(())
        };
        let result = run(&mut lent);
        let fuel_used = if lent.data().metered { CALL_FUEL.saturating_sub(lent.get_fuel().unwrap_or(0)) } else { 0 };
        result.map(|()| fuel_used).map_err(|error| Cut { cause: cause_of(&error), fuel_used })
    }

    /// The value of the guest's exported `i32` global `name`.
    #[cfg(test)]
    pub(super) fn global(&mut self, name: &str) -> i32 {
        let global = self.exports.instance.get_global(&mut self.store, name).expect("the guest exports the global");
        global.get(&mut self.store).i32().expect("an i32 global")
    }

    /// One hook: the event goes in, the answer bytes come out. Whatever the guest did through the lent host stays
    /// there; the caller decides what a cut call keeps.
    #[cfg(test)]
    pub(crate) fn call(&mut self, hook: Hook, event: &[u8], lend: Lend<'_>) -> Result<Answer, Cut> {
        self.call_with_fuel(hook, event, lend, CALL_FUEL)
    }

    /// [`WasmInstance::call`] with another fuel budget (the tests give the wall clock room to cut first).
    #[cfg(test)]
    pub(super) fn call_with_fuel(
        &mut self,
        hook: Hook,
        event: &[u8],
        lend: Lend<'_>,
        fuel: u64,
    ) -> Result<Answer, Cut> {
        let (bytes, fuel_used) = self.call_decoded(hook, event, lend, fuel, <[u8]>::to_vec)?;
        Ok(Answer { bytes, fuel_used })
    }

    /// One hook: the event goes in and `decode` reads the answer where the guest left it (no bytes when there is
    /// none), without copying it out; the decoded answer and the fuel used come back. Whatever the guest did through
    /// the lent host stays there; the caller decides what a cut call keeps.
    pub(crate) fn call_with<R>(
        &mut self,
        hook: Hook,
        event: &[u8],
        lend: Lend<'_>,
        decode: impl FnOnce(&[u8]) -> R,
    ) -> Result<(R, u64), Cut> {
        self.call_decoded(hook, event, lend, CALL_FUEL, decode)
    }

    fn call_decoded<R>(
        &mut self,
        hook: Hook,
        event: &[u8],
        lend: Lend<'_>,
        fuel: u64,
        decode: impl FnOnce(&[u8]) -> R,
    ) -> Result<(R, u64), Cut> {
        let mut lent = lend::lend(&mut self.store, lend);
        lent.data_mut().queued = Queued::default();
        let result = Self::run(&mut lent, &self.exports, self.module.deadline(), fuel, hook, event, decode);
        let fuel_used = if lent.data().metered { fuel.saturating_sub(lent.get_fuel().unwrap_or(0)) } else { 0 };
        match result {
            Ok(value) => Ok((value, fuel_used)),
            Err(error) => Err(Cut { cause: cause_of(&error), fuel_used }),
        }
    }

    fn run<R>(
        store: &mut Store<State>,
        exports: &Exports,
        deadline: Deadline,
        fuel: u64,
        hook: Hook,
        event: &[u8],
        decode: impl FnOnce(&[u8]) -> R,
    ) -> wasmtime::Result<R> {
        if store.data().metered {
            store.set_fuel(fuel)?;
        }
        deadline.arm(store);
        let length = u32::try_from(event.len())?;
        if let (Some(call2), Some((inbox, capacity))) = (&exports.call2, exports.inbox)
            && exports.abi == ABI_V2
            && length <= capacity
        {
            exports.memory.write(&mut *store, usize::try_from(inbox)?, event).map_err(wasmtime::Error::new)?;
            let packed = call2.call(&mut *store, (hook.wire_id(), length))?;
            // A v2 answer is borrowed until the next call into the guest: it is never freed.
            return read_answer(store, exports.memory, packed, decode);
        }
        let call = exports.call.as_ref().ok_or_else(|| wasmtime::Error::msg("the guest has no mod_call"))?;
        let pointer = exports.alloc.call(&mut *store, length)?;
        let start = usize::try_from(pointer)?;
        exports.memory.write(&mut *store, start, event).map_err(wasmtime::Error::new)?;
        let packed = call.call(&mut *store, (hook.wire_id(), pointer, length))?;
        exports.free.call(&mut *store, (pointer, length))?;
        let value = read_answer(store, exports.memory, packed, decode)?;
        if packed != 0 {
            let (answer_pointer, answer_length) = unpack(packed);
            exports.free.call(&mut *store, (answer_pointer, answer_length))?;
        }
        Ok(value)
    }

    /// The guest's answer at the numeric decision site `site`, given the answer so far: `None` when the guest does
    /// not export `avenue_decide`. The call gets the per-call fuel and deadline and no host.
    pub(crate) fn decide(&mut self, site: u32, args: [i64; 4], current: i64) -> Result<Option<i64>, Cut> {
        let Some(decide) = self.exports.decide.clone() else { return Ok(None) };
        let store = &mut self.store;
        store.data_mut().queued = Queued::default();
        let metered = store.data().metered;
        let run = |store: &mut Store<State>| -> wasmtime::Result<i64> {
            if metered {
                store.set_fuel(CALL_FUEL)?;
            }
            self.module.deadline().arm(store);
            decide.call(&mut *store, (site, args[0], args[1], args[2], args[3], current))
        };
        let result = run(store);
        let fuel_used = if metered { CALL_FUEL.saturating_sub(store.get_fuel().unwrap_or(0)) } else { 0 };
        result.map(Some).map_err(|error| Cut { cause: cause_of(&error), fuel_used })
    }

    /// A fresh instance of the same module, registered again; what it declares is not read.
    pub(crate) fn rebuild(&mut self) -> Result<(), WasmError> {
        let (mut store, mut exports) = open(&self.module, CALL_FUEL)?;
        register(&mut store, &mut exports)?;
        self.store = store;
        self.exports = exports;
        Ok(())
    }
}

fn cause_of(error: &wasmtime::Error) -> CutCause {
    match error.downcast_ref::<Trap>() {
        Some(Trap::OutOfFuel) => CutCause::Fuel,
        Some(Trap::Interrupt) => CutCause::Epoch,
        _ => CutCause::Trap(error.to_string()),
    }
}

/// Runs one job on a fresh instance with `JOB_FUEL` and, in play, a plain job's wall-clock deadline. The output is
/// what the guest gave `job_output`, the last call winning. What the guest declares here is thrown away.
pub(crate) fn run_job(module: &Module, kind: JobKind, input: &[u8]) -> Result<Vec<u8>, String> {
    run_job_with_fuel(module, kind, input, JOB_FUEL)
}

/// [`run_job`] under `bounds`: its store may hold `bounds.store_bytes`, `job_output` may take `bounds.output_bytes`
/// and in play it may run for `bounds.deadline` (a region job's bounds; a plain job runs under [`run_job`]'s).
/// A failure names its root cause (a refused output says the cap it passed).
pub(crate) fn run_job_within(
    module: &Module,
    kind: JobKind,
    input: &[u8],
    bounds: JobBounds,
) -> Result<Vec<u8>, String> {
    run_bounded(module, kind, input, JOB_FUEL, Some(bounds))
}

/// [`run_job`] with another fuel budget (the tests give the wall clock room to end it first).
pub(super) fn run_job_with_fuel(module: &Module, kind: JobKind, input: &[u8], fuel: u64) -> Result<Vec<u8>, String> {
    run_bounded(module, kind, input, fuel, None)
}

/// [`run_job_with_fuel`], under `bounds` when given.
fn run_bounded(
    module: &Module,
    kind: JobKind,
    input: &[u8],
    fuel: u64,
    bounds: Option<JobBounds>,
) -> Result<Vec<u8>, String> {
    let job = || -> wasmtime::Result<Vec<u8>> {
        let (mut store, exports) =
            open(module, fuel).map_err(|open_error| wasmtime::Error::msg(open_error.to_string()))?;
        if let Some(bounds) = bounds {
            store.data_mut().bound_job(bounds.store_bytes, bounds.output_bytes);
        }
        module.job_deadline(bounds.unwrap_or(JOB_BOUNDS)).arm(&mut store);
        call_register(&mut store, &exports)?;
        store.data_mut().registration = Registration::default();
        let length = u32::try_from(input.len())?;
        let pointer = exports.alloc.call(&mut store, length)?;
        exports.memory.write(&mut store, usize::try_from(pointer)?, input).map_err(wasmtime::Error::new)?;
        exports.job.call(&mut store, (kind.0, pointer, length))?;
        Ok(std::mem::take(&mut store.data_mut().job_output))
    };
    job().map_err(|error| match cause_of(&error) {
        CutCause::Fuel => "the job ran out of fuel".to_owned(),
        CutCause::Epoch => "the job ran out of time".to_owned(),
        CutCause::Trap(_) if bounds.is_some() => format!("{error}: {}", error.root_cause()),
        CutCause::Trap(_) => error.to_string(),
    })
}

#[cfg(test)]
mod deadline_tests {
    use super::*;
    use crate::runtime::limits::REGION_JOB_BOUNDS;

    /// A play module whose engine has no ticker: its epoch moves only when the guest calls `test.advance(ticks)`,
    /// so a job's wall clock is a fake one the guest drives. Each tick also brings the call's wall-clock end that
    /// much closer, so the wall-clock guard sees the same fake time as the epoch. The job reads a `u32` tick count
    /// from its input, advances the epoch by it, then runs a short loop (each loop header checks the epoch) and ends.
    fn fake_clock_module() -> Module {
        let engine = wasmtime::Engine::new(&super::super::engine::Engine::config(Timing::Play)).expect("the engine");
        let clock = engine.clone();
        let mut linker = wasmtime::Linker::<State>::new(&engine);
        linker
            .func_wrap("test", "advance", move |mut caller: wasmtime::Caller<'_, State>, ticks: u32| {
                let passed = Duration::from_micros(u64::from(ticks) * crate::runtime::limits::EPOCH_TICK_US);
                let state = caller.data_mut();
                state.call_ends = state.call_ends.and_then(|ends| ends.checked_sub(passed));
                for _ in 0..ticks {
                    clock.increment_epoch();
                }
            })
            .expect("the import links");
        let text = r#"(module
  (import "test" "advance" (func $advance (param i32)))
  (memory (export "memory") 1)
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10003))
  (func (export "mod_register"))
  (func (export "mod_job") (param i32) (param $at i32) (param i32)
    (local $left i32)
    (call $advance (i32.load (local.get $at)))
    (local.set $left (i32.const 3))
    (loop $on
      (local.set $left (i32.sub (local.get $left) (i32.const 1)))
      (br_if $on (local.get $left)))))"#;
        let module = wasmtime::Module::new(&engine, wat::parse_str(text).expect("valid text")).expect("it compiles");
        let pre = linker.instantiate_pre(&module).expect("it links");
        Module::new(engine, Timing::Play, false, pre)
    }

    /// Epoch ticks a plain job may last in play.
    const JOB_DEADLINE_TICKS: u64 = JOB_BOUNDS.deadline_ticks();

    fn ticks(n: u64) -> Vec<u8> {
        u32::try_from(n).expect("fits").to_le_bytes().to_vec()
    }

    /// Behaviour: in play a region job that runs past a plain job's 2 s, and up to just under 300 s, completes; at
    /// 300 s it is cut and fails naming the time. A plain job keeps its 2 s. Time is a fake epoch the guest moves, so
    /// no test sleeps.
    /// Why: converting a whole region takes far longer than 2 s on a worker; the plain job deadline cut every real
    /// region job, while an endless region job must still end.
    #[test]
    fn a_region_job_runs_past_two_seconds_and_is_cut_at_three_hundred() {
        let module = fake_clock_module();
        let past_plain = JOB_DEADLINE_TICKS + 1;
        assert_eq!(run_job_within(&module, JobKind(0), &ticks(past_plain), REGION_JOB_BOUNDS), Ok(Vec::new()));
        let just_under = 299_000_000 / crate::runtime::limits::EPOCH_TICK_US;
        assert_eq!(run_job_within(&module, JobKind(0), &ticks(just_under), REGION_JOB_BOUNDS), Ok(Vec::new()));
        let at_deadline = 300_000_000 / crate::runtime::limits::EPOCH_TICK_US + 1;
        assert_eq!(
            run_job_within(&module, JobKind(0), &ticks(at_deadline), REGION_JOB_BOUNDS),
            Err("the job ran out of time".to_owned())
        );
        assert_eq!(run_job(&module, JobKind(0), &ticks(JOB_DEADLINE_TICKS - 1)), Ok(Vec::new()));
        assert_eq!(
            run_job(&module, JobKind(0), &ticks(JOB_DEADLINE_TICKS)),
            Err("the job ran out of time".to_owned()),
            "a plain job keeps its 2 s"
        );
    }
}
