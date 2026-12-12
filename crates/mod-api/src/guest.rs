//! The wasm32 side of `export!`: the functions the exported `mod_*` symbols forward to, and the guest's half of the
//! host boundary.
//!
//! The host (`av_mods::wasm`) lends the guest the functions of the `host` import module; the guest answers its
//! calls with the `Wire` layouts of `wire.rs`. What crosses:
//!
//! - `mod_call(hook, pointer, length)`: the event (empty for `SettingsChanged` and the lifecycle hooks without one)
//!   is at `pointer`; the answer is the bare value (no `Option` tag; nothing at all for a notice or an empty
//!   replacement), left in a block of `alloc` and returned packed as `(pointer << 32) | length`, 0 for no answer.
//!   The host frees that block. [`dispatch`] does the work on plain bytes; `call` is its shim.
//! - `mod_call2(hook, length)` (ABI v2, [`abi_v2`]): the event is in the guest's inbox and the answer, borrowed
//!   until the next call, in its outbox; one crossing and no allocation per call.
//! - `mod_job(kind, pointer, length)`: the job's input is at `pointer`; the output goes out through `job_output`.
//! - Declarations (`subscribe`, `share`, `declare`) are made from `Hooks::register` through [`GuestRegistrar`].
//! - Queries (`view` then `view_read`) are the numbers of `av_mods::wasm::imports`.
//! - `avenue_describe_settings()`: the settings schema as JSON (`settings.rs`), packed like a hook's answer. It runs
//!   on a fresh instance and imports nothing; the host reads it in a store with no host functions.
//!
//! Built for `wasm32` only, and natively for this crate's unit tests, where `fake_host` stands in for the imports.
#![cfg(any(target_arch = "wasm32", test))]

use std::cell::RefCell;

use crate::attachment::{AnyAttachment, Holder};
use crate::camera::CameraPose;
use crate::command::Command;
use crate::decide::{DecisionSet, DecisionSite};
use crate::events::{
    BridgeSpanEvent, BudgetRecalculatingEvent, CameraInputEvent, CarInstance, CheatCodeEvent, CitySavedEvent,
    CliCommandEvent, CommandReceiptEvent, CommuteTripEvent, ConfirmAnsweredEvent, DayEvent, DecideBytesEvent,
    DemandEvent, EdgeDensityEvent, EdgeTableEvent, JobDoneEvent, KeyEvent, LocaleEvent, MonthEvent, MouseInputEvent,
    NetworkRulesEvent, PlaceLotEvent, PuzzlePieceEvent, RegionButtonEvent, RegionConvertedEvent, ScriptCommandEvent,
    SlopeCellsEvent, SystemAgentEvent, SystemMessageEvent, SystemStepEvent, TerrainChunkEvent, TickEvent,
    TileSubsetsEvent, TrafficDrawEvent, TrafficFrameEvent, TrafficNetworkEvent, TransportMapPaletteEvent,
    TripGoalCostEvent, UiActionEvent, VehicleDespawnEvent, VehiclePathEvent, VehicleReleaseEvent, VehicleSpawnEvent,
    WeatherEvent, WeekEvent,
};
use crate::events::{ChangeKind, ObjectChangeEvent, ObjectKind, object_events};
use crate::events::{GridPagesChangedEvent, InterfaceMessagesEvent, RouteCommittedEvent, RouteCostTransformEvent};
use crate::hooks::{Hook, Hooks};
use crate::host::{DrawHost, JobHost, SimHost, SimView};
use crate::parts::{BuildingPart, LotPart, NetworkPart, VehiclePart};
use crate::query::{Query, QueryReply};
use crate::registrar::{ObjectHandlerSpec, Registrar, SettingKind, SettingSpec, SettingValue, SystemSpec};
use crate::sim::{GridData, GridMap};
use crate::types::{
    BuildingTypeId, CellRect, CellXZ, Date, Flow, JobId, JobKind, LotConfigId, Money, NetworkType, VehicleId,
    VehicleType, ZoneType,
};
use crate::version::API;
use crate::wire::{Wire, from_bytes, to_bytes};
use crate::world::CellGrid;
use crate::world_events::{
    BudgetClosedEvent, BuildMenuEvent, BuildingPlacedEvent, DisasterEvent, ExemplarLoadedEvent, GrowthCandidateEvent,
    LotEvent, NetworkChangedEvent, OrdinanceAvailableEvent, OrdinanceChangedEvent, OrdinanceMonthlyEvent,
    PlacementConflictEvent, QueryEvent, ResourceEvent, ZoneChangedEvent,
};

thread_local! {
    static INSTANCE: RefCell<Option<Box<dyn Hooks>>> = const { RefCell::new(None) };
    /// The Parts the instance attached, by table index: what the SDK's object handlers route to.
    static PARTS: RefCell<Vec<GuestPart>> = const { RefCell::new(Vec::new()) };
    /// The `system@major` targets the module registered a replacing system for, in registration order.
    static REPLACED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The top bit of the handler id the SDK declares for an attached Part: the rest is the Part's index in `PARTS`.
/// An author's handler id never has it.
pub const PART_HANDLER_BIT: u32 = 0x8000_0000;

/// A Part a guest attached, kept in the guest: Parts are objects and cannot cross the boundary, so the SDK declares
/// an object handler for each and calls the Part when the handler's records come in.
enum GuestPart {
    Lot(Box<dyn LotPart>),
    Building(Box<dyn BuildingPart>),
    Network(Box<dyn NetworkPart>),
    Vehicle(Box<dyn VehiclePart>),
}

pub mod abi_v2;

#[cfg(not(target_arch = "wasm32"))]
mod fake_host;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod object_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

#[cfg(not(target_arch = "wasm32"))]
use fake_host::{
    host_car, host_command, host_declare, host_job_output, host_log, host_rand, host_share, host_spawn_job,
    host_subscribe, host_view, host_view_into, host_view_read,
};

// The imports, as `av_mods::wasm::imports::link` declares them. Pointers and lengths are offsets into this
// module's own memory; the host checks them against it, so the calls that take none are `safe`.
#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "host")]
unsafe extern "C" {
    #[link_name = "command"]
    fn host_command(pointer: *const u8, length: u32);
    #[link_name = "log"]
    fn host_log(pointer: *const u8, length: u32);
    #[link_name = "rand"]
    safe fn host_rand() -> u32;
    #[link_name = "spawn_job"]
    fn host_spawn_job(kind: u32, pointer: *const u8, length: u32, join_after_ticks: u32) -> u32;
    #[link_name = "view"]
    fn host_view(query: u32, pointer: *const u8, length: u32) -> u32;
    #[link_name = "view_read"]
    fn host_view_read(pointer: *mut u8);
    #[link_name = "view_into"]
    fn host_view_into(query: u32, pointer: *const u8, length: u32, out: *mut u8, capacity: u32) -> u32;
    #[link_name = "car"]
    fn host_car(pointer: *const u8, length: u32);
    #[link_name = "job_output"]
    fn host_job_output(pointer: *const u8, length: u32);
    #[link_name = "subscribe"]
    safe fn host_subscribe(hook: u32);
    #[link_name = "share"]
    safe fn host_share(fraction: f32);
    #[link_name = "declare"]
    fn host_declare(what: u32, pointer: *const u8, length: u32);
}

/// The numbers `view` takes (`av_mods::wasm::imports`).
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

/// The numbers `declare` takes (`av_mods::wasm::declare`).
const DECLARE_ATTACHMENT: u32 = 0;
const DECLARE_SETTING: u32 = 1;
const DECLARE_JOB_KIND: u32 = 2;
const DECLARE_SYSTEM: u32 = 3;
/// API 1.1: a hook the mod wants delivered immediately ([`Registrar::immediate`]); the payload is its wire id
/// (`u32`).
const DECLARE_IMMEDIATE: u32 = 4;
/// API 1.1: the decision sites the mod answers ([`Registrar::decide`]); the payload is their [`DecisionSet`]. Each
/// call declares every site declared so far, so the host keeps the last one.
const DECLARE_DECIDE: u32 = 5;
/// API 1.3: the provider the module implements for a slot; the payload is its
/// [`ProviderDecl`](crate::provider::schema::ProviderDecl). The loader checks it against the manifest's
/// `[[providers]]` and the module's registered replacement.
const DECLARE_PROVIDER: u32 = 6;
/// API 1.3: an object handler ([`Registrar::object_handler`]); the payload is its [`ObjectHandlerSpec`].
const DECLARE_OBJECT_HANDLER: u32 = 7;
/// API 1.3: a versioned interface the mod takes messages on ([`Registrar::interface_handler`]); the payload is the
/// interface's name and major, `(String, u16)`.
const DECLARE_INTERFACE_HANDLER: u32 = 8;

/// The length of `bytes` as the host takes it.
fn length_of(bytes: &[u8]) -> u32 {
    u32::try_from(bytes.len()).unwrap_or(u32::MAX)
}

fn host_declare_bytes(what: u32, bytes: &[u8]) {
    // SAFETY: the host reads `length` bytes at `pointer`, which `bytes` owns for the whole call.
    unsafe { host_declare(what, bytes.as_ptr(), length_of(bytes)) }
}

/// Registers the system `name` as replacing `target` (`system@major`, declaration kind 3), unless the module already
/// registered a system replacing `target`: that registration wins. Called during registration, before the provider
/// of `target` is declared.
pub fn declare_replacement(name: &'static str, target: &'static str) {
    if REPLACED.with_borrow(|replaced| replaced.iter().any(|seen| seen == target)) {
        return;
    }
    GuestRegistrar::default().system(SystemSpec { name, replaces: Some(target) });
}

/// Declares the provider the module implements (declaration kind 6), during registration.
pub fn declare_provider(decl: &crate::provider::schema::ProviderDecl) {
    host_declare_bytes(DECLARE_PROVIDER, &to_bytes(decl));
}

/// What `Hooks::register` declares to: forwards to the `subscribe`, `share` and `declare` imports.
#[derive(Default)]
struct GuestRegistrar {
    /// The decision sites declared so far.
    decisions: DecisionSet,
}

impl Registrar for GuestRegistrar {
    fn subscribe(&mut self, hook: Hook) {
        host_subscribe(hook.wire_id());
    }

    fn share(&mut self, fraction_of_tick: f32) {
        host_share(fraction_of_tick);
    }

    fn attachment(&mut self, t: &'static dyn AnyAttachment) {
        host_declare_bytes(DECLARE_ATTACHMENT, &to_bytes(&(t.mod_id().to_owned(), t.name().to_owned())));
    }

    fn setting(&mut self, s: SettingSpec) {
        let mut out = Vec::new();
        s.key.to_owned().encode(&mut out);
        s.label.to_owned().encode(&mut out);
        match s.kind {
            SettingKind::Bool { default } => {
                0u8.encode(&mut out);
                default.encode(&mut out);
            }
            SettingKind::Int { default, min, max } => {
                1u8.encode(&mut out);
                default.encode(&mut out);
                min.encode(&mut out);
                max.encode(&mut out);
            }
            SettingKind::Float { default, min, max } => {
                2u8.encode(&mut out);
                default.encode(&mut out);
                min.encode(&mut out);
                max.encode(&mut out);
            }
            SettingKind::Text { default } => {
                3u8.encode(&mut out);
                default.to_owned().encode(&mut out);
            }
            SettingKind::Choice { default, options } => {
                4u8.encode(&mut out);
                u32::try_from(default).unwrap_or(u32::MAX).encode(&mut out);
                options.iter().map(|option| (*option).to_owned()).collect::<Vec<String>>().encode(&mut out);
            }
        }
        host_declare_bytes(DECLARE_SETTING, &out);
    }

    fn job_kind(&mut self, kind: JobKind) {
        host_declare_bytes(DECLARE_JOB_KIND, &to_bytes(&kind));
    }

    fn system(&mut self, s: SystemSpec) {
        let mut out = Vec::new();
        s.name.to_owned().encode(&mut out);
        // An empty name means "replaces nothing" on the host side.
        s.replaces.unwrap_or_default().to_owned().encode(&mut out);
        if let Some(target) = s.replaces {
            REPLACED.with_borrow_mut(|replaced| replaced.push(target.to_owned()));
        }
        host_declare_bytes(DECLARE_SYSTEM, &out);
    }

    fn immediate(&mut self, hook: Hook) {
        host_declare_bytes(DECLARE_IMMEDIATE, &to_bytes(&hook.wire_id()));
    }

    fn decide(&mut self, sites: &[DecisionSite]) {
        self.decisions = self.decisions.union(DecisionSet::of(sites));
        host_declare_bytes(DECLARE_DECIDE, &to_bytes(&self.decisions));
    }

    fn object_handler(&mut self, spec: ObjectHandlerSpec) {
        host_declare_bytes(DECLARE_OBJECT_HANDLER, &to_bytes(&spec));
    }

    fn interface_handler(&mut self, interface: &str, major: u16) {
        host_declare_bytes(DECLARE_INTERFACE_HANDLER, &to_bytes(&(interface.to_owned(), major)));
    }

    // A Part stays in the guest; the host gets an object handler for its kind and type, and its records come back
    // to the Part through `object_changed`.
    fn lot_part(&mut self, lot: LotConfigId, part: Box<dyn LotPart>) {
        self.part(ObjectKind::Lot, lot.0, object_events::CREATED | object_events::REMOVED, GuestPart::Lot(part));
    }

    fn building_part(&mut self, building: BuildingTypeId, part: Box<dyn BuildingPart>) {
        let events = object_events::CREATED | object_events::REMOVED;
        self.part(ObjectKind::Building, building.0, events, GuestPart::Building(part));
    }

    fn network_part(&mut self, network: NetworkType, part: Box<dyn NetworkPart>) {
        let events = object_events::CREATED | object_events::UPDATED | object_events::REMOVED;
        self.part(ObjectKind::Network, network.0, events, GuestPart::Network(part));
    }

    fn vehicle_part(&mut self, vehicle: VehicleType, part: Box<dyn VehiclePart>) {
        let events = object_events::CREATED | object_events::REMOVED;
        self.part(ObjectKind::Vehicle, vehicle.0, events, GuestPart::Vehicle(part));
    }
}

impl GuestRegistrar {
    /// Keeps `part` in the guest's table and declares the handler that routes `kind` objects of `type_id` to it.
    fn part(&mut self, kind: ObjectKind, type_id: u32, events: u8, part: GuestPart) {
        let index = PARTS.with(|parts| {
            let mut parts = parts.borrow_mut();
            parts.push(part);
            parts.len() - 1
        });
        let handler = PART_HANDLER_BIT | u32::try_from(index).unwrap_or(u32::MAX >> 1);
        self.object_handler(ObjectHandlerSpec { handler, kind, type_filter: Some(type_id), events });
    }
}

/// One object record: an SDK handler's goes to its Part's method (created, removed, or any change of a network
/// piece), any other to [`Hooks::object_changed`]. A record for a Part index the guest does not have is dropped.
pub fn object_changed(hooks: &dyn Hooks, host: &mut dyn SimHost, e: &mut ObjectChangeEvent) {
    if e.handler & PART_HANDLER_BIT == 0 {
        hooks.object_changed(host, e);
        return;
    }
    let index = (e.handler & !PART_HANDLER_BIT) as usize;
    PARTS.with(|parts| {
        let parts = parts.borrow();
        let Some(part) = parts.get(index) else { return };
        match (part, e.change_kind()) {
            (GuestPart::Lot(part), Some(ChangeKind::Created)) => part.placed(host, e.live),
            (GuestPart::Lot(part), Some(ChangeKind::Removed)) => part.removed(host, e.live),
            (GuestPart::Building(part), Some(ChangeKind::Created)) => part.built(host, e.live),
            (GuestPart::Building(part), Some(ChangeKind::Removed)) => part.demolished(host, e.live),
            (GuestPart::Network(part), Some(_)) => part.changed(host, e.cell),
            (GuestPart::Vehicle(part), Some(ChangeKind::Created)) => part.spawned(host, VehicleId(e.live.raw())),
            (GuestPart::Vehicle(part), Some(ChangeKind::Removed)) => part.despawned(host, VehicleId(e.live.raw())),
            _ => {}
        }
    });
}

/// Asks the host one question: `view` takes the argument and says how long the answer is, `view_read` copies it.
fn ask<T: Wire>(query: u32, argument: &[u8]) -> Option<T> {
    // SAFETY: the host reads `length` bytes at `pointer`, which `argument` owns for the whole call.
    let length = unsafe { host_view(query, argument.as_ptr(), length_of(argument)) };
    let mut answer = vec![0u8; length as usize];
    if length > 0 {
        // SAFETY: `answer` has the `length` bytes the host writes at the pointer.
        unsafe { host_view_read(answer.as_mut_ptr()) };
    }
    from_bytes(&answer).ok()
}

/// What the host answers to a query it was lent a view for. One it leaves unanswered is a bug of the host: the
/// guest logs it and goes on with the type's default rather than trap, which would get the whole mod cut.
fn ask_known<T: Wire + Default>(query: u32, argument: &[u8]) -> T {
    ask(query, argument).unwrap_or_else(|| {
        log_line(&format!("the host gave no answer to query {query}; its default value is used"));
        T::default()
    })
}

/// What a hook on the sim thread is lent: the host's view and commands.
struct GuestSimHost;

/// The room a query's answer first gets; a longer one is fetched with a second call.
const QUERY_ROOM: usize = 4096;

/// Leaves the answer of a typed query in `buffer`, written by the host straight into it when it fits.
fn query_answer(q: &Query, buffer: &mut Vec<u8>) {
    let argument = to_bytes(q);
    // The first byte of an encoded query is its number; the rest is the argument.
    let (number, argument) = (u32::from(argument[0]), &argument[1..]);
    buffer.clear();
    buffer.resize(buffer.capacity().max(QUERY_ROOM), 0);
    let room = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
    // SAFETY: the host reads `argument` and writes at most `room` bytes into `buffer`, both owned for the call.
    let length = unsafe { host_view_into(number, argument.as_ptr(), length_of(argument), buffer.as_mut_ptr(), room) };
    buffer.resize(length as usize, 0);
    if length > room {
        // SAFETY: the host kept the answer, and `buffer` now has the `length` bytes it writes.
        unsafe { host_view_read(buffer.as_mut_ptr()) };
    }
}

impl SimView for GuestSimHost {
    fn query(&self, q: &Query) -> QueryReply {
        let mut buffer = Vec::new();
        query_answer(q, &mut buffer);
        from_bytes(&buffer).unwrap_or(QueryReply::Unsupported)
    }

    fn query_into(&self, q: &Query, buffer: &mut Vec<u8>) {
        query_answer(q, buffer);
    }

    fn date(&self) -> Date {
        ask_known(QUERY_DATE, &[])
    }

    fn funds(&self) -> Money {
        ask_known(QUERY_FUNDS, &[])
    }

    fn residential_population(&self) -> u32 {
        ask_known(QUERY_POPULATION, &[])
    }

    fn city_cells(&self) -> (u32, u32) {
        ask_known(QUERY_CITY_CELLS, &[])
    }

    fn zone_at(&self, cell: CellXZ) -> Option<ZoneType> {
        ask_known(QUERY_ZONE_AT, &to_bytes(&cell))
    }

    fn setting(&self, key: &str) -> Option<SettingValue> {
        ask_known(QUERY_SETTING, &to_bytes(&key.to_owned()))
    }

    fn attachment(&self, holder: Holder, name: &str) -> Option<Vec<u8>> {
        ask_known(QUERY_ATTACHMENT, &to_bytes(&(holder, name.to_owned())))
    }

    fn tax_rate(&self, zone: u32, wealth: u32) -> Option<f32> {
        ask_known(QUERY_TAX_RATE, &to_bytes(&(zone, wealth)))
    }

    fn funding(&self, department: u32) -> Option<u32> {
        ask_known(QUERY_FUNDING, &to_bytes(&department))
    }

    fn ordinance_active(&self, id: u32) -> bool {
        ask_known(QUERY_ORDINANCE, &to_bytes(&id))
    }

    fn demand(&self, id: u32) -> f32 {
        ask_known(QUERY_DEMAND, &to_bytes(&id))
    }

    fn population_by_wealth(&self, wealth: u32) -> u32 {
        ask_known(QUERY_POPULATION_BY_WEALTH, &to_bytes(&wealth))
    }

    fn grid(&self, map: GridMap, rect: CellRect) -> Option<GridData> {
        ask_known(QUERY_GRID, &to_bytes(&(map, rect)))
    }

    fn camera_pose(&self) -> Option<CameraPose> {
        ask_known(QUERY_CAMERA_POSE, &[])
    }

    fn cells(&self, rect: CellRect) -> Option<CellGrid> {
        ask_known(QUERY_CELLS, &to_bytes(&rect))
    }

    fn hovered_cell(&self) -> Option<CellXZ> {
        ask_known(QUERY_HOVERED_CELL, &[])
    }

    fn ground_at(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        ask_known(QUERY_GROUND_AT, &to_bytes(&(x, y)))
    }

    fn resource_loaded(&self, type_id: u32, group: u32, instance: u32) -> bool {
        ask_known(QUERY_RESOURCE_LOADED, &to_bytes(&(type_id, group, instance)))
    }

    fn plugin_file_loaded(&self, name_part: &str) -> bool {
        ask_known(QUERY_PLUGIN_FILE_LOADED, &to_bytes(&name_part.to_owned()))
    }
}

impl SimHost for GuestSimHost {
    fn command(&mut self, c: Command) {
        let bytes = to_bytes(&c);
        // SAFETY: the host reads `length` bytes at `pointer`, which `bytes` owns for the whole call.
        unsafe { host_command(bytes.as_ptr(), length_of(&bytes)) }
    }

    fn rand(&mut self) -> u32 {
        host_rand()
    }

    fn log(&mut self, line: &str) {
        log_line(line);
    }

    fn spawn_job(&mut self, kind: JobKind, input: &[u8], join_after_ticks: u32) -> JobId {
        // SAFETY: the host reads `length` bytes at `pointer`, which `input` owns for the whole call.
        JobId(unsafe { host_spawn_job(kind.0, input.as_ptr(), length_of(input), join_after_ticks) })
    }
}

fn log_line(line: &str) {
    // SAFETY: the host reads `length` bytes at `pointer`, which `line` owns for the whole call.
    unsafe { host_log(line.as_ptr(), length_of(line.as_bytes())) }
}

/// What a hook is lent while the city is drawn.
struct GuestDrawHost;

impl DrawHost for GuestDrawHost {
    fn car(&mut self, car: &CarInstance) {
        let bytes = to_bytes(car);
        // SAFETY: the host reads `length` bytes at `pointer`, which `bytes` owns for the whole call.
        unsafe { host_car(bytes.as_ptr(), length_of(&bytes)) }
    }

    fn log(&mut self, line: &str) {
        log_line(line);
    }
}

/// What a job running on a worker is lent: its input, and the way out for its output.
struct GuestJobHost {
    input: Vec<u8>,
}

impl JobHost for GuestJobHost {
    fn input(&self) -> &[u8] {
        &self.input
    }

    fn output(&mut self, bytes: &[u8]) {
        // SAFETY: the host reads `length` bytes at `pointer`, which `bytes` owns for the whole call.
        unsafe { host_job_output(bytes.as_ptr(), length_of(bytes)) }
    }
}

/// `mod_api`: the API line the mod was built against, packed (`ApiLine::packed`).
pub fn api() -> u32 {
    API.packed()
}

/// `mod_alloc`: a block of `length` bytes the host writes into (1-aligned, leaked until `free`). The bytes are not
/// zeroed: the host overwrites every one of them before the guest reads the block.
// A guest address fits in 32 bits on `wasm32`, the only target the host calls this on.
#[allow(clippy::cast_possible_truncation)]
pub fn alloc(length: u32) -> u32 {
    let Ok(layout) = std::alloc::Layout::array::<u8>(length as usize) else { return 0 };
    if layout.size() == 0 {
        return std::ptr::NonNull::<u8>::dangling().as_ptr().addr() as u32;
    }
    // SAFETY: the layout has a non-zero size; the block is given back by `free` as the boxed slice of `length` bytes
    // it is (the same size and alignment).
    let block = unsafe { std::alloc::alloc(layout) };
    if block.is_null() {
        std::alloc::handle_alloc_error(layout);
    }
    block.addr() as u32
}

/// `mod_free`: gives back a block from `alloc`.
pub fn free(pointer: u32, length: u32) {
    if pointer == 0 {
        return;
    }
    // SAFETY: the host only frees a (pointer, length) pair it got from `alloc`, or from the answer of `call`
    // (leaked the same way), once.
    unsafe {
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(pointer as *mut u8, length as usize)));
    }
}

/// `mod_register`: makes the mod's instance and lets it declare.
pub fn register(make: fn() -> Box<dyn Hooks>) {
    let hooks = make();
    PARTS.with(|parts| parts.borrow_mut().clear());
    REPLACED.with_borrow_mut(Vec::clear);
    hooks.register(&mut GuestRegistrar::default());
    INSTANCE.with(|i| *i.borrow_mut() = Some(hooks));
}

/// Runs `f` on the mod's instance; `None` when it has not registered.
fn with_hooks<R>(f: impl FnOnce(&dyn Hooks) -> R) -> Option<R> {
    INSTANCE.with(|i| i.borrow().as_deref().map(f))
}

/// The bytes the host wrote at `pointer` with `alloc`.
fn input_bytes<'a>(pointer: u32, length: u32) -> &'a [u8] {
    if length == 0 {
        return &[];
    }
    // SAFETY: the host wrote `length` bytes at `pointer` (a block of `alloc`) and frees it only after the call.
    unsafe { std::slice::from_raw_parts(pointer as *const u8, length as usize) }
}

/// The event of a call, or `None` when the bytes do not decode (the call then answers nothing).
fn event_of<E: Wire>(input: &[u8]) -> Option<E> {
    from_bytes(input).ok()
}

/// Writes a hook's bare answer into `out`; whether there is one.
fn answer<A: Wire>(value: Option<A>, out: &mut Vec<u8>) -> bool {
    let Some(value) = value else { return false };
    value.encode(out);
    true
}

/// Leaks `bytes` like `alloc`'s blocks and packs them as `(pointer << 32) | length`; 0 when empty.
fn leak(bytes: Vec<u8>) -> u64 {
    let block = bytes.into_boxed_slice();
    let length = block.len();
    if length == 0 {
        return 0;
    }
    let pointer = Box::into_raw(block).cast::<u8>().addr();
    ((pointer as u64) << 32) | length as u64
}

/// `avenue_describe_settings`: the settings schema of a fresh instance as JSON, packed like a hook's answer; 0 when
/// the mod declares no setting. Touches nothing of the host and of the registered instance.
pub fn describe_settings(make: fn() -> Box<dyn Hooks>) -> u64 {
    let settings = make().settings_schema();
    if settings.is_empty() {
        return 0;
    }
    leak(crate::settings::SettingSchema::new(settings).to_json().into_bytes())
}

/// A notice: the event goes in, nothing comes out.
fn notice<E: Wire>(input: &[u8], f: impl FnOnce(&dyn Hooks, &mut GuestSimHost, &mut E)) -> bool {
    if let Some(mut event) = event_of::<E>(input) {
        with_hooks(|hooks| f(hooks, &mut GuestSimHost, &mut event));
    }
    false
}

/// A notice lent only a view: the event goes in, nothing comes out, no command can be queued.
fn notice_view<E: Wire>(input: &[u8], f: impl FnOnce(&dyn Hooks, &dyn SimView, &E)) -> bool {
    if let Some(event) = event_of::<E>(input) {
        with_hooks(|hooks| f(hooks, &GuestSimHost, &event));
    }
    false
}

/// A cancellable hook: the answer is the `Flow`.
fn cancellable<E: Wire>(
    input: &[u8],
    out: &mut Vec<u8>,
    f: impl FnOnce(&dyn Hooks, &mut GuestSimHost, &mut E) -> Flow,
) -> bool {
    let Some(mut event) = event_of::<E>(input) else { return false };
    answer(with_hooks(|hooks| f(hooks, &mut GuestSimHost, &mut event)), out)
}

/// A replacement that only reads the world.
fn replacement_view<E: Wire, A: Wire>(
    input: &[u8],
    out: &mut Vec<u8>,
    f: impl FnOnce(&dyn Hooks, &dyn SimView, &E) -> Option<A>,
) -> bool {
    let Some(event) = event_of::<E>(input) else { return false };
    answer(with_hooks(|hooks| f(hooks, &GuestSimHost, &event)).flatten(), out)
}

/// A replacement that may also issue commands.
fn replacement_host<E: Wire, A: Wire>(
    input: &[u8],
    out: &mut Vec<u8>,
    f: impl FnOnce(&dyn Hooks, &mut GuestSimHost, &E) -> Option<A>,
) -> bool {
    let Some(event) = event_of::<E>(input) else { return false };
    answer(with_hooks(|hooks| f(hooks, &mut GuestSimHost, &event)).flatten(), out)
}

/// A gather hook: the answer is the mod's list.
fn gather<E: Wire, A: Wire>(
    input: &[u8],
    out: &mut Vec<u8>,
    f: impl FnOnce(&dyn Hooks, &dyn SimView, &E) -> Vec<A>,
) -> bool {
    let Some(event) = event_of::<E>(input) else { return false };
    answer(with_hooks(|hooks| f(hooks, &GuestSimHost, &event)), out)
}

/// A collection hook, while the city is drawn.
fn collection<E: Wire>(input: &[u8], f: impl FnOnce(&dyn Hooks, &mut GuestDrawHost, &E)) -> bool {
    if let Some(event) = event_of::<E>(input) {
        with_hooks(|hooks| f(hooks, &mut GuestDrawHost, &event));
    }
    false
}

/// A hook with no event: the call's input is ignored.
fn lifecycle(f: impl FnOnce(&dyn Hooks, &mut GuestSimHost)) -> bool {
    with_hooks(|hooks| f(hooks, &mut GuestSimHost));
    false
}

/// `mod_call(hook, pointer, length)`: the answer packed as `(pointer << 32) | length`, 0 for none.
pub fn call(hook: u32, pointer: u32, length: u32) -> u64 {
    let mut out = Vec::new();
    if dispatch(hook, input_bytes(pointer, length), &mut out) { leak(out) } else { 0 }
}

/// Runs the hook of wire id `hook` with its encoded event and leaves the encoded answer in `out` (cleared first);
/// whether there is an answer. An id the guest does not know, or an event that does not decode, has none.
pub(super) fn dispatch(hook: u32, input: &[u8], out: &mut Vec<u8>) -> bool {
    out.clear();
    let Some(hook) = Hook::from_index(hook) else { return false };
    match hook {
        Hook::Tick => notice::<TickEvent>(input, |h, host, e| h.tick(host, e)),
        Hook::DayReady => notice::<DayEvent>(input, |h, host, e| h.day_ready(host, e)),
        Hook::Month => notice::<MonthEvent>(input, |h, host, e| h.month(host, e)),
        Hook::VehicleDespawn => notice::<VehicleDespawnEvent>(input, |h, host, e| h.vehicle_despawn(host, e)),
        Hook::CommuteTrip => notice::<CommuteTripEvent>(input, |h, host, e| h.commute_trip(host, e)),
        Hook::TrafficNetwork => notice::<TrafficNetworkEvent>(input, |h, host, e| h.traffic_network(host, e)),
        Hook::SettingsChanged => lifecycle(|hooks, host| hooks.settings_changed(host)),
        Hook::JobDone => notice::<JobDoneEvent>(input, |h, host, e| h.job_done(host, e)),
        Hook::SystemStep => notice::<SystemStepEvent>(input, |h, host, e| h.system_step(host, e)),
        Hook::PlaceLot => cancellable::<PlaceLotEvent>(input, out, |h, host, e| h.place_lot(host, e)),
        Hook::VehicleSpawn => cancellable::<VehicleSpawnEvent>(input, out, |h, host, e| h.vehicle_spawn(host, e)),
        Hook::VehicleKeepAlive => {
            cancellable::<VehicleReleaseEvent>(input, out, |h, host, e| h.vehicle_keep_alive(host, e))
        }
        Hook::ScriptCommand => cancellable::<ScriptCommandEvent>(input, out, |h, host, e| h.script_command(host, e)),
        Hook::EdgeDensity => {
            replacement_view::<EdgeDensityEvent, f32>(input, out, |h, view, e| h.edge_density(view, e))
        }
        Hook::TripGoalCost => {
            replacement_view::<TripGoalCostEvent, f32>(input, out, |h, view, e| h.trip_goal_cost(view, e))
        }
        Hook::VehiclePath => {
            replacement_view::<VehiclePathEvent, u32>(input, out, |h, view, e| h.vehicle_path(view, e))
        }
        Hook::SystemAgent => {
            replacement_host::<SystemAgentEvent, crate::hooks::AgentAnswer>(input, out, |h, host, e| {
                h.system_agent(host, e)
            })
        }
        Hook::SystemMessage => {
            replacement_host::<SystemMessageEvent, bool>(input, out, |h, host, e| h.system_message(host, e))
        }
        Hook::TrafficFrame => collection::<TrafficFrameEvent>(input, |h, host, e| h.traffic_frame(host, e)),
        Hook::TrafficDraw => collection::<TrafficDrawEvent>(input, |h, host, e| h.traffic_draw(host, e)),
        Hook::CameraInput => notice::<CameraInputEvent>(input, |h, host, e| h.camera_input(host, e)),
        Hook::UiAction => notice::<UiActionEvent>(input, |h, host, e| h.ui_action(host, e)),
        Hook::Key => cancellable::<KeyEvent>(input, out, |h, host, e| h.key(host, e)),
        Hook::MouseInput => cancellable::<MouseInputEvent>(input, out, |h, host, e| h.mouse_input(host, e).into()),
        Hook::CheatCode => notice::<CheatCodeEvent>(input, |h, host, e| h.cheat_code(host, e)),
        Hook::Enabled => lifecycle(|hooks, host| hooks.enabled(host)),
        Hook::Disabling => lifecycle(|hooks, host| hooks.disabling(host)),
        Hook::CityOpened => lifecycle(|hooks, host| hooks.city_opened(host)),
        Hook::CityClosed => lifecycle(|hooks, host| hooks.city_closed(host)),
        Hook::CitySaving => lifecycle(|hooks, host| hooks.city_saving(host)),
        Hook::CitySaveBegin => lifecycle(|hooks, host| hooks.city_save_begin(host)),
        Hook::CitySaveEnd => lifecycle(|hooks, host| hooks.city_save_end(host)),
        Hook::LotDeveloped => notice::<LotEvent>(input, |h, host, e| h.lot_developed(host, e)),
        Hook::LotAbandoned => notice::<LotEvent>(input, |h, host, e| h.lot_abandoned(host, e)),
        Hook::LotDemolished => notice::<LotEvent>(input, |h, host, e| h.lot_demolished(host, e)),
        Hook::BuildingPlaced => notice::<BuildingPlacedEvent>(input, |h, host, e| h.building_placed(host, e)),
        Hook::ZoneChanged => notice::<ZoneChangedEvent>(input, |h, host, e| h.zone_changed(host, e)),
        Hook::NetworkChanged => notice::<NetworkChangedEvent>(input, |h, host, e| h.network_changed(host, e)),
        Hook::DisasterStarted => notice::<DisasterEvent>(input, |h, host, e| h.disaster_started(host, e)),
        Hook::BudgetClosed => notice::<BudgetClosedEvent>(input, |h, host, e| h.budget_closed(host, e)),
        Hook::OrdinanceChanged => notice::<OrdinanceChangedEvent>(input, |h, host, e| h.ordinance_changed(host, e)),
        Hook::QueryOpened => notice::<QueryEvent>(input, |h, host, e| h.query_opened(host, e)),
        Hook::PluginsLoaded => lifecycle(|hooks, host| hooks.plugins_loaded(host)),
        Hook::RegionOpened => lifecycle(|hooks, host| hooks.region_opened(host)),
        Hook::RegionClosed => lifecycle(|hooks, host| hooks.region_closed(host)),
        Hook::GrowthCandidate => {
            cancellable::<GrowthCandidateEvent>(input, out, |h, host, e| h.growth_candidate(host, e))
        }
        Hook::QueryLines => gather::<QueryEvent, _>(input, out, |h, view, e| h.query_lines(view, e)),
        Hook::BuildMenuItems => gather::<BuildMenuEvent, _>(input, out, |h, view, e| h.build_menu_items(view, e)),
        Hook::ExemplarLoaded => gather::<ExemplarLoadedEvent, _>(input, out, |h, view, e| h.exemplar_loaded(view, e)),
        Hook::ResourceOverride => {
            replacement_view::<ResourceEvent, _>(input, out, |h, view, e| h.resource_override(view, e))
        }
        Hook::OrdinanceMonthly => {
            replacement_view::<OrdinanceMonthlyEvent, _>(input, out, |h, view, e| h.ordinance_monthly(view, e))
        }
        Hook::OrdinanceAvailable => {
            replacement_view::<OrdinanceAvailableEvent, _>(input, out, |h, view, e| h.ordinance_available(view, e))
        }
        Hook::PlacementConflict => {
            replacement_view::<PlacementConflictEvent, _>(input, out, |h, view, e| h.placement_conflict(view, e))
        }
        Hook::WeekReady => notice::<WeekEvent>(input, |h, host, e| h.week_ready(host, e)),
        Hook::CitySaved => notice::<CitySavedEvent>(input, |h, host, e| h.city_saved(host, e)),
        Hook::CityReady => lifecycle(|hooks, host| hooks.city_ready(host)),
        Hook::RegionConverted => notice::<RegionConvertedEvent>(input, |h, host, e| h.region_converted(host, e)),
        Hook::WeatherChanged => notice::<WeatherEvent>(input, |h, host, e| h.weather_changed(host, e)),
        Hook::DemandUpdated => notice_view::<DemandEvent>(input, |h, view, e| h.demand_updated(view, e)),
        Hook::LocaleChanged => notice::<LocaleEvent>(input, |h, host, e| h.locale_changed(host, e)),
        Hook::EdgeTable => {
            replacement_view::<EdgeTableEvent, [[u16; 4]; 4]>(input, out, |h, view, e| h.edge_table(view, e))
        }
        Hook::BudgetRecalculating => {
            notice::<BudgetRecalculatingEvent>(input, |h, host, e| h.budget_recalculating(host, e))
        }
        Hook::TerrainCellDiagonals => {
            replacement_view::<TerrainChunkEvent, _>(input, out, |h, view, e| h.terrain_cell_diagonals(view, e))
        }
        Hook::BridgeFarAbutment => {
            replacement_view::<BridgeSpanEvent, _>(input, out, |h, view, e| h.bridge_far_abutment(view, e))
        }
        Hook::NetworkRulesLoaded => notice::<NetworkRulesEvent>(input, |h, host, e| h.network_rules_loaded(host, e)),
        Hook::AdjustTileSubsets => {
            gather::<TileSubsetsEvent, _>(input, out, |h, view, e| h.adjust_tile_subsets(view, e))
        }
        Hook::NetworkSlopeConstraints => {
            gather::<SlopeCellsEvent, _>(input, out, |h, view, e| h.network_slope_constraints(view, e))
        }
        Hook::PuzzlePiecePlacement => {
            replacement_view::<PuzzlePieceEvent, _>(input, out, |h, view, e| h.puzzle_piece_placement(view, e))
        }
        Hook::RegionButtonPressed => notice::<RegionButtonEvent>(input, |h, host, e| h.region_button_pressed(host, e)),
        Hook::ConfirmAnswered => notice::<ConfirmAnsweredEvent>(input, |h, host, e| h.confirm_answered(host, e)),
        Hook::CliCommand => replacement_host::<CliCommandEvent, _>(input, out, |h, host, e| h.cli_command(host, e)),
        Hook::Decide => replacement_view::<DecideBytesEvent, _>(input, out, |h, _view, e| {
            DecisionSite::from_id(u32::from(e.site)).and_then(|site| h.decide_bytes(site, &e.input))
        }),
        Hook::TransportMapPalette => {
            gather::<TransportMapPaletteEvent, _>(input, out, |h, view, e| h.transport_map_palette(view, e))
        }
        Hook::CommandReceipt => notice::<CommandReceiptEvent>(input, |h, host, e| h.command_receipt(host, e)),
        Hook::ObjectChanged => notice::<ObjectChangeEvent>(input, |h, host, e| object_changed(h, host, e)),
        // The provider envelope goes to the guest's provider instance, never to `Hooks`.
        Hook::Provider => crate::provider::guest::dispatch(input, out),
        Hook::RouteCostTransform => {
            gather::<RouteCostTransformEvent, _>(input, out, |h, view, e| h.route_cost_transform(view, e))
        }
        Hook::RouteCommitted => notice::<RouteCommittedEvent>(input, |h, host, e| h.route_committed(host, e)),
        Hook::InterfaceMessages => notice::<InterfaceMessagesEvent>(input, |h, host, e| h.interface_messages(host, e)),
        Hook::GridPagesChanged => notice::<GridPagesChangedEvent>(input, |h, host, e| h.grid_pages_changed(host, e)),
        // `NetworkTilePair` is native only: the host never calls a guest with it.
        Hook::NetworkTilePair => false,
    }
}

/// `avenue_decide(site, a0, a1, a2, a3, current)`: the registered instance's answer at a numeric decision site.
/// A site the guest does not know, or a guest with no instance, keeps `current`: the game's answer stands.
#[allow(clippy::similar_names, reason = "the arguments are numbered as the sites document them")]
pub fn decide(site: u32, a0: i64, a1: i64, a2: i64, a3: i64, current: i64) -> i64 {
    let Some(site) = DecisionSite::from_id(site) else { return current };
    with_hooks(|hooks| hooks.decide(site, [a0, a1, a2, a3], current)).unwrap_or(current)
}

/// `mod_job(kind, pointer, length)`: runs a job of the kind the mod declared.
pub fn job(kind: u32, pointer: u32, length: u32) {
    let mut host = GuestJobHost { input: input_bytes(pointer, length).to_vec() };
    with_hooks(|hooks| hooks.job(JobKind(kind), &mut host));
}
