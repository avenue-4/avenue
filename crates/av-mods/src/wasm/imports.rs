//! The functions a guest imports from the host: one per import of the guest, plus the store's data they work on.

use avenue_mod_api::command::{EXPORT_BYTES, command_tag};
use avenue_mod_api::query::FIRST_QUERY;
use avenue_mod_api::{
    CarInstance, CellRect, CellXZ, Command, GridMap, Holder, JobKind, Query, QueryReply, SettingValue, SimView, Wire,
};
use wasmtime::{AsContext, Caller, Error, Extern, Linker, Memory, ResourceLimiter, Result, Trap};

use super::declare;
use super::lend::Slot;
use crate::names::{EXPORT_MEMORY, IMPORT_MODULE};
use crate::runtime::limits::{
    ANSWER_BYTES, BYTES_PER_FUEL, CARS_PER_CALL, COMMAND_BYTES, COMMAND_BYTES_PER_CALL, COMMANDS_PER_CALL,
    DECLARATION_BYTES, JOB_INPUT_BYTES, LARGE_COMMAND_BYTES, LOG_LINE_BYTES, LOG_LINES_PER_CALL,
    MAX_DECLARATIONS_PER_KIND, MEMORY_LIMIT, TABLE_ELEMENTS_LIMIT,
};
use crate::runtime::registration::Registration;

#[cfg(test)]
mod tests_host_calls;

const QUERY_DATE: u32 = 0;
const QUERY_FUNDS: u32 = 1;
const QUERY_POPULATION: u32 = 2;
const QUERY_CITY_CELLS: u32 = 3;
const QUERY_ZONE_AT: u32 = 4;
const QUERY_SETTING: u32 = 5;
const QUERY_ATTACHMENT: u32 = 6;
const QUERY_TAX_RATE: u32 = 7;
const QUERY_FUNDING: u32 = 8;
const QUERY_ORDINANCE: u32 = 9;
const QUERY_DEMAND: u32 = 10;
const QUERY_POPULATION_BY_WEALTH: u32 = 11;
const QUERY_GRID: u32 = 12;
const QUERY_CAMERA_POSE: u32 = 13;
const QUERY_CELLS: u32 = 14;
const QUERY_HOVERED_CELL: u32 = 15;
const QUERY_RESOURCE_LOADED: u32 = 16;
const QUERY_PLUGIN_FILE_LOADED: u32 = 17;
const QUERY_GROUND_AT: u32 = 18;

/// What a store holds for the guest living in it.
pub(crate) struct State {
    limits: Limits,
    /// The answer of the last `view`, kept until `view_read` copies it out.
    pub(super) view_answer: Vec<u8>,
    /// What the guest declares while it registers.
    pub(super) registration: Registration,
    /// Set only while `mod_register` runs; declarations outside it trap.
    pub(super) registering: bool,
    /// `subscribe` and `share` calls made, held to the declaration cap.
    subscriptions: usize,
    shares: usize,
    /// What this call has queued so far, held to the per-call caps.
    pub(super) queued: Queued,
    /// What the guest gave `job_output`; the last call wins.
    pub(super) job_output: Vec<u8>,
    /// The most bytes `job_output` takes: [`ANSWER_BYTES`], or a region job's output bound ([`State::bound_job`]).
    job_output_cap: usize,
    /// The hosts lent for the call in progress.
    pub(super) lend: Slot,
    /// Whether the store counts fuel; host imports charge fuel only then.
    pub(super) metered: bool,
    /// The guest's memory, kept once the instance is made so an import does not look it up by name.
    pub(super) memory: Option<Memory>,
    /// The lines the guest logged under a read-only view lend, which has no log of its own: the caller hands them
    /// to the host it lent the view from once the call returns ([`State::take_view_log`]).
    view_log: Vec<String>,
    /// The wall-clock instant the call in progress must end by, in play; `None` in a deterministic run.
    pub(super) call_ends: Option<std::time::Instant>,
}

impl State {
    pub(super) fn new(metered: bool) -> State {
        State {
            limits: Limits::default(),
            view_answer: Vec::new(),
            registration: Registration::default(),
            registering: false,
            subscriptions: 0,
            shares: 0,
            queued: Queued::default(),
            job_output: Vec::new(),
            job_output_cap: ANSWER_BYTES,
            lend: Slot::empty(),
            metered,
            memory: None,
            view_log: Vec::new(),
            call_ends: None,
        }
    }

    /// The lines logged under a view lend since the last take, in the order the guest wrote them.
    pub(super) fn take_view_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.view_log)
    }

    pub(super) fn limits(&mut self) -> &mut dyn ResourceLimiter {
        &mut self.limits
    }

    /// Holds this job's store to `store_bytes` of linear memory and its `job_output` to `output_bytes`, in place of
    /// [`MEMORY_LIMIT`] and [`ANSWER_BYTES`]: the bounds of a region job.
    pub(super) fn bound_job(&mut self, store_bytes: usize, output_bytes: usize) {
        self.limits.memory_cap = store_bytes;
        self.job_output_cap = output_bytes;
    }
}

/// What one guest call has handed the host.
#[derive(Default)]
pub(super) struct Queued {
    commands: usize,
    command_bytes: usize,
    export_bytes: usize,
    log_lines: usize,
    cars: usize,
}

/// Takes the fuel a host import costs for moving `bytes`; a guest that cannot pay runs out of fuel here. A store
/// that counts no fuel (play) is not charged.
fn charge(caller: &mut Caller<'_, State>, bytes: usize) -> Result<()> {
    if !caller.data().metered {
        return Ok(());
    }
    let cost = u64::try_from(bytes).map_err(Error::new)? / BYTES_PER_FUEL + 1;
    let fuel = caller.get_fuel()?;
    if let Some(left) = fuel.checked_sub(cost) {
        return caller.set_fuel(left);
    }
    caller.set_fuel(0)?;
    Err(Trap::OutOfFuel.into())
}

/// Fails unless the guest is inside `mod_register`.
fn while_registering(state: &State, what: &str) -> Result<()> {
    if state.registering { Ok(()) } else { Err(Error::msg(format!("{what} is only allowed while registering"))) }
}

/// Counts one more of `what`, failing past [`MAX_DECLARATIONS_PER_KIND`].
fn count_declaration(count: &mut usize, what: &str) -> Result<()> {
    if *count >= MAX_DECLARATIONS_PER_KIND {
        return Err(Error::msg(format!("more than {MAX_DECLARATIONS_PER_KIND} {what} declarations")));
    }
    *count += 1;
    Ok(())
}

/// Writes one line to the log of whichever host is lent. A read-only view has no log: the line is kept for the
/// caller, who hands it to the host it lent the view from when the call returns.
fn write_log(state: &mut State, line: &str) {
    if let Some(sim) = state.lend.sim() {
        sim.log(line);
    } else if let Some(draw) = state.lend.draw() {
        draw.log(line);
    } else if state.lend.view().is_some() && state.view_log.len() < LOG_LINES_PER_CALL {
        // Bounded even when a caller never takes them (a call whose lines nobody keeps).
        state.view_log.push(line.to_owned());
    }
}

/// The most tables one store may hold.
const TABLES_LIMIT: usize = 4;

/// All the linear memories of one store together may not pass [`MEMORY_LIMIT`] (a region job's store bound for a
/// region job), and all its tables together may not pass [`TABLE_ELEMENTS_LIMIT`] elements; a refused growth makes
/// `memory.grow` / `table.grow` return -1 in the guest. A store holds one instance, one memory and a few tables.
struct Limits {
    /// The bytes of linear memory the store holds now.
    memory: usize,
    /// The elements of all the tables the store holds now.
    table_elements: usize,
    /// The most bytes of linear memory the store may hold.
    memory_cap: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { memory: 0, table_elements: 0, memory_cap: MEMORY_LIMIT }
    }
}

impl ResourceLimiter for Limits {
    fn memory_growing(&mut self, current: usize, desired: usize, _maximum: Option<usize>) -> Result<bool> {
        let total = self.memory.saturating_sub(current).saturating_add(desired);
        if total > self.memory_cap {
            return Ok(false);
        }
        self.memory = total;
        Ok(true)
    }

    fn table_growing(&mut self, current: usize, desired: usize, _maximum: Option<usize>) -> Result<bool> {
        let total = self.table_elements.saturating_sub(current).saturating_add(desired);
        if total > TABLE_ELEMENTS_LIMIT {
            return Ok(false);
        }
        self.table_elements = total;
        Ok(true)
    }

    fn instances(&self) -> usize {
        1
    }

    fn tables(&self) -> usize {
        TABLES_LIMIT
    }

    fn memories(&self) -> usize {
        1
    }
}

fn guest_memory(caller: &mut Caller<'_, State>) -> Result<Memory> {
    if let Some(memory) = caller.data().memory {
        return Ok(memory);
    }
    caller.get_export(EXPORT_MEMORY).and_then(Extern::into_memory).ok_or_else(|| Error::msg("the guest has no memory"))
}

/// Runs `f` on the `length` bytes at `pointer`, read in place in the guest's memory, and on the store's data; an
/// error when the bytes are not all inside the memory.
fn with_guest_bytes<R>(
    caller: &mut Caller<'_, State>,
    pointer: u32,
    length: u32,
    f: impl FnOnce(&[u8], &mut State) -> R,
) -> Result<R> {
    let memory = guest_memory(caller)?;
    let start = usize::try_from(pointer).map_err(Error::new)?;
    let end = start.checked_add(usize::try_from(length).map_err(Error::new)?);
    let (data, state) = memory.data_and_store_mut(&mut *caller);
    let bytes = end
        .and_then(|end| data.get(start..end))
        .ok_or_else(|| Error::msg("the guest gave a pointer outside its memory"))?;
    Ok(f(bytes, state))
}

/// `length` as a size, or an error when it is over `cap`.
fn capped(length: u32, cap: usize) -> Result<usize> {
    match usize::try_from(length) {
        Ok(size) if size <= cap => Ok(size),
        _ => Err(Error::msg(format!("the guest gave {length} bytes where {cap} is the most"))),
    }
}

/// Hands one car to the lent draw host, unless this call already gave [`CARS_PER_CALL`].
fn deliver_car(state: &mut State, car: &CarInstance) {
    if state.queued.cars >= CARS_PER_CALL {
        return;
    }
    state.queued.cars += 1;
    if let Some(draw) = state.lend.draw() {
        draw.car(car);
    }
}

/// The bytes of one car on the wire.
pub(super) const CAR_BYTES: usize = 27;

/// `cars(pointer, length)`: a `u32` count, then that many cars in their wire layout, read in place. More than
/// [`CARS_PER_CALL`] cars, or bytes that are not exactly that, cut the call; the cars past what this call may still
/// give are dropped.
fn cars(mut caller: Caller<'_, State>, pointer: u32, length: u32) -> Result<()> {
    let size = capped(length, 4 + CARS_PER_CALL * CAR_BYTES)?;
    charge(&mut caller, size)?;
    with_guest_bytes(&mut caller, pointer, length, |bytes, state| -> Result<()> {
        let mut input = bytes;
        let count = u32::decode(&mut input).map_err(|_| Error::msg("a car batch without its count"))?;
        let count = usize::try_from(count).map_err(Error::new)?;
        if count > CARS_PER_CALL {
            return Err(Error::msg(format!("a batch of {count} cars where {CARS_PER_CALL} is the most")));
        }
        if input.len() != count * CAR_BYTES {
            return Err(Error::msg("a car batch whose length does not match its count"));
        }
        for _ in 0..count {
            let car = CarInstance::decode(&mut input).map_err(|_| Error::msg("a car that does not decode"))?;
            deliver_car(state, &car);
        }
        Ok(())
    })?
}

/// Like [`read_bytes`], but a `length` over `cap` is an error before anything is copied.
fn read_capped(caller: &mut Caller<'_, State>, pointer: u32, length: u32, cap: usize) -> Result<Vec<u8>> {
    if usize::try_from(length).map_or(true, |length| length > cap) {
        return Err(Error::msg(format!("the guest gave {length} bytes where {cap} is the most")));
    }
    read_bytes(caller, pointer, length)
}

/// Says in the mod's log that a request over a cap was dropped.
fn refuse(caller: &mut Caller<'_, State>, what: &str, length: u32, cap: usize) {
    let line = format!("{what} of {length} bytes is over the {cap} byte cap; it was dropped");
    queue_log(caller.data_mut(), &line);
}

/// Logs a line unless this call already queued [`LOG_LINES_PER_CALL`].
fn queue_log(state: &mut State, line: &str) {
    if state.queued.log_lines < LOG_LINES_PER_CALL {
        state.queued.log_lines += 1;
        write_log(state, line);
    }
}

/// Copies `length` bytes at `pointer` out of the guest, after checking them against the memory.
pub(super) fn read_bytes(caller: &mut Caller<'_, State>, pointer: u32, length: u32) -> Result<Vec<u8>> {
    let memory = guest_memory(caller)?;
    let start = usize::try_from(pointer).map_err(Error::new)?;
    let end = start.checked_add(usize::try_from(length).map_err(Error::new)?);
    end.and_then(|end| memory.data(caller.as_context()).get(start..end))
        .map(<[u8]>::to_vec)
        .ok_or_else(|| Error::msg("the guest gave a pointer outside its memory"))
}

fn write_bytes(caller: &mut Caller<'_, State>, pointer: u32, bytes: &[u8]) -> Result<()> {
    let memory = guest_memory(caller)?;
    let start = usize::try_from(pointer).map_err(Error::new)?;
    memory.write(&mut *caller, start, bytes).map_err(|_| Error::msg("the guest gave a pointer outside its memory"))
}

fn decode_all<T: Wire>(bytes: &[u8]) -> Option<T> {
    let mut input = bytes;
    let value = T::decode(&mut input).ok()?;
    input.is_empty().then_some(value)
}

fn encode<T: Wire>(value: &T) -> Vec<u8> {
    let mut out = Vec::new();
    value.encode(&mut out);
    out
}

/// The reply to an encoded `Query`, held to [`ANSWER_BYTES`]. `None` when the bytes are no query.
fn typed_answer(view: &dyn SimView, bytes: &[u8]) -> Option<Vec<u8>> {
    let reply = encode(&view.query(&decode_all::<Query>(bytes)?));
    Some(if reply.len() > ANSWER_BYTES { encode(&QueryReply::TooLarge) } else { reply })
}

/// The answer of one query, as the guest's `ask` decodes it. `None` when the query or its argument is bad.
fn answer(view: &dyn SimView, query: u32, argument: &[u8]) -> Option<Vec<u8>> {
    Some(match query {
        QUERY_DATE => encode(&view.date()),
        QUERY_FUNDS => encode(&view.funds()),
        QUERY_POPULATION => encode(&view.residential_population()),
        QUERY_CITY_CELLS => encode(&view.city_cells()),
        QUERY_ZONE_AT => encode(&view.zone_at(decode_all::<CellXZ>(argument)?)),
        QUERY_SETTING => encode::<Option<SettingValue>>(&view.setting(&decode_all::<String>(argument)?)),
        QUERY_ATTACHMENT => {
            let (holder, name) = decode_all::<(Holder, String)>(argument)?;
            encode(&view.attachment(holder, &name))
        }
        // The sim reads: the view lent answers its defaults when the mod lacks `sim-read` (runtime::host).
        QUERY_TAX_RATE => {
            let (zone, wealth) = decode_all::<(u32, u32)>(argument)?;
            encode(&view.tax_rate(zone, wealth))
        }
        QUERY_FUNDING => encode(&view.funding(decode_all::<u32>(argument)?)),
        QUERY_ORDINANCE => encode(&view.ordinance_active(decode_all::<u32>(argument)?)),
        QUERY_DEMAND => encode(&view.demand(decode_all::<u32>(argument)?)),
        QUERY_POPULATION_BY_WEALTH => encode(&view.population_by_wealth(decode_all::<u32>(argument)?)),
        QUERY_GRID => {
            let (map, rect) = decode_all::<(GridMap, CellRect)>(argument)?;
            // A view that hands back more than the cap is refused here too: the answer stays bounded whatever
            // the view does.
            let grid = view.grid(map, rect).filter(|grid| grid.bytes().len() <= avenue_mod_api::GRID_BYTES);
            encode(&grid)
        }
        // The view lent answers `None` when the mod lacks `camera` (runtime::host).
        QUERY_CAMERA_POSE if argument.is_empty() => encode(&view.camera_pose()),
        // The world reads: the view lent answers its defaults when the mod lacks `sim-read` (runtime::host).
        QUERY_CELLS => {
            let grid = view.cells(decode_all::<CellRect>(argument)?);
            encode(&grid.filter(|grid| grid.cells().len() <= avenue_mod_api::GRID_CELLS))
        }
        QUERY_HOVERED_CELL if argument.is_empty() => encode(&view.hovered_cell()),
        QUERY_RESOURCE_LOADED => {
            let (type_id, group, instance) = decode_all::<(u32, u32, u32)>(argument)?;
            encode(&view.resource_loaded(type_id, group, instance))
        }
        QUERY_PLUGIN_FILE_LOADED => encode(&view.plugin_file_loaded(&decode_all::<String>(argument)?)),
        QUERY_GROUND_AT => {
            let (x, y) = decode_all::<(f32, f32)>(argument)?;
            encode(&view.ground_at(x, y))
        }
        // A typed v0.2 query: its number is the first byte of its encoding.
        number if number >= FIRST_QUERY => {
            let mut bytes = vec![u8::try_from(number).ok()?];
            bytes.extend_from_slice(argument);
            typed_answer(view, &bytes)?
        }
        _ => return None,
    })
}

fn log(mut caller: Caller<'_, State>, pointer: u32, length: u32) -> Result<()> {
    // One byte past the line cap is enough for the host to cut the line and mark it.
    let wanted = length.min(u32::try_from(LOG_LINE_BYTES + 1).unwrap_or(u32::MAX));
    // The guest pays for the length it gave, not only for what is kept.
    charge(&mut caller, usize::try_from(length).map_err(Error::new)?)?;
    with_guest_bytes(&mut caller, pointer, wanted, |bytes, state| queue_log(state, &String::from_utf8_lossy(bytes)))
}

fn view(mut caller: Caller<'_, State>, query: u32, pointer: u32, length: u32) -> Result<u32> {
    stage(&mut caller, query, pointer, length)
}

/// Answers a query into the store and says how long the answer is.
fn stage(caller: &mut Caller<'_, State>, query: u32, pointer: u32, length: u32) -> Result<u32> {
    let argument = read_capped(caller, pointer, length, DECLARATION_BYTES)?;
    charge(caller, argument.len())?;
    let state = caller.data_mut();
    state.view_answer = state.lend.view().and_then(|view| answer(view, query, &argument)).unwrap_or_default();
    u32::try_from(state.view_answer.len()).map_err(Error::new)
}

/// Like `view`, but the answer is written into the guest's buffer when it fits (returns its length). A longer one is
/// kept for `view_read`.
fn view_into(
    mut caller: Caller<'_, State>,
    query: u32,
    pointer: u32,
    length: u32,
    out: u32,
    capacity: u32,
) -> Result<u32> {
    let needed = stage(&mut caller, query, pointer, length)?;
    if needed <= capacity {
        let bytes = std::mem::take(&mut caller.data_mut().view_answer);
        charge(&mut caller, bytes.len())?;
        write_bytes(&mut caller, out, &bytes)?;
    }
    Ok(needed)
}

/// `query`: an encoded `Query` in, the length of the reply out; `view_read` copies it.
fn query(mut caller: Caller<'_, State>, pointer: u32, length: u32) -> Result<u32> {
    let bytes = read_capped(&mut caller, pointer, length, DECLARATION_BYTES)?;
    charge(&mut caller, bytes.len())?;
    let state = caller.data_mut();
    state.view_answer = state.lend.view().and_then(|view| typed_answer(view, &bytes)).unwrap_or_default();
    u32::try_from(state.view_answer.len()).map_err(Error::new)
}

/// The most bytes a command that starts with `tag` may take from a guest.
fn command_cap(tag: Option<u8>) -> usize {
    match tag {
        Some(command_tag::EXPORT) => EXPORT_BYTES + 1024,
        Some(command_tag::BATCH | command_tag::LOTS | command_tag::TERRAIN | command_tag::OVERLAY) => {
            LARGE_COMMAND_BYTES
        }
        _ => COMMAND_BYTES,
    }
}

/// Declares every import the guest side of the boundary has, in the module the guest imports from.
pub(super) fn link(linker: &mut Linker<State>) -> Result<()> {
    linker.func_wrap(
        IMPORT_MODULE,
        "command",
        |mut caller: Caller<'_, State>, pointer: u32, length: u32| -> Result<()> {
            // A pointer that cannot be read is judged below, under the smallest cap.
            let tag =
                (length > 0).then(|| with_guest_bytes(&mut caller, pointer, 1, |bytes, _| bytes[0]).ok()).flatten();
            let cap = command_cap(tag);
            if usize::try_from(length).map_or(true, |length| length > cap) {
                refuse(&mut caller, "a command", length, cap);
                return Ok(());
            }
            let size = usize::try_from(length).map_err(Error::new)?;
            charge(&mut caller, size)?;
            let queued = &mut caller.data_mut().queued;
            // Exports have a byte budget of their own: one file may be larger than all other commands together.
            let (used, budget) = if tag == Some(command_tag::EXPORT) {
                (&mut queued.export_bytes, EXPORT_BYTES + 1024)
            } else {
                (&mut queued.command_bytes, COMMAND_BYTES_PER_CALL)
            };
            if queued.commands >= COMMANDS_PER_CALL || *used + size > budget {
                // Said once: the count moves past the cap with the first refusal.
                if queued.commands <= COMMANDS_PER_CALL {
                    queued.commands = COMMANDS_PER_CALL + 1;
                    queue_log(caller.data_mut(), "too many commands in one call; the rest were dropped");
                }
                return Ok(());
            }
            *used += size;
            queued.commands += 1;
            let command = with_guest_bytes(&mut caller, pointer, length, |bytes, _| decode_all::<Command>(bytes))?
                .ok_or_else(|| Error::msg("the guest gave a command that does not decode"))?;
            if let Some(sim) = caller.data_mut().lend.sim() {
                sim.command(command);
            }
            Ok(())
        },
    )?;
    linker.func_wrap(IMPORT_MODULE, "log", log)?;
    linker.func_wrap(IMPORT_MODULE, "rand", |mut caller: Caller<'_, State>| -> u32 {
        caller.data_mut().lend.sim().map_or(0, avenue_mod_api::SimHost::rand)
    })?;
    linker.func_wrap(
        IMPORT_MODULE,
        "spawn_job",
        |mut caller: Caller<'_, State>, kind: u32, pointer: u32, length: u32, join_after_ticks: u32| -> Result<u32> {
            if usize::try_from(length).map_or(true, |length| length > JOB_INPUT_BYTES) {
                refuse(&mut caller, "a job input", length, JOB_INPUT_BYTES);
                return Ok(0);
            }
            let input = read_bytes(&mut caller, pointer, length)?;
            charge(&mut caller, input.len())?;
            Ok(caller.data_mut().lend.sim().map_or(0, |sim| sim.spawn_job(JobKind(kind), &input, join_after_ticks).0))
        },
    )?;
    linker.func_wrap(IMPORT_MODULE, "view", view)?;
    linker.func_wrap(IMPORT_MODULE, "view_into", view_into)?;
    linker.func_wrap(IMPORT_MODULE, "query", query)?;
    linker.func_wrap(IMPORT_MODULE, "view_read", |mut caller: Caller<'_, State>, pointer: u32| -> Result<()> {
        let bytes = std::mem::take(&mut caller.data_mut().view_answer);
        charge(&mut caller, bytes.len())?;
        write_bytes(&mut caller, pointer, &bytes)
    })?;
    linker.func_wrap(
        IMPORT_MODULE,
        "car",
        |mut caller: Caller<'_, State>, pointer: u32, length: u32| -> Result<()> {
            let size = capped(length, DECLARATION_BYTES)?;
            charge(&mut caller, size)?;
            let car = with_guest_bytes(&mut caller, pointer, length, |bytes, _| decode_all::<CarInstance>(bytes))?
                .ok_or_else(|| Error::msg("the guest gave a car that does not decode"))?;
            deliver_car(caller.data_mut(), &car);
            Ok(())
        },
    )?;
    linker.func_wrap(IMPORT_MODULE, "cars", cars)?;
    linker.func_wrap(
        IMPORT_MODULE,
        "job_output",
        |mut caller: Caller<'_, State>, pointer: u32, length: u32| -> Result<()> {
            let cap = caller.data().job_output_cap;
            let bytes = read_capped(&mut caller, pointer, length, cap)?;
            charge(&mut caller, bytes.len())?;
            caller.data_mut().job_output = bytes;
            Ok(())
        },
    )?;
    linker.func_wrap(IMPORT_MODULE, "subscribe", |mut caller: Caller<'_, State>, hook: u32| -> Result<()> {
        let hook = avenue_mod_api::Hook::from_index(hook)
            .ok_or_else(|| Error::msg("the guest subscribed to a hook that does not exist"))?;
        if !hook.is_subscribable() {
            return Err(Error::msg("the provider hook is not subscribable"));
        }
        let state = caller.data_mut();
        while_registering(state, "subscribe")?;
        count_declaration(&mut state.subscriptions, "subscription")?;
        state.registration.subscribed.insert(hook);
        Ok(())
    })?;
    linker.func_wrap(IMPORT_MODULE, "share", |mut caller: Caller<'_, State>, fraction: f32| -> Result<()> {
        let state = caller.data_mut();
        while_registering(state, "share")?;
        count_declaration(&mut state.shares, "share")?;
        state.registration.share = Some(fraction);
        Ok(())
    })?;
    linker.func_wrap(
        IMPORT_MODULE,
        "declare",
        |mut caller: Caller<'_, State>, what: u32, pointer: u32, length: u32| -> Result<()> {
            while_registering(caller.data(), "declare")?;
            let bytes = read_capped(&mut caller, pointer, length, DECLARATION_BYTES)?;
            charge(&mut caller, bytes.len())?;
            declare::declare(&mut caller.data_mut().registration, what, &bytes).map_err(Error::msg)
        },
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use avenue_mod_api::{
        CellGrid, CellInfo, CellRect, Date, GridData, GridMap, GridValueKind, Holder, Money, SettingValue, SimView,
        ZoneType,
    };

    use super::*;

    /// A view whose sim reads answer fixed values.
    struct Fixed;

    impl SimView for Fixed {
        fn date(&self) -> Date {
            Date::default()
        }
        fn funds(&self) -> Money {
            Money(0)
        }
        fn residential_population(&self) -> u32 {
            0
        }
        fn city_cells(&self) -> (u32, u32) {
            (0, 0)
        }
        fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
            None
        }
        fn setting(&self, _key: &str) -> Option<SettingValue> {
            None
        }
        fn attachment(&self, _holder: Holder, _name: &str) -> Option<Vec<u8>> {
            None
        }
        // Test fake with small values; this crate has no `framework` cast helpers.
        #[allow(clippy::cast_precision_loss)]
        fn tax_rate(&self, zone: u32, wealth: u32) -> Option<f32> {
            Some((zone * 10 + wealth) as f32)
        }
        fn funding(&self, department: u32) -> Option<u32> {
            Some(department + 1)
        }
        fn ordinance_active(&self, id: u32) -> bool {
            id == 3
        }
        // Test fake with small values; this crate has no `framework` cast helpers.
        #[allow(clippy::cast_precision_loss)]
        fn demand(&self, id: u32) -> f32 {
            id as f32 / 2.0
        }
        fn population_by_wealth(&self, wealth: u32) -> u32 {
            wealth * 7
        }
        // Test fake with small values; this crate has no `framework` cast helpers.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        fn grid(&self, map: GridMap, rect: CellRect) -> Option<GridData> {
            (map == GridMap::Power).then(|| GridData::new(1, 1, 0, GridValueKind::U8, vec![rect.x0 as u8]).unwrap())
        }
        fn cells(&self, rect: CellRect) -> Option<CellGrid> {
            CellGrid::new(CellXZ { x: rect.x0, z: rect.z0 }, 1, 1, vec![CellInfo::default()])
        }
        fn hovered_cell(&self) -> Option<CellXZ> {
            Some(CellXZ { x: 8, z: 9 })
        }
        fn ground_at(&self, x: f32, y: f32) -> Option<[f32; 3]> {
            Some([x, 7.0, y])
        }
        fn resource_loaded(&self, type_id: u32, group: u32, instance: u32) -> bool {
            type_id + group == instance
        }
        fn plugin_file_loaded(&self, name_part: &str) -> bool {
            name_part == "sample_b"
        }
    }

    /// The numbers 14..=18 answer the world reads in the guest's encoding (`avenue_mod_api::guest`); a bad argument
    /// answers nothing.
    #[test]
    fn the_world_queries_answer_in_the_guests_encoding() {
        let view = Fixed;
        let rect = CellRect { x0: 5, z0: 6, x1: 5, z1: 6 };
        let grid = CellGrid::new(CellXZ { x: 5, z: 6 }, 1, 1, vec![CellInfo::default()]);
        assert_eq!(answer(&view, QUERY_CELLS, &encode(&rect)), Some(encode(&grid)));
        assert_eq!(answer(&view, QUERY_CELLS, &[1]), None);
        assert_eq!(answer(&view, QUERY_HOVERED_CELL, &[]), Some(encode(&Some(CellXZ { x: 8, z: 9 }))));
        assert_eq!(answer(&view, QUERY_HOVERED_CELL, &[0]), None);
        assert_eq!(answer(&view, QUERY_RESOURCE_LOADED, &encode(&(1u32, 2u32, 3u32))), Some(encode(&true)));
        assert_eq!(answer(&view, QUERY_RESOURCE_LOADED, &encode(&(1u32, 2u32, 4u32))), Some(encode(&false)));
        assert_eq!(answer(&view, QUERY_PLUGIN_FILE_LOADED, &encode(&"sample_b".to_owned())), Some(encode(&true)));
        assert_eq!(answer(&view, QUERY_PLUGIN_FILE_LOADED, &[9, 9]), None);
        assert_eq!(QUERY_GROUND_AT, 18);
        let point = encode(&Some([3.0f32, 7.0, 4.0]));
        assert_eq!(answer(&view, QUERY_GROUND_AT, &encode(&(3.0f32, 4.0f32))), Some(point));
        assert_eq!(answer(&view, QUERY_GROUND_AT, &encode(&3.0f32)), None);
    }

    /// The numbers 7..=12 answer the sim reads in the guest's encoding (`avenue_mod_api::guest`); a bad argument answers
    /// nothing.
    #[test]
    fn the_sim_queries_answer_in_the_guests_encoding() {
        let view = Fixed;
        assert_eq!(answer(&view, QUERY_TAX_RATE, &encode(&(1u32, 2u32))), Some(encode(&Some(12.0f32))));
        assert_eq!(answer(&view, QUERY_FUNDING, &encode(&4u32)), Some(encode(&Some(5u32))));
        assert_eq!(answer(&view, QUERY_ORDINANCE, &encode(&3u32)), Some(encode(&true)));
        assert_eq!(answer(&view, QUERY_DEMAND, &encode(&9u32)), Some(encode(&4.5f32)));
        assert_eq!(answer(&view, QUERY_POPULATION_BY_WEALTH, &encode(&3u32)), Some(encode(&21u32)));
        let rect = CellRect { x0: 5, z0: 0, x1: 5, z1: 0 };
        let grid = GridData::new(1, 1, 0, GridValueKind::U8, vec![5]);
        assert_eq!(answer(&view, QUERY_GRID, &encode(&(GridMap::Power, rect))), Some(encode(&grid)));
        assert_eq!(answer(&view, QUERY_GRID, &encode(&(GridMap::Crime, rect))), Some(encode(&None::<GridData>)));
        assert_eq!(answer(&view, QUERY_GRID, &[99]), None);
        assert_eq!(answer(&view, QUERY_TAX_RATE, &encode(&1u32)), None);
    }
}

#[cfg(test)]
mod limits_tests {
    use super::*;

    #[test]
    fn table_elements_are_capped_across_all_tables() {
        let mut limits = Limits::default();
        for _ in 0..4 {
            assert!(limits.table_growing(0, TABLE_ELEMENTS_LIMIT / 4, None).unwrap());
        }
        assert!(!limits.table_growing(0, 1, None).unwrap(), "a fifth slice passes the cumulative cap");
        // Growing one table in place only counts the difference.
        assert!(!limits.table_growing(10, 11, None).unwrap());
    }

    #[test]
    fn one_table_over_the_cap_is_refused() {
        let mut limits = Limits::default();
        assert!(!limits.table_growing(0, TABLE_ELEMENTS_LIMIT + 1, None).unwrap());
        assert!(limits.table_growing(0, TABLE_ELEMENTS_LIMIT, None).unwrap());
    }

    #[test]
    fn counts_of_tables_memories_and_instances_are_small() {
        let limits = Limits::default();
        assert_eq!((limits.tables(), limits.memories(), limits.instances()), (4, 1, 1));
    }

    #[test]
    fn a_module_with_five_tables_does_not_instantiate() {
        let config = wasmtime::Config::new();
        let engine = wasmtime::Engine::new(&config).expect("engine");
        let tables = "(table 1 funcref)".repeat(5);
        let wasm = wat_bytes(&format!("(module {tables})"));
        let module = wasmtime::Module::new(&engine, wasm).expect("module");
        let mut store = wasmtime::Store::new(&engine, State::new(false));
        store.limiter(State::limits);
        assert!(wasmtime::Instance::new(&mut store, &module, &[]).is_err());
        let wasm = wat_bytes(&format!("(module {})", "(table 1 funcref)".repeat(4)));
        let module = wasmtime::Module::new(&engine, wasm).expect("module");
        let mut store = wasmtime::Store::new(&engine, State::new(false));
        store.limiter(State::limits);
        assert!(wasmtime::Instance::new(&mut store, &module, &[]).is_ok());
    }

    #[test]
    fn tables_that_together_pass_the_cap_do_not_instantiate() {
        let engine = wasmtime::Engine::default();
        let each = TABLE_ELEMENTS_LIMIT / 2 + 1;
        let wasm = wat_bytes(&format!("(module (table {each} funcref) (table {each} funcref))"));
        let module = wasmtime::Module::new(&engine, wasm).expect("module");
        let mut store = wasmtime::Store::new(&engine, State::new(false));
        store.limiter(State::limits);
        assert!(wasmtime::Instance::new(&mut store, &module, &[]).is_err());
    }

    fn wat_bytes(text: &str) -> Vec<u8> {
        wat::parse_str(text).expect("wat")
    }
}
