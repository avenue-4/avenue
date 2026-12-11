//! The mayor robot's mind map: what the robot knows of the city, one record per city cell,
//! rebuilt from the game every month ([`crate::mayor::read`]) or built by hand in the tests.
//! Test-only code; the brain ([`crate::mayor::plan`]) decides on it, so every rule the robot depends on is encoded here once:
//! Road access (frontage). A lot gets road access from the row of cells just outside one lot edge: only the facing edge (`1 << facing`) for zones 1..=6 (R and C), all four edges for the others (industry, plopped lots). Side 1 is north `z1 - 1`, 2 east `x2 + 1`, 4 south `z2 + 1`, 8 west `x1 - 1`. A network occupant there whose type is in [`ACCESS_NETS`] counts: Road, Street, Avenue or `OneWayRoad`. Highways and rail give no access.
//! Power. Wire bits are set over the neighbourhood (reach 2, or a tuned value) of every power pole and line cell, every building's bounding cells, every zoned cell (any non-zero zone type, built or not), and the cell of a network with flag 0x40000. A plant's component then grows over the wires, 4-connected. So power crosses a road between two zones and needs a line only across a gap wider than the two neighbourhoods ([`Mind::wire_components`]).
//! Zoning. Zone placement skips cells with a network and water cells, and, when privileged, cells steeper than the zone's maximum slope. The zone developer then makes lots that face a road up to 3 cells deep (lot depth 2 or 3), so a strip 3 deep along a road is all frontage.
//! The edge. A neighbour connection is a cell just outside the city (x = -1 or w, z = -1 or h). The city across it is the region's tile there, founded or not; there is none past the region's border ([`Mind::edges`]).
//! Coordinates: x in `0..w`, z in `0..h`; vertices `0..=w` x `0..=h` for the altitude.

use framework::cast::*;
use std::collections::VecDeque;

/// The bits of the network types (`1 << type`), in the order of `crate::NETWORK_NAMES`.
pub const ROAD: u16 = 1 << 0;
pub const RAIL: u16 = 1 << 1;
pub const HIGHWAY: u16 = 1 << 2;
pub const STREET: u16 = 1 << 3;
pub const PIPE: u16 = 1 << 4;
pub const POWERLINE: u16 = 1 << 5;
pub const AVENUE: u16 = 1 << 6;
pub const SUBWAY: u16 = 1 << 7;
pub const LIGHTRAIL: u16 = 1 << 8;
pub const MONORAIL: u16 = 1 << 9;
pub const ONEWAY: u16 = 1 << 10;
pub const DIRTROAD: u16 = 1 << 11;
pub const GROUNDHIGHWAY: u16 = 1 << 12;

/// The networks that give a lot road access: Road, Street, Avenue, `OneWayRoad`.
pub const ACCESS_NETS: u16 = 0x449;
/// The networks cars drive on (the robot's connectivity): the access ones plus the highways and
/// dirt roads.
pub const DRIVABLE: u16 = ACCESS_NETS | HIGHWAY | GROUNDHIGHWAY | DIRTROAD;
/// Networks on the surface (a cell with one is not free land). Pipes and subways are underground.
pub const SURFACE: u16 = !(PIPE | SUBWAY);

/// The neighbour connection type each network type makes at the edge.
pub const CONNECTION_TYPE_OF_NETWORK: [u32; 13] = [2, 1, 3, 0, 5, 4, 8, 6, 7, 11, 0, 10, 12];

/// True when neighbour connection type `t` is one cars use (made by a drivable network).
pub fn drivable_connection(t: u32) -> bool {
    (0..13).any(|n| DRIVABLE & (1 << n) != 0 && CONNECTION_TYPE_OF_NETWORK[n] == t)
}

/// The zone classes: 1..=3 R, 4..=6 C, 7..=9 I (7 agriculture), 15 plopped.
pub fn zone_class(z: u8) -> Option<Class> {
    match z {
        1..=3 => Some(Class::R),
        4..=6 => Some(Class::C),
        7..=9 => Some(Class::I),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Class {
    R,
    C,
    I,
}

impl Class {
    pub fn letter(self) -> char {
        match self {
            Class::R => 'R',
            Class::C => 'C',
            Class::I => 'I',
        }
    }
}

/// An inclusive cell rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x1: i32,
    pub z1: i32,
    pub x2: i32,
    pub z2: i32,
}

impl Rect {
    pub fn new(x1: i32, z1: i32, x2: i32, z2: i32) -> Self {
        Rect { x1: x1.min(x2), z1: z1.min(z2), x2: x1.max(x2), z2: z1.max(z2) }
    }
    pub fn contains(&self, x: i32, z: i32) -> bool {
        x >= self.x1 && x <= self.x2 && z >= self.z1 && z <= self.z2
    }
    pub fn cells(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        (self.z1..=self.z2).flat_map(move |z| (self.x1..=self.x2).map(move |x| (x, z)))
    }
    pub fn area(&self) -> i32 {
        (self.x2 - self.x1 + 1) * (self.z2 - self.z1 + 1)
    }
    pub fn grow(&self, n: i32) -> Rect {
        Rect { x1: self.x1 - n, z1: self.z1 - n, x2: self.x2 + n, z2: self.z2 + n }
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        self.x1 <= o.x2 && o.x1 <= self.x2 && self.z1 <= o.z2 && o.z1 <= self.z2
    }
    /// Chebyshev gap between two rectangles: 0 when they touch or overlap, else the number of
    /// cells you step over plus one along the longer axis.
    pub fn gap(&self, o: &Rect) -> i32 {
        let dx = (o.x1 - self.x2).max(self.x1 - o.x2).max(0);
        let dz = (o.z1 - self.z2).max(self.z1 - o.z2).max(0);
        dx.max(dz)
    }
    pub fn center(&self) -> (i32, i32) {
        (i32::midpoint(self.x1, self.x2), i32::midpoint(self.z1, self.z2))
    }
    /// The cells just outside edge `side` (0 north z1-1, 1 east x2+1, 2 south z2+1, 3 west x1-1), unclipped.
    pub fn edge_row(&self, side: u8) -> Rect {
        match side & 3 {
            0 => Rect { x1: self.x1, z1: self.z1 - 1, x2: self.x2, z2: self.z1 - 1 },
            1 => Rect { x1: self.x2 + 1, z1: self.z1, x2: self.x2 + 1, z2: self.z2 },
            2 => Rect { x1: self.x1, z1: self.z2 + 1, x2: self.x2, z2: self.z2 + 1 },
            _ => Rect { x1: self.x1 - 1, z1: self.z1, x2: self.x1 - 1, z2: self.z2 },
        }
    }
}

/// One city cell as the robot sees it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cell {
    /// Network types present (`1 << eNetworkType`).
    pub net: u16,
    /// ZoneManagerInterface zone type (0 none).
    pub zone: u8,
    /// Index + 1 into [`Mind::lots`] of the lot covering the cell (0 none).
    pub lot: u16,
    /// `TerrainMapInterface::CellHasWater`.
    pub water: bool,
    /// The power simulator's powered grid: 0 no wire, 1 wired, 2 wired and energized.
    pub power: u8,
    /// The plumbing simulator's watered grid is not zero.
    pub watered: bool,
    /// The traffic simulator's congestion map.
    pub congestion: u8,
    /// Coverage grids: fire, police (FireProtectionSimulatorInterface / PoliceSimulatorInterface grids).
    pub fire: u8,
    pub police: u8,
    /// Water pollution grid value of the cell: a water source on a cell above the plumbing limit (100 by default) produces nothing.
    pub water_pollution: i16,
    /// Bit d is set when the drivable network piece here connects toward `DIRS[d]`; edges 0..=3 are west, north, east, south.
    /// Two neighbouring road cells are one road only when both join toward each other: a drag that stops next to a road is a dead end.
    pub links: u8,
}

/// What a lot is, for the robot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LotKind {
    /// A lot of a zone (1..=9).
    Zoned,
    /// A plopped lot (zone 15 or anything else).
    Plopped,
}

#[derive(Clone, Debug)]
pub struct Lot {
    pub rect: Rect,
    pub zone: u8,
    pub facing: u8,
    /// The lot configuration id (the exemplar instance).
    pub config: u32,
    /// Habitation state: 1 empty, 2 under construction, 3 occupied, 4 abandoned.
    pub state: u8,
    /// Whether the lot has power.
    pub powered: bool,
    /// The game's own road access cache for the lot. The road access check answers with this value
    /// once computed; None while the game has not computed it.
    pub access: Option<bool>,
}

impl Lot {
    pub fn kind(&self) -> LotKind {
        if (1..=9).contains(&self.zone) { LotKind::Zoned } else { LotKind::Plopped }
    }
    /// A building stands on it (constructing or occupied).
    pub fn developed(&self) -> bool {
        self.state == 2 || self.state == 3
    }
}

/// An existing neighbour connection (NeighborConnectionInterface `GetType`, `GetConnectionCell`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Conn {
    pub ty: u32,
    pub x: i32,
    pub z: i32,
}

/// One growth developer's source demand: the demand its growth plans test.
/// A growth plan is dropped when its source demand's active value truncates below 6. The source is the demand of property 0x87cd6301 with flag 0x20000, so R$ (developer 0x1010) grows on demand 0x21010, not 0x1010 (the residents' own supply record, always negative, with demand side 0).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SourceDemand {
    /// The developer's sub type: 0x1010 R$ .. 0x4400 IHT.
    pub sub: u32,
    /// The demand's id.
    pub id: u32,
    /// The demand's active value.
    pub active: f64,
    /// The demand's cap: the share of the maximum the cap takes away, so the active value stays under `max - cap * max`.
    pub cap: f64,
    /// The demand's maximum.
    pub max: f64,
}

/// The developer sub types by zone class (the exemplars of group 0x67cd5fa1, property 0x21:
/// R$ 0x1010, R$$ 0x1020, R$$$ 0x1030; Cs 0x3110..0x3130, Co 0x3320, 0x3330; I 0x4100 resource
/// (agriculture, zone 7), 0x4200 dirty, 0x4300 manufacturing, 0x4400 high tech).
pub fn developer_class(sub: u32) -> Option<Class> {
    match sub {
        0x1010 | 0x1020 | 0x1030 => Some(Class::R),
        0x3110 | 0x3120 | 0x3130 | 0x3320 | 0x3330 => Some(Class::C),
        0x4200 | 0x4300 | 0x4400 => Some(Class::I),
        _ => None,
    }
}

/// A water source the robot reads: the water producer info of the lot's building, and the lot's power need and whether it has power, the inputs of the water production update.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WaterLot {
    pub x: i32,
    pub z: i32,
    pub config: u32,
    /// Found in the plumbing simulator's producer list.
    pub listed: bool,
    pub production: u32,
    pub capacity: u32,
    pub efficiency: f32,
    pub polluted: bool,
    pub needs_power: bool,
    pub has_power: bool,
}

/// The city numbers the rules read.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub pop: f64,
    pub funds: f64,
    pub income: f64,
    pub expense: f64,
    /// The growth demand of each class: the sum of the active values of its developers' source
    /// demands ([`SourceDemand`], [`developer_class`]); agriculture apart ([`Stats::demand_ag`]).
    pub demand_r: f64,
    pub demand_c: f64,
    pub demand_i: f64,
    /// The agricultural developer's (0x4100) source demand.
    pub demand_ag: f64,
    /// Every growth developer's source demand, by sub type.
    pub source: Vec<SourceDemand>,
    /// The water sources (pump, tower) as the plumbing simulator sees them.
    pub water_lots: Vec<WaterLot>,
    /// The plumbing department's (0xaa4014b4) funding percentage: every water source is scaled by the funding curve at `funding * 100`.
    pub water_funding: Option<f64>,
    /// Why the region lookups across the edges answer what they answer (the app's region, the
    /// city's regional record, its position and size), for the notes.
    pub region: String,
    pub power_prod: f64,
    pub power_cons: f64,
    pub plants: f64,
    pub water_cap: f64,
    pub water_used: f64,
    /// The R$ tax rate.
    pub tax: f64,
}

impl Stats {
    /// The growth demand of `class` ([`Stats::demand_r`] and the others).
    pub fn demand(&self, class: Class) -> f64 {
        match class {
            Class::R => self.demand_r,
            Class::C => self.demand_c,
            Class::I => self.demand_i,
        }
    }

    /// Sums the source demands into the class demands (agriculture apart).
    pub fn sum_source_demands(&mut self) {
        let (mut r, mut c, mut i, mut ag) = (0.0, 0.0, 0.0, 0.0);
        for s in &self.source {
            match developer_class(s.sub) {
                Some(Class::R) => r += s.active,
                Some(Class::C) => c += s.active,
                Some(Class::I) => i += s.active,
                None if s.sub == 0x4100 => ag += s.active,
                None => {}
            }
        }
        (self.demand_r, self.demand_c, self.demand_i, self.demand_ag) = (r, c, i, ag);
    }
}

/// The mind map. `edges[side][i]`: a region tile lies across cell `i` of edge `side` (0 north
/// z = -1, cells by x; 1 east x = w, by z; 2 south z = h, by x; 3 west x = -1, by z).
#[derive(Clone, Debug)]
pub struct Mind {
    pub w: i32,
    pub h: i32,
    pub cells: Vec<Cell>,
    /// Vertex altitudes, `(w + 1) * (h + 1)`, index `z * (w + 1) + x`.
    pub alt: Vec<f32>,
    pub edges: [Vec<bool>; 4],
    pub conns: Vec<Conn>,
    pub lots: Vec<Lot>,
    pub stats: Stats,
    /// The power neighbourhood, as the power simulator tracks it.
    pub power_reach: i32,
    /// Per network type, the largest height step between neighbouring cells the network solver takes: tan of property 0x879d12e7 (in degrees) * 16; 0 when unknown.
    pub max_step: [f32; 13],
    /// [`Cell::links`] are known (built by [`Mind::lay`] or read from the game); false: any two
    /// neighbouring drivable cells count as joined.
    pub links_known: bool,
}

impl Mind {
    /// A flat, empty city of `w` x `h` cells at altitude `y`, with region tiles across every edge.
    pub fn flat(w: i32, h: i32, y: f32) -> Mind {
        Mind {
            w,
            h,
            cells: vec![Cell::default(); (w * h).wrap::<usize>()],
            alt: vec![y; ((w + 1) * (h + 1)).wrap::<usize>()],
            edges: [
                vec![true; w.wrap::<usize>()],
                vec![true; h.wrap::<usize>()],
                vec![true; w.wrap::<usize>()],
                vec![true; h.wrap::<usize>()],
            ],
            conns: vec![],
            lots: vec![],
            stats: Stats::default(),
            power_reach: 2,
            max_step: [0.0; 13],
            links_known: true,
        }
    }

    /// A straight drag of network `bit` from `a` to `b`, as the network tool lays it: every cell
    /// gets the network and, for a drivable one, each cell joins the next (a drag that starts or
    /// ends on an existing road makes the intersection there).
    pub fn lay(&mut self, a: (i32, i32), b: (i32, i32), bit: u16) {
        let (dx, dz) = ((b.0 - a.0).signum(), (b.1 - a.1).signum());
        let n = (b.0 - a.0).abs().max((b.1 - a.1).abs());
        let fwd = DIRS.iter().position(|&d| d == (dx, dz)).unwrap_or(0).trunc::<u8>();
        let back = (fwd + 2) & 3;
        for i in 0..=n {
            let (x, z) = (a.0 + dx * i, a.1 + dz * i);
            if !self.inb(x, z) {
                continue;
            }
            let c = self.cell_mut(x, z);
            c.net |= bit;
            if bit & DRIVABLE != 0 && n > 0 {
                if i < n {
                    c.links |= 1 << fwd;
                }
                if i > 0 {
                    c.links |= 1 << back;
                }
            }
        }
    }

    /// The road graph: from cell `a` one step toward `DIRS[d]`, both pieces joined that way.
    pub fn joined(&self, a: (i32, i32), d: usize) -> bool {
        let b = (a.0 + DIRS[d].0, a.1 + DIRS[d].1);
        if !self.drivable(a.0, a.1) || !self.drivable(b.0, b.1) {
            return false;
        }
        if !self.links_known {
            return true;
        }
        self.cell(a.0, a.1).links & (1 << d) != 0 && self.cell(b.0, b.1).links & (1 << ((d + 2) & 3)) != 0
    }

    /// The road cells reached from `starts` over the road graph ([`Mind::joined`]).
    pub fn road_flood(&self, starts: &[(i32, i32)]) -> Vec<bool> {
        let mut seen = vec![false; self.cells.len()];
        let mut q = VecDeque::new();
        for &(x, z) in starts {
            if self.drivable(x, z) && !seen[self.idx(x, z)] {
                seen[self.idx(x, z)] = true;
                q.push_back((x, z));
            }
        }
        while let Some((x, z)) = q.pop_front() {
            for (d, dir) in DIRS.iter().enumerate() {
                let (nx, nz) = (x + dir.0, z + dir.1);
                if self.inb(nx, nz) && !seen[self.idx(nx, nz)] && self.joined((x, z), d) {
                    seen[self.idx(nx, nz)] = true;
                    q.push_back((nx, nz));
                }
            }
        }
        seen
    }

    pub fn inb(&self, x: i32, z: i32) -> bool {
        x >= 0 && z >= 0 && x < self.w && z < self.h
    }
    pub fn idx(&self, x: i32, z: i32) -> usize {
        (z * self.w + x).wrap::<usize>()
    }
    pub fn cell(&self, x: i32, z: i32) -> &Cell {
        &self.cells[self.idx(x, z)]
    }
    pub fn cell_mut(&mut self, x: i32, z: i32) -> &mut Cell {
        let i = self.idx(x, z);
        &mut self.cells[i]
    }
    pub fn vertex(&self, x: i32, z: i32) -> f32 {
        self.alt[(z * (self.w + 1) + x).wrap::<usize>()]
    }
    /// The mean of the cell's four corners.
    pub fn height(&self, x: i32, z: i32) -> f32 {
        (self.vertex(x, z) + self.vertex(x + 1, z) + self.vertex(x, z + 1) + self.vertex(x + 1, z + 1)) / 4.0
    }
    /// The highest minus the lowest corner of the cell.
    pub fn slope(&self, x: i32, z: i32) -> f32 {
        let v = [self.vertex(x, z), self.vertex(x + 1, z), self.vertex(x, z + 1), self.vertex(x + 1, z + 1)];
        let mx = v.iter().copied().fold(f32::MIN, f32::max);
        let mn = v.iter().copied().fold(f32::MAX, f32::min);
        mx - mn
    }
    /// The step a network makes between two neighbouring cells.
    pub fn step(&self, a: (i32, i32), b: (i32, i32)) -> f32 {
        (self.height(a.0, a.1) - self.height(b.0, b.1)).abs()
    }
    /// The step limit for network type `t` (meters between neighbouring cells): the game's value,
    /// else 6 m (well under the 10 m the solver's tables default to).
    pub fn step_limit(&self, t: usize) -> f32 {
        let v = self.max_step.get(t).copied().unwrap_or(0.0);
        if v > 0.0 { v * 0.8 } else { 6.0 }
    }

    /// Land a lot, a zone or a surface network can take: no surface network, zone, lot or water.
    pub fn free(&self, x: i32, z: i32) -> bool {
        if !self.inb(x, z) {
            return false;
        }
        let c = self.cell(x, z);
        c.net & SURFACE == 0 && c.zone == 0 && c.lot == 0 && !c.water
    }
    pub fn has_access_net(&self, x: i32, z: i32) -> bool {
        self.inb(x, z) && self.cell(x, z).net & ACCESS_NETS != 0
    }
    pub fn drivable(&self, x: i32, z: i32) -> bool {
        self.inb(x, z) && self.cell(x, z).net & DRIVABLE != 0
    }

    /// A region tile lies across the edge cell `(x, z)` (a cell on the border, outward `dir`).
    pub fn neighbour_across(&self, x: i32, z: i32, dir: (i32, i32)) -> bool {
        match dir {
            (0, -1) if z == 0 => self.edges[0].get(x.wrap::<usize>()).copied().unwrap_or(false),
            (1, 0) if x == self.w - 1 => self.edges[1].get(z.wrap::<usize>()).copied().unwrap_or(false),
            (0, 1) if z == self.h - 1 => self.edges[2].get(x.wrap::<usize>()).copied().unwrap_or(false),
            (-1, 0) if x == 0 => self.edges[3].get(z.wrap::<usize>()).copied().unwrap_or(false),
            _ => false,
        }
    }

    /// The inner (border) cell of connection `c`: the city cell next to its connection cell.
    pub fn conn_inner(&self, c: &Conn) -> (i32, i32) {
        (c.x.clamp(0, self.w - 1), c.z.clamp(0, self.h - 1))
    }
    /// The connections cars use.
    pub fn drivable_conns(&self) -> impl Iterator<Item = &Conn> {
        self.conns.iter().filter(|c| drivable_connection(c.ty))
    }

    /// The cells cars reach from the region: the road graph walked from the inner cells of the
    /// drivable connections. Empty without a connection.
    pub fn outside_reach(&self) -> Vec<bool> {
        let starts: Vec<(i32, i32)> =
            self.drivable_conns().map(|c| self.conn_inner(c)).filter(|&(x, z)| self.drivable(x, z)).collect();
        self.road_flood(&starts)
    }

    /// Breadth-first, 4-connected, from `starts` over the cells `pass` lets through.
    pub fn flood(&self, starts: &[(i32, i32)], pass: impl Fn(&Mind, i32, i32) -> bool) -> Vec<bool> {
        let mut seen = vec![false; self.cells.len()];
        let mut q = VecDeque::new();
        for &(x, z) in starts {
            if self.inb(x, z) && pass(self, x, z) && !seen[self.idx(x, z)] {
                seen[self.idx(x, z)] = true;
                q.push_back((x, z));
            }
        }
        while let Some((x, z)) = q.pop_front() {
            for (dx, dz) in DIRS {
                let (nx, nz) = (x + dx, z + dz);
                if self.inb(nx, nz) && !seen[self.idx(nx, nz)] && pass(self, nx, nz) {
                    seen[self.idx(nx, nz)] = true;
                    q.push_back((nx, nz));
                }
            }
        }
        seen
    }

    /// The cells the road access check looks at for a lot `rect` of zone `zone` facing `facing`: the facing edge for zones 1..=6, all four edges otherwise; clipped to the city (nothing past the border).
    pub fn access_cells(&self, rect: &Rect, facing: u8, zone: u8) -> Vec<(i32, i32)> {
        let sides: Vec<u8> = if (1..=6).contains(&zone) { vec![facing & 3] } else { vec![0, 1, 2, 3] };
        let mut out = vec![];
        for s in sides {
            for (x, z) in rect.edge_row(s).cells() {
                if self.inb(x, z) {
                    out.push((x, z));
                }
            }
        }
        out
    }
    /// The frontage rule of `CalculateRoadAccess`: a Road, Street, Avenue or `OneWayRoad` on one of
    /// [`Mind::access_cells`].
    pub fn has_frontage(&self, rect: &Rect, facing: u8, zone: u8) -> bool {
        self.access_cells(rect, facing, zone).iter().any(|&(x, z)| self.has_access_net(x, z))
    }
    /// Frontage on a road the region reaches (`reach` from [`Mind::outside_reach`] or any
    /// connected set).
    pub fn has_connected_frontage(&self, rect: &Rect, facing: u8, zone: u8, reach: &[bool]) -> bool {
        self.access_cells(rect, facing, zone).iter().any(|&(x, z)| self.has_access_net(x, z) && reach[self.idx(x, z)])
    }

    /// The wire bits: the `power_reach` neighbourhood of every zoned cell, power line cell and lot (its building's bounding cells: the lot rectangle for the robot), clipped to the city.
    pub fn wires(&self) -> Vec<bool> {
        let n = self.power_reach.max(0);
        let mut wire = vec![false; self.cells.len()];
        let mark = |r: Rect, wire: &mut Vec<bool>| {
            for z in r.z1.max(0)..=r.z2.min(self.h - 1) {
                for x in r.x1.max(0)..=r.x2.min(self.w - 1) {
                    wire[(z * self.w + x).wrap::<usize>()] = true;
                }
            }
        };
        for z in 0..self.h {
            for x in 0..self.w {
                let c = self.cell(x, z);
                if c.zone != 0 || c.net & POWERLINE != 0 {
                    mark(Rect::new(x, z, x, z).grow(n), &mut wire);
                }
            }
        }
        for l in &self.lots {
            mark(l.rect.grow(n), &mut wire);
        }
        wire
    }

    /// 4-connected components of the wire bits (`UpdatePowerGrid`'s `Bit1_SelectionGrow)`: a label
    /// per cell, 0 for no wire.
    pub fn wire_components(&self) -> Vec<u32> {
        let wire = self.wires();
        let mut lab = vec![0u32; self.cells.len()];
        let mut next = 0u32;
        for i in 0..self.cells.len() {
            if !wire[i] || lab[i] != 0 {
                continue;
            }
            next += 1;
            let mut q = VecDeque::from([i]);
            lab[i] = next;
            while let Some(j) = q.pop_front() {
                let (x, z) = ((j.trunc::<i32>()) % self.w, (j.trunc::<i32>()) / self.w);
                for (dx, dz) in DIRS {
                    let (nx, nz) = (x + dx, z + dz);
                    if self.inb(nx, nz) {
                        let k = self.idx(nx, nz);
                        if wire[k] && lab[k] == 0 {
                            lab[k] = next;
                            q.push_back(k);
                        }
                    }
                }
            }
        }
        lab
    }
}

/// The four directions: north, east, south, west (the facings 0..=3).
pub const DIRS: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

/// The facing whose edge row is the one in direction `d` (0 north, 1 east, 2 south, 3 west).
pub fn facing_of(d: (i32, i32)) -> u8 {
    DIRS.iter().position(|&x| x == d).unwrap_or(0).trunc::<u8>()
}

#[cfg(test)]
mod tests;
