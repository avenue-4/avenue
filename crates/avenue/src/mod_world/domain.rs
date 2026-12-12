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
use av_view::view_input_control_demolish::ViewInputControlDemolish;
use av_view::view_input_control_place_lot::ViewInputControlPlaceLot;
use av_view::view_input_control_query::ViewInputControlQuery;
use av_view::view3_d_win::{
    CAT_FLORA, CAT_LOT, CAT_NETWORK, CAT_ZONE, NETWORK_INTX_MASK_VALUE, NETWORK_TOOLS, View3DWin,
};
use avenue_mod_api::query::MAX_ITEMS;
use avenue_mod_api::support;
use avenue_mod_api::{
    CellRect, CellXZ, CheatCommand, Command, EconomyCommand, EnvCommand, LotCommand, NetworkCommand, ObjRef,
    OccupantKind, OccupantKinds, QueryReply, RegionCommand, StorageCommand, TerrainCommand, Tgi, ToolCommand, ToolRef,
    WorldEditCommand,
};
use framework::EngineString;
use framework::cast::{FloatCast, ToFloat};
use framework::date::JulianDate;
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
        Command::Economy(EconomyCommand::SetTransientCapRelief { .. }) => Err(support::NO_CAP_RELIEF),
        Command::Economy(EconomyCommand::SetYearToDate { .. }) => Err(support::NO_YEAR_TO_DATE),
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
        Command::WorldEdit(WorldEditCommand::FoundCity { .. }) => Err(support::NO_FOUND_CITY),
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
            bulk::Run::Bracket(held) => bulk::deferred(|| held.iter().for_each(carry_out_logged)),
        }
    }
    DRAINING.set(false);
}

fn carry_out_logged(Pending { owner, command }: &Pending) {
    if let Err(why) = carry_out(owner, command) {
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
        Command::Economy(economy) => spend(economy),
        Command::Tool(tool) => hold(tool),
        Command::Lots(lots) => lot_command(owner, lots),
        Command::Network(NetworkCommand::Drag { kind, from, to }) => {
            build::drag_network(*kind, *from, *to);
            Ok(())
        }
        Command::Storage(StorageCommand::RequestAutoSave) => {
            super::save::request(framework::clock::deterministic());
            Ok(())
        }
        Command::Terrain(terrain) => reshape(terrain),
        Command::Region(RegionCommand::OpenCity { tile }) => open_city(*tile),
        Command::Rules(rules) => super::rules::apply_rule_command(owner, rules),
        Command::WorldEdit(WorldEditCommand::BeginBulk | WorldEditCommand::EndBulk) => Ok(()),
        other => supported(other).map_err(str::to_owned),
    }
}

fn open_city_now() -> Result<Rc<dyn CityInterface>, String> {
    ctx().try_city().ok_or_else(|| "no city is open".to_owned())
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
            let date = city.get_simulator().ok_or("no simulator")?.get_sim_date().ok_or("no date")?;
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

fn spend(command: &EconomyCommand) -> Result<(), String> {
    match *command {
        EconomyCommand::Deposit(_)
        | EconomyCommand::Withdraw(_)
        | EconomyCommand::SetTaxRate { .. }
        | EconomyCommand::SetFunding { .. }
        | EconomyCommand::SetOrdinance { .. }
        | EconomyCommand::SetLineItemFullExpenses { .. }
        | EconomyCommand::RemoveLineItem { .. } => super::economy_now(command),
        EconomyCommand::SetTransientCapRelief { .. } => return Err(support::NO_CAP_RELIEF.to_owned()),
        EconomyCommand::SetYearToDate { .. } => return Err(support::NO_YEAR_TO_DATE.to_owned()),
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

/// Demolishes one occupant, charged as the bulldozer charges it.
fn remove(city: &Rc<dyn CityInterface>, occupant: &Rc<dyn av_iface::OccupantInterface>) -> Result<(), String> {
    let done = if catalog::kind_of(&**occupant) == OccupantKind::Prop {
        city.get_prop_manager().is_some_and(|p| p.remove_prop_a(Some(occupant)))
    } else {
        let demolition = city.get_demolition_utility().ok_or("no bulldozer")?;
        let privilege = Demolition_PrivilegeType(1);
        demolition.demolish_occupant(true, Some(occupant), privilege, 1, None, false, None)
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
        let done = demolition.demolish_region(true, &region, privilege, 1, false, None, None, None, None, 0, 0);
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
    use avenue_mod_api::{AudioCommand, Money, NetworkKind, ResourceCommand, SoundScope, TerrainBrush};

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

    #[test]
    fn the_time_of_day_is_split_into_hour_and_minute() {
        assert_eq!(split_hour(0.0), (0, 0));
        assert_eq!(split_hour(13.5), (13, 30));
        assert_eq!(split_hour(23.9999), (23, 59));
    }
}
