//! `WorldView::domain_command`: the v0.2 commands that act on the game.
//!
//! The host hands a command over while the mod is still running, so it is checked and queued here and carried out by
//! [`drain`] once the call is over. Each goes through the game's own code for the player's action. What cannot be done
//! is refused (in the mod's log when it is known at once, on stderr when it is only known later).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{
    AuraSimulator_TransientAuraEffect, CityInterface, Demolition_PrivilegeType, GridRect, Vector3,
    View3DWin_ViewInputControlStackOperation as StackOperation, View3DWinInterface, ViewInputControlInterface,
};
use av_sim::budget_simulator::BudgetSimulator;
use av_sim::demand_simulator::DemandSimulator;
use av_view::view_input_control_demolish::ViewInputControlDemolish;
use av_view::view_input_control_place_lot::ViewInputControlPlaceLot;
use av_view::view_input_control_query::ViewInputControlQuery;
use av_view::view3_d_win::{
    CAT_FLORA, CAT_LOT, CAT_NETWORK, CAT_ZONE, NETWORK_INTX_MASK_VALUE, NETWORK_TOOLS, View3DWin,
};
use avenue_mod_api::query::MAX_ITEMS;
use avenue_mod_api::support;
use avenue_mod_api::{
    CellRect, CellXZ, CheatCommand, Command, Date, EconomyCommand, EnvCommand, LotCommand, Money, NetworkCommand,
    ObjRef, OccupantKind, OccupantKinds, QueryReply, RegionCommand, StorageCommand, TerrainCommand, Tgi, ToolCommand,
    ToolRef, WorldEditCommand,
};
use framework::EngineString;
use framework::cast::{FloatCast, ToFloat};
use framework::date::{DateInterface, JulianDate};
use framework::object::RoleLookup;

use super::catalog::{self, CELL_METRES};
use super::{build, bulk, grids, lots};

/// The most commands waiting at a time.
const MAX_PENDING: usize = 4096;
/// The most placement requests whose objects are remembered.
const MAX_REQUESTS: usize = 4096;

/// A command waiting to be carried out.
#[derive(Clone, Debug, PartialEq)]
struct Pending {
    owner: String,
    command: Command,
}

/// What the placements of one city made, by mod and request number.
#[derive(Default)]
struct Placed {
    city: i32,
    objects: HashMap<(String, u32), Vec<ObjRef>>,
}

thread_local! {
    static PENDING: RefCell<Vec<Pending>> = const { RefCell::new(Vec::new()) };
    static PLACED: RefCell<Placed> = RefCell::new(Placed::default());
    /// Whether a command is being carried out: a mod hook it fires may queue more, which wait for the next frame.
    static DRAINING: Cell<bool> = const { Cell::new(false) };
}

/// Whether a command changes only how the game is being played, which a deterministic run must not depend on.
fn is_live_only(command: &Command) -> bool {
    matches!(
        command,
        Command::Env(_) | Command::Tool(_) | Command::Region(_) | Command::Storage(StorageCommand::RequestAutoSave)
    )
}

/// Why the game has no way to carry the command out; `Ok` for the ones [`carry_out`] does. The reasons are the API's
/// support table's (`avenue_mod_api::support`), so what a mod is told and what the table says are one.
fn supported(command: &Command) -> Result<(), &'static str> {
    match command {
        Command::Env(_) | Command::Cheat(_) | Command::Economy(_) | Command::Lots(_) | Command::Network(_) => Ok(()),
        Command::Storage(StorageCommand::RequestAutoSave) => Ok(()),
        Command::Tool(ToolCommand::Arm(ToolRef::Prop { .. })) => Err(support::NO_PROP_TOOL),
        Command::Tool(_) => Ok(()),
        Command::Terrain(TerrainCommand::SetAltitudes { .. } | TerrainCommand::Flatten { .. }) => Ok(()),
        Command::Terrain(_) => Err(support::NO_TERRAIN_BRUSH),
        Command::Region(RegionCommand::OpenCity { .. }) => Ok(()),
        Command::Region(RegionCommand::RefreshThumbnail) => Err(support::NO_THUMBNAIL),
        Command::Resources(_) => Err(support::NO_RESOURCES),
        Command::Rules(_) => Ok(()),
        // A bracket's markers: [`drain`] carries the commands between them out with the game's rebuilds deferred.
        Command::WorldEdit(WorldEditCommand::BeginBulk | WorldEditCommand::EndBulk) => Ok(()),
        Command::WorldEdit(WorldEditCommand::FoundCity { .. }) => Ok(()),
        Command::Job(_) => Err(support::NO_CITY_JOB),
        Command::System { .. } => Err(support::NO_SYSTEM),
        _ => Err("unsupported"),
    }
}

/// The command's own bounds. The host checks them too; this world does not rely on it.
fn check(command: &Command) -> Result<(), String> {
    match command {
        Command::Env(c) => c.check(),
        Command::Cheat(c) => c.check(),
        Command::Economy(c) => c.check(),
        Command::Lots(c) => c.check(),
        Command::Terrain(c) => c.check(),
        Command::Rules(c) => c.check(),
        Command::WorldEdit(c) => c.check(),
        Command::Job(c) => c.check(),
        _ => Ok(()),
    }
}

/// Checks the command and queues it.
///
/// # Errors
/// Why it cannot be done.
pub(super) fn request(owner: &str, command: &Command, deterministic: bool) -> Result<(), String> {
    check(command)?;
    supported(command)?;
    if deterministic && is_live_only(command) {
        // Refused, not dropped as done: the mod's log says why a deterministic run did not carry it out.
        return Err(support::LIVE_ONLY.to_owned());
    }
    if needs_city(command) && ctx().try_city().is_none() {
        return Err(support::NEEDS_CITY.to_owned());
    }
    PENDING.with_borrow_mut(|pending| {
        if pending.len() >= MAX_PENDING {
            return Err(format!("{MAX_PENDING} commands are already waiting"));
        }
        pending.push(Pending { owner: owner.to_owned(), command: command.clone() });
        Ok(())
    })
}

/// `Query::PlacedObjects` of one mod: empty for a request that made nothing (yet).
pub(super) fn placed_objects(owner: &str, request: u32) -> QueryReply {
    let Some(city) = ctx().try_city() else { return QueryReply::Unsupported };
    let serial = city.get_city_serial_number();
    PLACED.with_borrow(|placed| {
        let objects = (placed.city == serial).then(|| placed.objects.get(&(owner.to_owned(), request))).flatten();
        QueryReply::Objects(objects.cloned().unwrap_or_default())
    })
}

fn remember(city: i32, owner: &str, request: u32, object: ObjRef) {
    PLACED.with_borrow_mut(|placed| {
        if placed.city != city || placed.objects.len() >= MAX_REQUESTS {
            placed.objects.clear();
            placed.city = city;
        }
        let objects = placed.objects.entry((owner.to_owned(), request)).or_default();
        if objects.len() < MAX_ITEMS {
            objects.push(object);
        }
    });
}

/// Carries the queued commands out, in order. Call outside any mod call. The commands a mod brackets with
/// `BeginBulk` / `EndBulk` are carried out together with the game's rebuilds deferred ([`bulk::deferred`]).
pub(super) fn drain() {
    if DRAINING.replace(true) {
        return;
    }
    let queue = PENDING.with_borrow_mut(std::mem::take);
    for run in bulk::runs(queue, |p| (p.owner.as_str(), &p.command)) {
        match run {
            bulk::Run::One(pending) => carry_out_logged(&pending),
            bulk::Run::Bracket(held) => bulk::deferred(|| founding_first(held).iter().for_each(carry_out_logged)),
        }
    }
    DRAINING.set(false);
}

/// The commands of one bracket in the order they are carried out: a bracket founds its city before it builds. Every
/// `FoundCity` goes first and the other commands keep their order, so the lots, zones and networks a mod queues in the
/// same bracket land in the city it founds (a lot is refused in a city that is not founded).
fn founding_first(held: Vec<Pending>) -> Vec<Pending> {
    let founds = |p: &Pending| matches!(p.command, Command::WorldEdit(WorldEditCommand::FoundCity { .. }));
    let (mut founding, building): (Vec<Pending>, Vec<Pending>) = held.into_iter().partition(founds);
    founding.extend(building);
    founding
}

/// Carries one queued command out; a refusal goes to the log, and one whose text names a reason (such as a city
/// already founded) also comes back to its sender as a refused `CommandReceipt`.
fn carry_out_logged(Pending { owner, command }: &Pending) {
    if let Err(why) = carry_out(owner, command) {
        if let Some(reason) = avenue_mod_api::ReceiptReason::of_refusal(&why) {
            av_mods::site::command_refused(owner, command, reason);
        }
        crate::log_line!("[mods] {owner}: the command was not carried out: {why}");
    }
    grids::invalidate();
}

/// Drops the queued commands of a city that is gone. Opening a city is the one command that needs none.
pub(super) fn discard_city_commands() {
    PENDING.with_borrow_mut(|pending| {
        pending.retain(|p| matches!(p.command, Command::Region(RegionCommand::OpenCity { .. })));
    });
}

fn carry_out(owner: &str, command: &Command) -> Result<(), String> {
    match command {
        Command::Env(env) => environment(env),
        Command::Cheat(CheatCommand::Execute { line }) => cheat(line),
        Command::Economy(economy) => spend(owner, economy),
        Command::Tool(tool) => hold(tool),
        Command::Lots(lots) => lot_command(owner, lots),
        Command::Network(NetworkCommand::Drag { kind, from, to }) => {
            build::drag_network(*kind, *from, *to);
            Ok(())
        }
        Command::Storage(StorageCommand::RequestAutoSave) => {
            super::save::request(owner, framework::clock::deterministic());
            Ok(())
        }
        Command::Terrain(terrain) => reshape(terrain),
        Command::Region(RegionCommand::OpenCity { tile }) => open_city(*tile),
        Command::Rules(rules) => super::rules::apply_rule_command(owner, rules),
        Command::WorldEdit(WorldEditCommand::BeginBulk | WorldEditCommand::EndBulk) => Ok(()),
        Command::WorldEdit(WorldEditCommand::FoundCity { name, funds, date }) => found_city(name, *funds, *date),
        other => supported(other).map_err(str::to_owned),
    }
}

fn open_city_now() -> Result<Rc<dyn CityInterface>, String> {
    ctx().try_city().ok_or_else(|| "no city is open".to_owned())
}

/// Whether the support table marks the command as acting on the open city only, so it is refused where no city is
/// open with the table's reason.
fn needs_city(command: &Command) -> bool {
    support::command_support(command).1.why() == Some(support::NEEDS_CITY)
}

/// The open city of a command that [`needs_city`]; refused with the table's reason when there is none.
fn city_for_command() -> Result<Rc<dyn CityInterface>, String> {
    ctx().try_city().ok_or_else(|| support::NEEDS_CITY.to_owned())
}

/// The simulator's date object of `city`, which the game reads its date from.
fn sim_date(city: &Rc<dyn CityInterface>) -> Result<Rc<dyn DateInterface>, String> {
    city.get_simulator().ok_or("no simulator")?.get_sim_date().ok_or_else(|| "no date".to_owned())
}

/// Founds the open, unfounded city as the game's founding dialog does: the name (marked as the player's own) and, when
/// `date` is a day of the calendar (day number above 0), the date; then it is established, and then it gets the
/// starting funds (the establishment itself gives the difficulty's funds, which these replace).
/// The open tile's region record gets the same name and is marked founded, since the region view and a reopen read
/// that record (a save writes it as it is). Everything is checked before anything changes, so a refusal leaves the
/// city and its record as they were.
fn found_city(name: &str, funds: Money, date: Date) -> Result<(), String> {
    let city = city_for_command()?;
    if city.get_established() {
        return Err(avenue_mod_api::ALREADY_FOUNDED.to_owned());
    }
    let budget = city.get_budget_simulator().ok_or("no budget")?;
    let day = if date.day_number == 0 { None } else { Some(sim_date(&city)?) };
    let name = EngineString::from_str(name);
    city.set_city_name(&name);
    city.set_city_name_changed(true);
    if let Some(day) = day {
        day.set_4(date.day_number);
    }
    city.set_established(true);
    // After the founding: the game's own founding starts the city with its difficulty's funds.
    budget.set_total_funds(funds.0);
    if let Some(record) = ctx().try_sc4().and_then(|app| app.get_regional_city()) {
        record.set_city_name(&name);
        record.set_established(true);
    }
    Ok(())
}

/// Sets budget line `line`'s year to date to the sum of `values` (`EconomyCommand::SetYearToDate`).
fn set_year_to_date_on(budget: &BudgetSimulator, line: u32, values: &[Money]) -> Result<(), String> {
    let values: Vec<i64> = values.iter().map(|value| value.0).collect();
    if budget.set_year_to_date(line, &values) {
        Ok(())
    } else {
        Err(format!("budget line {line:#x} has no year to date"))
    }
}

/// [`set_year_to_date_on`] on the open city's budget.
fn year_to_date(line: u32, values: &[Money]) -> Result<(), String> {
    let budget = city_for_command()?.get_budget_simulator().ok_or("no budget")?;
    let budget = budget.role::<BudgetSimulator>().ok_or("no budget")?;
    set_year_to_date_on(&budget, line, values)
}

/// Sets a cap relief on the open city's demand simulator through `set`: the simulator keeps it until the city closes
/// and never saves it.
fn cap_relief(set: impl FnOnce(&DemandSimulator)) -> Result<(), String> {
    let demand = city_for_command()?.get_demand_simulator().ok_or("no demand simulator")?;
    let demand = demand.role::<DemandSimulator>().ok_or("no demand simulator")?;
    set(&demand);
    Ok(())
}

fn environment(command: &EnvCommand) -> Result<(), String> {
    let city = open_city_now()?;
    match *command {
        EnvCommand::SetSimSpeed(speed) => {
            let simulator = city.get_simulator().ok_or("no simulator")?;
            if !simulator.set_sim_speed(i32::from(speed)) {
                return Err(format!("the speed {speed} was refused"));
            }
        }
        EnvCommand::SetPaused(paused) => {
            let simulator = city.get_simulator().ok_or("no simulator")?;
            // Pauses are counted, so only a change is passed on.
            if paused != simulator.is_paused() {
                if paused { simulator.pause() } else { simulator.resume() }
            }
        }
        EnvCommand::SetTimeOfDay { hour } => {
            let clock = city.get24_hour_clock().ok_or("no clock")?;
            let (hours, minutes) = split_hour(hour);
            clock.set_hour(hours);
            clock.set_minute(minutes);
        }
        EnvCommand::SetDate { year, month, day } => {
            let date = sim_date(&city)?;
            let day_number = JulianDate::to_jday(u32::from(month), u32::from(day), year);
            if day_number == 0 {
                return Err(format!("{year}-{month:02}-{day:02} is not a date"));
            }
            date.set_4(day_number);
        }
        // One day of time passage, as the clock runs it at midnight (it may skip the day while agents still run).
        EnvCommand::StepTimePassage => {
            av_ui::simulator::Simulator::current().ok_or("no simulator")?.simulate_time_passage();
        }
    }
    Ok(())
}

/// The whole hour and the minute of an hour of the day.
fn split_hour(hour: f32) -> (u32, u32) {
    let minutes = (hour.clamp(0.0, 24.0) * 60.0).trunc_sat::<u32>().min(24 * 60 - 1);
    (minutes / 60, minutes % 60)
}

/// Runs a cheat line as the cheat box does: a mod's own cheat first, then the game's codes, then its commands.
fn cheat(line: &str) -> Result<(), String> {
    if av_mods::site::with_session(|mods, world, out| mods.cheat_code(world, line, out)) == Some(true) {
        return Ok(());
    }
    let codes = ctx().try_ccm().ok_or("the game takes no cheats now")?;
    let mut id = 0;
    codes.do_default_cheat_code_processing(line, &mut id);
    if id == 0 {
        let length = u32::try_from(line.len()).map_err(|_| "the line is too long")?;
        if ctx().command_server().execute_command(line, length, None) == 2 {
            return Err(format!("\"{line}\" is no cheat or command"));
        }
    }
    Ok(())
}

fn spend(owner: &str, command: &EconomyCommand) -> Result<(), String> {
    match *command {
        EconomyCommand::Deposit(_)
        | EconomyCommand::Withdraw(_)
        | EconomyCommand::SetTaxRate { .. }
        | EconomyCommand::SetFunding { .. }
        | EconomyCommand::SetOrdinance { .. }
        | EconomyCommand::SetLineItemFullExpenses { .. }
        | EconomyCommand::RemoveLineItem { .. } => super::economy_now(command)?,
        // Legacy (old guests): the I-HT cap, the only demand this command reaches.
        EconomyCommand::SetTransientCapRelief { building_type, amount } => {
            cap_relief(|demand| demand.set_transient_cap_relief(building_type.0, amount))?;
        }
        EconomyCommand::SetDemandCapRelief { demand: id, building_type, amount } => {
            cap_relief(|demand| demand.set_demand_cap_relief(id, building_type.0, amount))?;
        }
        EconomyCommand::SetYearToDate { line, ref values } => year_to_date(line, values)?,
        // Queued in the open city's budget for its next monthly pass, under the posting mod's name.
        EconomyCommand::PostLedger { ref transaction } => {
            let budget = city_for_command()?.get_budget_simulator().ok_or("no budget")?;
            budget.role::<BudgetSimulator>().ok_or("no budget")?.post_ledger(owner, transaction)?;
        }
        EconomyCommand::IssueBond { amount } => {
            let budget = open_city_now()?.get_budget_simulator().ok_or("no budget")?;
            let limit = budget.get_current_bond_limit();
            let value = u32::try_from(amount.0).ok().filter(|_| amount.0 <= limit);
            let value = value.ok_or_else(|| format!("a bond of {} is over the limit of {limit}", amount.0))?;
            if !budget.issue_bond(value) {
                return Err("the bond was refused".to_owned());
            }
        }
    }
    Ok(())
}

/// The catalogue id of the tool that lays a network, or a puzzle piece of one.
fn network_tool_id(network: u8, puzzle_piece: Option<u32>) -> Option<u32> {
    match puzzle_piece {
        None => NETWORK_TOOLS.iter().find(|(_, t)| *t == u32::from(network)).map(|(id, _)| *id),
        Some(piece) if piece <= 0xffff => Some(NETWORK_INTX_MASK_VALUE | piece),
        Some(piece) if piece & 0xffff_0000 == NETWORK_INTX_MASK_VALUE => Some(piece),
        Some(_) => None,
    }
}

fn view() -> Result<Rc<dyn View3DWinInterface>, String> {
    ctx().try_view3d().ok_or_else(|| "there is no city view".to_owned())
}

fn established() -> Result<Rc<dyn CityInterface>, String> {
    let city = open_city_now()?;
    if !city.get_established() {
        return Err("the city is not established".to_owned());
    }
    Ok(city)
}

fn lot_configuration_exists(city: &Rc<dyn CityInterface>, id: u32) -> Result<(), String> {
    let known = city.get_lot_configuration_manager().and_then(|m| m.get_lot_configuration(id));
    if id == 0 || known.is_none() {
        return Err(format!("there is no lot {id:#010x}"));
    }
    Ok(())
}

fn hold(command: &ToolCommand) -> Result<(), String> {
    let view = view()?;
    let ToolCommand::Arm(tool) = command else {
        view.remove_all_view_input_controls(false);
        return Ok(());
    };
    let control: Rc<dyn ViewInputControlInterface> = match *tool {
        ToolRef::Query => ViewInputControlQuery::new_rc(0, 50),
        ToolRef::Bulldoze => ViewInputControlDemolish::new().into_rc(),
        ref catalogued => {
            let (command, id) = match *catalogued {
                ToolRef::PlopLot { lot } => {
                    lot_configuration_exists(&established()?, lot.0)?;
                    (CAT_LOT, lot.0)
                }
                ToolRef::Network { kind, puzzle_piece } => {
                    established()?;
                    let id = network_tool_id(kind.index(), puzzle_piece);
                    (CAT_NETWORK, id.ok_or_else(|| format!("there is no {} tool for the piece", kind.name()))?)
                }
                ToolRef::Zone { zone } => {
                    established()?;
                    (CAT_ZONE, u32::from(zone.index()))
                }
                ToolRef::Flora { flora } => {
                    flora_type(&open_city_now()?, flora)?;
                    (CAT_FLORA, flora.instance_id)
                }
                _ => return Err("unsupported".to_owned()),
            };
            let window = view.role::<View3DWin>().ok_or("there is no city view")?;
            window.invoke_catalog_item_command(command, id, false);
            return Ok(());
        }
    };
    view.set_current_view_input_control(Some(&control), StackOperation(2));
    Ok(())
}

fn flora_type(city: &Rc<dyn CityInterface>, flora: Tgi) -> Result<u32, String> {
    let known = city.get_flora_simulator().and_then(|s| s.get_static_flora_data(flora.instance_id));
    known.map(|_| flora.instance_id).ok_or_else(|| format!("there is no flora {:#010x}", flora.instance_id))
}

/// A point of the city's ground at (x, z) in world metres.
fn ground(city: &Rc<dyn CityInterface>, x: f32, z: f32) -> Result<[f32; 3], String> {
    if !city.location_is_in_bounds(x, z) {
        return Err(format!("({x}, {z}) is outside the city"));
    }
    let terrain = city.get_terrain().ok_or("no terrain")?;
    Ok([x, terrain.get_altitude(x, z), z])
}

fn lot_command(owner: &str, command: &LotCommand) -> Result<(), String> {
    let city = open_city_now()?;
    let serial = city.get_city_serial_number();
    match command {
        LotCommand::PlaceProp { request, prop, position, rotation } => {
            if !city.location_is_in_bounds(position[0], position[2]) {
                return Err("the prop is outside the city".to_owned());
            }
            let props = city.get_prop_manager().ok_or("no prop manager")?;
            let kind = prop.instance_id;
            let mut made = None;
            if !props.is_prop_type_valid(kind) || !props.create_prop(kind, &mut made) {
                return Err(format!("there is no prop {kind:#010x}"));
            }
            let made = made.ok_or("the prop was not made")?;
            let occupant = made.as_occupant().ok_or("the prop was not made")?;
            occupant.set_position(position);
            made.set_orientation(i32::from(*rotation & 3));
            if !props.add_city_prop_occupant(Some(&occupant)) {
                return Err("the prop cannot stand there".to_owned());
            }
            remember(serial, owner, *request, catalog::occupant_ref(serial, &occupant));
        }
        LotCommand::PlaceFlora { request, flora, position } => {
            let kind = flora_type(&city, *flora)?;
            let simulator = city.get_flora_simulator().ok_or("no flora simulator")?;
            let budget = city.get_budget_simulator().ok_or("no budget")?;
            let cost = simulator.get_static_flora_data(kind).map_or(0, |d| d.property_value);
            if budget.get_total_funds() < cost {
                return Err(format!("the city cannot pay {cost}"));
            }
            let mut point = ground(&city, position[0], position[1])?;
            let made = simulator.add_new_flora_occupant_at(kind, &mut point, false);
            let made = made.ok_or("the flora cannot grow there")?;
            budget.withdraw_funds(cost);
            if let Some(aura) = city.get_aura_simulator() {
                aura.add_transient_effect_kind(point[0], point[2], AuraSimulator_TransientAuraEffect(1));
            }
            remember(serial, owner, *request, catalog::occupant_ref(serial, &made));
        }
        LotCommand::PlopLot { request, lot, cell, facing } => {
            let made = plop(lot.0, *cell, *facing as i32)?;
            remember(serial, owner, *request, made);
        }
        LotCommand::Bulldoze { rect, kinds } => bulldoze(&city, *rect, *kinds)?,
        LotCommand::RemoveOccupant { object } => {
            let occupant = catalog::occupant_of(serial, *object).ok_or("the object is gone")?;
            remove(&city, &occupant)?;
        }
        LotCommand::SetHistorical { cell, historical } => {
            let lot = city.get_lot_manager().and_then(|m| m.get_lot(cell.x, cell.z, false));
            lot.ok_or_else(|| format!("no lot on ({}, {})", cell.x, cell.z))?.set_historical(*historical);
        }
        LotCommand::SetZone { cell_x, cell_z, zone, historical } => {
            lots::set_zone(CellXZ { x: *cell_x, z: *cell_z }, *zone, *historical)?;
        }
        LotCommand::PlaceZoneCells { zone, cells, auto_streets } => {
            build::place_zone_cells(*zone, cells, *auto_streets)
        }
        LotCommand::SetActiveStyles { styles, one_at_a_time } => {
            if styles.is_empty() {
                return Err("at least one style must stay active".to_owned());
            }
            let developer = city.get_tract_developer().ok_or("no tract developer")?;
            developer.use_all_styles_at_once(!one_at_a_time);
            developer.set_active_styles(styles);
        }
    }
    Ok(())
}

/// Places a lot with the game's lot tool, centred on `cell`, as a click with it there does.
fn plop(lot: u32, cell: CellXZ, facing: i32) -> Result<ObjRef, String> {
    let city = established()?;
    lot_configuration_exists(&city, lot)?;
    let view = view()?;
    let budget = city.get_budget_simulator().ok_or("no budget")?;
    let metres = |c: i32| (c.to_f32_lossy() + 0.5) * CELL_METRES;
    let [x, y, z] = ground(&city, metres(cell.x), metres(cell.z))?;
    let position = Vector3 { x, y, z };

    let tool = ViewInputControlPlaceLot::new_rc(0, lot, 0, false);
    let control: Rc<dyn ViewInputControlInterface> = tool.clone();
    // Pushed over whatever the player holds, and taken off again below.
    view.set_current_view_input_control(Some(&control), StackOperation(0));
    let mut rect = GridRect::<i32>::default();
    let (mut fits, mut cost, mut reason, mut message) = (false, 0i64, 0i32, EngineString::new());
    let placed = if !tool.can_place_lot(&position, facing, &mut rect, &mut fits, &mut cost, &mut reason, &mut message) {
        Err(format!("the lot cannot be placed there: {}", message.as_str()))
    } else if budget.get_total_funds() < cost {
        Err(format!("the city cannot pay {cost}"))
    } else if !tool.place_lot(&position, facing, true, &mut rect) {
        Err("the lot was not placed".to_owned())
    } else {
        city.get_lot_manager()
            .and_then(|m| m.get_lot(rect.x1, rect.y1, false))
            .map(|made| ObjRef::from_raw(made.creation_serial()))
            .ok_or_else(|| "the placed lot was not found".to_owned())
    };
    view.remove_current_view_input_control(false);
    placed
}

/// Charges what the bulldozer's pricing pass (`price`, which fills in the cost) asks, from the city's funds, as the
/// bulldozer charges it before it demolishes.
///
/// # Errors
/// The pricing pass refuses: nothing is charged.
fn pay_demolition(city: &Rc<dyn CityInterface>, price: impl FnOnce(&mut i64) -> bool) -> Result<i64, String> {
    let mut cost = 0i64;
    if !price(&mut cost) {
        return Err("it cannot be demolished".to_owned());
    }
    let budget = city.get_budget_simulator().ok_or("no budget")?;
    budget.set_total_funds(budget.get_total_funds().wrapping_sub(cost));
    Ok(cost)
}

/// Demolishes one occupant, charged as the bulldozer charges it.
fn remove(city: &Rc<dyn CityInterface>, occupant: &Rc<dyn av_iface::OccupantInterface>) -> Result<(), String> {
    let done = if catalog::kind_of(&**occupant) == OccupantKind::Prop {
        city.get_prop_manager().is_some_and(|p| p.remove_prop_a(Some(occupant)))
    } else {
        let demolition = city.get_demolition_utility().ok_or("no bulldozer")?;
        let privilege = Demolition_PrivilegeType(1);
        let mut cost = pay_demolition(city, |cost| {
            demolition.demolish_occupant(false, Some(occupant), privilege, 1, Some(cost), false, None)
        })?;
        demolition.demolish_occupant(true, Some(occupant), privilege, 1, Some(&mut cost), false, None)
    };
    if done { Ok(()) } else { Err("it cannot be demolished".to_owned()) }
}

/// Every cell of a rectangle.
fn cells_of(rect: CellRect) -> Vec<CellXZ> {
    (rect.z0..=rect.z1).flat_map(|z| (rect.x0..=rect.x1).map(move |x| CellXZ { x, z })).collect()
}

fn bulldoze(city: &Rc<dyn CityInterface>, rect: CellRect, kinds: OccupantKinds) -> Result<(), String> {
    let rect = catalog::clip(rect, (city.cell_count_x(), city.cell_count_z())).ok_or("outside the city")?;
    if kinds == OccupantKinds::ALL {
        // Everything: exactly the bulldozer's drag over the rectangle.
        let demolition = city.get_demolition_utility().ok_or("no bulldozer")?;
        let region = build::zone_region(&cells_of(rect)).ok_or("the rectangle is too large")?;
        let privilege = Demolition_PrivilegeType(1);
        let price = |cost: &mut i64| {
            demolition.demolish_region(false, &region, privilege, 1, false, None, Some(cost), None, None, 0, 0)
        };
        let mut cost = pay_demolition(city, price).map_err(|_| "the bulldozer refused the area".to_owned())?;
        let done =
            demolition.demolish_region(true, &region, privilege, 1, false, None, Some(&mut cost), None, None, 0, 0);
        return if done { Ok(()) } else { Err("the bulldozer refused the area".to_owned()) };
    }
    let found = catalog::occupants(city, rect, kinds).ok_or("no occupant manager")?;
    let refused = found.iter().filter(|o| remove(city, o).is_err()).count();
    if refused == 0 { Ok(()) } else { Err(format!("{refused} of {} could not be demolished", found.len())) }
}

/// The vertices a terrain command sets: the first vertex, the width, and the heights row by row.
fn vertex_block(command: &TerrainCommand) -> Option<(CellXZ, i32, Vec<f32>)> {
    match command {
        TerrainCommand::SetAltitudes { origin, width, heights, .. } => {
            Some((*origin, i32::from(*width), heights.clone()))
        }
        TerrainCommand::Flatten { rect, height } => {
            // A rectangle of n cells has n + 1 vertices a side.
            let width = rect.x1.checked_sub(rect.x0)?.checked_add(2)?;
            let depth = rect.z1.checked_sub(rect.z0)?.checked_add(2)?;
            let count = usize::try_from(width).ok()?.checked_mul(usize::try_from(depth).ok()?)?;
            (count <= 257 * 257).then(|| (CellXZ { x: rect.x0, z: rect.z0 }, width, vec![*height; count]))
        }
        _ => None,
    }
}

/// The cells touching a `width × depth` block of vertices, or why the block does not fit a city of `cells`.
fn touched_cells(origin: CellXZ, width: i32, depth: i32, cells: (i32, i32)) -> Result<CellRect, String> {
    let fits = |first: i32, count: i32, last: i32| {
        first >= 0 && count > 0 && first.checked_add(count - 1).is_some_and(|end| end <= last)
    };
    if !fits(origin.x, width, cells.0) || !fits(origin.z, depth, cells.1) {
        return Err("the vertices leave the city".to_owned());
    }
    Ok(CellRect {
        x0: (origin.x - 1).max(0),
        z0: (origin.z - 1).max(0),
        x1: (origin.x + width - 1).min(cells.0 - 1),
        z1: (origin.z + depth - 1).min(cells.1 - 1),
    })
}

fn reshape(command: &TerrainCommand) -> Result<(), String> {
    let city = open_city_now()?;
    let terrain = city.get_terrain().ok_or("no terrain")?;
    let (origin, width, heights) = vertex_block(command).ok_or("the block is too large")?;
    let depth = i32::try_from(heights.len()).map_err(|_| "the block is too large")? / width.max(1);
    let cells = touched_cells(origin, width, depth, (city.cell_count_x(), city.cell_count_z()))?;
    // What stands on the ground would be left floating or buried.
    let lots = city.get_lot_manager();
    let network = city.get_traffic_network();
    let built = cells_of(cells).into_iter().any(|c| {
        lots.as_ref().is_some_and(|l| l.get_lot(c.x, c.z, false).is_some())
            || network.as_ref().is_some_and(|n| n.safe_get_tile_info_at_cell(c.x, c.z).is_some())
    });
    if built {
        return Err("a lot or a network stands on that ground".to_owned());
    }
    let (low, high) = (terrain.min_allowed_height(), terrain.max_allowed_height());
    for (z, row) in (origin.z..).zip(heights.chunks(usize::try_from(width).map_err(|_| "no width")?)) {
        for (x, height) in (origin.x..).zip(row) {
            terrain.set_altitude_at_vertex(x, z, height.max(low).min(high));
        }
    }
    let dirty = GridRect { x1: cells.x0, y1: cells.z0, x2: cells.x1, y2: cells.z1 };
    terrain.redisplay_terrain_rect(true, true, &dirty, 0);
    Ok(())
}

/// Opens an established city of the region. Only from the region view: leaving an open city is the player's choice,
/// who is asked about unsaved changes.
fn open_city(tile: [u32; 2]) -> Result<(), String> {
    if ctx().try_city().is_some() {
        return Err("a city is open; the player has to leave it first".to_owned());
    }
    let app = ctx().try_sc4().ok_or("no game")?;
    let region = app.get_region().ok_or("no region is open")?;
    let coordinate = |v: u32| i32::try_from(v).map_err(|_| "there is no such tile".to_owned());
    let city = region.get_city(coordinate(tile[0])?, coordinate(tile[1])?);
    let city = city.ok_or_else(|| format!("no city at ({}, {})", tile[0], tile[1]))?;
    let mut path = EngineString::new();
    city.get_city_save_file_path(&mut path);
    if path.as_str().is_empty() {
        return Err("the city was never saved".to_owned());
    }
    if !app.load_city(&path, &mut Some(city)) {
        return Err(format!("{} could not be loaded", path.as_str()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use av_iface::{
        BudgetSimulatorInterface, DemandInterface, DemandSimulatorInterface, FakeCityInterface, FakeSimulatorInterface,
        LotConfigurationManagerInterface, SimulatorInterface,
    };
    use av_lib::demand::Demand;
    use av_sim::budget_simulator::{BudgetSimulator, HISTORY_MONTHLY_EXPENSE, HISTORY_MONTHLY_INCOME};
    use av_sim::demand_simulator::{DEMAND_IHT_CAP, DemandSimulator};
    use avenue_mod_api::{
        AudioCommand, BuildingTypeId, Date, Edge, LotConfigId, Money, NetworkKind, ResourceCommand, SoundScope,
        TerrainBrush, ZoneKind,
    };
    use framework::date::{DateInterface, SharedDate};

    use super::*;

    fn queued() -> Vec<Command> {
        PENDING.with_borrow(|p| p.iter().map(|p| p.command.clone()).collect())
    }

    fn clear() {
        PENDING.with_borrow_mut(Vec::clear);
    }

    #[test]
    fn a_command_waits_for_the_drain() {
        clear();
        let commands = [
            Command::Env(EnvCommand::SetPaused(true)),
            Command::Cheat(CheatCommand::Execute { line: "weaknesspays".to_owned() }),
            Command::Tool(ToolCommand::Disarm),
            Command::Economy(EconomyCommand::IssueBond { amount: Money(5000) }),
            Command::Lots(LotCommand::SetActiveStyles { styles: vec![0x2000], one_at_a_time: true }),
        ];
        for command in &commands {
            assert_eq!(request("mod", command, false), Ok(()));
        }
        assert_eq!(queued(), commands);
        // With no city and no game each is dropped with a note, not carried out and not a panic.
        drain();
        assert!(queued().is_empty());
    }

    /// Behaviour: a deterministic run queues no command of live play, and refuses each one with the support table's
    /// reason instead of answering `Ok`. Why: a mod told `Ok` believes the game paused, armed a tool or opened a city.
    #[test]
    fn a_deterministic_run_takes_no_command_that_changes_how_it_is_played() {
        clear();
        for command in [
            Command::Env(EnvCommand::SetSimSpeed(3)),
            Command::Tool(ToolCommand::Arm(ToolRef::Bulldoze)),
            Command::Region(RegionCommand::OpenCity { tile: [0, 0] }),
            Command::Storage(StorageCommand::RequestAutoSave),
        ] {
            assert_eq!(request("mod", &command, true), Err(support::LIVE_ONLY.to_owned()), "{command:?}");
            assert_eq!(support::command_support(&command).1.why(), Some(support::LIVE_ONLY), "{command:?}");
        }
        assert!(queued().is_empty());
        let bond = Command::Economy(EconomyCommand::IssueBond { amount: Money(1) });
        assert_eq!(request("mod", &bond, true), Ok(()));
        assert_eq!(queued(), [bond]);
        clear();
    }

    #[test]
    fn what_the_game_cannot_do_is_refused_at_once() {
        clear();
        let tgi = Tgi { type_id: 1, group_id: 2, instance_id: 3 };
        for command in [
            Command::Region(RegionCommand::RefreshThumbnail),
            Command::Tool(ToolCommand::Arm(ToolRef::Prop { prop: tgi })),
            Command::Terrain(TerrainCommand::ApplyBrush {
                brush: TerrainBrush::Raise,
                center: [0.0, 0.0],
                radius: 1.0,
                strength: 0.5,
            }),
            Command::Resources(ResourceCommand::RegisterOrdinance { exemplar: tgi }),
            Command::Audio(AudioCommand::SuppressSounds { ids: Vec::new(), scope: SoundScope::Zoning }),
        ] {
            let why = request("mod", &command, false).expect_err("refused");
            assert!(why.starts_with("unsupported"), "{why}");
        }
        assert!(queued().is_empty());
    }

    #[test]
    fn heights_that_are_not_numbers_or_do_not_match_are_refused() {
        clear();
        let heights = |heights| {
            Command::Terrain(TerrainCommand::SetAltitudes {
                origin: CellXZ { x: 0, z: 0 },
                width: 2,
                height: 1,
                heights,
            })
        };
        assert!(request("mod", &heights(vec![1.0, f32::NAN]), false).is_err());
        assert!(request("mod", &heights(vec![1.0]), false).is_err());
        assert!(queued().is_empty());
        assert_eq!(request("mod", &heights(vec![1.0, 2.0]), false), Ok(()));
        clear();
    }

    #[test]
    fn vertex_blocks_stay_inside_the_city() {
        let at = |x, z| CellXZ { x, z };
        // A 64-cell city has 65 vertices a side.
        assert_eq!(touched_cells(at(0, 0), 65, 65, (64, 64)), Ok(CellRect { x0: 0, z0: 0, x1: 63, z1: 63 }));
        assert_eq!(touched_cells(at(10, 10), 1, 1, (64, 64)), Ok(CellRect { x0: 9, z0: 9, x1: 10, z1: 10 }));
        for (origin, width) in [(at(64, 0), 2), (at(-1, 0), 1), (at(0, 0), 66)] {
            assert!(touched_cells(origin, width, 1, (64, 64)).is_err(), "{origin:?} {width}");
        }
        let flat = TerrainCommand::Flatten { rect: CellRect { x0: 1, z0: 2, x1: 2, z1: 2 }, height: 270.0 };
        assert_eq!(vertex_block(&flat), Some((at(1, 2), 3, vec![270.0; 6])));
    }

    #[test]
    fn only_opening_a_city_outlives_the_city() {
        clear();
        let open = Command::Region(RegionCommand::OpenCity { tile: [1, 2] });
        request("mod", &Command::Tool(ToolCommand::Disarm), false).expect("queued");
        request("mod", &open, false).expect("queued");
        discard_city_commands();
        assert_eq!(queued(), [open]);
        clear();
    }

    #[test]
    fn network_tools_are_found_by_kind_or_piece() {
        assert_eq!(network_tool_id(NetworkKind::Road.index(), None), Some(2_352_126_263));
        assert_eq!(network_tool_id(NetworkKind::Rail.index(), None), Some(41));
        assert_eq!(network_tool_id(0, Some(0x1234)), Some(NETWORK_INTX_MASK_VALUE | 0x1234));
        assert_eq!(network_tool_id(0, Some(NETWORK_INTX_MASK_VALUE | 7)), Some(NETWORK_INTX_MASK_VALUE | 7));
        assert_eq!(network_tool_id(0, Some(0x0001_0000)), None);
    }

    /// A clock whose date is a real one of the engine's.
    struct Clock {
        date: Rc<SharedDate>,
    }

    impl framework::Object for Clock {}

    impl FakeSimulatorInterface for Clock {
        fn get_sim_date(&self) -> Option<Rc<dyn DateInterface>> {
            Some(self.date.clone())
        }
        /// The demand simulator takes its agent off the clock when the city closes.
        fn remove_agent_by_target(&self, _target: Option<&framework::message2::TargetRef>) -> bool {
            true
        }
    }

    /// A city tile that is open but not founded yet, with the engine's own budget and demand simulators. It counts
    /// the lookups of a lot configuration: a lot placement makes one only once it is past the founding check.
    struct Town {
        established: Cell<bool>,
        name: RefCell<String>,
        name_changed: Cell<bool>,
        budget: Rc<BudgetSimulator>,
        demand: Rc<DemandSimulator>,
        clock: Rc<Clock>,
        lot_lookups: Cell<u32>,
    }

    impl framework::Object for Town {}

    impl FakeCityInterface for Town {
        fn get_city_serial_number(&self) -> i32 {
            7
        }
        fn get_established(&self) -> bool {
            self.established.get()
        }
        /// As the game founds a city: the city-established message makes the budget simulator start the city with
        /// its difficulty's starting funds.
        fn set_established(&self, established: bool) {
            if established && !self.established.get() {
                self.budget.set_total_funds(DIFFICULTY_STARTING_FUNDS);
            }
            self.established.set(established);
        }
        fn get_city_name(&self, out: &mut EngineString) {
            *out = EngineString::from_str(&self.name.borrow());
        }
        fn set_city_name(&self, name: &EngineString) {
            *self.name.borrow_mut() = name.as_str().to_owned();
        }
        fn get_city_name_changed(&self) -> bool {
            self.name_changed.get()
        }
        fn set_city_name_changed(&self, changed: bool) {
            self.name_changed.set(changed);
        }
        fn get_budget_simulator(&self) -> Option<Rc<dyn BudgetSimulatorInterface>> {
            Some(self.budget.clone())
        }
        fn get_demand_simulator(&self) -> Option<Rc<dyn DemandSimulatorInterface>> {
            Some(self.demand.clone())
        }
        fn get_simulator(&self) -> Option<Rc<dyn SimulatorInterface>> {
            Some(self.clock.clone())
        }
        fn get_lot_configuration_manager(&self) -> Option<Rc<dyn LotConfigurationManagerInterface>> {
            self.lot_lookups.set(self.lot_lookups.get() + 1);
            None
        }
    }

    /// The date the town starts on, as a day number.
    const FIRST_DAY: u32 = 2_451_545;

    /// An unfounded town opened as this thread's city; it is closed again when the guard drops.
    /// The starting funds the game's own founding gives a city (the difficulty's, from the budget exemplar).
    const DIFFICULTY_STARTING_FUNDS: i64 = 500_000;

    fn open_town() -> (Rc<Town>, impl Drop) {
        struct Close;
        impl Drop for Close {
            fn drop(&mut self) {
                ctx().set_city(None);
            }
        }
        let town = Rc::new(Town {
            established: Cell::new(false),
            name: RefCell::new("New City".to_owned()),
            name_changed: Cell::new(false),
            budget: BudgetSimulator::new(),
            demand: DemandSimulator::new(),
            clock: Rc::new(Clock { date: SharedDate::new_rc(FIRST_DAY) }),
            lot_lookups: Cell::new(0),
        });
        town.budget.set_total_funds(20_000);
        ctx().set_city(Some(town.clone() as Rc<dyn CityInterface>));
        (town, Close)
    }

    fn found(name: &str, funds: i64, day_number: u32) -> Command {
        let date = Date { day_number, day: 1, month: 0, year: 2010 };
        Command::WorldEdit(WorldEditCommand::FoundCity { name: name.to_owned(), funds: Money(funds), date })
    }

    fn plop_lot() -> Command {
        let cell = CellXZ { x: 4, z: 4 };
        Command::Lots(LotCommand::PlopLot { request: 1, lot: LotConfigId(0x6000_0001), cell, facing: Edge::South })
    }

    /// Behaviour: `SetYearToDate` sets the budget's year to date of the income or the expense line to the sum of the
    /// months it sends; another line is refused and changes nothing. Why: the budget window's year-end estimate adds
    /// the year to date, which a load leaves at 0.
    #[test]
    fn set_year_to_date_sets_the_budget_line() {
        let (town, _close) = open_town();
        let year_to_date = |line, values: &[i64]| {
            let values = values.iter().copied().map(Money).collect();
            carry_out("mod", &Command::Economy(EconomyCommand::SetYearToDate { line, values }))
        };
        assert_eq!(year_to_date(HISTORY_MONTHLY_INCOME, &[100, -1, 50]), Ok(()));
        assert_eq!(town.budget.get_ytd_income(), 149);
        assert_eq!(year_to_date(HISTORY_MONTHLY_EXPENSE, &[30, 12]), Ok(()));
        assert_eq!(town.budget.get_ytd_expenses(), 42);
        assert!(year_to_date(0x1234, &[5]).expect_err("no such line").contains("0x1234"));
        assert_eq!((town.budget.get_ytd_income(), town.budget.get_ytd_expenses()), (149, 42));
    }

    /// Behaviour: a balanced ledger transaction a mod sends is queued, and the drain hands it to the open city's
    /// budget under the mod's name for the next monthly pass; an unbalanced one is refused with the `Unbalanced`
    /// text and leaves the budget as it was. `Query::LedgerLines` answers the budget's lines by mod then line.
    /// Why: 6.1d: the ledger is namespaced per (mod, line) by the host, never by what the mod claims.
    #[test]
    fn a_ledger_transaction_reaches_the_city_budget_under_its_mod() {
        use avenue_mod_api::ledger::{LedgerAccount, LedgerEntry, LedgerLine, LedgerTransaction, UNBALANCED};
        clear();
        let (town, _close) = open_town();
        let post = |household: i64| {
            let entries = vec![
                LedgerEntry { account: LedgerAccount::CityFunds, amount: 1200 },
                LedgerEntry { account: LedgerAccount::Mod { name: "households".to_owned() }, amount: household },
            ];
            let transaction = LedgerTransaction { line: "housing_levy".to_owned(), entries };
            Command::Economy(EconomyCommand::PostLedger { transaction })
        };
        assert_eq!(request("housing", &post(-1200), true), Ok(()));
        assert!(town.budget.ledger.borrow().pending.is_empty(), "nothing moves before the drain");
        drain();
        let pending = town.budget.ledger.borrow().pending.clone();
        assert_eq!(pending, [("housing".to_owned(), "housing_levy".to_owned(), 1200)]);
        assert_eq!(request("housing", &post(-1000), true), Err(UNBALANCED.to_owned()));
        assert_eq!(carry_out("housing", &post(-1000)), Err(UNBALANCED.to_owned()));
        assert_eq!(town.budget.ledger.borrow().pending, pending);
        assert_eq!(town.budget.get_total_funds(), 20_000, "the money moves only at the monthly pass");

        town.budget.ledger.borrow_mut().year_to_date.insert(("housing".to_owned(), "housing_levy".to_owned()), 1200);
        let line = LedgerLine { owner: "housing".to_owned(), line: "housing_levy".to_owned(), year_to_date: 1200 };
        assert_eq!(
            super::super::query::answer(&avenue_mod_api::Query::LedgerLines, Date::default()),
            QueryReply::LedgerLines(vec![line])
        );
        clear();
    }

    /// Behaviour: a mod's cap relief raises the I-HT cap's supply by exactly its amount, an amount of 0 takes it
    /// back, and the relief ends with the city (it is never saved). Why: a mod relieves the cap for the buildings it
    /// counts, and a relief that outlived the city would raise the next city's cap for good.
    #[test]
    fn cap_relief_moves_the_iht_cap_supply_until_the_city_closes() {
        let (town, _close) = open_town();
        let cap = Demand::gzcom_create();
        cap.id.set(DEMAND_IHT_CAP);
        cap.supply_value.set(1000.0);
        town.demand.demands.borrow_mut().insert(DEMAND_IHT_CAP, cap.clone() as Rc<dyn DemandInterface>);
        let relief = |amount| {
            let command = EconomyCommand::SetTransientCapRelief { building_type: BuildingTypeId(0x0384_0000), amount };
            carry_out("mod", &Command::Economy(command))
        };
        assert_eq!(relief(150_000.0), Ok(()));
        assert_eq!(town.demand.demand_cap_relief(), [(DEMAND_IHT_CAP, 0x0384_0000, 150_000.0)]);
        assert_eq!(cap.query_supply_value(), 151_000.0);
        assert_eq!(relief(0.0), Ok(()));
        assert!(town.demand.demand_cap_relief().is_empty());
        assert_eq!(cap.query_supply_value(), 1000.0);

        assert_eq!(relief(500.0), Ok(()));
        town.demand.set_initialized(1);
        assert!(DemandSimulatorInterface::shutdown(&*town.demand));
        assert!(town.demand.demand_cap_relief().is_empty(), "closing the city ends the relief");
    }

    /// Behaviour: a demand-addressed cap relief moves the supply of exactly the demand it names: 300 on a second cap
    /// leaves the I-HT cap at 1000, 50 on the I-HT cap leaves the second cap at 2300, an old guest's relief still
    /// lands on the I-HT cap only, an amount of 0 takes one relief back, and a relief of a demand the city lacks
    /// moves nothing. Why: a guest names the demand it relieves (SCHEMA R1); the host picks no demand for it.
    #[test]
    fn demand_cap_relief_moves_only_the_named_demand() {
        const OTHER_CAP: u32 = 0x4c10;
        let (town, _close) = open_town();
        let caps = [(DEMAND_IHT_CAP, 1000.0), (OTHER_CAP, 2000.0)].map(|(id, supply)| {
            let cap = Demand::gzcom_create();
            cap.id.set(id);
            cap.supply_value.set(supply);
            town.demand.demands.borrow_mut().insert(id, cap.clone() as Rc<dyn DemandInterface>);
            cap
        });
        let supplies = || caps.each_ref().map(|cap| cap.query_supply_value());
        let relief = |demand, building_type, amount| {
            let command =
                EconomyCommand::SetDemandCapRelief { demand, building_type: BuildingTypeId(building_type), amount };
            carry_out("mod", &Command::Economy(command))
        };
        assert_eq!(relief(OTHER_CAP, 0x10, 300.0), Ok(()));
        assert_eq!(supplies(), [1000.0, 2300.0], "only the named demand moves");
        assert_eq!(relief(DEMAND_IHT_CAP, 0x10, 50.0), Ok(()));
        assert_eq!(supplies(), [1050.0, 2300.0]);
        let legacy = EconomyCommand::SetTransientCapRelief { building_type: BuildingTypeId(0x20), amount: 25.0 };
        assert_eq!(carry_out("mod", &Command::Economy(legacy)), Ok(()));
        assert_eq!(supplies(), [1075.0, 2300.0], "the old command keeps the I-HT cap");
        assert_eq!(relief(0x9999, 0x10, 40.0), Ok(()));
        assert_eq!(supplies(), [1075.0, 2300.0], "a demand the city lacks moves nothing");
        assert_eq!(relief(OTHER_CAP, 0x10, 0.0), Ok(()));
        assert_eq!(supplies(), [1075.0, 2000.0]);
        assert_eq!(
            town.demand.demand_cap_relief(),
            [(DEMAND_IHT_CAP, 0x10, 50.0), (DEMAND_IHT_CAP, 0x20, 25.0), (0x9999, 0x10, 40.0)]
        );
    }

    /// Behaviour: founding names the open tile, sets its funds and its date, and establishes it; the funds asked for
    /// win over the difficulty's starting funds the game's founding gives; a city that is founded already is refused
    /// and keeps its name and funds. Why: a converted city is written unfounded and the mod founds it once its plan is
    /// built, and a scenario founds its city with its own funds.
    #[test]
    fn found_city_founds_the_open_tile_once() {
        let (town, _close) = open_town();
        assert_eq!(carry_out("mod", &found("Mega", 75_000, FIRST_DAY + 400)), Ok(()));
        assert!(town.established.get());
        assert_eq!((town.name.borrow().as_str(), town.name_changed.get()), ("Mega", true));
        assert_eq!(town.budget.get_total_funds(), 75_000);
        assert_eq!(town.clock.date.day_number(), FIRST_DAY + 400);

        let again = carry_out("mod", &found("Other", 1, FIRST_DAY)).expect_err("founded already");
        assert!(again.contains("already founded"), "{again}");
        assert_eq!((town.name.borrow().as_str(), town.budget.get_total_funds()), ("Mega", 75_000));
        assert_eq!(town.clock.date.day_number(), FIRST_DAY + 400);
    }

    /// The region's record of the open tile: the name and the founded flag the region view lists and a save writes.
    #[derive(Default)]
    struct TileRecord {
        name: RefCell<String>,
        established: Cell<bool>,
    }

    impl framework::Object for TileRecord {}

    impl av_iface::FakeRegionalCityInterface for TileRecord {
        fn get_city_name(&self, out: &mut EngineString) {
            *out = EngineString::from_str(&self.name.borrow());
        }
        fn set_city_name(&self, name: &EngineString) {
            *self.name.borrow_mut() = name.as_str().to_owned();
        }
        fn get_established(&self) -> bool {
            self.established.get()
        }
        fn set_established(&self, established: bool) {
            self.established.set(established);
        }
    }

    /// A game whose region has `record` as the open tile's record.
    struct Game {
        record: Rc<TileRecord>,
    }

    impl framework::Object for Game {}

    impl av_iface::FakeApplicationInterface for Game {
        fn get_regional_city(&self) -> Option<Rc<dyn av_iface::RegionalCityInterface>> {
            Some(self.record.clone())
        }
    }

    /// Behaviour: founding also names the open tile's region record and marks it founded; a refused second founding
    /// leaves the record as it was. Why: the region view and the reopen read the record a save writes, so a city a
    /// mod founded would otherwise come back as an empty tile named after the launch.
    #[test]
    fn found_city_names_and_establishes_the_region_record() {
        let (town, _close) = open_town();
        let record = Rc::new(TileRecord::default());
        *record.name.borrow_mut() = "New City (3)".to_owned();
        ctx().set_app(Some(Rc::new(Game { record: record.clone() }) as Rc<dyn av_iface::ApplicationInterface>));
        let founded = carry_out("mod", &found("Isle", 50_000, 0));
        let again = carry_out("mod", &found("Other", 1, 0));
        ctx().set_app(None);
        assert_eq!(founded, Ok(()));
        assert!(again.is_err(), "founded already");
        assert!(town.established.get());
        assert_eq!((record.name.borrow().as_str(), record.established.get()), ("Isle", true));
    }

    /// Behaviour: a date of day 0 leaves the city's date as it is. Why: a plan with no date of its own sends the
    /// default date, which is no day of the calendar.
    #[test]
    fn found_city_without_a_date_keeps_the_city_date() {
        let (town, _close) = open_town();
        assert_eq!(carry_out("mod", &found("Mega", 0, 0)), Ok(()));
        assert!(town.established.get());
        assert_eq!(town.clock.date.day_number(), FIRST_DAY);
    }

    /// Behaviour: with no city open (the region view) the three city commands are refused at once with the support
    /// table's reason; with a city open they are queued. Why: the mod hears in its own call that the region has no
    /// budget, demand or tile to found, as the table tells its author.
    #[test]
    fn city_commands_need_an_open_city() {
        clear();
        let commands = [
            found("Mega", 1, FIRST_DAY),
            Command::Economy(EconomyCommand::SetYearToDate { line: HISTORY_MONTHLY_INCOME, values: vec![Money(1)] }),
            Command::Economy(EconomyCommand::SetTransientCapRelief { building_type: BuildingTypeId(1), amount: 1.0 }),
            Command::Economy(EconomyCommand::SetDemandCapRelief {
                demand: 0x4c10,
                building_type: BuildingTypeId(1),
                amount: 1.0,
            }),
        ];
        for command in &commands {
            assert_eq!(request("mod", command, false), Err(support::NEEDS_CITY.to_owned()), "{command:?}");
            assert_eq!(support::command_support(command).1.why(), Some(support::NEEDS_CITY), "{command:?}");
            assert_eq!(carry_out("mod", command), Err(support::NEEDS_CITY.to_owned()), "{command:?}");
        }
        assert!(queued().is_empty());
        let (_town, _close) = open_town();
        for command in &commands {
            assert_eq!(request("mod", command, true), Ok(()), "a deterministic run takes {command:?}");
        }
        assert_eq!(queued(), commands);
        clear();
    }

    /// Behaviour: inside one bracket the founding is carried out before the bracket's other edits, which keep their
    /// order. Why: a replay queues its lots before `FoundCity`, and a lot is refused in a city not founded yet.
    #[test]
    fn a_bracket_founds_before_it_builds() {
        let held = |commands: Vec<Command>| -> Vec<Pending> {
            commands.into_iter().map(|command| Pending { owner: "mod".to_owned(), command }).collect()
        };
        let zone = Command::Lots(LotCommand::PlaceZoneCells {
            zone: ZoneKind::ResidentialLow,
            cells: vec![CellXZ { x: 1, z: 1 }],
            auto_streets: false,
        });
        let queue = held(vec![
            Command::WorldEdit(WorldEditCommand::BeginBulk),
            plop_lot(),
            zone.clone(),
            found("Mega", 1, 0),
            Command::WorldEdit(WorldEditCommand::EndBulk),
        ]);
        let runs = bulk::runs(queue, |p| (p.owner.as_str(), &p.command));
        let [bulk::Run::Bracket(bracket)] = &runs[..] else { panic!("one bracket: {runs:?}") };
        let order: Vec<Command> = founding_first(bracket.clone()).into_iter().map(|p| p.command).collect();
        assert_eq!(order, [found("Mega", 1, 0), plop_lot(), zone]);
    }

    /// Behaviour: a replay bracket that queues a lot before `FoundCity` founds the city first, so the lot passes the
    /// founding check (it goes on to look its lot configuration up). Why: otherwise every lot of a converted city's
    /// plan is refused with "the city is not established".
    #[test]
    fn a_replay_bracket_places_its_lots_in_the_city_it_founds() {
        let _deterministic = framework::clock::deterministic_on_this_thread(true);
        clear();
        let (town, _close) = open_town();
        assert_eq!(carry_out("mod", &plop_lot()), Err("the city is not established".to_owned()));
        assert_eq!(town.lot_lookups.get(), 0);
        for command in [
            Command::WorldEdit(WorldEditCommand::BeginBulk),
            plop_lot(),
            found("Mega", 9_000, FIRST_DAY + 30),
            Command::WorldEdit(WorldEditCommand::EndBulk),
        ] {
            assert_eq!(request("mod", &command, true), Ok(()), "{command:?}");
        }
        drain();
        assert!(queued().is_empty());
        assert!(town.established.get());
        assert_eq!((town.name.borrow().as_str(), town.budget.get_total_funds()), ("Mega", 9_000));
        assert_eq!(town.lot_lookups.get(), 1, "the lot got past the founding check");
    }

    /// Behaviour: a second `FoundCity` drained in a city already founded comes back to its sender, once, as a refused
    /// receipt with the reason `AlreadyFounded`; the founding that worked gets none and the city keeps its name.
    /// Why: a conversion mod must learn that the tile it meant to found already was.
    #[test]
    fn a_second_founding_comes_back_as_an_already_founded_receipt() {
        let _turn = crate::mod_boot::decide_turn();
        clear();
        let dir = tempfile::tempdir().expect("a temp folder");
        super::super::save::tests::install(dir.path(), &["founder"]);
        let (town, _close) = open_town();
        for name in ["Mega", "Other"] {
            assert_eq!(request("founder", &found(name, 9_000, 0), false), Ok(()));
            drain();
        }
        let logs = super::super::save::tests::step_and_logs(&["founder"]);
        av_mods::site::uninstall();
        let op = avenue_mod_api::command_op(&found("x", 0, 0));
        let refused = format!("receipt 0 {op:#06x} 1 {}", avenue_mod_api::ReceiptReason::AlreadyFounded as u8);
        assert_eq!(logs, [vec![refused]]);
        assert_eq!(town.name.borrow().as_str(), "Mega");
    }

    #[test]
    fn the_time_of_day_is_split_into_hour_and_minute() {
        assert_eq!(split_hour(0.0), (0, 0));
        assert_eq!(split_hour(13.5), (13, 30));
        assert_eq!(split_hour(23.9999), (23, 59));
    }
}
