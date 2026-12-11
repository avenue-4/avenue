//! The mayor robot's brain (test code only; the hands are scenarios/lua/mayor.lua). Every month it gets a fresh [`Mind`] (the city as the game reports it), keeps a plan of its own (the town site, the trunk road to the region, districts of blocks), and returns an ordered list of [`Action`]s, each with the cause that picked it. It is not an AI: it scores the options a sensible player weighs and, among near-equal ones, lets the seed choose.
//! The order of the rules is the order of a player's worries:
//! 1. the outside connection: a new city first builds its trunk road from the town to a map edge that has a region tile across, dragged onto the border going out, which is what makes the network tool offer a neighbour connection (the cell past the drag's end must be outside the city; the connection's confirmation dialog answers false while popups are off, so the hands confirm it through the UI);
//! 2. what is not connected: trunk runs not built, roads the region does not reach, lots the robot placed without connected frontage;
//! 3. power: a plant with frontage on a connected road next to the industry (its wire neighbourhood reaches the zones across the trunk, [`Mind::wire_components`]), another one when consumption passes 85% of production, power lines to zoned components no plant reaches;
//! 4. water: a pump with frontage, 20+ cells from industry and plants, pipes under the town's roads; a water tower when the pump still gives nothing;
//! 5. demand: a class whose zoned blocks have filled up gets its district's next block (its roads first), the one with the highest active demand among those; the start zones homes, jobs and shops the way gen/city.lua's canonical city does;
//! 6. services where coverage is low, on sites with connected frontage;
//! 7. traffic: a congested street becomes a road, a congested district gets its loop road;
//! 8. money: a bond near bankruptcy, taxes by the runway (low while the treasury lasts), funding in debt.
//!    Districts hang on the trunk: industry near the edge connection with the plant slots across the trunk, then commerce along the trunk as the buffer, then the residential district at least [`SEPARATION`] cells from the industry. R and I districts have a street every 7 cells perpendicular to the trunk (dragged from the trunk's own cell, so it joins it) and a loop road over their far ends; each block is the 6-deep rectangle between two streets, zoned at once. A C district is a loop (two stubs and a back road 4 cells off the trunk) around one 3-deep block. Every block has roads on two opposite sides ([`Block`]).

use framework::cast::*;
use std::collections::{BTreeMap, BTreeSet};

use super::mind::{
    ACCESS_NETS, AVENUE, CONNECTION_TYPE_OF_NETWORK, Class, Conn, DIRS, Lot, Mind, PIPE, POWERLINE, ROAD, Rect, STREET,
    SURFACE, facing_of, zone_class,
};
use super::route::{Cost, Router, run_cells, straight_runs};

/// Industry and residential zones stay at least this many cells apart (pollution and the
/// player's sense; the C district sits between).
pub const SEPARATION: i32 = 10;
/// Cells between the streets of a residential district: 6-wide blocks, two rows of lots 3 deep, each facing its street (the zone developer's R and C lots are 2 or 3 deep, in rows facing alternate sides).
pub const R_SPACING: usize = 7;
/// Cells between the streets of an industrial district: 2-wide blocks, so every cell touches a street. The zone developer lays industry as one 1x1 lot per cell, and a 1x1 lot has access only when one of its four edges touches a Road, Street, Avenue or `OneWayRoad` (all edges count above zone 6). Measured (`mayor.new_2m`, 2026-11-18): 6-wide industrial blocks left their four inner columns' lots, 33 of 181 zoned lots, without the game's access flag.
pub const I_SPACING: usize = 3;
/// The growth demand (R, C, I: the sum of the class's developers' source demands) above which the class gets another block. The growth plans need 6 per developer (a plan whose source demand truncates below 6 is dropped); the margins keep the robot from zoning on noise. Homes need more: one R block holds about a hundred people.
pub const ZONE_DEMAND: [f64; 3] = [100.0, 30.0, 30.0];
/// The start, about gen/city.lua's canonical city (216 R and 344 I cells in month 0, 144 C
/// cells by month 6), within what the districts hold.
pub const START_CELLS: [usize; 3] = [180, 60, 120];
/// A class gets a block only while at most this share of its zoned cells (and at least
/// [`ROOM_MIN`]) still waits to be built.
pub const ROOM_SHARE: f64 = 0.15;
pub const ROOM_MIN: [usize; 3] = [30, 12, 12];
/// A block zoned this many months ago and still under a quarter built is stuck.
pub const STUCK_MONTHS: i32 = 6;
/// Congestion map value the traffic rule reacts to (the old rule's threshold).
pub const CONGESTION: u8 = 180;
/// A fire station within this many cells covers a fire (the old rule's reach).
pub const FIRE_REACH: i32 = 14;
/// Coverage grid average below which a district gets the service.
pub const COVER_LOW: f64 = 8.0;
pub const HOSPITAL_POP: f64 = 4000.0;

/// A lot the hands can plop: its role for the brain, the exemplar name and the catalog size
/// (width along the frontage, depth away from it: mayor.lua's `lot_size` swaps them for facings
/// 1 and 3).
#[derive(Clone, Debug)]
pub struct LotSpec {
    pub role: String,
    pub name: String,
    pub w: i32,
    pub d: i32,
}

/// The default specs (scenarios/lua/catalog.lua sizes); the hands pass the catalog's own.
pub fn default_lots() -> Vec<LotSpec> {
    let s = |r: &str, n: &str, w, d| LotSpec { role: r.into(), name: n.into(), w, d };
    vec![
        s("coal", "Up4x4_CoalPowerPlant", 4, 4),
        s("gas", "Up4x4_NaturalGasPowerPlant", 4, 4),
        s("pump", "Uw1x1_WaterPumpingStation", 1, 1),
        s("tower", "Uw1x1_Water Tower", 1, 1),
        s("fire", "CV1x2_2engineStationHouse", 1, 2),
        s("police", "CV3X2_4carLocalPrecinct", 3, 2),
        s("clinic", "CV1x2_UrgentCareClinic", 1, 2),
        s("school", "CV3x3_K-8SmallSchool", 2, 3),
        s("hospital", "CV3x4_LargeMedicalCenter", 4, 3),
        s("park_small", "PZ1x1_ParkFlowerGarden1", 1, 1),
        s("playground", "PZ1x1_Playground", 1, 1),
        s("park", "PZ2x2_ParkGreens2", 2, 2),
    ]
}

/// What the hands do.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// A straight network drag from `a` to `b` (`net`: a `NETWORK_NAMES` name). `edge`: the drag
    /// ends on the border going out and must make the neighbour connection (the UI path).
    Net {
        net: &'static str,
        a: (i32, i32),
        b: (i32, i32),
        edge: bool,
    },
    /// `PlaceZone` of `zone` over `rect`.
    Zone {
        zone: u8,
        rect: Rect,
    },
    /// `PlaceLot` of the catalog lot `name` with footprint `rect` (top-left x1, z1) facing `facing`.
    Lot {
        role: String,
        name: String,
        rect: Rect,
        facing: u8,
    },
    Tax {
        rate: f64,
    },
    Bond {
        n: i64,
    },
    Funding {
        f: f64,
    },
    /// Exit to the region and back into the city (mayor.lua `mayor_reenter`, logged `reenter`).
    Reenter,
}

#[derive(Clone, Debug)]
pub struct Action {
    pub id: u32,
    pub act: Act,
    pub cause: String,
}

impl Action {
    /// The key a failure is remembered by.
    pub fn key(&self) -> String {
        match &self.act {
            Act::Net { net, a, b, .. } => format!("net {net} {} {} {} {}", a.0, a.1, b.0, b.1),
            Act::Zone { zone, rect } => format!("zone {zone} {} {} {} {}", rect.x1, rect.z1, rect.x2, rect.z2),
            Act::Lot { role, rect, .. } => format!("lot {role} {} {}", rect.x1, rect.z1),
            Act::Tax { .. } => "tax".into(),
            Act::Bond { .. } => "bond".into(),
            Act::Funding { .. } => "funding".into(),
            Act::Reenter => "reenter".into(),
        }
    }
}

/// What the hands tell the brain besides the city.
#[derive(Clone, Debug, Default)]
pub struct Input {
    pub month: i32,
    /// A fire the hands located (mayor.lua's quadrant search over `GetOccupantCount` "Fire").
    pub fire: Option<(i32, i32)>,
}

/// The kinds of district.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DKind {
    R,
    C,
    I,
    /// Utilities: plant slots facing the trunk.
    U,
}

impl DKind {
    fn class(self) -> Option<Class> {
        match self {
            DKind::R => Some(Class::R),
            DKind::C => Some(Class::C),
            DKind::I => Some(Class::I),
            DKind::U => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct District {
    pub kind: DKind,
    pub name: String,
    pub rect: Rect,
    /// The direction away from the trunk.
    pub side: (i32, i32),
    /// The district's loop road (the far ends of its streets), built once two streets are.
    pub cross: Option<((i32, i32), (i32, i32))>,
    pub cross_built: bool,
}

/// A road of the plan: a straight drag of `net` from `a` to `b`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Road {
    pub a: (i32, i32),
    pub b: (i32, i32),
    pub net: &'static str,
}

/// One block: a rectangle zoned at once, between two roads. The zone developer lays its lots in rows that face alternate sides, so a block with a road on one side only leaves its inner rows without access (measured: a third of the lots of 3-deep one-road strips); between two roads every row faces one.
#[derive(Clone, Debug)]
pub struct Block {
    pub district: usize,
    /// The roads the block needs, built before it is zoned (in this order).
    pub needs: Vec<Road>,
    pub strip: Rect,
    /// The direction of its first road (for the log).
    pub facing: u8,
    pub order: i32,
    pub zoned: bool,
    pub tries: u32,
    /// The month the robot zoned it (or first saw it zoned).
    pub zoned_month: Option<i32>,
    /// The density it was zoned at: 1 low, 2 medium, 3 high.
    pub density: u8,
}

/// A slot for a utility lot (a plant) facing the trunk.
#[derive(Clone, Debug)]
pub struct Slot {
    pub rect: Rect,
    pub facing: u8,
    pub used: bool,
}

/// The town: where the trunk leaves the city and the path it follows.
#[derive(Clone, Debug)]
pub struct Town {
    /// The border cell of the outside connection (None: a founded city's existing network).
    pub border: Option<(i32, i32)>,
    /// The outward direction at the border.
    pub out: (i32, i32),
    /// The trunk's cells, from the border (or the existing road) inward.
    pub trunk: Vec<(i32, i32)>,
}

/// A lot the brain placed.
#[derive(Clone, Debug)]
pub struct Placed {
    pub role: String,
    pub rect: Rect,
    pub facing: u8,
    pub month: i32,
}

pub struct Brain {
    pub seed: u64,
    rng: u64,
    /// The work area (a founded city's cleared box); None: the whole city.
    pub area: Option<Rect>,
    pub lots: Vec<LotSpec>,
    pub town: Option<Town>,
    pub districts: Vec<District>,
    pub blocks: Vec<Block>,
    pub slots: Vec<Slot>,
    pub placed: Vec<Placed>,
    /// Failed action keys and the month they failed.
    pub failed: BTreeMap<String, i32>,
    /// This month's actions, by id.
    pub issued: BTreeMap<u32, Action>,
    next_id: u32,
    pub month: i32,
    pub conn_month: Option<i32>,
    pub edge_tries: u32,
    /// The robot exited to the region and came back because no edge had a region tile.
    pub reentered: bool,
    /// The month of the last exit and return the brain asked for, and the one it asks for at
    /// the end of this month (the simulators stopped).
    last_reenter: i32,
    want_reenter: Option<String>,
    last_edge_try: i32,
    last_plant: i32,
    last_pump: i32,
    last_tax: i32,
    last_bond: i32,
    last_upzone: i32,
    last_park: i32,
    pub tax: f64,
    pub funding: Option<f64>,
    /// The exploration strip (6x6, away from the plan).
    pub strip: Option<Rect>,
    /// Streets already upgraded for traffic.
    upgraded: BTreeSet<((i32, i32), (i32, i32))>,
    /// The road runs pipes went under.
    piped: BTreeSet<((i32, i32), (i32, i32))>,
    /// Blocks (by index) and lots (by footprint corner) the game's powered grid leaves dark: the
    /// month first seen dark, and the month a line last went toward them.
    dark_since: BTreeMap<(i32, i32), i32>,
    lined: BTreeMap<(i32, i32), i32>,
    /// Zoned lots the game computed without road access: the month first seen.
    noaccess_since: BTreeMap<(i32, i32, i32, i32), i32>,
    /// (power consumption, production, zoned cells) of each month read, to see a power
    /// simulator that does not run.
    power_hist: Vec<(f64, f64, usize)>,
    pub log: Vec<String>,
}

/// The plumbing simulator's record of a water source, for the notes: a type 2 source gives `capacity * efficiency` unless its lot needs power and has none, or its cell's water pollution is over the limit.
pub fn water_note(w: &super::mind::WaterLot) -> String {
    if !w.listed {
        return format!(
            "; the plumbing simulator lists no producer for its building (lot power {}/{})",
            u8::from(w.needs_power),
            u8::from(w.has_power)
        );
    }
    format!(
        "; the plumbing simulator: production {} of capacity {}, efficiency {:.2}, polluted {}, lot needs power {} has power {}",
        w.production,
        w.capacity,
        w.efficiency,
        u8::from(w.polluted),
        u8::from(w.needs_power),
        u8::from(w.has_power)
    )
}

/// The tax rate a player keeps for a residential growth demand `r` (the source demands' sum): about the neutral rate while people want to come, lower when they do not. The canonical city keeps 8..10% (gen/city.lua `tax_guard`); every demand's tax modifier comes from a curve over the rate's history relative to the neutral rate.
pub fn tax_target(r: f64) -> f64 {
    if r >= 600.0 {
        9.0
    } else if r >= 100.0 {
        8.5
    } else if r >= -200.0 {
        8.0
    } else {
        7.0
    }
}

/// xorshift64* (the brain's only randomness, from the seed).
fn mix(seed: u64) -> u64 {
    let s = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0xd1b5_4a32_d192_ed03;
    if s == 0 { 1 } else { s }
}

fn add(p: (i32, i32), d: (i32, i32), k: i32) -> (i32, i32) {
    (p.0 + d.0 * k, p.1 + d.1 * k)
}

fn net_bit(net: &str) -> u16 {
    match crate::NETWORK_NAMES.iter().position(|n| *n == net) {
        Some(i) => 1 << i,
        None => 0,
    }
}

fn net_index(net: &str) -> usize {
    crate::NETWORK_NAMES.iter().position(|n| *n == net).unwrap_or(0)
}

/// A town layout under evaluation: score, town, districts, blocks, slots and a note.
type TownCandidate = (f64, Town, Vec<District>, Vec<Block>, Vec<Slot>, String);

/// A zoned block's or lot's anchor cell, a label and its dark cells.
type LotTarget = ((i32, i32), String, Vec<(i32, i32)>);

/// The best site found so far: score, cells, anchor cell and a rank.
type BestSite = (f64, Vec<(i32, i32)>, (i32, i32), i32);

const SIDE_NAMES: [&str; 4] = ["north", "east", "south", "west"];

/// The edge side (0 north .. 3 west) an outward direction points to.
fn side_of(out: (i32, i32)) -> usize {
    facing_of(out) as usize
}

/// Applies an action to a mind map the way the game would (`PlaceNetwork`: the cells of the drag get the network; `PlaceZone`: free land of the rectangle only, leaving out network and water cells; `PlaceLot`: the footprint). An `edge` road that ends on a border with a region tile across makes the connection. Used for the brain's own projection within a month and by the tests' fake game.
pub fn apply(m: &mut Mind, act: &Act) {
    match act {
        Act::Net { net, a, b, edge } => {
            let bit = net_bit(net);
            m.lay(*a, *b, bit);
            for (x, z) in run_cells(*a, *b) {
                if m.inb(x, z) && bit & SURFACE != 0 && bit & POWERLINE == 0 {
                    m.cell_mut(x, z).zone = 0;
                }
            }
            if *edge {
                let out = ((b.0 - a.0).signum(), (b.1 - a.1).signum());
                if m.neighbour_across(b.0, b.1, out) {
                    let ty = CONNECTION_TYPE_OF_NETWORK[net_index(net)];
                    let c = Conn { ty, x: b.0 + out.0, z: b.1 + out.1 };
                    if !m.conns.contains(&c) {
                        m.conns.push(c);
                    }
                }
            }
        }
        Act::Zone { zone: 0, rect } => {
            // Dezoning clears the zone and the empty lots on it (ZONE_NONE).
            for (x, z) in rect.cells() {
                if m.inb(x, z) {
                    let l = m.cell(x, z).lot;
                    if l != 0 && m.lots.get(l as usize - 1).is_some_and(|l| !l.developed()) {
                        let lot = &mut m.lots[l as usize - 1];
                        lot.zone = 0;
                        lot.access = None;
                        m.cell_mut(x, z).lot = 0;
                    }
                    m.cell_mut(x, z).zone = 0;
                }
            }
        }
        Act::Zone { zone, rect } => {
            for (x, z) in rect.cells() {
                if m.inb(x, z) {
                    let c = m.cell_mut(x, z);
                    if c.net & SURFACE == 0 && !c.water && c.lot == 0 {
                        c.zone = *zone;
                    }
                }
            }
        }
        Act::Lot { rect, facing, .. } => {
            m.lots.push(Lot {
                rect: *rect,
                zone: 15,
                facing: *facing,
                config: 0,
                state: 3,
                powered: false,
                access: None,
            });
            let n = m.lots.len().trunc::<u16>();
            for (x, z) in rect.cells() {
                if m.inb(x, z) {
                    let c = m.cell_mut(x, z);
                    c.lot = n;
                    c.zone = 0;
                }
            }
        }
        _ => {}
    }
}

impl Brain {
    pub fn new(seed: u64, area: Option<Rect>, lots: Vec<LotSpec>) -> Brain {
        Brain {
            seed,
            rng: mix(seed),
            area,
            lots: if lots.is_empty() { default_lots() } else { lots },
            town: None,
            districts: vec![],
            blocks: vec![],
            slots: vec![],
            placed: vec![],
            failed: BTreeMap::new(),
            issued: BTreeMap::new(),
            next_id: 0,
            month: 0,
            conn_month: None,
            edge_tries: 0,
            reentered: false,
            last_reenter: -99,
            want_reenter: None,
            last_edge_try: -99,
            last_plant: -99,
            last_pump: -99,
            last_tax: -99,
            last_bond: -99,
            last_upzone: -99,
            last_park: -99,
            tax: 9.0,
            funding: None,
            strip: None,
            upgraded: BTreeSet::new(),
            piped: BTreeSet::new(),
            dark_since: BTreeMap::new(),
            lined: BTreeMap::new(),
            noaccess_since: BTreeMap::new(),
            power_hist: vec![],
            log: vec![],
        }
    }

    fn next(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn pick(&mut self, n: usize) -> usize {
        if n <= 1 { 0 } else { (self.next() % n as u64).wrap::<usize>() }
    }
    /// A uniform number in [0, 1).
    fn unit(&mut self) -> f64 {
        (self.next() >> 11).to_f64_lossy() / (1u64 << 53).to_f64_lossy()
    }
    /// The best of `cands` (higher score better) or, among those within `tol` of it (relative),
    /// the seed's pick. Returns the index into `cands`.
    fn choose(&mut self, cands: &[f64], tol: f64) -> Option<usize> {
        let best = cands.iter().copied().fold(f64::MIN, f64::max);
        if cands.is_empty() {
            return None;
        }
        let near: Vec<usize> = (0..cands.len()).filter(|&i| cands[i] >= best - tol * best.abs().max(1.0)).collect();
        let k = self.pick(near.len());
        Some(near[k])
    }

    fn area(&self, m: &Mind) -> Rect {
        let full = Rect::new(0, 0, m.w - 1, m.h - 1);
        match self.area {
            Some(a) => Rect::new(a.x1.max(0), a.z1.max(0), a.x2.min(m.w - 1), a.z2.min(m.h - 1)),
            None => full,
        }
    }

    pub fn spec(&self, role: &str) -> Option<LotSpec> {
        self.lots.iter().find(|l| l.role == role).cloned()
    }

    fn failed_recently(&self, key: &str) -> bool {
        self.failed.get(key).is_some_and(|&m| self.month - m < 6)
    }

    fn issue(&mut self, out: &mut Vec<Action>, proj: &mut Mind, act: Act, cause: String) {
        self.next_id += 1;
        let a = Action { id: self.next_id, act, cause };
        apply(proj, &a.act);
        self.issued.insert(a.id, a.clone());
        out.push(a);
    }

    /// The hands' report on action `id`.
    pub fn done(&mut self, id: u32, ok: bool, why: &str) {
        let Some(a) = self.issued.get(&id).cloned() else { return };
        if ok {
            if matches!(a.act, Act::Net { edge: true, .. }) && self.conn_month.is_none() {
                self.conn_month = Some(self.month);
            }
            if let Act::Lot { role, rect, facing, .. } = &a.act
                && !self.placed.iter().any(|p| p.rect == *rect)
            {
                self.placed.push(Placed { role: role.clone(), rect: *rect, facing: *facing, month: self.month });
            }
            return;
        }
        self.log.push(format!("failed #{id} {}: {why}", a.key()));
        self.failed.insert(a.key(), self.month);
        match &a.act {
            Act::Zone { rect, .. } => {
                for b in self.blocks.iter_mut().filter(|b| b.strip == *rect) {
                    b.tries += 1;
                    b.zoned = false;
                    b.zoned_month = None;
                }
            }
            Act::Net { a: p, b: q, .. } => {
                for b in self.blocks.iter_mut().filter(|b| b.needs.iter().any(|r| r.a == *p && r.b == *q)) {
                    b.tries += 1;
                }
            }
            Act::Lot { rect, .. } => {
                for s in self.slots.iter_mut().filter(|s| s.rect == *rect) {
                    s.used = true;
                }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------------------------------
    // Founding: the town site, the trunk and the districts.

    /// A route for a surface network over free land (existing access roads are cheap to follow):
    /// water and cells the network solver cannot take (a step above the type's limit) are out;
    /// slope costs.
    fn land_router<'a>(&self, m: &'a Mind, net: usize, avoid: &'a [bool]) -> Router<'a> {
        let lim = m.step_limit(net);
        Router {
            mind: m,
            turn: 40,
            min_step: 10,
            step: Box::new(move |m: &Mind, a, b| {
                let c = m.cell(b.0, b.1);
                if c.water || m.step(a, b) > lim || m.slope(b.0, b.1) > lim * 1.5 {
                    return None;
                }
                let road = c.net & ACCESS_NETS != 0;
                if !road && !m.free(b.0, b.1) {
                    return None;
                }
                let base: Cost = if road { 4 } else { 10 };
                let av = if avoid[m.idx(b.0, b.1)] { 60 } else { 0 };
                Some(
                    base + (m.step(a, b) * 6.0).trunc_sat::<Cost>()
                        + (m.slope(b.0, b.1) * 3.0).trunc_sat::<Cost>()
                        + av,
                )
            }),
        }
    }

    /// Plans the town on a city with no road to the region yet: for every border cell with a
    /// region tile across (every third one), the trunk A* inward and the districts along it;
    /// the best layout, or the seed's pick among the near-best.
    fn found(&mut self, m: &Mind) {
        let area = self.area(m);
        let reach = m.outside_reach();
        if reach.iter().any(|&b| b) || self.area.is_some() {
            self.found_on_network(m, &reach);
            return;
        }
        let mut cands: Vec<TownCandidate> = vec![];
        let none = vec![false; m.cells.len()];
        let good = |m: &Mind, x: i32, z: i32| m.free(x, z) && m.slope(x, z) <= m.step_limit(0);
        // Room: free gentle cells in a 17x17 square (an integral image).
        let w1 = (m.w + 1).wrap::<usize>();
        let mut sum = vec![0i32; w1 * (m.h + 1).wrap::<usize>()];
        for z in 0..m.h {
            for x in 0..m.w {
                let v = i32::from(good(m, x, z));
                let (xi, zi) = (x.wrap::<usize>(), z.wrap::<usize>());
                sum[(zi + 1) * w1 + xi + 1] = v + sum[zi * w1 + xi + 1] + sum[(zi + 1) * w1 + xi] - sum[zi * w1 + xi];
            }
        }
        let room = |x: i32, z: i32| {
            let (x1, z1, x2, z2) = (
                (x - 8).max(0).wrap::<usize>(),
                (z - 8).max(0).wrap::<usize>(),
                (x + 9).min(m.w).wrap::<usize>(),
                (z + 9).min(m.h).wrap::<usize>(),
            );
            sum[z2 * w1 + x2] - sum[z1 * w1 + x2] - sum[z2 * w1 + x1] + sum[z1 * w1 + x1]
        };
        let want = (m.w.min(m.h) * 7 / 10).clamp(26, 48);
        for side in 0..4usize {
            let out = DIRS[side];
            let inw = (-out.0, -out.1);
            let n = if side % 2 == 0 { m.w } else { m.h };
            let step = ((n - 12) / 8).max(3);
            let mut p = 6 + (self.next() % step.wrap::<u64>()).trunc::<i32>();
            while p < n - 6 {
                let border = match side {
                    0 => (p, 0),
                    1 => (m.w - 1, p),
                    2 => (p, m.h - 1),
                    _ => (0, p),
                };
                p += step;
                if !m.neighbour_across(border.0, border.1, out) || !area.contains(border.0, border.1) {
                    continue;
                }
                // The first leg: four free, gentle cells straight in from the border.
                if (0..4).any(|i| {
                    let c = add(border, inw, i);
                    !m.inb(c.0, c.1) || !good(m, c.0, c.1)
                }) {
                    continue;
                }
                let start = add(border, inw, 3);
                // The land the start reaches, by walking distance.
                let dist = Self::walk_dist(m, start, &good);
                let reached = dist.iter().filter(|d| **d >= 0).count();
                if reached < 600 {
                    continue;
                }
                // Targets: cells about `want` steps away with the most room, the seed breaking ties.
                let mut tg: Vec<(i64, (i32, i32))> = vec![];
                for z in 0..m.h {
                    for x in 0..m.w {
                        let d = dist[m.idx(x, z)];
                        if d >= want - 8 && d <= want {
                            tg.push((
                                i64::from(room(x, z)) * 4 - i64::from(want - d) * 3 + (self.next() % 7).cast_signed(),
                                (x, z),
                            ));
                        }
                    }
                }
                if tg.is_empty() {
                    continue;
                }
                tg.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
                let mut tried: Vec<(i32, i32)> = vec![];
                for &(_, t) in &tg {
                    if tried.len() >= 2 {
                        break;
                    }
                    if tried.iter().any(|u| (u.0 - t.0).abs() + (u.1 - t.1).abs() < 12) {
                        continue;
                    }
                    tried.push(t);
                    let r = self.land_router(m, 0, &none);
                    let Some(path) = r.find(&[start], &|x, z| (x, z) == t, 200_000) else { continue };
                    let mut trunk: Vec<(i32, i32)> = (0..3).map(|i| add(border, inw, i)).collect();
                    trunk.extend(path);
                    // On past the target, straight, while the land is free.
                    let k = trunk.len();
                    let d = (trunk[k - 1].0 - trunk[k - 2].0, trunk[k - 1].1 - trunk[k - 2].1);
                    let mut q = add(trunk[k - 1], d, 1);
                    while trunk.len() < (want + 14).wrap::<usize>()
                        && m.inb(q.0, q.1)
                        && good(m, q.0, q.1)
                        && q.0 > 1
                        && q.1 > 1
                        && q.0 < m.w - 2
                        && q.1 < m.h - 2
                    {
                        trunk.push(q);
                        q = add(q, d, 1);
                    }
                    let turns = straight_runs(&trunk).len().to_f64_lossy();
                    let town = Town { border: Some(border), out, trunk };
                    let Some((score, ds, bs, ss, why)) = self.layout(m, &town) else { continue };
                    let noise = self.unit() * 0.02 * score.abs().max(1.0);
                    let s = score - turns * 3.0 + noise;
                    cands.push((
                        s,
                        town,
                        ds,
                        bs,
                        ss,
                        format!(
                            "{} edge at ({},{}): {why}, {} trunk runs",
                            SIDE_NAMES[side], border.0, border.1, turns
                        ),
                    ));
                }
            }
        }
        let scores: Vec<f64> = cands.iter().map(|c| c.0).collect();
        let Some(k) = self.choose(&scores, 0.03) else {
            self.log.push("no site: no border cell with a region tile across and room for a town".into());
            return;
        };
        let (s, town, ds, bs, ss, why) = cands.swap_remove(k);
        self.log.push(format!("town: {why} (score {s:.0} of {} candidates)", scores.len()));
        self.town = Some(town);
        self.districts = ds;
        self.blocks = bs;
        self.slots = ss;
        self.reserve_strip(m);
    }

    /// Walking distances (4-connected steps over `good` cells) from `start`; -1 unreached.
    fn walk_dist(m: &Mind, start: (i32, i32), good: &dyn Fn(&Mind, i32, i32) -> bool) -> Vec<i32> {
        let mut d = vec![-1i32; m.cells.len()];
        if !m.inb(start.0, start.1) || !good(m, start.0, start.1) {
            return d;
        }
        let mut q = std::collections::VecDeque::new();
        d[m.idx(start.0, start.1)] = 0;
        q.push_back(start);
        while let Some((x, z)) = q.pop_front() {
            let dd = d[m.idx(x, z)];
            for (dx, dz) in DIRS {
                let (nx, nz) = (x + dx, z + dz);
                if m.inb(nx, nz) && d[m.idx(nx, nz)] < 0 && good(m, nx, nz) {
                    d[m.idx(nx, nz)] = dd + 1;
                    q.push_back((nx, nz));
                }
            }
        }
        d
    }

    /// A founded city (Tegel): the region is reached already; the trunk starts at the connected
    /// road nearest to the work area's centre and runs into it.
    fn found_on_network(&mut self, m: &Mind, reach: &[bool]) {
        let area = self.area(m);
        let c = area.center();
        let none = vec![false; m.cells.len()];
        let mut best: Option<((i32, i32), i32)> = None;
        for z in 0..m.h {
            for x in 0..m.w {
                if reach[m.idx(x, z)] && m.has_access_net(x, z) {
                    let d = (x - c.0).abs() + (z - c.1).abs();
                    if best.is_none_or(|b| d < b.1) {
                        best = Some(((x, z), d));
                    }
                }
            }
        }
        let Some((start, _)) = best else {
            self.log.push("no connected road to hang the town on".into());
            return;
        };
        // Into the area, then straight across its longer axis.
        let r = self.land_router(m, 0, &none);
        let inside = area.grow(-2);
        let Some(mut path) = r.find(&[start], &|x, z| inside.contains(x, z), 200_000) else {
            self.log.push(format!("no route from the network at ({},{}) into the work area", start.0, start.1));
            return;
        };
        let last = *path.last().unwrap();
        let dir = if area.x2 - area.x1 >= area.z2 - area.z1 {
            if (last.0 - area.x1) < (area.x2 - last.0) { (1, 0) } else { (-1, 0) }
        } else if (last.1 - area.z1) < (area.z2 - last.1) {
            (0, 1)
        } else {
            (0, -1)
        };
        let mut p = add(last, dir, 1);
        while inside.contains(p.0, p.1) && m.free(p.0, p.1) {
            path.push(p);
            p = add(p, dir, 1);
        }
        let town = Town { border: None, out: (-dir.0, -dir.1), trunk: path };
        if let Some((_, ds, bs, ss, why)) = self.layout(m, &town) {
            self.log.push(format!("town on the existing network at ({},{}): {why}", start.0, start.1));
            self.districts = ds;
            self.blocks = bs;
            self.slots = ss;
        }
        self.town = Some(town);
        self.reserve_strip(m);
    }

    /// The share of `rect`'s cells a district can use (free, dry, gentle).
    fn buildable(m: &Mind, rect: &Rect) -> f64 {
        let mut ok = 0;
        let mut n = 0;
        for (x, z) in rect.cells() {
            n += 1;
            if m.inb(x, z) && m.free(x, z) && m.slope(x, z) <= 4.0 {
                ok += 1;
            }
        }
        if n == 0 { 0.0 } else { f64::from(ok) / f64::from(n) }
    }

    /// Districts along the trunk: I (near the edge), U across from it, C, then R. Returns the
    /// score, the districts, their blocks, the plant slots and a description; None when even
    /// the R and I districts do not fit.
    #[allow(clippy::type_complexity)]
    fn layout(&mut self, m: &Mind, town: &Town) -> Option<(f64, Vec<District>, Vec<Block>, Vec<Slot>, String)> {
        let path = &town.trunk;
        // Index ranges of the straight runs.
        let mut runs: Vec<(usize, usize, (i32, i32))> = vec![];
        let mut i = 0;
        while i + 1 < path.len() {
            let d = (path[i + 1].0 - path[i].0, path[i + 1].1 - path[i].1);
            let mut j = i + 1;
            while j + 1 < path.len() && (path[j + 1].0 - path[j].0, path[j + 1].1 - path[j].1) == d {
                j += 1;
            }
            runs.push((i, j, d));
            i = j;
        }
        // Lengths along the trunk: 7n + 1 for the street districts (a street at both ends).
        // Lengths along the trunk: a street at both ends, `spacing * n + 1`.
        let pref_i = [16usize, 22][self.pick(2)];
        let pref_c = [12usize, 14][self.pick(2)];
        let pref_r = [22usize, 29][self.pick(2)];
        let di = 9 + self.pick(3).trunc::<i32>();
        let dr = 9 + self.pick(4).trunc::<i32>();
        let mut ds: Vec<District> = vec![];
        let mut bs: Vec<Block> = vec![];
        let mut ss: Vec<Slot> = vec![];
        let mut score = 0.0;
        let mut cursor = if town.border.is_some() { 3usize } else { 1 };
        let mut desc = vec![];
        // A range of `len` path cells within one run, from `cursor` on.
        let find_range = |cursor: usize, len: usize| -> Option<(usize, (i32, i32))> {
            for &(a, b, d) in &runs {
                let s = cursor.max(a + usize::from(a != 0));
                if s + len <= b + 1 && s + len <= path.len() {
                    return Some((s, d));
                }
            }
            None
        };
        let perp = |d: (i32, i32)| [(-d.1, d.0), (d.1, -d.0)];
        let rect_of = |a: usize, len: usize, s: (i32, i32), t1: i32, t2: i32| {
            let p = add(path[a], s, t1);
            let q = add(path[a + len - 1], s, t2);
            Rect::new(p.0, p.1, q.0, q.1)
        };
        // A district rectangle may not hold a trunk cell or touch another district.
        let clear = |r: &Rect, ds: &[District]| -> bool {
            !path.iter().any(|&(x, z)| r.contains(x, z))
                && !ds.iter().any(|d| d.rect.grow(1).intersects(r))
                && r.x1 >= 1
                && r.z1 >= 1
                && r.x2 < m.w - 1
                && r.z2 < m.h - 1
        };
        // I: the first range near the edge that is buildable on one side, longest first.
        let mut got_i = None;
        for li in [pref_i, 16, 13] {
            let Some((ai, dir_i)) = find_range(cursor, li) else { continue };
            let sides = perp(dir_i);
            let k0 = self.pick(2);
            let cand = [sides[k0], sides[1 - k0]];
            let mut best: Option<((i32, i32), f64)> = None;
            for s in cand {
                let r = rect_of(ai, li, s, 1, di);
                let f = Self::buildable(m, &r);
                if clear(&r, &ds) && f >= 0.6 && best.is_none_or(|b| f > b.1 + 0.05) {
                    best = Some((s, f));
                }
            }
            if let Some((s, f)) = best {
                got_i = Some((ai, li, dir_i, s, f));
                break;
            }
        }
        let (ai, li, dir_i, si, fi) = got_i?;
        let ri = rect_of(ai, li, si, 1, di);
        score += 150.0 * fi;
        ds.push(District { kind: DKind::I, name: "I1".into(), rect: ri, side: si, cross: None, cross_built: false });
        self.street_blocks(m, path, ai, li, dir_i, si, di, ds.len() - 1, "Road", I_SPACING, &mut ds, &mut bs);
        desc.push(format!("I1 {}x{} at ({},{})", ri.x2 - ri.x1 + 1, ri.z2 - ri.z1 + 1, ri.x1, ri.z1));
        // U: plant slots across the trunk from the industry.
        let su = (-si.0, -si.1);
        for k in 0..2 {
            let a = ai + 1 + 5 * k;
            if a + 4 <= ai + li {
                let r = rect_of(a, 4, su, 1, 4);
                if clear(&r, &ds) && Self::buildable(m, &r) >= 0.99 {
                    ss.push(Slot { rect: r, facing: facing_of(si), used: false });
                }
            }
        }
        if !ss.is_empty() {
            let r = ss
                .iter()
                .map(|s| s.rect)
                .reduce(|a, b| Rect::new(a.x1.min(b.x1), a.z1.min(b.z1), a.x2.max(b.x2), a.z2.max(b.z2)))
                .unwrap();
            ds.push(District { kind: DKind::U, name: "U1".into(), rect: r, side: su, cross: None, cross_built: false });
            score += 20.0;
        }
        cursor = ai + li + 1;
        // C along the trunk (both sides), the longest that fits.
        let lc_ok = [pref_c, 10, 8].into_iter().find(|&l| find_range(cursor, l).is_some());
        if let Some((lc, (ac, dir_c))) = lc_ok.and_then(|l| find_range(cursor, l).map(|r| (l, r))) {
            let mut any = false;
            for s in perp(dir_c) {
                // Its loop: a stub at each end and a back road 4 cells off the trunk.
                let r = rect_of(ac, lc, s, 1, 4);
                if clear(&r, &ds) && Self::buildable(m, &r) >= 0.6 {
                    any = true;
                    ds.push(District {
                        kind: DKind::C,
                        name: format!("C{}", ds.iter().filter(|d| d.kind == DKind::C).count() + 1),
                        rect: r,
                        side: s,
                        cross: None,
                        cross_built: false,
                    });
                    Self::loop_block(m, path, ac, lc, s, ds.len() - 1, &mut bs);
                    score += 40.0 * Self::buildable(m, &r);
                }
            }
            if any {
                desc.push(format!("C along the trunk for {lc}"));
            }
            cursor = ac + lc + 1;
        }
        // R, at least SEPARATION from I, the longest that fits.
        let mut placed_r = false;
        'r: for lr in [pref_r, 22, 15] {
            let mut c = cursor;
            while let Some((ar, dir_r)) = find_range(c, lr) {
                let sides = perp(dir_r);
                let k0 = self.pick(2);
                let cand = [sides[k0], sides[1 - k0]];
                let mut best: Option<((i32, i32), f64)> = None;
                for s in cand {
                    let r = rect_of(ar, lr, s, 1, dr);
                    let f = Self::buildable(m, &r);
                    if r.gap(&ri) >= SEPARATION && clear(&r, &ds) && f >= 0.6 && best.is_none_or(|b| f > b.1 + 0.05) {
                        best = Some((s, f));
                    }
                }
                if let Some((sr, f)) = best {
                    let r = rect_of(ar, lr, sr, 1, dr);
                    ds.push(District {
                        kind: DKind::R,
                        name: "R1".into(),
                        rect: r,
                        side: sr,
                        cross: None,
                        cross_built: false,
                    });
                    self.street_blocks(
                        m,
                        path,
                        ar,
                        lr,
                        dir_r,
                        sr,
                        dr,
                        ds.len() - 1,
                        "Street",
                        R_SPACING,
                        &mut ds,
                        &mut bs,
                    );
                    score += 200.0 * f * (lr.to_f64_lossy() / 28.0);
                    desc.push(format!(
                        "R1 {}x{} at ({},{}), {} cells from I1",
                        r.x2 - r.x1 + 1,
                        r.z2 - r.z1 + 1,
                        r.x1,
                        r.z1,
                        r.gap(&ri)
                    ));
                    placed_r = true;
                    break 'r;
                }
                c += 2;
            }
        }
        if !placed_r {
            return None;
        }
        Some((score, ds, bs, ss, desc.join(", ")))
    }

    /// The blocks of an R or I district on path range [a, a + len) (len = `spacing` * n + 1), side `s`, depth `d`: a street every `spacing` cells perpendicular to the trunk, the first at `a` and the last at `a + len - 1`, one block between each two, zoned at once, and the loop road across the far ends. Residential: [`R_SPACING`], 6 x d blocks, every lot row facing a road (the zone developer's R and C lots are 2 or 3 deep, in rows facing alternate sides). Industry: [`I_SPACING`], 2 x d blocks, every cell touching a street (its lots are 1x1).
    #[allow(clippy::too_many_arguments)]
    fn street_blocks(
        &mut self,
        m: &Mind,
        path: &[(i32, i32)],
        a: usize,
        len: usize,
        dir: (i32, i32),
        s: (i32, i32),
        d: i32,
        di: usize,
        net: &'static str,
        spacing: usize,
        ds: &mut [District],
        bs: &mut Vec<Block>,
    ) {
        let mut ks = vec![];
        let mut k = a;
        while k < a + len && k < path.len() {
            ks.push(k);
            k += spacing;
        }
        if ks.len() < 2 {
            return;
        }
        // The loop row past the far ends (t = d + 1), when it is free land inside the city.
        let cross = if ks.len() >= 2 {
            let p = add(path[ks[0]], s, d + 1);
            let q = add(path[*ks.last().unwrap()], s, d + 1);
            let ok = run_cells(p, q).iter().all(|&(x, z)| {
                x > 0 && z > 0 && x < m.w - 1 && z < m.h - 1 && m.free(x, z) && m.slope(x, z) <= m.step_limit(0)
            });
            if ok { Some((p, q)) } else { None }
        } else {
            None
        };
        let reach = if cross.is_some() { d + 1 } else { d };
        // Dragged from the trunk's own cell, a street makes its intersection there; with a loop
        // row it ends on that row, where the loop road's drag passes over it.
        let roads: Vec<Road> = ks.iter().map(|&k| Road { a: path[k], b: add(path[k], s, reach), net }).collect();
        // A street the road cannot take (a step over its limit) drops the
        // blocks beside it.
        let lim = m.step_limit(net_index(net));
        let ok_road =
            |r: &Road| run_cells(r.a, r.b).windows(2).all(|w| m.inb(w[1].0, w[1].1) && m.step(w[0], w[1]) <= lim);
        let cross = cross.filter(|&(p, q)| run_cells(p, q).windows(2).all(|w| m.step(w[0], w[1]) <= lim));
        for j in 0..ks.len() - 1 {
            if !ok_road(&roads[j]) || !ok_road(&roads[j + 1]) {
                continue;
            }
            let p = add(path[ks[j] + 1], s, 1);
            let q = add(path[ks[j + 1] - 1], s, d);
            bs.push(Block {
                district: di,
                needs: vec![roads[j], roads[j + 1]],
                strip: Rect::new(p.0, p.1, q.0, q.1),
                facing: facing_of((-dir.0, -dir.1)),
                order: j.trunc::<i32>(),
                zoned: false,
                tries: 0,
                zoned_month: None,
                density: 0,
            });
        }
        ds[di].cross = cross;
    }

    /// The block of a C district on path range [a, a + len), side `s`: shops 3 deep between the
    /// trunk and a back road 4 cells off it, with a stub at each end joining the two (the loop).
    fn loop_block(m: &Mind, path: &[(i32, i32)], a: usize, len: usize, s: (i32, i32), di: usize, bs: &mut Vec<Block>) {
        let (p0, p1) = (path[a], path[a + len - 1]);
        let stub1 = Road { a: p0, b: add(p0, s, 4), net: "Road" };
        let back = Road { a: add(p0, s, 4), b: add(p1, s, 4), net: "Road" };
        let stub2 = Road { a: p1, b: add(p1, s, 4), net: "Road" };
        let lim = m.step_limit(0);
        if ![stub1, back, stub2]
            .iter()
            .all(|r| run_cells(r.a, r.b).windows(2).all(|w| m.inb(w[1].0, w[1].1) && m.step(w[0], w[1]) <= lim))
        {
            return;
        }
        let p = add(path[a + 1], s, 1);
        let q = add(path[a + len - 2], s, 3);
        bs.push(Block {
            district: di,
            needs: vec![stub1, back, stub2],
            strip: Rect::new(p.0, p.1, q.0, q.1),
            facing: facing_of((-s.0, -s.1)),
            order: 0,
            zoned: false,
            tries: 0,
            zoned_month: None,
            density: 0,
        });
    }

    /// A 6x6 piece of free land for the exploration actions, away from the plan.
    fn reserve_strip(&mut self, m: &Mind) {
        let area = self.area(m);
        let mut best: Option<(Rect, i32)> = None;
        let mut z = area.z1 + 1;
        while z + 6 <= area.z2 {
            let mut x = area.x1 + 1;
            while x + 6 <= area.x2 {
                let r = Rect::new(x, z, x + 5, z + 5);
                if r.cells().all(|(x, z)| m.free(x, z) && m.slope(x, z) <= 4.0) && !self.reserved_any(&r.grow(2)) {
                    let d = self.districts.iter().map(|d| d.rect.gap(&r)).min().unwrap_or(99);
                    let near = (d - 6).abs();
                    if best.is_none_or(|b| near < b.1) {
                        best = Some((r, near));
                    }
                }
                x += 3;
            }
            z += 3;
        }
        self.strip = best.map(|b| b.0);
    }

    /// True when `r` touches a planned district, slot or the trunk.
    fn reserved_any(&self, r: &Rect) -> bool {
        self.districts.iter().any(|d| {
            d.rect.grow(1).intersects(r) || d.cross.is_some_and(|(a, b)| Rect::new(a.0, a.1, b.0, b.1).intersects(r))
        }) || self.town.as_ref().is_some_and(|t| t.trunk.iter().any(|&(x, z)| r.contains(x, z)))
    }

    /// Per cell: planned for something not built yet (the plan's land, which other uses avoid).
    fn reserved_cells(&self, m: &Mind) -> Vec<bool> {
        let mut v = vec![false; m.cells.len()];
        let mark = |r: &Rect, v: &mut Vec<bool>| {
            for (x, z) in r.cells() {
                if m.inb(x, z) {
                    v[m.idx(x, z)] = true;
                }
            }
        };
        for b in &self.blocks {
            if !b.zoned {
                mark(&b.strip, &mut v);
            }
            for r in &b.needs {
                mark(&Rect::new(r.a.0, r.a.1, r.b.0, r.b.1), &mut v);
            }
        }
        for d in &self.districts {
            if let Some((p, q)) = d.cross {
                mark(&Rect::new(p.0, p.1, q.0, q.1), &mut v);
            }
        }
        for s in &self.slots {
            if !s.used {
                mark(&s.rect, &mut v);
            }
        }
        if let Some(t) = &self.town {
            for &(x, z) in &t.trunk {
                if m.inb(x, z) {
                    v[m.idx(x, z)] = true;
                }
            }
        }
        if let Some(s) = self.strip {
            mark(&s, &mut v);
        }
        v
    }

    // ------------------------------------------------------------------------------------------
    // The month.

    /// The cells cars reach: from the region when a connection exists, else from the trunk (the
    /// town still works inside while the connection waits).
    pub fn town_reach(&self, m: &Mind) -> Vec<bool> {
        let r = m.outside_reach();
        if r.iter().any(|&b| b) {
            return r;
        }
        let starts: Vec<(i32, i32)> =
            self.town.as_ref().map_or_default(|t| t.trunk.iter().copied().filter(|&(x, z)| m.drivable(x, z)).collect());
        // The trunk's largest joined piece (its first built cell may be a stray one).
        let mut best = vec![false; m.cells.len()];
        let mut best_n = 0;
        let mut seen = vec![false; m.cells.len()];
        for s in starts {
            if seen[m.idx(s.0, s.1)] {
                continue;
            }
            let f = m.road_flood(&[s]);
            let n = f.iter().filter(|&&b| b).count();
            for (i, b) in f.iter().enumerate() {
                if *b {
                    seen[i] = true;
                }
            }
            if n > best_n {
                best_n = n;
                best = f;
            }
        }
        best
    }

    /// One month of decisions.
    pub fn decide(&mut self, m: &Mind, inp: &Input) -> Vec<Action> {
        self.month = inp.month;
        self.issued.clear();
        self.log.clear();
        let mut out = vec![];
        if self.town.is_none() {
            // No region tile across any edge and no road to the region yet: the city has not
            // learned its region (the game window's founded tile, mayor.lua notes `edges:`). A
            // player waits a month, then exits to the region and comes back; three months on,
            // the town is founded anyway (its trunk ends on an edge; the connection waits).
            let blind = m.edges.iter().all(|e| e.iter().all(|b| !b))
                && self.area.is_none()
                && !m.outside_reach().iter().any(|&b| b);
            if blind && self.month < 3 {
                if self.month >= 1 && !self.reentered {
                    self.reentered = true;
                    let mut proj = m.clone();
                    let cause = format!(
                        "edges: no region tile across any edge in month {} ({}); exit to the region and back so the city reads its region again",
                        self.month, m.stats.region
                    );
                    self.issue(&mut out, &mut proj, Act::Reenter, cause);
                } else {
                    self.log.push(format!("edges: no region tile across any edge yet; waiting ({})", m.stats.region));
                }
                return out;
            }
            if blind {
                let mut seen = m.clone();
                for e in &mut seen.edges {
                    e.fill(true);
                }
                self.log.push(
                    "edges: still no region tile across any edge; the town is founded on every edge alike".into(),
                );
                self.found(&seen);
            } else {
                self.found(m);
                if self.town.is_none() && self.area.is_none() {
                    // The region tiles lie across edges without land (a coastal tile at the
                    // region's border: the game window's sandbox region hands out such tiles):
                    // the town goes on the land anyway, its trunk ending on a land edge with no
                    // tile across, so no neighbour connection is asked for.
                    let mut seen = m.clone();
                    for e in &mut seen.edges {
                        e.fill(true);
                    }
                    self.found(&seen);
                    if let Some(t) = self.town.as_mut()
                        && let Some(b) = t.border.filter(|&b| !m.neighbour_across(b.0, b.1, t.out))
                    {
                        t.border = None;
                        self.log.push(format!("edges: no edge with land has a region tile across; the town is founded on the land, its trunk ending at ({},{}) without a neighbour connection", b.0, b.1));
                    }
                }
            }
        }
        let mut proj = m.clone();
        let has_conn = m.drivable_conns().next().is_some();
        if has_conn && self.conn_month.is_none() {
            self.conn_month = Some(self.month);
        }
        self.sync(m);
        self.note_game(m);
        // Where the game's power does not reach (its powered grid), per district.
        for d in self.districts.iter().filter(|d| d.kind != DKind::U) {
            let cells: Vec<&super::mind::Cell> = d
                .rect
                .cells()
                .filter(|&(x, z)| m.inb(x, z))
                .map(|(x, z)| m.cell(x, z))
                .filter(|c| c.zone != 0)
                .collect();
            let lit = cells.iter().filter(|c| c.power == 2).count();
            if !cells.is_empty() && lit * 10 < cells.len() * 9 {
                self.log.push(format!("power: {} has {lit} of {} zoned cells energized", d.name, cells.len()));
            }
        }
        self.rule_outside(&mut proj, has_conn, &mut out);
        self.rule_disconnected(&mut proj, &mut out);
        self.rule_access(&mut proj, &mut out);
        self.rule_power(&mut proj, &mut out);
        self.rule_water(&mut proj, &mut out);
        self.rule_demand(&mut proj, &mut out);
        self.rule_services(&mut proj, inp, &mut out);
        self.rule_parks(&mut proj, &mut out);
        self.rule_traffic(&mut proj, &mut out);
        self.rule_money(m, &mut out);
        if let Some(cause) = self.want_reenter.take() {
            self.issue(&mut out, &mut proj, Act::Reenter, cause);
        }
        out
    }

    /// The game's numbers behind the rules, as notes: the growth developers' source demands, the
    /// water sources, the region lookups when no edge has a tile across, the zoned lots the game
    /// computed without road access.
    fn note_game(&mut self, m: &Mind) {
        let st = &m.stats;
        if !st.source.is_empty() {
            let v: Vec<String> = st
                .source
                .iter()
                .map(|s| {
                    format!(
                        "{:x}:{:.0}{}",
                        s.sub,
                        s.active,
                        if s.cap > 0.0 { format!("/cap{:.2}", s.cap) } else { String::new() }
                    )
                })
                .collect();
            self.log.push(format!(
                "demand (source demands, active): R {:.0} C {:.0} I {:.0} Ag {:.0} | {}",
                st.demand_r,
                st.demand_c,
                st.demand_i,
                st.demand_ag,
                v.join(" ")
            ));
        }
        for w in &st.water_lots {
            let f = st.water_funding.map_or_default(|f| format!(", the water department funded {:.0}%", f * 100.0));
            self.log.push(format!("water source {:08x} at ({},{}){}{f}", w.config, w.x, w.z, water_note(w)));
        }
        if m.edges.iter().all(|e| e.iter().all(|b| !b)) {
            self.log.push(format!("edges: no region tile across any edge; {}", st.region));
        }
        let bad: Vec<&Lot> =
            m.lots.iter().filter(|l| l.kind() == super::mind::LotKind::Zoned && l.access == Some(false)).collect();
        if !bad.is_empty() {
            let by: Vec<String> = [Class::R, Class::C, Class::I]
                .iter()
                .map(|&c| format!("{} {}", c.letter(), bad.iter().filter(|l| zone_class(l.zone) == Some(c)).count()))
                .collect();
            let v: Vec<String> = bad
                .iter()
                .take(40)
                .map(|l| {
                    format!(
                        "{}x{}@({},{})z{}f{}",
                        l.rect.x2 - l.rect.x1 + 1,
                        l.rect.z2 - l.rect.z1 + 1,
                        l.rect.x1,
                        l.rect.z1,
                        l.zone,
                        l.facing
                    )
                })
                .collect();
            self.log.push(format!(
                "access: {} zoned lots without road access (the game's flag; {}): {}",
                bad.len(),
                by.join(", "),
                v.join(" ")
            ));
        }
    }

    /// The plan against what the game shows: blocks zoned (their strip mostly zoned), slots
    /// taken, plants and pumps the robot placed that are gone.
    fn sync(&mut self, m: &Mind) {
        for b in &mut self.blocks {
            let cells: Vec<(i32, i32)> = b.strip.cells().filter(|&(x, z)| m.inb(x, z)).collect();
            let zoned = cells.iter().filter(|&&(x, z)| m.cell(x, z).zone != 0 || m.cell(x, z).lot != 0).count();
            // A block the robot zoned stays zoned in the plan (its lots without access are
            // dezoned on purpose, rule_access).
            b.zoned = (!cells.is_empty() && zoned * 2 >= cells.len()) || b.zoned_month.is_some();
            if b.zoned && b.zoned_month.is_none() {
                b.zoned_month = Some(self.month);
                b.density = 1;
            }
        }
        for s in &mut self.slots {
            if s.rect.cells().any(|(x, z)| m.inb(x, z) && m.cell(x, z).lot != 0) {
                s.used = true;
            }
        }
        self.placed.retain(|p| p.rect.cells().any(|(x, z)| m.inb(x, z) && m.cell(x, z).lot != 0));
        for d in &mut self.districts {
            if let Some((p, q)) = d.cross {
                d.cross_built = run_cells(p, q).iter().all(|&(x, z)| m.has_access_net(x, z));
            }
        }
    }

    fn run_built(m: &Mind, a: (i32, i32), b: (i32, i32), bits: u16) -> bool {
        run_cells(a, b).iter().all(|&(x, z)| m.inb(x, z) && m.cell(x, z).net & bits != 0)
    }

    /// 1. The outside connection.
    fn rule_outside(&mut self, proj: &mut Mind, has_conn: bool, out: &mut Vec<Action>) {
        let Some(town) = self.town.clone() else { return };
        let runs = straight_runs(&town.trunk);
        if let Some(border) = town.border
            && !has_conn
        {
            let due = self.edge_tries < 4 || self.month - self.last_edge_try >= 12;
            if due {
                // The run that touches the border, dragged from the town onto the border.
                let (first_a, first_b) = runs[0];
                let inner = if first_a == border { first_b } else { first_a };
                self.edge_tries += 1;
                self.last_edge_try = self.month;
                let side = SIDE_NAMES[side_of(town.out)];
                let cause = format!(
                    "outside first: no neighbour connection yet; the trunk leaves the town by the {side} edge at ({},{}), a region tile lies across; dragged {} cells onto the border going out so the network tool offers the connection (AttemptNeighborConnections), try {}",
                    border.0,
                    border.1,
                    run_cells(inner, border).len(),
                    self.edge_tries
                );
                self.issue(out, proj, Act::Net { net: "Road", a: inner, b: border, edge: true }, cause);
            }
        }
        // The rest of the trunk, from the border inward.
        let n = runs.len();
        for (k, &(a, b)) in runs.iter().enumerate() {
            if Self::run_built(proj, a, b, ACCESS_NETS) {
                continue;
            }
            let key = format!("net Road {} {} {} {}", a.0, a.1, b.0, b.1);
            if self.failed_recently(&key) {
                continue;
            }
            let cause = format!(
                "trunk run {}/{n}: from ({},{}) to ({},{}) toward the town (A* over free land, no water, steps under the road's limit)",
                k + 1,
                a.0,
                a.1,
                b.0,
                b.1
            );
            self.issue(out, proj, Act::Net { net: "Road", a, b, edge: false }, cause);
        }
    }

    /// 2. Disconnected things: roads the town does not reach (a connector, A*), and the robot's
    ///    lots without connected frontage (a road from their front to the network).
    fn rule_disconnected(&mut self, proj: &mut Mind, out: &mut Vec<Action>) {
        let reach = self.town_reach(proj);
        if !reach.iter().any(|&b| b) {
            return;
        }
        let area = self.area(proj);
        // Road components in the work area the town does not reach.
        let mut seen = vec![false; proj.cells.len()];
        let mut done = 0;
        let mut attempts = 0;
        for z in area.z1..=area.z2 {
            for x in area.x1..=area.x2 {
                let i = proj.idx(x, z);
                if done >= 1 || attempts >= 3 || seen[i] || reach[i] || !proj.has_access_net(x, z) {
                    continue;
                }
                let comp = proj.road_flood(&[(x, z)]);
                let cells: Vec<(i32, i32)> = (0..proj.cells.len())
                    .filter(|&j| comp[j])
                    .map(|j| ((j.trunc::<i32>()) % proj.w, (j.trunc::<i32>()) / proj.w))
                    .collect();
                for &(cx, cz) in &cells {
                    seen[proj.idx(cx, cz)] = true;
                }
                if cells.len() < 2 {
                    continue;
                }
                attempts += 1;
                let resv = vec![false; proj.cells.len()];
                let r = self.land_router(proj, 0, &resv);
                let Some(path) = r.find(&cells, &|x, z| reach[proj.idx(x, z)], 60_000) else { continue };
                let runs = straight_runs(&path);
                drop(r);
                for (a, b) in runs {
                    if Self::run_built(proj, a, b, ACCESS_NETS) {
                        continue;
                    }
                    let cause = format!(
                        "connected: a road of {} cells at ({},{}) is not reached from the town; connector ({},{})-({},{})",
                        cells.len(),
                        x,
                        z,
                        a.0,
                        a.1,
                        b.0,
                        b.1
                    );
                    self.issue(out, proj, Act::Net { net: "Road", a, b, edge: false }, cause);
                }
                done += 1;
            }
        }
        // The robot's lots without connected frontage.
        let reach = self.town_reach(proj);
        let placed = self.placed.clone();
        for p in placed {
            if proj.has_connected_frontage(&p.rect, p.facing, 15, &reach) {
                continue;
            }
            let fronts: Vec<(i32, i32)> = proj
                .access_cells(&p.rect, p.facing, 15)
                .into_iter()
                .filter(|&(x, z)| proj.free(x, z) || proj.has_access_net(x, z))
                .collect();
            if fronts.is_empty() {
                self.log.push(format!("{} at ({},{}) has no free front cell", p.role, p.rect.x1, p.rect.z1));
                continue;
            }
            let resv = vec![false; proj.cells.len()];
            let r = self.land_router(proj, 0, &resv);
            let Some(path) = r.find(&fronts, &|x, z| reach[proj.idx(x, z)], 100_000) else { continue };
            drop(r);
            for (a, b) in straight_runs(&path) {
                if Self::run_built(proj, a, b, ACCESS_NETS) {
                    continue;
                }
                let cause = format!(
                    "connected: the {} at ({},{}) has no frontage on a connected road; road ({},{})-({},{})",
                    p.role, p.rect.x1, p.rect.z1, a.0, a.1, b.0, b.1
                );
                self.issue(out, proj, Act::Net { net: "Road", a, b, edge: false }, cause);
            }
        }
    }

    /// 2b. Road access, the game's own answer: an empty zoned lot the game computed without road access in two reads running is dezoned (its cells only; the block stays zoned in the plan, so it is not zoned again). A lot without access never develops: the lot's cached road-access answer is what the developers see; zone type 0 clears a zone (`ZONE_NONE`).
    fn rule_access(&mut self, proj: &mut Mind, out: &mut Vec<Action>) {
        let bad: Vec<Rect> = proj
            .lots
            .iter()
            .filter(|l| l.kind() == super::mind::LotKind::Zoned && l.access == Some(false) && !l.developed())
            .map(|l| l.rect)
            .collect();
        let keys: BTreeSet<(i32, i32, i32, i32)> = bad.iter().map(|r| (r.x1, r.z1, r.x2, r.z2)).collect();
        self.noaccess_since.retain(|k, _| keys.contains(k));
        let month = self.month;
        let mut n = 0;
        for r in bad {
            let k = (r.x1, r.z1, r.x2, r.z2);
            let since = *self.noaccess_since.entry(k).or_insert(month);
            if month - since < 1
                || n >= 12
                || self.failed_recently(&format!("zone 0 {} {} {} {}", r.x1, r.z1, r.x2, r.z2))
            {
                continue;
            }
            n += 1;
            let cause = format!(
                "access: the game finds the zoned lot {}x{} at ({},{}) without road access since month {since} (CalculateRoadAccess): dezoned, it would never develop",
                r.x2 - r.x1 + 1,
                r.z2 - r.z1 + 1,
                r.x1,
                r.z1
            );
            self.issue(out, proj, Act::Zone { zone: 0, rect: r }, cause);
        }
    }

    /// A site for lot `spec`: free land with frontage (the facing edge) on a road `reach` covers,
    /// within `radius` of `near`, not reserved by the plan, gentle; `ok` filters. The nearest
    /// (plus a little seeded noise), as (footprint, facing, distance).
    fn find_site(
        &mut self,
        m: &Mind,
        spec: &LotSpec,
        near: (i32, i32),
        radius: i32,
        reach: &[bool],
        ok: &dyn Fn(&Rect) -> bool,
    ) -> Option<(Rect, u8, i32)> {
        let resv = self.reserved_cells(m);
        let area = self.area(m);
        let mut cands: Vec<(f64, (Rect, u8, i32))> = vec![];
        for z in (near.1 - radius).max(area.z1)..=(near.1 + radius).min(area.z2) {
            for x in (near.0 - radius).max(area.x1)..=(near.0 + radius).min(area.x2) {
                for f in 0..4u8 {
                    let (fw, fd) = if f % 2 == 0 { (spec.w, spec.d) } else { (spec.d, spec.w) };
                    let r = Rect::new(x, z, x + fw - 1, z + fd - 1);
                    if !area.contains(r.x2, r.z2) {
                        continue;
                    }
                    if !r.cells().all(|(cx, cz)| m.free(cx, cz) && !resv[m.idx(cx, cz)] && m.slope(cx, cz) <= 3.0) {
                        continue;
                    }
                    let front = r.edge_row(f);
                    if !front.cells().any(|(cx, cz)| m.inb(cx, cz) && m.has_access_net(cx, cz) && reach[m.idx(cx, cz)])
                    {
                        continue;
                    }
                    if !ok(&r) {
                        continue;
                    }
                    let key = format!("lot {} {} {}", spec.role, r.x1, r.z1);
                    if self.failed_recently(&key) {
                        continue;
                    }
                    let c = r.center();
                    let d = (c.0 - near.0).abs() + (c.1 - near.1).abs();
                    cands.push((-f64::from(d), (r, f, d)));
                }
            }
        }
        let scores: Vec<f64> = cands.iter().map(|c| c.0).collect();
        let k = self.choose(&scores, 0.0)?;
        Some(cands[k].1)
    }

    fn plant_count(&self) -> usize {
        self.placed.iter().filter(|p| p.role == "coal" || p.role == "gas").count()
    }

    /// 3. Power.
    fn rule_power(&mut self, proj: &mut Mind, out: &mut Vec<Action>) {
        let st = proj.stats.clone();
        let plants_game = st.plants.trunc_sat::<usize>();
        let mine = self.plant_count();
        let zoned_any = proj.cells.iter().any(|c| c.zone != 0);
        let mut need: Option<String> = None;
        if plants_game == 0 && mine == 0 && (zoned_any || !self.blocks.is_empty()) {
            need = Some("power: no plant yet".into());
        } else if st.power_prod > 0.0 && st.power_cons > 0.85 * st.power_prod && self.month - self.last_plant >= 3 {
            need = Some(format!("power: consumption {} > 85% of production {}", st.power_cons, st.power_prod));
        }
        if let Some(why) = need {
            let role = if (mine + plants_game) % 3 == 2 { "gas" } else { "coal" };
            if let Some(spec) = self.spec(role) {
                let reach = self.town_reach(proj);
                let slot = self.slots.iter().position(|s| {
                    !s.used
                        && proj.has_connected_frontage(&s.rect, s.facing, 15, &reach)
                        && s.rect.cells().all(|(x, z)| proj.free(x, z))
                });
                let site = if let Some(k) = slot {
                    self.slots[k].used = true;
                    let s = self.slots[k].clone();
                    Some((s.rect, s.facing, format!("utility slot {} across the trunk from the industry", k + 1)))
                } else {
                    let near = self
                        .districts
                        .iter()
                        .find(|d| d.kind == DKind::I)
                        .map(|d| d.rect.center())
                        .or_else(|| self.town.as_ref().map(|t| t.trunk[t.trunk.len() / 3]))
                        .unwrap_or((proj.w / 2, proj.h / 2));
                    let r_dist: Vec<Rect> =
                        self.districts.iter().filter(|d| d.kind == DKind::R).map(|d| d.rect).collect();
                    let ok = move |r: &Rect| r_dist.iter().all(|d| d.gap(r) >= SEPARATION / 2);
                    self.find_site(proj, &spec, near, 20, &reach, &ok)
                        .map(|(r, f, d)| (r, f, format!("free site {d} cells from the industry")))
                };
                if let Some((rect, facing, where_)) = site {
                    let front = rect.edge_row(facing);
                    let cause = format!(
                        "{why}; {} at ({},{}) {where_}, frontage on the connected road at ({},{}) facing {}",
                        spec.name, rect.x1, rect.z1, front.x1, front.z1, SIDE_NAMES[facing as usize]
                    );
                    self.last_plant = self.month;
                    self.issue(out, proj, Act::Lot { role: role.into(), name: spec.name.clone(), rect, facing }, cause);
                } else {
                    self.log.push(format!("{why}: no site with frontage"));
                }
            }
        }
        self.rule_power_model(proj, out);
        self.rule_power_game(proj, out);
    }

    /// The router of a power line: free land and road crossings (not rail or highways), no
    /// water, zone or lot cells, steps under the line's limit; reserved land costs more.
    fn line_router<'a>(proj: &'a Mind, resv: &'a [bool]) -> Router<'a> {
        let lim = proj.step_limit(5);
        Router {
            mind: proj,
            turn: 30,
            min_step: 10,
            step: Box::new(move |m: &Mind, a, b| {
                let c = m.cell(b.0, b.1);
                if c.water || c.zone != 0 || c.lot != 0 || m.step(a, b) > lim {
                    return None;
                }
                // Lines cross roads; they do not share a cell with rail or highways.
                let crossing = c.net & SURFACE & !POWERLINE;
                if crossing & !(ACCESS_NETS) != 0 {
                    return None;
                }
                let mut cost: Cost = 10 + (m.slope(b.0, b.1) * 2.0).trunc_sat::<Cost>();
                if crossing != 0 {
                    cost += 40;
                }
                if resv[m.idx(b.0, b.1)] {
                    cost += 25;
                }
                Some(cost)
            }),
        }
    }

    /// Zoned components no plant's wires reach (the wire model, [`Mind::wire_components`]) get a
    /// power line.
    fn rule_power_model(&mut self, proj: &mut Mind, out: &mut Vec<Action>) {
        let plant_rects: Vec<Rect> = self
            .placed
            .iter()
            .filter(|p| p.role == "coal" || p.role == "gas")
            .map(|p| p.rect)
            .chain(out.iter().filter_map(|a| match &a.act {
                Act::Lot { role, rect, .. } if role == "coal" || role == "gas" => Some(*rect),
                _ => None,
            }))
            .collect();
        if plant_rects.is_empty() {
            return;
        }
        let lab = proj.wire_components();
        let plant_labs: BTreeSet<u32> = plant_rects
            .iter()
            .flat_map(|r| {
                r.cells().filter(|&(x, z)| proj.inb(x, z)).map(|(x, z)| lab[proj.idx(x, z)]).collect::<Vec<_>>()
            })
            .filter(|&l| l != 0)
            .collect();
        let mut groups: BTreeMap<u32, usize> = BTreeMap::new();
        for (i, c) in proj.cells.iter().enumerate() {
            // Only cells the game does not energize (the powered grid's 2: wired and lit) and
            // the wire model puts off every plant's component.
            if c.zone != 0 && c.power < 2 && !plant_labs.contains(&lab[i]) && lab[i] != 0 {
                *groups.entry(lab[i]).or_insert(0) += 1;
            }
        }
        let Some((&target, &n)) = groups.iter().max_by_key(|(l, n)| (**n, std::cmp::Reverse(**l))) else { return };
        let resv = self.reserved_cells(proj);
        let starts: Vec<(i32, i32)> = (0..proj.cells.len())
            .filter(|&i| {
                plant_labs.contains(&lab[i])
                    && proj.cells[i].net & SURFACE == 0
                    && proj.cells[i].zone == 0
                    && proj.cells[i].lot == 0
                    && !proj.cells[i].water
            })
            .map(|i| ((i.trunc::<i32>()) % proj.w, (i.trunc::<i32>()) / proj.w))
            .collect();
        let r = Self::line_router(proj, &resv);
        let Some(path) = r.find(&starts, &|x, z| lab[proj.idx(x, z)] == target && proj.cell(x, z).zone == 0, 150_000)
        else {
            self.log.push(format!("power: {n} zoned cells unwired, no line route"));
            return;
        };
        drop(r);
        let runs = straight_runs(&path);
        let len = path.len();
        for (a, b) in runs {
            if Self::run_built(proj, a, b, POWERLINE) {
                continue;
            }
            let cause = format!(
                "power: {n} zoned cells around ({},{}) are out of every plant's wires (neighbourhood {}, UpdateWireBits); line of {len} cells from the plant's grid, run ({},{})-({},{})",
                path.last().unwrap().0,
                path.last().unwrap().1,
                proj.power_reach,
                a.0,
                a.1,
                b.0,
                b.1
            );
            self.issue(out, proj, Act::Net { net: "PowerLine", a, b, edge: false }, cause);
        }
    }

    /// The game's powered grid is the truth over the wire model: a zoned block (or a lot the robot placed) whose cells the grid leaves unlit (value under 2) in two reads running gets a line from the cells the grid lights, one target a month, again three months later if it is still dark. Where the wires already reach (the line would be one cell), the note says so: then the power simulator is not running (it stays idle until a specific game-state marker appears, see `scenarios/diff/reload_sims.lua`). Also a note when the simulator's numbers have not moved for six reads while the zones grew.
    fn rule_power_game(&mut self, proj: &mut Mind, out: &mut Vec<Action>) {
        let zoned = proj.cells.iter().filter(|c| c.zone != 0).count();
        // One entry a month (the hands ask twice in a month when an action failed).
        if self.power_hist.len() < (self.month + 1).max(0).wrap::<usize>() {
            self.power_hist.resize((self.month + 1).max(0).wrap::<usize>(), (f64::NAN, f64::NAN, 0));
        }
        if let Some(e) = self.power_hist.get_mut(self.month.max(0).wrap::<usize>()) {
            *e = (proj.stats.power_cons, proj.stats.power_prod, zoned);
        }
        let h: Vec<(f64, f64, usize)> = self.power_hist[..(self.month + 1).max(0).wrap::<usize>()].to_vec();
        if h.len() >= 4 && h[h.len() - 4..].iter().all(|e| !e.0.is_nan()) {
            let last = h[h.len() - 1];
            let first = h[h.len() - 4];
            if (first.0, first.1) == (last.0, last.1) && last.2 > first.2 && last.1 > 0.0 {
                let why = format!(
                    "power: consumption {}/{} has not moved for 3 months while the zoned cells went {} -> {} (the power simulator does not run: DoIdle waits for 0x6ac284f3, which a load sends only with popups on)",
                    last.0, last.1, first.2, last.2
                );
                self.log.push(why.clone());
                // A player who sees the city stop exits to the region and comes back.
                if self.month - self.last_reenter >= 6 {
                    self.last_reenter = self.month;
                    self.want_reenter = Some(format!("{why}; exit to the region and back"));
                }
            }
        }
        if proj.stats.power_prod <= 0.0 || !proj.cells.iter().any(|c| c.power >= 2) {
            return;
        }
        // The targets: zoned blocks and the robot's lots, with their dark cells.
        let mut targets: Vec<LotTarget> = vec![];
        for b in self.blocks.iter().filter(|b| b.zoned) {
            let cells: Vec<(i32, i32)> =
                b.strip.cells().filter(|&(x, z)| proj.inb(x, z) && proj.cell(x, z).zone != 0).collect();
            let dark: Vec<(i32, i32)> = cells.iter().copied().filter(|&(x, z)| proj.cell(x, z).power < 2).collect();
            if !cells.is_empty() && dark.len() * 2 > cells.len() {
                targets.push((
                    (b.strip.x1, b.strip.z1),
                    format!("block of {} at ({},{})", self.districts[b.district].name, b.strip.x1, b.strip.z1),
                    dark,
                ));
            }
        }
        for p in &self.placed {
            if p.month == self.month {
                continue;
            }
            let dark: Vec<(i32, i32)> =
                p.rect.cells().filter(|&(x, z)| proj.inb(x, z) && proj.cell(x, z).power < 2).collect();
            if !dark.is_empty() && dark.len() == p.rect.area().wrap::<usize>() && p.role != "coal" && p.role != "gas" {
                targets.push(((p.rect.x1, p.rect.z1), format!("{} at ({},{})", p.role, p.rect.x1, p.rect.z1), dark));
            }
        }
        let keys: BTreeSet<(i32, i32)> = targets.iter().map(|t| t.0).collect();
        self.dark_since.retain(|k, _| keys.contains(k));
        let month = self.month;
        for t in &targets {
            self.dark_since.entry(t.0).or_insert(month);
        }
        let due = targets
            .into_iter()
            .find(|t| month - self.dark_since[&t.0] >= 1 && self.lined.get(&t.0).is_none_or(|&m| month - m >= 3));
        let Some((key, what, dark)) = due else { return };
        self.lined.insert(key, month);
        let n = proj.power_reach.max(1);
        // The cells within the wire neighbourhood of a set (Chebyshev distance n).
        let dilate = |set: &dyn Fn(usize) -> bool| -> Vec<bool> {
            let mut v = vec![false; proj.cells.len()];
            for i in (0..proj.cells.len()).filter(|&i| set(i)) {
                let (x, z) = ((i.trunc::<i32>()) % proj.w, (i.trunc::<i32>()) / proj.w);
                for cz in (z - n).max(0)..=(z + n).min(proj.h - 1) {
                    for cx in (x - n).max(0)..=(x + n).min(proj.w - 1) {
                        v[proj.idx(cx, cz)] = true;
                    }
                }
            }
            v
        };
        let lit_near = dilate(&|i| proj.cells[i].power >= 2);
        let dark_set: BTreeSet<usize> = dark.iter().map(|&(x, z)| proj.idx(x, z)).collect();
        let dark_near = dilate(&|i| dark_set.contains(&i));
        // A wired dark cell next to a lit one is one wire component already (the wire grid grows over 4-connected wire bits): no line helps, the simulator has not run since.
        let touching = dark.iter().any(|&(x, z)| {
            proj.cell(x, z).power == 1
                && DIRS.iter().any(|&(dx, dz)| proj.inb(x + dx, z + dz) && proj.cell(x + dx, z + dz).power >= 2)
        });
        if touching {
            self.log.push(format!("power: the game's powered grid leaves the {what} dark ({} cells) though its wires touch lit ones: the power simulator has not run since", dark.len()));
            return;
        }
        // A pole stands on free land, not on a road (lines only cross roads).
        let open = |m: &Mind, x: i32, z: i32| {
            let c = m.cell(x, z);
            !c.water && c.zone == 0 && c.lot == 0 && c.net & SURFACE & !POWERLINE == 0
        };
        let near = |_: &[(i32, i32)], x: i32, z: i32| dark_near[proj.idx(x, z)] && open(proj, x, z);
        // Lines start where their wires would touch the lit ones and end where they would touch the dark block's (a line's own neighbourhood).
        let starts: Vec<(i32, i32)> = (0..proj.cells.len())
            .map(|i| ((i.trunc::<i32>()) % proj.w, (i.trunc::<i32>()) / proj.w))
            .filter(|&(x, z)| open(proj, x, z) && lit_near[proj.idx(x, z)])
            .collect();
        let resv = self.reserved_cells(proj);
        let r = Self::line_router(proj, &resv);
        let Some(path) = r.find(&starts, &|x, z| near(&dark, x, z), 150_000) else {
            self.log.push(format!(
                "power: the game's powered grid leaves the {what} dark ({} cells), no line route",
                dark.len()
            ));
            return;
        };
        drop(r);
        let len = path.len();
        for (a, b) in straight_runs(&path) {
            if Self::run_built(proj, a, b, POWERLINE) {
                continue;
            }
            let cause = format!(
                "power: the game's powered grid leaves the {what} dark ({} cells unlit two months running; a stage above the developer's power cap 0 needs a lit cell); line of {len} cells from the lit wires, run ({},{})-({},{})",
                dark.len(),
                a.0,
                a.1,
                b.0,
                b.1
            );
            self.issue(out, proj, Act::Net { net: "PowerLine", a, b, edge: false }, cause);
        }
    }

    /// 4. Water: a pump with frontage away from industry once people live here, pipes under the
    ///    town's built roads.
    fn rule_water(&mut self, proj: &mut Mind, out: &mut Vec<Action>) {
        let st = proj.stats.clone();
        let sources: Vec<Placed> =
            self.placed.iter().filter(|p| p.role == "pump" || p.role == "tower").cloned().collect();
        let pumps = sources.iter().filter(|p| p.role == "pump").count();
        let towers = sources.iter().filter(|p| p.role == "tower").count();
        let mut need: Option<(String, &str)> = None;
        // Water early, as the canonical city does (its tower in month 3): a stage above the
        // developers' water cap needs a watered cell (3 for R$, R$$, Cs; 1 for ID and IM; 0 for
        // R$$$: property 0x87cd6370 of SimCity_1.dat's developer exemplars).
        let zoned_any = proj.cells.iter().any(|c| c.zone != 0);
        if (st.pop >= 100.0 || (self.month >= 3 && zoned_any))
            && st.water_cap <= 0.0
            && sources.is_empty()
            && self.month - self.last_pump >= 2
        {
            need = Some((format!("water: {} people, month {}, no water capacity", st.pop, self.month), "pump"));
        } else if st.water_cap <= 0.0 && pumps > 0 && towers == 0 && self.month - self.last_pump >= 2 {
            // A source the game gives no water (no water within its nearest-water range, or its cell's water pollution over the limit): a tower.
            need = Some((
                "water: the pump gives no water two months on (no water near it, or polluted water); a water tower"
                    .into(),
                "tower",
            ));
        } else if st.water_cap > 0.0 && st.water_used > 0.85 * st.water_cap && self.month - self.last_pump >= 2 {
            need = Some((
                format!("water: use {} > 85% of capacity {}", st.water_used, st.water_cap),
                if towers > pumps { "tower" } else { "pump" },
            ));
        }
        if let Some((why, role)) = need {
            let spec = self.spec(role).or_else(|| self.spec("pump"));
            if let Some(spec) = spec {
                let reach = self.town_reach(proj);
                // Away from what pollutes water: the industry and the plants.
                let dirty: Vec<Rect> = self
                    .districts
                    .iter()
                    .filter(|d| d.kind == DKind::I || d.kind == DKind::U)
                    .map(|d| d.rect)
                    .chain(self.placed.iter().filter(|p| p.role == "coal" || p.role == "gas").map(|p| p.rect))
                    .collect();
                let near = sources
                    .first()
                    .map(|p| p.rect.center())
                    .or_else(|| self.districts.iter().find(|d| d.kind == DKind::R).map(|d| d.rect.center()))
                    .unwrap_or((proj.w / 2, proj.h / 2));
                // Clean water under the source: the cell's water pollution well under the plumbing
                // limit (100), or the source gives nothing.
                let wpol: Vec<i16> = proj.cells.iter().map(|c| c.water_pollution).collect();
                let pw = proj.w;
                for s in &sources {
                    let (x, z) = (s.rect.x1, s.rect.z1);
                    if proj.inb(x, z) {
                        let info =
                            proj.stats.water_lots.iter().find(|w| (w.x, w.z) == (x, z)).map_or_default(water_note);
                        self.log.push(format!(
                            "water: the {} at ({x},{z}) stands on water pollution {} (limit 100){info}",
                            s.role,
                            wpol[(z * pw + x).wrap::<usize>()]
                        ));
                    }
                }
                let mut site = None;
                for gap in [20, SEPARATION] {
                    let d2 = dirty.clone();
                    let wp = wpol.clone();
                    let ok = move |r: &Rect| {
                        d2.iter().all(|d| d.gap(r) >= gap)
                            && r.cells().all(|(x, z)| wp.get((z * pw + x).wrap::<usize>()).is_some_and(|v| *v < 60))
                    };
                    site = self.find_site(proj, &spec, near, 26, &reach, &ok).map(|s| (s, gap));
                    if site.is_some() {
                        break;
                    }
                }
                if let Some(((rect, facing, d), gap)) = site {
                    let cause = format!(
                        "{why}; {} at ({},{}) {d} cells from the homes, {gap}+ from industry and plants, frontage facing {}",
                        spec.name, rect.x1, rect.z1, SIDE_NAMES[facing as usize]
                    );
                    self.last_pump = self.month;
                    self.issue(out, proj, Act::Lot { role: role.into(), name: spec.name.clone(), rect, facing }, cause);
                    // Its own pipe onto the road in front of it.
                    let front = rect.edge_row(facing);
                    let a = rect.center();
                    let b = (front.x1, front.z1);
                    self.issue(
                        out,
                        proj,
                        Act::Net { net: "Pipe", a, b, edge: false },
                        format!("water: the {role}'s pipe to the road at ({},{})", b.0, b.1),
                    );
                }
            }
        }
        if sources.is_empty()
            && !out.iter().any(|a| matches!(&a.act, Act::Lot { role, .. } if role == "pump" || role == "tower"))
        {
            return;
        }
        // Pipes under the built roads of the plan (the trunk, the streets), a few a month.
        let mut runs: Vec<((i32, i32), (i32, i32))> = vec![];
        if let Some(t) = &self.town {
            runs.extend(straight_runs(&t.trunk));
        }
        for b in &self.blocks {
            for r in &b.needs {
                if !runs.contains(&(r.a, r.b)) {
                    runs.push((r.a, r.b));
                }
            }
        }
        let mut n = 0;
        for (a, b) in runs {
            if n >= 4 || self.piped.contains(&(a, b)) {
                continue;
            }
            if !Self::run_built(proj, a, b, ACCESS_NETS) {
                continue;
            }
            if Self::run_built(proj, a, b, PIPE) {
                self.piped.insert((a, b));
                continue;
            }
            self.piped.insert((a, b));
            n += 1;
            self.issue(
                out,
                proj,
                Act::Net { net: "Pipe", a, b, edge: false },
                format!("water: pipe under the road ({},{})-({},{})", a.0, a.1, b.0, b.1),
            );
        }
    }

    /// The zone type of a new block: low density first; medium once the city has water and the
    /// people (a growth stage above the developer's water cap needs a watered cell: cap 3 for R$
    /// and R$$, 0 for R$$$, 1 for ID and IM, properties 0x87cd6370 of `SimCity_1.dat`'s developer
    /// exemplars, TractDeveloper outcome 25), high only for a big city.
    fn density(class: Class, st: &super::mind::Stats) -> u8 {
        let water = st.water_cap > 0.0;
        match class {
            Class::R if water && st.pop >= 8000.0 => 3,
            Class::R if water && st.pop >= 800.0 && st.demand_r >= 300.0 => 2,
            Class::R => 1,
            Class::C if water && st.pop >= 10000.0 => 6,
            Class::C if water && st.pop >= 3000.0 => 5,
            Class::C => 4,
            Class::I if water && st.pop >= 8000.0 => 9,
            Class::I => 8,
        }
    }

    /// Per class: (zoned cells, room). Room: the zoned cells of blocks zoned in the last
    /// [`STUCK_MONTHS`] months that no developed lot covers yet; an older block still under a
    /// quarter built is stuck (something else holds it: power, access, desirability) and no
    /// longer counts as room.
    fn room(&self, m: &Mind, class: Class) -> (usize, usize, Vec<usize>) {
        let mut zoned = 0;
        let mut room = 0;
        let mut stuck = vec![];
        for (k, b) in self.blocks.iter().enumerate() {
            if !b.zoned || self.districts[b.district].kind.class() != Some(class) {
                continue;
            }
            let cells: Vec<(i32, i32)> =
                b.strip.cells().filter(|&(x, z)| m.inb(x, z) && m.cell(x, z).zone != 0).collect();
            zoned += cells.len();
            let open = cells
                .iter()
                .filter(|&&(x, z)| {
                    let l = m.cell(x, z).lot;
                    !(l != 0 && m.lots.get(l as usize - 1).is_some_and(super::mind::Lot::developed))
                })
                .count();
            let age = b.zoned_month.map_or(0, |z| self.month - z);
            if age >= STUCK_MONTHS && Self::built_share(m, b) < 0.25 {
                stuck.push(k);
                continue;
            }
            room += open;
        }
        (zoned, room, stuck)
    }

    /// The share of a block's zoned or lot cells under developed lots (a building stands or is
    /// going up); the streets the zone developer laid in it do not count.
    fn built_share(m: &Mind, b: &Block) -> f64 {
        let cells: Vec<(i32, i32)> = b
            .strip
            .cells()
            .filter(|&(x, z)| m.inb(x, z) && (m.cell(x, z).zone != 0 || m.cell(x, z).lot != 0))
            .collect();
        let built = cells
            .iter()
            .filter(|&&(x, z)| {
                let l = m.cell(x, z).lot;
                l != 0 && m.lots.get(l as usize - 1).is_some_and(super::mind::Lot::developed)
            })
            .count();
        if cells.is_empty() { 1.0 } else { built.to_f64_lossy() / cells.len().to_f64_lossy() }
    }

    /// 5. Demand, the way a player reads the RCI bars: the game's growth demand of each class (the sum of its developers' source demands, [`super::mind::Stats::demand`]) decides.
    ///    The start zones about what gen/city.lua's canonical city zones ([`START_CELLS`]: homes and jobs in month 0, shops from month 1). Then, every month, a class whose demand is over [`ZONE_DEMAND`] gets its next block when little of its zoned land is still waiting to be built (its room, [`Brain::room`], at most [`ROOM_SHARE`] of its zoned cells, and blocks stuck for [`STUCK_MONTHS`] do not count): small steps, one block a class a month (two for homes when the demand is high and nothing waits), the class furthest over its threshold first. A class under its threshold gets nothing. The demand readings are the residents' supply side (always negative in the game's query); the growth plans test the developers' source values, which the canonical city keeps at +250..+1,100 for R$ while it grows (scenarios/evidence city.canon dumps). When a class has no block left, its district grows across the trunk or past its loop road ([`Brain::expand`]); when homes have none at all, the oldest built low-density block is upzoned once the city has water.
    fn rule_demand(&mut self, proj: &mut Mind, out: &mut Vec<Action>) {
        let st = proj.stats.clone();
        let line = format!("R {:.0} C {:.0} I {:.0}", st.demand_r, st.demand_c, st.demand_i);
        let classes = [Class::R, Class::C, Class::I];
        let ci = |c: Class| match c {
            Class::R => 0usize,
            Class::C => 1,
            Class::I => 2,
        };
        let mut wanted: Vec<(Class, String)> = vec![];
        let mut room_note = vec![];
        let mut started = [true; 3];
        for c in classes {
            let (zoned, room, stuck) = self.room(proj, c);
            if !stuck.is_empty() {
                let v: Vec<String> = stuck
                    .iter()
                    .map(|&k| format!("({},{})", self.blocks[k].strip.x1, self.blocks[k].strip.z1))
                    .collect();
                self.log.push(format!(
                    "stuck: {} {} block(s) zoned {STUCK_MONTHS}+ months ago still under a quarter built at {}",
                    stuck.len(),
                    c.letter(),
                    v.join(" ")
                ));
            }
            room_note.push(format!("{} zoned {zoned} room {room}", c.letter()));
            // The start, before the demand counts: homes and jobs at once, shops from month 1.
            if zoned < START_CELLS[ci(c)] && (c != Class::C || self.month >= 1) {
                started[ci(c)] = false;
                let blocks = self.blocks_to_cells(proj, c, START_CELLS[ci(c)] - zoned);
                let what = match c {
                    Class::R => "homes first",
                    Class::C => "shops along the trunk for the first homes",
                    Class::I => "jobs for the first homes",
                };
                for _ in 0..blocks.max(1) {
                    wanted.push((
                        c,
                        format!("start: {what}, {zoned} of the canon's {} cells (demand {line})", START_CELLS[ci(c)]),
                    ));
                }
            }
        }
        // Growth: the classes over their threshold, furthest first.
        let mut cands: Vec<(Class, f64)> =
            classes.iter().filter(|&&c| started[ci(c)]).map(|&c| (c, st.demand(c) / ZONE_DEMAND[ci(c)])).collect();
        cands.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        for (c, ratio) in cands {
            let (zoned, room, _) = self.room(proj, c);
            let limit = (zoned.to_f64_lossy() * ROOM_SHARE).max(ROOM_MIN[ci(c)].to_f64_lossy()).trunc_sat::<usize>();
            let d = st.demand(c);
            if ratio < 1.0 {
                continue;
            }
            if room > limit {
                self.log.push(format!("demand {line}: {} is in demand ({d:.0}) but {room} zoned cells still wait to be built (limit {limit})", c.letter()));
                continue;
            }
            let n = if c == Class::R && d >= 600.0 && room == 0 { 2 } else { 1 };
            for _ in 0..n {
                wanted.push((
                    c,
                    format!(
                        "demand {line}: {} {d:.0} over its threshold {:.0}, {room} of {zoned} zoned cells waiting",
                        c.letter(),
                        ZONE_DEMAND[ci(c)]
                    ),
                ));
            }
        }
        if wanted.is_empty() {
            self.log.push(format!("demand {line}: nothing to zone ({})", room_note.join(", ")));
        }
        let mut done = 0;
        for (class, why) in wanted {
            if done >= 8 {
                break;
            }
            let mut k = self.next_block(proj, class);
            if k.is_none() && self.expand(proj, class) {
                k = self.next_block(proj, class);
            }
            let Some(k) = k else {
                if !self.upzone(proj, class, &why, out) {
                    self.log.push(format!("{why}: no block left for {}", class.letter()));
                }
                continue;
            };
            self.zone_block(proj, k, &why, out);
            done += 1;
        }
    }

    /// How many of `class`'s next blocks make `cells` zoned cells (at least one).
    fn blocks_to_cells(&self, m: &Mind, class: Class, cells: usize) -> usize {
        let mut sizes: Vec<(usize, usize)> = self
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| !b.zoned && b.tries < 3 && self.districts[b.district].kind.class() == Some(class))
            .map(|(i, b)| (i, b.strip.cells().filter(|&(x, z)| m.free(x, z)).count()))
            .collect();
        sizes.sort_by_key(|&(i, _)| (self.blocks[i].district, self.blocks[i].order, i));
        let mut n = 0;
        let mut sum = 0;
        for (_, s) in sizes {
            if sum >= cells {
                break;
            }
            sum += s;
            n += 1;
        }
        n.max(1)
    }

    /// A class with no block left while its demand stays: the oldest of its low-density blocks
    /// that is mostly built goes one density up (R 1 -> 2, C 4 -> 5, I 8 -> 9), once the city has
    /// water (a stage above the developers' water cap needs a watered cell: 3 for R$, R$$ and
    /// Cs, 1 for ID and IM). One every three months. gen/city.lua's canonical city upzones its
    /// first R and C blocks at month 24 (stage `upzone`).
    fn upzone(&mut self, proj: &mut Mind, class: Class, why: &str, out: &mut Vec<Action>) -> bool {
        let st = &proj.stats;
        if st.water_cap <= 0.0 || st.water_used > 0.85 * st.water_cap || self.month - self.last_upzone < 3 {
            return false;
        }
        let (kind, zone) = match class {
            Class::R => (DKind::R, 2),
            Class::C => (DKind::C, 5),
            Class::I => (DKind::I, 9),
        };
        let pick = (0..self.blocks.len())
            .filter(|&k| {
                let b = &self.blocks[k];
                b.zoned
                    && self.districts[b.district].kind == kind
                    && b.density == 1
                    && Self::built_share(proj, b) >= 0.7
            })
            .min_by_key(|&k| (self.blocks[k].zoned_month.unwrap_or(0), k));
        let Some(k) = pick else { return false };
        let r = self.blocks[k].strip;
        self.last_upzone = self.month;
        self.blocks[k].density = 2;
        let cause = format!(
            "{why}; no {} block left: the block at ({},{}) {}x{} is mostly built, upzoned to zone {zone} (the city has water {}/{})",
            class.letter(),
            r.x1,
            r.z1,
            r.x2 - r.x1 + 1,
            r.z2 - r.z1 + 1,
            st.water_used,
            st.water_cap
        );
        self.issue(out, proj, Act::Zone { zone, rect: r }, cause);
        true
    }

    /// The next block of `class`: the lowest order among the districts of that class, its strip
    /// still mostly free land.
    fn next_block(&self, m: &Mind, class: Class) -> Option<usize> {
        let resv_ok = |b: &Block| {
            let cells: Vec<(i32, i32)> = b.strip.cells().filter(|&(x, z)| m.inb(x, z)).collect();
            let free = cells.iter().filter(|&&(x, z)| m.free(x, z)).count();
            !cells.is_empty() && free * 10 >= cells.len() * 6
        };
        self.blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                !b.zoned && b.tries < 3 && self.districts[b.district].kind.class() == Some(class) && resv_ok(b)
            })
            .min_by_key(|(i, b)| (b.district, b.order, *i))
            .map(|(i, _)| i)
    }

    /// Streets first, then the zone: the block's roads not built yet (each dragged from the road
    /// it hangs on), the block zoned at once, and the district's loop road once two of its
    /// streets stand.
    fn zone_block(&mut self, proj: &mut Mind, k: usize, why: &str, out: &mut Vec<Action>) {
        let b = self.blocks[k].clone();
        let d = self.districts[b.district].clone();
        let class = d.kind.class().unwrap_or(Class::R);
        for r in &b.needs {
            let bit = net_bit(r.net) | ACCESS_NETS;
            if Self::run_built(proj, r.a, r.b, bit)
                || self.failed_recently(&format!("net {} {} {} {} {}", r.net, r.a.0, r.a.1, r.b.0, r.b.1))
            {
                continue;
            }
            let cause = format!(
                "streets first: a {} of block {k} of {} ({},{})-({},{}), from the road it hangs on",
                r.net, d.name, r.a.0, r.a.1, r.b.0, r.b.1
            );
            self.issue(out, proj, Act::Net { net: r.net, a: r.a, b: r.b, edge: false }, cause);
        }
        let zone = Self::density(class, &proj.stats);
        let r = b.strip;
        let cause = format!(
            "{why}; next block of {} ({}x{} at ({},{}), between {} roads, every lot row facing one)",
            d.name,
            r.x2 - r.x1 + 1,
            r.z2 - r.z1 + 1,
            r.x1,
            r.z1,
            b.needs.len().max(1) + 1
        );
        self.issue(out, proj, Act::Zone { zone, rect: r }, cause);
        self.blocks[k].zoned = true;
        self.blocks[k].zoned_month = Some(self.month);
        self.blocks[k].density = match zone {
            2 | 5 | 9 => 2,
            3 | 6 => 3,
            _ => 1,
        };
        let streets: BTreeSet<Road> =
            self.blocks.iter().filter(|x| x.district == b.district).flat_map(|x| x.needs.clone()).collect();
        let streets_built = streets.iter().filter(|r| Self::run_built(proj, r.a, r.b, ACCESS_NETS)).count();
        if let Some((p, q)) = d.cross {
            let net = b.needs.first().map_or("Road", |r| r.net);
            if streets_built >= 2
                && !Self::run_built(proj, p, q, ACCESS_NETS)
                && !self.failed_recently(&format!("net {net} {} {} {} {}", p.0, p.1, q.0, q.1))
            {
                self.issue(
                    out,
                    proj,
                    Act::Net { net, a: p, b: q, edge: false },
                    format!(
                        "{}: loop road across the far ends of its streets ({},{})-({},{}), a second way out",
                        d.name, p.0, p.1, q.0, q.1
                    ),
                );
            }
        }
    }

    /// A new district of `class` when its blocks ran out: the mirror side of an existing one
    /// across the trunk, when it is free and far enough from the other class.
    fn expand(&mut self, m: &Mind, class: Class) -> bool {
        let Some(town) = self.town.clone() else { return false };
        let kind = match class {
            Class::R => DKind::R,
            Class::C => DKind::C,
            Class::I => DKind::I,
        };
        let existing: Vec<District> = self.districts.iter().filter(|d| d.kind == kind).cloned().collect();
        for d in existing {
            let mirror = (-d.side.0, -d.side.1);
            // The district's trunk range: the trunk cells next to its rect.
            let idx: Vec<usize> = (0..town.trunk.len())
                .filter(|&i| d.rect.contains(town.trunk[i].0 + d.side.0, town.trunk[i].1 + d.side.1))
                .collect();
            if idx.len() < 7 {
                continue;
            }
            let (a, len) = (idx[0], idx.len());
            let depth = (d.rect.x2 - d.rect.x1 + 1).min(d.rect.z2 - d.rect.z1 + 1).max(3);
            let depth = if kind == DKind::C { 4 } else { depth };
            let p = add(town.trunk[a], mirror, 1);
            let q = add(town.trunk[a + len - 1], mirror, depth);
            let r = Rect::new(p.0, p.1, q.0, q.1);
            if self.districts.iter().any(|o| o.rect.intersects(&r))
                || town.trunk.iter().any(|&(x, z)| r.contains(x, z))
                || Self::buildable(m, &r) < 0.6
            {
                continue;
            }
            let other = if kind == DKind::R {
                Some(DKind::I)
            } else if kind == DKind::I {
                Some(DKind::R)
            } else {
                None
            };
            if other.is_some_and(|o| self.districts.iter().any(|x| x.kind == o && x.rect.gap(&r) < SEPARATION)) {
                continue;
            }
            let dir = (town.trunk[a + 1].0 - town.trunk[a].0, town.trunk[a + 1].1 - town.trunk[a].1);
            let name = format!("{}{}", class.letter(), self.districts.iter().filter(|x| x.kind == kind).count() + 1);
            self.log.push(format!("expand: {name} across the trunk from {}", d.name));
            self.districts.push(District { kind, name, rect: r, side: mirror, cross: None, cross_built: false });
            let di = self.districts.len() - 1;
            let mut ds = std::mem::take(&mut self.districts);
            let mut bs = std::mem::take(&mut self.blocks);
            let path = town.trunk.clone();
            if kind == DKind::C {
                Self::loop_block(m, &path, a, len, mirror, di, &mut bs);
            } else {
                let (net, spacing) = if kind == DKind::R { ("Street", R_SPACING) } else { ("Road", I_SPACING) };
                self.street_blocks(m, &path, a, len, dir, mirror, depth, di, net, spacing, &mut ds, &mut bs);
            }
            self.districts = ds;
            self.blocks = bs;
            return true;
        }
        self.expand_beyond(m, kind) || self.expand_along(m, kind)
    }

    /// A new district along a straight run of a built road the town reaches, with free land on
    /// one side: R and I with their street blocks (the streets dragged from the road's own cells,
    /// so they join it), C a loop block (stubs and a back road 4 cells off). The longest run that
    /// fits, nearest the town; R stays [`SEPARATION`] cells from industry and industry from homes.
    fn expand_along(&mut self, m: &Mind, kind: DKind) -> bool {
        let (spacing, min_len, max_len, depths): (usize, usize, usize, &[i32]) = match kind {
            DKind::R => (R_SPACING, 15, 29, &[10, 8]),
            DKind::I => (I_SPACING, 10, 22, &[10, 8]),
            DKind::C => (1, 8, 14, &[4]),
            DKind::U => return false,
        };
        let reach = self.town_reach(m);
        let road = |x: i32, z: i32| m.inb(x, z) && m.has_access_net(x, z) && reach[m.idx(x, z)];
        let mut runs: Vec<Vec<(i32, i32)>> = vec![];
        for z in 0..m.h {
            let mut x = 0;
            while x < m.w {
                if !road(x, z) {
                    x += 1;
                    continue;
                }
                let x0 = x;
                while x < m.w && road(x, z) {
                    x += 1;
                }
                runs.push((x0..x).map(|i| (i, z)).collect());
            }
        }
        for x in 0..m.w {
            let mut z = 0;
            while z < m.h {
                if !road(x, z) {
                    z += 1;
                    continue;
                }
                let z0 = z;
                while z < m.h && road(x, z) {
                    z += 1;
                }
                runs.push((z0..z).map(|i| (x, i)).collect());
            }
        }
        let centre = self.town.as_ref().map_or((m.w / 2, m.h / 2), |t| t.trunk[t.trunk.len() / 2]);
        let other = match kind {
            DKind::R => Some(DKind::I),
            DKind::I => Some(DKind::R),
            _ => None,
        };
        let resv = self.reserved_cells(m);
        let mut best: Option<BestSite> = None;
        // Why the candidates failed: off the map, a district beside, reserved land, too close
        // to the other class, not free or too steep.
        let mut why = [0usize; 5];
        for run in runs.iter().filter(|r| r.len() >= min_len) {
            let dir = (run[1].0 - run[0].0, run[1].1 - run[0].1);
            let len = if kind == DKind::C {
                run.len().min(max_len)
            } else {
                ((run.len().min(max_len) - 1) / spacing) * spacing + 1
            };
            if len < min_len {
                continue;
            }
            for o in (0..=run.len() - len).step_by(2) {
                let path = &run[o..o + len];
                for side in [(-dir.1, dir.0), (dir.1, -dir.0)] {
                    for &depth in depths {
                        let p = add(path[0], side, 1);
                        let q = add(path[len - 1], side, depth + i32::from(kind != DKind::C));
                        let r = Rect::new(p.0, p.1, q.0, q.1);
                        if r.x1 < 1 || r.z1 < 1 || r.x2 > m.w - 2 || r.z2 > m.h - 2 {
                            why[0] += 1;
                            continue;
                        }
                        if self.districts.iter().any(|d| d.rect.intersects(&r)) {
                            why[1] += 1;
                            continue;
                        }
                        if r.cells().any(|(x, z)| resv[m.idx(x, z)]) {
                            why[2] += 1;
                            continue;
                        }
                        if other
                            .is_some_and(|o| self.districts.iter().any(|d| d.kind == o && d.rect.gap(&r) < SEPARATION))
                        {
                            why[3] += 1;
                            continue;
                        }
                        let f = Self::buildable(m, &r);
                        if f < 0.9 {
                            why[4] += 1;
                            continue;
                        }
                        let mid = path[len / 2];
                        let dist = f64::from((mid.0 - centre.0).abs() + (mid.1 - centre.1).abs());
                        let score = len.to_f64_lossy() * f64::from(depth) * f - dist * 0.5;
                        if best.as_ref().is_none_or(|b| score > b.0) {
                            best = Some((score, path.to_vec(), side, depth));
                        }
                        break;
                    }
                }
            }
        }
        let Some((_, path, side, depth)) = best else {
            self.log.push(format!(
                "expand: no site for {kind:?} along {} road runs (off the map {}, a district there {}, reserved {}, near the other class {}, not free {})",
                runs.iter().filter(|r| r.len() >= min_len).count(),
                why[0],
                why[1],
                why[2],
                why[3],
                why[4]
            ));
            return false;
        };
        let len = path.len();
        let class = kind.class().unwrap();
        let p = add(path[0], side, 1);
        let q = add(path[len - 1], side, depth);
        let rect = Rect::new(p.0, p.1, q.0, q.1);
        let name = format!("{}{}", class.letter(), self.districts.iter().filter(|x| x.kind == kind).count() + 1);
        self.log.push(format!(
            "expand: {name} along the road ({},{})-({},{}), {} cells deep",
            path[0].0,
            path[0].1,
            path[len - 1].0,
            path[len - 1].1,
            depth
        ));
        self.districts.push(District { kind, name, rect, side, cross: None, cross_built: false });
        let di = self.districts.len() - 1;
        let mut ds = std::mem::take(&mut self.districts);
        let mut bs = std::mem::take(&mut self.blocks);
        if kind == DKind::C {
            Self::loop_block(m, &path, 0, len, side, di, &mut bs);
        } else {
            let dir = (path[1].0 - path[0].0, path[1].1 - path[0].1);
            let net = if kind == DKind::R { "Street" } else { "Road" };
            self.street_blocks(m, &path, 0, len, dir, side, depth, di, net, spacing, &mut ds, &mut bs);
        }
        self.districts = ds;
        self.blocks = bs;
        true
    }

    /// A new R or I district past the loop road of an existing one (the loop road its trunk:
    /// its streets dragged from the loop road's own cells, so they join it), when the land past it
    /// is free, inside the city and far enough from the other class.
    fn expand_beyond(&mut self, m: &Mind, kind: DKind) -> bool {
        if kind == DKind::C || kind == DKind::U {
            return false;
        }
        let existing: Vec<District> =
            self.districts.iter().filter(|d| d.kind == kind && d.cross_built && d.cross.is_some()).cloned().collect();
        for d in existing {
            let (p, q) = d.cross.unwrap();
            let path = run_cells(p, q);
            let len = path.len();
            let spacing = if kind == DKind::R { R_SPACING } else { I_SPACING };
            if len < spacing + 1 {
                continue;
            }
            let len = (len - 1) / spacing * spacing + 1;
            let s = d.side;
            let depth = if s.0 == 0 { d.rect.z2 - d.rect.z1 + 1 } else { d.rect.x2 - d.rect.x1 + 1 };
            let a0 = add(path[0], s, 1);
            let b0 = add(path[len - 1], s, depth);
            let r = Rect::new(a0.0, a0.1, b0.0, b0.1);
            if r.x1 < 1 || r.z1 < 1 || r.x2 > m.w - 2 || r.z2 > m.h - 2 {
                continue;
            }
            if self.districts.iter().any(|o| o.rect.grow(1).intersects(&r)) || Self::buildable(m, &r) < 0.6 {
                continue;
            }
            let other = if kind == DKind::R { DKind::I } else { DKind::R };
            if self.districts.iter().any(|x| x.kind == other && x.rect.gap(&r) < SEPARATION) {
                continue;
            }
            let dir = (path[1].0 - path[0].0, path[1].1 - path[0].1);
            let class = kind.class().unwrap();
            let name = format!("{}{}", class.letter(), self.districts.iter().filter(|x| x.kind == kind).count() + 1);
            self.log
                .push(format!("expand: {name} past the loop road of {} ({},{})-({},{})", d.name, p.0, p.1, q.0, q.1));
            self.districts.push(District { kind, name, rect: r, side: s, cross: None, cross_built: false });
            let di = self.districts.len() - 1;
            let mut ds = std::mem::take(&mut self.districts);
            let mut bs = std::mem::take(&mut self.blocks);
            let net = if kind == DKind::R { "Street" } else { "Road" };
            self.street_blocks(m, &path, 0, len, dir, s, depth, di, net, spacing, &mut ds, &mut bs);
            self.districts = ds;
            self.blocks = bs;
            return true;
        }
        false
    }

    /// The services: (role, coverage grid or none, population threshold).
    fn rule_services(&mut self, proj: &mut Mind, inp: &Input, out: &mut Vec<Action>) {
        let reach = self.town_reach(proj);
        if !reach.iter().any(|&b| b) {
            return;
        }
        if let Some((fx, fz)) = inp.fire {
            let covered = self.placed.iter().any(|p| {
                p.role == "fire" && {
                    let c = p.rect.center();
                    (c.0 - fx).abs().max((c.1 - fz).abs()) <= FIRE_REACH
                }
            });
            if !covered
                && let Some(spec) = self.spec("fire")
                && let Some((rect, facing, d)) = self.find_site(proj, &spec, (fx, fz), 16, &reach, &|_| true)
            {
                let cause = format!(
                    "fire at ({fx},{fz}), no fire station within {FIRE_REACH}; station {d} cells from it with frontage"
                );
                self.issue(out, proj, Act::Lot { role: "fire".into(), name: spec.name.clone(), rect, facing }, cause);
                return;
            }
        }
        let pop = proj.stats.pop;
        let checks: [(&str, u8, f64); 4] =
            [("fire", 1, 0.0), ("police", 2, 300.0), ("clinic", 0, 300.0), ("school", 0, 500.0)];
        let dists: Vec<District> = self.districts.iter().filter(|d| d.kind != DKind::U).cloned().collect();
        for d in &dists {
            let lots_built = proj
                .lots
                .iter()
                .filter(|l| {
                    l.developed() && l.kind() == super::mind::LotKind::Zoned && d.rect.contains(l.rect.x1, l.rect.z1)
                })
                .count();
            if lots_built < 3 {
                continue;
            }
            for (role, grid, min_pop) in checks {
                if pop < min_pop {
                    continue;
                }
                // Residential services only where people live.
                if (role == "clinic" || role == "school") && d.kind != DKind::R {
                    continue;
                }
                let c = d.rect.center();
                let near = self.placed.iter().any(|p| {
                    p.role == role && {
                        let pc = p.rect.center();
                        (pc.0 - c.0).abs().max((pc.1 - c.1).abs()) <= 14
                    }
                });
                if near {
                    continue;
                }
                let cov = match grid {
                    1 | 2 => {
                        let cells: Vec<(i32, i32)> = d.rect.cells().filter(|&(x, z)| proj.inb(x, z)).collect();
                        let sum: f64 = cells
                            .iter()
                            .map(|&(x, z)| {
                                f64::from(if grid == 1 { proj.cell(x, z).fire } else { proj.cell(x, z).police })
                            })
                            .sum();
                        Some(sum / cells.len().max(1).to_f64_lossy())
                    }
                    _ => None,
                };
                if cov.is_some_and(|v| v >= COVER_LOW) {
                    continue;
                }
                let Some(spec) = self.spec(role) else { continue };
                if let Some((rect, facing, dd)) = self.find_site(proj, &spec, c, 18, &reach, &|_| true) {
                    let cov_s = cov.map_or_else(
                        || format!("no {role} within 14 cells"),
                        |v| format!("{role} coverage {v:.1} < {COVER_LOW}"),
                    );
                    let cause = format!(
                        "services: {} has {lots_built} buildings, {cov_s}; {} at ({},{}) {dd} cells from its centre, frontage facing {}",
                        d.name, spec.name, rect.x1, rect.z1, SIDE_NAMES[facing as usize]
                    );
                    self.issue(out, proj, Act::Lot { role: role.into(), name: spec.name.clone(), rect, facing }, cause);
                    return;
                }
            }
        }
        if pop > HOSPITAL_POP
            && !self.placed.iter().any(|p| p.role == "hospital")
            && let (Some(spec), Some(d)) = (self.spec("hospital"), dists.iter().find(|d| d.kind == DKind::R))
            && let Some((rect, facing, _)) = self.find_site(proj, &spec, d.rect.center(), 22, &reach, &|_| true)
        {
            let cause =
                format!("services: population {pop:.0} > {HOSPITAL_POP}; hospital at ({},{})", rect.x1, rect.z1);
            self.issue(out, proj, Act::Lot { role: "hospital".into(), name: spec.name.clone(), rect, facing }, cause);
        }
    }

    /// 6b. Parks by the homes, for their desirability: a residential district with a dozen built
    /// lots gets a small park, a playground, then a park, one every four months, one per 25
    /// built lots, on free land with connected frontage within 10 cells of the district's centre
    /// (gen/city.lua's canonical city lays a park, a small park and a playground in month 13).
    /// Parks raise the aura the developers weigh; R$$$ above stage 3 needs a cell with park
    /// effect (park cap 3, property 0x87cd6372; the park map, outcome 24).
    fn rule_parks(&mut self, proj: &mut Mind, out: &mut Vec<Action>) {
        if self.month - self.last_park < 4 {
            return;
        }
        let reach = self.town_reach(proj);
        if !reach.iter().any(|&b| b) {
            return;
        }
        const ROLES: [&str; 3] = ["park_small", "playground", "park"];
        let dists: Vec<District> = self.districts.iter().filter(|d| d.kind == DKind::R).cloned().collect();
        for d in dists {
            let built = proj
                .lots
                .iter()
                .filter(|l| {
                    l.developed() && l.kind() == super::mind::LotKind::Zoned && d.rect.contains(l.rect.x1, l.rect.z1)
                })
                .count();
            if built < 12 {
                continue;
            }
            let c = d.rect.center();
            let near = self
                .placed
                .iter()
                .filter(|p| {
                    ROLES.contains(&p.role.as_str()) && {
                        let pc = p.rect.center();
                        (pc.0 - c.0).abs().max((pc.1 - c.1).abs()) <= 12
                    }
                })
                .count();
            if near > built / 25 || near >= 6 {
                continue;
            }
            let role = ROLES[near % ROLES.len()];
            let Some(spec) = self.spec(role) else { continue };
            if let Some((rect, facing, dd)) = self.find_site(proj, &spec, c, 10, &reach, &|_| true) {
                self.last_park = self.month;
                let cause = format!(
                    "parks: {} has {built} built lots and {near} park(s) near; {} at ({},{}) {dd} cells from its centre, frontage facing {}",
                    d.name, spec.name, rect.x1, rect.z1, SIDE_NAMES[facing as usize]
                );
                self.issue(out, proj, Act::Lot { role: role.into(), name: spec.name.clone(), rect, facing }, cause);
                return;
            }
        }
    }

    /// 7. Traffic: the congestion map's hottest road cell.
    fn rule_traffic(&mut self, proj: &mut Mind, out: &mut Vec<Action>) {
        let mut best: Option<((i32, i32), u8)> = None;
        for z in 0..proj.h {
            for x in 0..proj.w {
                let c = proj.cell(x, z);
                if c.net & ACCESS_NETS != 0 && c.congestion >= CONGESTION && best.is_none_or(|b| c.congestion > b.1) {
                    best = Some(((x, z), c.congestion));
                }
            }
        }
        let Some(((x, z), v)) = best else { return };
        // A street of a block: upgrade it to a road.
        let street = self
            .blocks
            .iter()
            .flat_map(|b| b.needs.iter())
            .find(|r| r.net == "Street" && run_cells(r.a, r.b).contains(&(x, z)))
            .map(|r| (r.a, r.b));
        if let Some((p, q)) = street {
            if self.upgraded.insert((p, q)) {
                let cause = format!(
                    "traffic: congestion {v} at ({x},{z}) on a street; the street ({},{})-({},{}) becomes a road",
                    p.0, p.1, q.0, q.1
                );
                self.issue(out, proj, Act::Net { net: "Road", a: p, b: q, edge: false }, cause);
            }
            return;
        }
        // A district near it without its loop road: build the loop.
        let cross = self
            .districts
            .iter()
            .find(|d| !d.cross_built && d.cross.is_some() && d.rect.grow(3).contains(x, z))
            .and_then(|d| d.cross.map(|c| (c, d.name.clone())));
        if let Some(((p, q), name)) = cross
            && self.upgraded.insert((p, q))
        {
            let cause = format!(
                "traffic: congestion {v} at ({x},{z}) by {name}; its loop road ({},{})-({},{}) adds a second way",
                p.0, p.1, q.0, q.1
            );
            self.issue(out, proj, Act::Net { net: "Road", a: p, b: q, edge: false }, cause);
        }
    }

    /// 8. Money: a bond near bankruptcy; taxes by the runway (funds over the monthly deficit):
    ///    up 0.5 (to 12) when it is under three years, down 0.5 (to 7) while there are ten years or
    ///    a surplus (low taxes raise demand; a player with a full treasury does not tax a town that
    ///    is trying to grow), every three months; departments at 90% while in debt, 100% again
    ///    when healthy.
    fn rule_money(&mut self, m: &Mind, out: &mut Vec<Action>) {
        let st = &m.stats;
        let mut proj = m.clone();
        if st.funds < 5000.0 && self.month - self.last_bond >= 12 {
            self.last_bond = self.month;
            let cause = format!("money: funds {:.0} < 5000", st.funds);
            self.issue(out, &mut proj, Act::Bond { n: 25000 }, cause);
        }
        if self.month - self.last_tax >= 3 {
            let deficit = st.expense - st.income;
            let runway = if deficit > 0.0 { st.funds / deficit } else { f64::INFINITY };
            let target = tax_target(st.demand_r);
            if runway < 36.0 && self.tax < 12.0 {
                self.last_tax = self.month;
                self.tax += 0.5;
                let cause = format!(
                    "money: income {:.0} < expense {:.0}, funds {:.0} last {runway:.0} months",
                    st.income, st.expense, st.funds
                );
                self.issue(out, &mut proj, Act::Tax { rate: self.tax }, cause);
            } else if (self.tax - target).abs() >= 0.5 {
                self.last_tax = self.month;
                self.tax += if target > self.tax { 0.5 } else { -0.5 };
                let left = if runway.is_finite() { format!("{runway:.0} months of funds") } else { "a surplus".into() };
                let cause = format!(
                    "money: taxes by demand: R {:.0} wants {target}% (lower taxes raise the demands' tax modifier, UpdateTaxAndEconomyModifiers); funds {:.0}, income {:.0}, expense {:.0}: {left}",
                    st.demand_r, st.funds, st.income, st.expense
                );
                self.issue(out, &mut proj, Act::Tax { rate: self.tax }, cause);
            }
        }
        if st.funds < 0.0 && self.funding != Some(0.9) {
            self.funding = Some(0.9);
            let cause = format!("money: funds {:.0} < 0", st.funds);
            self.issue(out, &mut proj, Act::Funding { f: 0.9 }, cause);
        } else if st.funds > 20000.0 && self.funding == Some(0.9) {
            self.funding = Some(1.0);
            let cause = format!("money: funds {:.0} healthy again", st.funds);
            self.issue(out, &mut proj, Act::Funding { f: 1.0 }, cause);
        }
    }

    // ------------------------------------------------------------------------------------------
    // What the hands ask besides the month's actions.

    /// A site for an exploration action: "strip" (the reserved 6x6), "free" (w x d free land
    /// away from the plan), "frontage" (a w x d site with connected frontage near the town),
    /// "building" (a developed lot's cell), "road" (a straight built run of the trunk, up to w
    /// cells). (rect, facing).
    pub fn site(&mut self, m: &Mind, kind: &str, w: i32, d: i32) -> Option<(Rect, u8)> {
        match kind {
            "strip" => self.strip.map(|r| (r, 0)),
            "free" => {
                let resv = self.reserved_cells(m);
                let area = self.area(m);
                let mut z = area.z1 + 1;
                while z + d < area.z2 {
                    let mut x = area.x1 + 1;
                    while x + w < area.x2 {
                        let r = Rect::new(x, z, x + w - 1, z + d - 1);
                        if r.grow(1).cells().all(|(cx, cz)| m.inb(cx, cz) && m.free(cx, cz) && !resv[m.idx(cx, cz)])
                            && !self.strip.is_some_and(|s| s.intersects(&r.grow(1)))
                        {
                            return Some((r, 0));
                        }
                        x += 2;
                    }
                    z += 2;
                }
                None
            }
            "frontage" => {
                let reach = self.town_reach(m);
                let near = self.town.as_ref().map_or((m.w / 2, m.h / 2), |t| t.trunk[t.trunk.len() / 2]);
                let spec = LotSpec { role: "explore".into(), name: String::new(), w, d };
                self.find_site(m, &spec, near, 30, &reach, &|_| true).map(|(r, f, _)| (r, f))
            }
            "building" => {
                let l = m
                    .lots
                    .iter()
                    .filter(|l| l.developed() && l.kind() == super::mind::LotKind::Zoned)
                    .min_by_key(|l| (l.rect.z1, l.rect.x1))?;
                Some((l.rect, l.facing))
            }
            "road" => {
                let t = self.town.as_ref()?;
                let (a, b) = straight_runs(&t.trunk)
                    .into_iter()
                    .filter(|&(a, b)| Self::run_built(m, a, b, ACCESS_NETS))
                    .max_by_key(|&(a, b)| run_cells(a, b).len())?;
                let cells = run_cells(a, b);
                let n = cells.len().min(w.max(2).wrap::<usize>());
                let mid = cells.len() / 2;
                let lo = mid.saturating_sub(n / 2);
                let (p, q) = (cells[lo], cells[(lo + n - 1).min(cells.len() - 1)]);
                Some((Rect::new(p.0, p.1, q.0, q.1), 0))
            }
            _ => None,
        }
    }

    /// The ASCII minimap of `m` with the plan's names: one character per cell (legend in the
    /// first line).
    pub fn ascii(&self, m: &Mind) -> String {
        let mut s = String::from(
            "legend: . free  ~ water  # road  + street  = avenue  H highway  % rail  | power line  r c i zoned  R C I built  P plant  W pump  S service  L other lot  , planned\n",
        );
        let resv = self.reserved_cells(m);
        let role_at = |x: i32, z: i32| self.placed.iter().find(|p| p.rect.contains(x, z)).map(|p| p.role.as_str());
        for z in 0..m.h {
            for x in 0..m.w {
                let c = m.cell(x, z);
                let ch = if c.lot != 0 {
                    let l = &m.lots[c.lot as usize - 1];
                    match zone_class(l.zone) {
                        Some(k) => {
                            if l.developed() {
                                k.letter()
                            } else {
                                k.letter().to_ascii_lowercase()
                            }
                        }
                        None => match role_at(x, z) {
                            Some("coal" | "gas") => 'P',
                            Some("pump") => 'W',
                            Some(_) => 'S',
                            None => 'L',
                        },
                    }
                } else if c.net & ROAD != 0 || c.net & super::mind::ONEWAY != 0 {
                    '#'
                } else if c.net & STREET != 0 {
                    '+'
                } else if c.net & AVENUE != 0 {
                    '='
                } else if c.net & (super::mind::HIGHWAY | super::mind::GROUNDHIGHWAY) != 0 {
                    'H'
                } else if c.net & super::mind::RAIL != 0 {
                    '%'
                } else if c.net & POWERLINE != 0 {
                    '|'
                } else if c.net & SURFACE != 0 {
                    '#'
                } else if let Some(k) = zone_class(c.zone) {
                    k.letter().to_ascii_lowercase()
                } else if c.water {
                    '~'
                } else if resv[m.idx(x, z)] {
                    ','
                } else {
                    '.'
                };
                s.push(ch);
            }
            s.push('\n');
        }
        s
    }
}

/// The numbers the report and the log's `K` lines carry.
#[derive(Clone, Debug, Default)]
pub struct Metrics {
    pub pop: f64,
    pub zoned: usize,
    pub zoned_powered: usize,
    /// Zoned cells the plumbing simulator's watered grid covers.
    pub zoned_watered: usize,
    pub zoned_lots: usize,
    /// Zoned lots whose road access the game computed true.
    pub lots_access_game: usize,
    /// Zoned lots whose road access the game has computed at all.
    pub lots_access_known: usize,
    /// Zoned lots with frontage by the `CalculateRoadAccess` rule.
    pub lots_frontage: usize,
    pub conns: usize,
    /// Developed zoned lots, and those the game says have power.
    pub lots_developed: usize,
    pub lots_powered: usize,
    pub dr: f64,
    pub dc: f64,
    pub di: f64,
    pub funds: f64,
    pub power_prod: f64,
    pub power_cons: f64,
    pub water_cap: f64,
    pub water_used: f64,
}

pub fn metrics(m: &Mind) -> Metrics {
    let st = &m.stats;
    let mut k = Metrics {
        pop: st.pop,
        dr: st.demand_r,
        dc: st.demand_c,
        di: st.demand_i,
        funds: st.funds,
        power_prod: st.power_prod,
        power_cons: st.power_cons,
        water_cap: st.water_cap,
        water_used: st.water_used,
        ..Default::default()
    };
    for c in &m.cells {
        if c.zone != 0 && zone_class(c.zone).is_some() {
            k.zoned += 1;
            if c.power == 2 {
                k.zoned_powered += 1;
            }
            if c.watered {
                k.zoned_watered += 1;
            }
        }
    }
    for l in &m.lots {
        if l.kind() != super::mind::LotKind::Zoned {
            continue;
        }
        k.zoned_lots += 1;
        if l.developed() {
            k.lots_developed += 1;
            if l.powered {
                k.lots_powered += 1;
            }
        }
        if let Some(a) = l.access {
            k.lots_access_known += 1;
            if a {
                k.lots_access_game += 1;
            }
        }
        if m.has_frontage(&l.rect, l.facing, l.zone) {
            k.lots_frontage += 1;
        }
    }
    k.conns = m.drivable_conns().count();
    k
}
