//! This contract runs only in Avenue: what a mod reads and changes in a real city. A native mod written against the
//! public SDK (`avenue-mod-api`) registers a cheat code; each time the test types it, the mod asks the queries and
//! sends the commands the test planned, through the game's own cheat entry (the one the cheat box calls). Every
//! answer is compared with the same fact read from the game objects through the av-e2e readers, and every command
//! with the city state after the game carried it out.
//!
//! The mod is linked into a mod host that replaces the booted one, as a restart with that choice would. The original
//! game has no mods, so there is no original to compare with.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard, PoisonError};

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::state::lots::{DemandKind, LotInfo};
use av_e2e::state::ordinances::OrdinanceId;
use av_e2e::state::{TaxGroup, Wealth};
use av_e2e::{Game, Net, child, ids};
use av_iface::OccupantInterface;
use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, run_inline};
use avenue_mod_api::query::LotInfo as ModLot;
use avenue_mod_api::{
    API, CellRect, CellXZ, CheatCodeEvent, CheatCommand, Command, EconomyCommand, Edge, Hook, Hooks, LotCommand,
    LotConfigId, Money, NativeMod, NetworkCommand, NetworkKind, ObjRef, OccupantKind, OccupantKinds, PropertyValue,
    Query, QueryReply, Registrar, SimHost, TerrainCommand, Tgi, ZoneKind,
};

const ID: &str = "city_ops";
const VERSION: &str = "1.0.0";
const MANIFEST: &str = "id = \"city_ops\"\nname = \"city_ops\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n\
                        capabilities = [\"sim-read\", \"sim-write\", \"lots\", \"networks\", \"terrain\", \
                        \"world-write\", \"funds\", \"ui\"]\n[native]\nbuild = \"test\"\n";
/// The cheat code the mod registers; typing it runs the planned steps.
const CODE: &str = "cityops";

/// The exemplar resource type, and the Exemplar Type property with its value for a building.
const EXEMPLAR_TYPE: u32 = 0x6534_284a;
const PROPERTY_EXEMPLAR_TYPE: u32 = 0x10;
const EXEMPLAR_TYPE_BUILDING: u32 = 0x02;
/// The Exemplar Name property.
const PROPERTY_EXEMPLAR_NAME: u32 = 0x20;
/// A cell is 16 metres wide.
const CELL_METRES: f32 = 16.0;

/// One step of the mod's plan.
enum Step {
    Ask(Query),
    Send(Command),
}

/// The steps the next cheat runs, and the answers of its queries in order.
static PLAN: Mutex<Vec<Step>> = Mutex::new(Vec::new());
static ANSWERS: Mutex<Vec<QueryReply>> = Mutex::new(Vec::new());

fn lock<T>(m: &'static Mutex<T>) -> MutexGuard<'static, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Registers [`CODE`]; on it, asks and sends what [`PLAN`] holds.
#[derive(Default)]
struct CityOps;

impl CityOps {
    fn register_code(host: &mut dyn SimHost) {
        host.command(Command::Cheat(CheatCommand::Register { code: CODE.to_owned(), help: String::new() }));
    }
}

impl Hooks for CityOps {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::CityOpened);
        r.subscribe(Hook::CheatCode);
    }
    fn city_opened(&self, host: &mut dyn SimHost) {
        Self::register_code(host);
    }
    fn cheat_code(&self, host: &mut dyn SimHost, _e: &mut CheatCodeEvent) {
        let steps = std::mem::take(&mut *lock(&PLAN));
        for step in steps {
            match step {
                Step::Ask(query) => {
                    let reply = host.query(&query);
                    lock(&ANSWERS).push(reply);
                }
                Step::Send(command) => host.command(command),
            }
        }
    }
}

fn entry() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(CityOps) } }
}

fn paths() -> ModPaths {
    let root = std::env::temp_dir().join(format!("av-e2e-city-ops-{}", std::process::id()));
    ModPaths { mods_dir: root.join("Mods"), settings_dir: root.join("ModSettings") }
}

/// Points the game at empty mod folders (runs in the child before the boot).
fn prepare_folders() {
    let paths = paths();
    let _ = std::fs::remove_dir_all(paths.mods_dir.parent().expect("a root"));
    std::fs::create_dir_all(&paths.mods_dir).expect("mods folder");
    std::fs::create_dir_all(&paths.settings_dir).expect("settings folder");
    // SAFETY: runs in the child before the game boots; nothing else reads the environment yet.
    unsafe {
        std::env::set_var("AVENUE_MODS", &paths.mods_dir);
        std::env::set_var("AVENUE_MODS_SETTINGS", &paths.settings_dir);
    }
}

/// Replaces the mod host with one started with the mod enabled and trusted.
fn restart_with_mod() -> Result<(), String> {
    let paths = paths();
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new(ID).expect("id"), true);
    choices.set_trusted(format!("{ID}@{VERSION}"), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices.toml");
    let mut session = av_mods::site::uninstall().ok_or("no mod session is installed")?;
    session.mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { locales: &[], manifest: MANIFEST, entry }],
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    av_mods::site::install(session);
    Ok(())
}

/// Boots the mod, opens a flat founded city with money and frames the cells the test builds on.
fn open_city(g: &Game) -> Result<(), String> {
    restart_with_mod()?;
    g.ensure(av_mods::site::with_mods(|m| m.is_running(ID)) == Some(true), "the mod is not running")?;
    g.load_template(av_e2e::Template::FlatEmpty)?;
    g.setup().funds(1_000_000)?;
    g.show_cells(4, 4, 44, 44)?;
    g.frames(2);
    Ok(())
}

/// Types [`CODE`] the way the cheat box offers a line to the mods; the mod runs `steps`. Returns the answers.
fn run_steps(g: &Game, steps: Vec<Step>) -> Result<Vec<QueryReply>, String> {
    lock(&ANSWERS).clear();
    *lock(&PLAN) = steps;
    let taken = av_mods::site::with_session(|mods, world, out| mods.cheat_code(world, CODE, out));
    g.ensure(taken == Some(true), format!("no mod took the cheat {CODE}: {taken:?}"))?;
    g.ensure(lock(&PLAN).is_empty(), "the mod did not run its plan")?;
    // The game carries the queued commands out once the mod's call is over, in the frame services the game window's
    // main loop runs every tick (the kernel's own frame runs none of them).
    for _ in 0..3 {
        av_mods::site::frame(0.033);
        avenue::mod_world::frame_services();
        g.frames(1);
    }
    Ok(std::mem::take(&mut *lock(&ANSWERS)))
}

fn ask(g: &Game, query: Query) -> Result<QueryReply, String> {
    let mut answers = run_steps(g, vec![Step::Ask(query)])?;
    g.ensure(answers.len() == 1, format!("one query, {} answers", answers.len()))?;
    Ok(answers.remove(0))
}

fn send(g: &Game, command: Command) -> Result<(), String> {
    run_steps(g, vec![Step::Send(command)]).map(|_| ())
}

fn rect(x0: i32, z0: i32, x1: i32, z1: i32) -> CellRect {
    CellRect { x0, z0, x1, z1 }
}

fn area_of(r: CellRect) -> Area {
    Area::new(r.x0, r.z0, r.x1, r.z1)
}

fn cell_rect(lot: &LotInfo) -> CellRect {
    let (x1, z1, x2, z2) = lot.rect;
    rect(x1.min(x2), z1.min(z2), x1.max(x2), z1.max(z2))
}

/// The lot of configuration `config` touching `area`.
fn lot_of(g: &Game, config: u32, area: Area) -> Result<LotInfo, String> {
    let lots = g.city().lots_in(area)?;
    match lots.iter().find(|l| l.config == config) {
        Some(lot) => Ok(lot.clone()),
        None => g.err(format!(
            "no lot {config:#010x} in {area:?}; lots there: {:?}",
            lots.iter().map(|l| (l.config, l.rect)).collect::<Vec<_>>()
        )),
    }
}

/// The occupants whose boxes reach into the cells of `r`, read from the city's occupant manager.
fn occupants_in(g: &Game, r: CellRect) -> Result<Vec<Rc<dyn OccupantInterface>>, String> {
    let manager = g.city().get("occupant manager", |c| c.get_occupant_manager())?;
    let metres = |cell: i32| cell as f32 * CELL_METRES;
    let min = [metres(r.x0), -f32::MAX, metres(r.z0)];
    let max = [metres(r.x1 + 1), f32::MAX, metres(r.z1 + 1)];
    let mut found = Vec::new();
    manager.get_occupants_by_b_box(&mut found, Some(&min), Some(&max), 0, u32::MAX);
    Ok(found)
}

/// The city props standing on the cells of `r`, read from the prop manager.
fn props_in(g: &Game, r: CellRect) -> Result<usize, String> {
    let props = g.city().get("prop manager", |c| c.get_prop_manager())?;
    let mut found = Vec::new();
    props.get_city_props(&mut found, &av_iface::GridRect { x1: r.x0, y1: r.z0, x2: r.x1, y2: r.z1 });
    Ok(found.len())
}

fn trees_in(g: &Game, r: CellRect) -> Result<usize, String> {
    Ok(occupants_in(g, r)?.iter().filter(|o| o.as_flora_occupant().is_some()).count())
}

fn funds(g: &Game) -> Result<i64, String> {
    g.city().funds()
}

/// Behaviour: inside a real city with a raised block of terrain, a road and a police kiosk, every query a mod asks
/// answers what the game objects hold: the vertex heights and the sea level of the terrain, the kiosk's lot (alone,
/// by cell and in a rectangle), its building occupant with its exemplar and that exemplar's properties, the exemplar
/// listed among the game's resources, the budget (funds, department funding and the department's line items), the
/// ordinances, the residential demand, the clock, the road's tiles and lanes, the active building styles, and the
/// building types standing.
/// Why: port-only; a mod's queries must read the live city through the game's own objects, not defaults.
#[test]
fn every_city_query_of_a_mod_answers_what_the_city_holds() {
    child::before_boot(prepare_folders);
    child::run(concat!(module_path!(), "::every_city_query_of_a_mod_answers_what_the_city_holds"), |g: &mut Game| {
        open_city(g)?;
        let raised = rect(20, 20, 23, 23);
        let ground = g.city().vertex_altitude(10, 10)?;
        g.setup().flatten(raised.x0, raised.z0, raised.x1, raised.z1, ground + 12.0)?;
        g.setup().place_network(Net::Road, 8, 34, 30, 34)?;
        let kiosk_id = ids::lot::POLICE_KIOSK.1;
        g.setup().place_lot(kiosk_id, 16, 33, 2)?;
        let kiosk = lot_of(g, kiosk_id, Area::new(12, 28, 22, 34))?;
        let kiosk_rect = cell_rect(&kiosk);
        g.pause();
        g.frames(2);

        // HeightField: every vertex of the window, the raised block included.
        let window = rect(18, 18, 25, 25);
        let QueryReply::HeightField(field) = ask(g, Query::HeightField { rect: window })? else {
            return g.err("HeightField did not answer a height field");
        };
        g.ensure(
            field.origin == CellXZ { x: 18, z: 18 } && field.width == 9 && field.height == 9,
            format!("the field covers {:?} {}x{}", field.origin, field.width, field.height),
        )?;
        for z in 0..field.height as i32 {
            for x in 0..field.width as i32 {
                let read = g.city().vertex_altitude(18 + x, 18 + z)?;
                let answered = field.heights[(z * field.width as i32 + x) as usize];
                g.ensure(answered == read, format!("vertex ({}, {}) answered {answered}, is {read}", 18 + x, 18 + z))?;
            }
        }
        g.ensure(field.heights.contains(&(ground + 12.0)), "the raised block is not in the field")?;
        g.ensure(field.heights.contains(&ground), "the ground around the block is not in the field")?;

        // SeaLevel: the terrain's.
        let sea = g.city().terrain()?.sea_level;
        g.ensure(ask(g, Query::SeaLevel)? == QueryReply::SeaLevel(sea), format!("the sea level is {sea}"))?;
        g.ensure(sea < ground, format!("the flat ground {ground} is above the sea {sea}"))?;

        // LotAt and LotsInRect: the kiosk.
        let same_lot = |answer: &ModLot| {
            answer.lot_config == LotConfigId(kiosk_id)
                && answer.rect == kiosk_rect
                && answer.zone == ZoneKind::Plopped
                && answer.historical == kiosk.historical
                && answer.state as u32 == kiosk.state.0
        };
        let cell = CellXZ { x: kiosk_rect.x0, z: kiosk_rect.z0 };
        let QueryReply::Lot(Some(at)) = ask(g, Query::LotAt { cell })? else {
            return g.err(format!("LotAt {cell:?} answered no lot; the kiosk is {kiosk:?}"));
        };
        g.ensure(same_lot(&at), format!("LotAt answered {at:?}; the kiosk is {kiosk:?}"))?;
        let empty = CellXZ { x: 40, z: 40 };
        g.ensure(ask(g, Query::LotAt { cell: empty })? == QueryReply::Lot(None), "a lot on an empty cell")?;
        let around = rect(12, 28, 22, 34);
        let QueryReply::Lots(lots) = ask(g, Query::LotsInRect { rect: around })? else {
            return g.err("LotsInRect did not answer lots");
        };
        let read: BTreeSet<(u32, (i32, i32, i32, i32))> = g
            .city()
            .lots_in(area_of(around))?
            .iter()
            .map(|l| {
                let r = cell_rect(l);
                (l.config, (r.x0, r.z0, r.x1, r.z1))
            })
            .collect();
        let answered: BTreeSet<(u32, (i32, i32, i32, i32))> =
            lots.iter().map(|l| (l.lot_config.0, (l.rect.x0, l.rect.z0, l.rect.x1, l.rect.z1))).collect();
        g.ensure(answered == read, format!("LotsInRect answered {answered:?}, the city holds {read:?}"))?;
        g.ensure(lots.iter().any(same_lot), "LotsInRect misses the kiosk")?;

        // OccupantsInRect: the kiosk's building, standing on its cells.
        let kinds = OccupantKinds::NONE.with(OccupantKind::Building);
        let QueryReply::Occupants(buildings) = ask(g, Query::OccupantsInRect { rect: kiosk_rect, kinds })? else {
            return g.err("OccupantsInRect did not answer occupants");
        };
        let read = occupants_in(g, kiosk_rect)?.iter().filter(|o| o.as_building_occupant().is_some()).count();
        g.ensure(
            buildings.len() == 1 && read == 1,
            format!("OccupantsInRect answered {buildings:?}; the city holds {read} buildings there"),
        )?;
        let building = &buildings[0];
        let inside = |v: f32, lo: i32, hi: i32| v >= lo as f32 * CELL_METRES && v <= (hi + 1) as f32 * CELL_METRES;
        g.ensure(
            building.kind == OccupantKind::Building
                && inside(building.position[0], kiosk_rect.x0, kiosk_rect.x1)
                && inside(building.position[2], kiosk_rect.z0, kiosk_rect.z1),
            format!("the building {building:?} is not on the kiosk's cells {kiosk_rect:?}"),
        )?;
        let building_tgi = building.exemplar;
        g.ensure(building_tgi.type_id == EXEMPLAR_TYPE, format!("the building's exemplar is {building_tgi:?}"))?;

        // OccupantProperty: the building's Exemplar Type is a building's, and its name is the exemplar's.
        let property = |id| Query::OccupantProperty { object: building.id, property: id };
        g.ensure(
            ask(g, property(PROPERTY_EXEMPLAR_TYPE))?
                == QueryReply::OccupantProperty(Some(PropertyValue::U32(vec![EXEMPLAR_TYPE_BUILDING]))),
            "the building's Exemplar Type is not a building's",
        )?;
        let QueryReply::OccupantProperty(Some(PropertyValue::Text(name))) = ask(g, property(PROPERTY_EXEMPLAR_NAME))?
        else {
            return g.err("the building has no Exemplar Name");
        };
        g.ensure(!name.is_empty(), "the building's name is empty")?;
        let gone = Query::OccupantProperty { object: ObjRef::from_raw(u64::MAX), property: PROPERTY_EXEMPLAR_TYPE };
        g.ensure(ask(g, gone)? == QueryReply::OccupantProperty(None), "a property of no object")?;

        // Exemplar: the building's exemplar holds the same type and name.
        let QueryReply::Exemplar(Some(exemplar)) = ask(g, Query::Exemplar(building_tgi))? else {
            return g.err(format!("no exemplar {building_tgi:?}"));
        };
        let value = |id: u32| exemplar.properties.iter().find(|p| p.id == id).map(|p| p.value.clone());
        g.ensure(
            exemplar.tgi == building_tgi
                && value(PROPERTY_EXEMPLAR_TYPE) == Some(PropertyValue::U32(vec![EXEMPLAR_TYPE_BUILDING]))
                && value(PROPERTY_EXEMPLAR_NAME) == Some(PropertyValue::Text(name.clone())),
            format!("the exemplar {building_tgi:?} does not hold the building's type and name {name:?}"),
        )?;
        let missing = Tgi { type_id: EXEMPLAR_TYPE, group_id: 0xdead_beef, instance_id: 0xdead_beef };
        g.ensure(ask(g, Query::Exemplar(missing))? == QueryReply::Exemplar(None), "an exemplar that does not exist")?;

        // ResourceList: the building's exemplar is listed in its group, page after page.
        let (mut cursor, mut listed, mut pages) = (0, false, 0);
        loop {
            let query = Query::ResourceList { type_id: EXEMPLAR_TYPE, group_id: Some(building_tgi.group_id), cursor };
            let QueryReply::Resources(page) = ask(g, query)? else { return g.err("ResourceList did not answer") };
            g.ensure(
                page.items.iter().all(|t| t.type_id == EXEMPLAR_TYPE && t.group_id == building_tgi.group_id),
                "ResourceList answered a key of another type or group",
            )?;
            listed |= page.items.contains(&building_tgi);
            pages += 1;
            match page.next {
                Some(next) if !listed && pages < 200 => cursor = next,
                _ => break,
            }
        }
        g.ensure(listed, format!("the building's exemplar {building_tgi:?} is not listed ({pages} pages)"))?;

        // OccupiedBuildingTypes: the kiosk's building type, once.
        let building_type = kiosk.building.as_ref().ok_or("the kiosk has no building")?.building_type as u32;
        let QueryReply::BuildingTypes(types) = ask(g, Query::OccupiedBuildingTypes)? else {
            return g.err("OccupiedBuildingTypes did not answer");
        };
        g.ensure(
            types.iter().any(|t| t.building_type.0 == building_type && t.count == 1),
            format!("the kiosk's type {building_type:#x} is not standing once in {types:?}"),
        )?;

        // BudgetSummary and BudgetLineItems: the budget the city keeps.
        let budget = g.city().budget()?;
        let QueryReply::Budget(summary) = ask(g, Query::BudgetSummary)? else {
            return g.err("BudgetSummary did not answer");
        };
        g.ensure(
            summary.funds == Money(budget.funds)
                && summary.monthly_income == Money(budget.monthly_income)
                && summary.monthly_expense == Money(budget.monthly_expense)
                && summary.bonds.len() == budget.loans.len(),
            format!("the summary {summary:?} is not the budget {budget:?}"),
        )?;
        let read: BTreeSet<(u32, u32)> =
            budget.departments.iter().map(|(id, d)| (*id as u32, (d.funding * 100.0).round() as u32)).collect();
        let answered: BTreeSet<(u32, u32)> =
            summary.departments.iter().map(|d| (d.department, d.funding_pct)).collect();
        g.ensure(answered == read, format!("the departments answered {answered:?}, the budget holds {read:?}"))?;
        let (department, held) = budget
            .departments
            .iter()
            .filter(|(_, d)| d.ideal_monthly_funding > 0)
            .max_by_key(|(_, d)| d.ideal_monthly_funding)
            .ok_or("no department pays for the kiosk")?;
        let QueryReply::LineItems(items) = ask(g, Query::BudgetLineItems { department: *department as u32 })? else {
            return g.err("BudgetLineItems did not answer");
        };
        let full: i64 = items.iter().map(|i| i.full_expense.0).sum();
        let current: i64 = items.iter().map(|i| i.expense.0).sum();
        g.ensure(
            !items.is_empty() && full == held.ideal_monthly_funding && current == held.total_expenses,
            format!("department {department:#x}'s lines {items:?} do not add up to {held:?}"),
        )?;

        // Ordinances: every ordinance, on and available as the city has it.
        let QueryReply::Ordinances(ordinances) = ask(g, Query::Ordinances)? else {
            return g.err("Ordinances did not answer");
        };
        let read_ids = g.city().ordinance_ids()?;
        g.ensure(
            ordinances.iter().map(|o| OrdinanceId(o.id)).collect::<Vec<_>>() == read_ids,
            format!("the ordinances answered are not the city's {read_ids:?}"),
        )?;
        for o in &ordinances {
            let id = OrdinanceId(o.id);
            g.ensure(
                o.on == g.city().ordinance_is_on(id)? && o.available == g.city().ordinance_is_available(id)?,
                format!("ordinance {:#x} answered {o:?}", o.id),
            )?;
        }

        // DemandDetail: the residential demand.
        let QueryReply::Demand(Some(demand)) = ask(g, Query::DemandDetail { id: DemandKind::ResLow.id() })? else {
            return g.err("DemandDetail answered no R$ demand");
        };
        let active = g.city().demand(DemandKind::ResLow)?;
        g.ensure(demand.active == active, format!("the R$ demand answered {demand:?}, is {active}"))?;
        g.ensure(ask(g, Query::DemandDetail { id: 0xdead })? == QueryReply::Demand(None), "a demand that is none")?;

        // Clock: paused, at the simulator's speed.
        let QueryReply::Clock(clock) = ask(g, Query::Clock)? else { return g.err("Clock did not answer") };
        let speed = g.city().speed()?.raw();
        g.ensure(
            clock.paused == g.city().paused()? && clock.paused && i32::from(clock.speed) == speed,
            format!("the clock {clock:?} is not the simulator's (speed {speed}, paused)"),
        )?;
        g.ensure((0.0..24.0).contains(&clock.hour), format!("the hour is {}", clock.hour))?;

        // NetworkTilesInRect and LanePolylines: the road.
        let row = rect(8, 33, 30, 35);
        let road: BTreeSet<(i32, i32, u32)> =
            g.net_cells_of(Net::Road, area_of(row))?.iter().map(|c| (c.x, c.z, c.piece)).collect();
        g.ensure(road.len() >= 20, format!("the road has {} tiles", road.len()))?;
        let QueryReply::NetworkTiles(tiles) = ask(g, Query::NetworkTilesInRect { rect: row })? else {
            return g.err("NetworkTilesInRect did not answer");
        };
        let answered: BTreeSet<(i32, i32, u32)> =
            tiles.iter().filter(|t| t.kind == NetworkKind::Road).map(|t| (t.cell.x, t.cell.z, t.piece)).collect();
        g.ensure(answered == road, format!("the road tiles answered {answered:?}, the city holds {road:?}"))?;
        let QueryReply::Lanes(lanes) = ask(g, Query::LanePolylines { rect: row })? else {
            return g.err("LanePolylines did not answer");
        };
        let road_cells: BTreeSet<(i32, i32)> = road.iter().map(|(x, z, _)| (*x, *z)).collect();
        let lane_cells: BTreeSet<(i32, i32)> = lanes.iter().map(|l| (l.cell.x, l.cell.z)).collect();
        g.ensure(
            lane_cells == road_cells && lanes.iter().all(|l| l.kind == NetworkKind::Road && l.points.len() >= 2),
            format!("the lanes cover {lane_cells:?}; the road is {road_cells:?}"),
        )?;

        // BuildingStyles: the tract developer's.
        let developer = g.city().get("tract developer", |c| c.get_tract_developer())?;
        let QueryReply::BuildingStyles(styles) = ask(g, Query::BuildingStyles)? else {
            return g.err("BuildingStyles did not answer");
        };
        let active = developer.get_active_styles();
        g.ensure(
            !active.is_empty()
                && styles.active == active
                && styles.one_at_a_time == !developer.is_using_all_styles_at_once()
                && active.iter().all(|id| styles.catalogue.iter().any(|s| s.id == *id)),
            format!("the styles answered {styles:?}; the city's are {active:?}"),
        )?;

        // RegionInfo: the open city is the region's current one, with its live funds and date.
        let QueryReply::Region(region) = ask(g, Query::RegionInfo)? else { return g.err("RegionInfo did not answer") };
        let current: Vec<_> = region.cities.iter().filter(|c| c.current).collect();
        let (date, money, size) = (g.city().date()?, funds(g)?, g.city().size_cells()?);
        g.ensure(
            current.len() == 1
                && current[0].funds == Money(money)
                && current[0].size == size.0
                && current[0].established
                && i64::from(current[0].date.year) == date.year
                && i64::from(current[0].date.day) == date.day
                && current[0].date.day_number as i64 == date.day_number,
            format!("the region answered {region:?}; the city has {money}, is {size:?} cells on {date:?}"),
        )?;
        g.check_invariants()
    });
}

/// Behaviour: in a real city every world command a mod sends is carried out by the game: a plopped kiosk stands on
/// its cell and is the object its request made; it can be marked historical, rezoned and bulldozed; a prop and a tree
/// stand where the mod put them and the prop goes again by its object; the active styles are the mod's; a dragged
/// road lays its tiles; vertex heights and a flattened block are as sent; funds move by a deposit, a withdrawal and a
/// bond; and a tax rate, a department's funding and an ordinance read back as the mod set them.
/// Why: port-only; a mod's commands must go through the game's own tools and change the live city.
#[test]
fn every_world_command_of_a_mod_changes_the_city() {
    child::before_boot(prepare_folders);
    child::run(concat!(module_path!(), "::every_world_command_of_a_mod_changes_the_city"), |g: &mut Game| {
        open_city(g)?;
        g.pause();
        let city = g.city().raw()?;

        // Economy: funds, taxes, funding, ordinances, bonds.
        let before = funds(g)?;
        send(g, Command::Economy(EconomyCommand::Deposit(Money(54_321))))?;
        g.ensure(funds(g)? == before + 54_321, format!("a deposit of 54321 moved funds {before} -> {}", funds(g)?))?;
        send(g, Command::Economy(EconomyCommand::Withdraw(Money(4_321))))?;
        g.ensure(funds(g)? == before + 50_000, format!("a withdrawal of 4321 left {}", funds(g)?))?;

        let rate = 13.0;
        g.ensure(g.city().tax_rate(TaxGroup::Residential, Wealth::Low)? != rate, "R$ tax is already 13%")?;
        let residential = avenue_mod_api::sim::TAX_RESIDENTIAL;
        send(g, Command::Economy(EconomyCommand::SetTaxRate { zone: residential, wealth: 1, rate }))?;
        let read = g.city().tax_rate(TaxGroup::Residential, Wealth::Low)?;
        g.ensure(read == rate, format!("R$ tax reads {read} after the mod set {rate}"))?;

        let kiosk_id = ids::lot::POLICE_KIOSK.1;
        g.setup().place_network(Net::Road, 8, 34, 30, 34)?;
        g.setup().place_lot(kiosk_id, 26, 33, 2)?;
        let budget = g.city().budget()?;
        let (department, held) = budget
            .departments
            .iter()
            .filter(|(_, d)| d.ideal_monthly_funding > 0 && !d.fixed_funding)
            .max_by_key(|(_, d)| d.ideal_monthly_funding)
            .ok_or("no department pays for the kiosk")?;
        g.ensure((held.funding - 0.5).abs() > 0.01, format!("department {department:#x} is already at half"))?;
        send(g, Command::Economy(EconomyCommand::SetFunding { department: *department as u32, pct: 50 }))?;
        let now = g.city().department(*department as u32)?.funding;
        g.ensure((now - 0.5).abs() < 0.001, format!("department {department:#x} funding reads {now} after 50%"))?;

        let ordinance = OrdinanceId::NEIGHBORHOOD_WATCH;
        g.setup().ordinance_available(ordinance, true)?;
        g.ensure(!g.city().ordinance_is_on(ordinance)?, "the ordinance is already on")?;
        send(g, Command::Economy(EconomyCommand::SetOrdinance { id: ordinance.0, enabled: true }))?;
        g.ensure(g.city().ordinance_is_on(ordinance)?, "the ordinance is off after the mod turned it on")?;

        let (loans, before) = (g.city().loans()?.len(), funds(g)?);
        let budget = g.city().budget()?;
        let bond = budget.bond_increment.max(1).min(budget.bond_limit);
        g.ensure(bond > 0, format!("the city may borrow nothing: {budget:?}"))?;
        send(g, Command::Economy(EconomyCommand::IssueBond { amount: Money(bond) }))?;
        g.ensure(
            g.city().loans()?.len() == loans + 1 && funds(g)? == before + bond,
            format!("a bond of {bond}: {} loans, funds {before} -> {}", g.city().loans()?.len(), funds(g)?),
        )?;

        // Lots: plop, the object its request made, historical, zone, bulldoze.
        let site = CellXZ { x: 16, z: 33 };
        let area = Area::new(12, 28, 22, 34);
        g.ensure(!g.city().lots_in(area)?.iter().any(|l| l.config == kiosk_id), "a kiosk already stands there")?;
        let plop = LotCommand::PlopLot { request: 7, lot: LotConfigId(kiosk_id), cell: site, facing: Edge::South };
        send(g, Command::Lots(plop))?;
        let kiosk = lot_of(g, kiosk_id, area)?;
        let kiosk_rect = cell_rect(&kiosk);
        g.ensure(
            kiosk_rect.x0 <= site.x && site.x <= kiosk_rect.x1 && kiosk_rect.z0 <= site.z && site.z <= kiosk_rect.z1,
            format!("the kiosk covers {kiosk_rect:?}, not the cell {site:?}"),
        )?;
        let QueryReply::Lot(Some(at)) = ask(g, Query::LotAt { cell: site })? else {
            return g.err("no lot on the plopped cell");
        };
        g.ensure(
            ask(g, Query::PlacedObjects { request: 7 })? == QueryReply::Objects(vec![at.lot]),
            format!("request 7 did not make the lot {:?}", at.lot),
        )?;
        g.ensure(
            ask(g, Query::PlacedObjects { request: 8 })? == QueryReply::Objects(Vec::new()),
            "a request that made nothing",
        )?;

        g.ensure(!kiosk.historical, "the new kiosk is historical")?;
        send(g, Command::Lots(LotCommand::SetHistorical { cell: site, historical: true }))?;
        g.ensure(lot_of(g, kiosk_id, area)?.historical, "the kiosk is not historical after SetHistorical")?;

        let zone = ZoneKind::CommercialLow.index();
        let set_zone = LotCommand::SetZone { cell_x: site.x, cell_z: site.z, zone, historical: false };
        send(g, Command::Lots(set_zone))?;
        let rezoned = g.city().lots_in(area)?;
        let on_site = rezoned.iter().find(|l| {
            let r = cell_rect(l);
            r.x0 <= site.x && site.x <= r.x1 && r.z0 <= site.z && site.z <= r.z1
        });
        g.ensure(
            on_site.is_some_and(|l| l.zone == Zone::ComLow && !l.historical)
                && g.city().zone_at(site.x, site.z)? == Zone::ComLow,
            format!("the lot on {site:?} after SetZone C$: {on_site:?}, zone {:?}", g.city().zone_at(site.x, site.z)?),
        )?;

        // The bulldozer over the other kiosk, the one the setup plopped: its lot goes and the demolition is paid.
        let other = lot_of(g, kiosk_id, Area::new(24, 30, 30, 34))?;
        let other_rect = cell_rect(&other);
        let before = funds(g)?;
        let all = OccupantKinds::ALL;
        send(g, Command::Lots(LotCommand::Bulldoze { rect: other_rect, kinds: all }))?;
        let left = g.city().lots_in(area_of(other_rect))?;
        g.ensure(
            left.is_empty() && funds(g)? < before,
            format!(
                "after the bulldozer over {other_rect:?}: lots {:?}, funds {before} -> {}",
                left.iter().map(|l| (l.config, l.rect, l.state)).collect::<Vec<_>>(),
                funds(g)?
            ),
        )?;

        // A prop and a tree: placed, counted, the prop removed by its object.
        let open_ground = rect(36, 10, 38, 12);
        let props = city.get_prop_manager().ok_or("no prop manager")?;
        let mut kinds = Vec::new();
        props.get_all_prop_types(&mut kinds);
        let prop = *kinds.iter().find(|k| props.is_prop_type_valid(**k)).ok_or("the game has no prop")?;
        let mut key = av_iface::PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        g.ensure(props.get_prop_key_from_type(prop, &mut key), format!("no key for prop {prop:#x}"))?;
        let prop_tgi = Tgi { type_id: key.type_id, group_id: key.group_id, instance_id: prop };
        g.ensure(props_in(g, open_ground)? == 0, "a prop already stands there")?;
        let centre = |cell: i32| (cell as f32 + 0.5) * CELL_METRES;
        let altitude = g.city().altitude(37, 11)?;
        let position = [centre(37), altitude, centre(11)];
        send(g, Command::Lots(LotCommand::PlaceProp { request: 11, prop: prop_tgi, position, rotation: 1 }))?;
        g.ensure(props_in(g, open_ground)? == 1, format!("{} props after PlaceProp", props_in(g, open_ground)?))?;
        let QueryReply::Objects(made) = ask(g, Query::PlacedObjects { request: 11 })? else {
            return g.err("PlacedObjects did not answer");
        };
        g.ensure(made.len() == 1, format!("PlaceProp made {made:?}"))?;
        send(g, Command::Lots(LotCommand::RemoveOccupant { object: made[0] }))?;
        g.ensure(props_in(g, open_ground)? == 0, "the prop is still there after RemoveOccupant")?;

        let flora = city.get_flora_simulator().ok_or("no flora simulator")?;
        let mut trees = Vec::new();
        flora.get_all_flora_types_vec(&mut trees);
        let tree = *trees.iter().find(|t| flora.get_static_flora_data(**t).is_some()).ok_or("the game has no tree")?;
        let tree_ground = rect(36, 16, 38, 18);
        let before = trees_in(g, tree_ground)?;
        let tree_tgi = Tgi { type_id: EXEMPLAR_TYPE, group_id: 0, instance_id: tree };
        let position = [centre(37), centre(17)];
        send(g, Command::Lots(LotCommand::PlaceFlora { request: 12, flora: tree_tgi, position }))?;
        let after = trees_in(g, tree_ground)?;
        g.ensure(after == before + 1, format!("trees {before} -> {after} after PlaceFlora"))?;

        // Styles: the mod's, one at a time.
        let developer = g.city().get("tract developer", |c| c.get_tract_developer())?;
        let styles = vec![0x2001, 0x2003];
        g.ensure(developer.get_active_styles() != styles, "the styles are already the mod's")?;
        send(g, Command::Lots(LotCommand::SetActiveStyles { styles: styles.clone(), one_at_a_time: true }))?;
        g.ensure(
            developer.get_active_styles() == styles && !developer.is_using_all_styles_at_once(),
            format!("the styles read {:?} after the mod set {styles:?}", developer.get_active_styles()),
        )?;

        // Network: a dragged road.
        let line = Area::new(10, 40, 24, 40);
        g.ensure(g.net_cells_of(Net::Road, line)?.is_empty(), "a road already runs there")?;
        let from = CellXZ { x: 10, z: 40 };
        let to = CellXZ { x: 24, z: 40 };
        send(g, Command::Network(NetworkCommand::Drag { kind: NetworkKind::Road, from, to }))?;
        let laid: BTreeSet<i32> = g.net_cells_of(Net::Road, line)?.iter().map(|c| c.x).collect();
        g.ensure(laid == (10..=24).collect(), format!("the drag laid road on x {laid:?}"))?;

        // Terrain: vertex heights, then a flattened block.
        let ground = g.city().vertex_altitude(30, 22)?;
        let heights = vec![ground + 3.0, ground + 4.0, ground + 5.0, ground + 6.0];
        let origin = CellXZ { x: 30, z: 22 };
        send(
            g,
            Command::Terrain(TerrainCommand::SetAltitudes { origin, width: 2, height: 2, heights: heights.clone() }),
        )?;
        let read = [
            g.city().vertex_altitude(30, 22)?,
            g.city().vertex_altitude(31, 22)?,
            g.city().vertex_altitude(30, 23)?,
            g.city().vertex_altitude(31, 23)?,
        ];
        g.ensure(read.to_vec() == heights, format!("the vertices read {read:?} after {heights:?}"))?;
        let block = rect(30, 26, 32, 27);
        let height = ground + 9.0;
        send(g, Command::Terrain(TerrainCommand::Flatten { rect: block, height }))?;
        for z in block.z0..=block.z1 + 1 {
            for x in block.x0..=block.x1 + 1 {
                let read = g.city().vertex_altitude(x, z)?;
                g.ensure(read == height, format!("vertex ({x}, {z}) reads {read} after Flatten to {height}"))?;
            }
        }
        g.ensure(g.city().vertex_altitude(block.x1 + 3, block.z0)? == ground, "Flatten reached past its block")?;
        g.check_invariants()
    });
}
