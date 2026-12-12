//! The independent proof of `traffic.routes@1` (docs/WASM-MODDING-PLAN.md, "Replacing route selection" ->
//! "Independent proof") at the runtime level, with compiled guests.
//!
//! Every provider is a real wasm package from `tests/fixtures/route-guests`, booted as a mod that holds the slot, and
//! every exchange crosses the route port, the metered session, the frame encoder and the guest SDK. The pages are
//! built here from the public projection schema 1, and every answer is checked here against an independent reading
//! of the same pages ([`GraphCache`]): legality, cost and transfers are computed by the test, never taken from the
//! guest.
//!
//! The canonical fixture (cell shift 5, one tile) has two legal routes from O = (2,4) to D = (5,4):
//! - A: bus out of O, rail out of X1 = (3,4), bus out of X2 = (4,4): 180,000 + 240,000 + 180,000 = 600,000 ms, two
//!   transfers (X1 and X2 are transit switches);
//! - B: car around through row 3, five steps of 168,000 = 840,000 ms, no transfer.
//!
//! The time-minimising package returns A, the separately written transfer-minimising package returns B, and a
//! pricing package that adds five minutes to A's rail leg moves the time-minimiser to B. The suite then permutes the
//! ids, changes costs, removes an edge, changes the origin and repeats on a held-out graph against a reference
//! solver written here. An always-delegate guest, a hardcoded route and a host that runs two providers and discards
//! one answer must fail it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use av_mods::provider::{ModsRoutePort, ProviderCache, ProviderLimits, ProviderStats};
use av_mods::{ModId, ModStatus, Mods, Refused, Timing};
use avenue_mod_api::provider::graph::{Edge as GraphEdge, GraphCache, projection_digest, tile_digest};
use avenue_mod_api::provider::schema::{
    BeginRecord, OpenRecord, PageKind, PageRecord, ResultKind, RouteRect, RouteRequest, RouteResult, SealRecord,
};
use avenue_mod_api::provider::sdk::is_corner;
use avenue_mod_api::{Hook, ObjRef, QueryEvent, QueryTarget, RouteCommittedEvent, RouteCostTransformEvent, SystemId};
use sha2::{Digest as _, Sha256};

use crate::support::{Bare, load, paths};

const SLOT: &str = "traffic.routes";
const SHIFT: u8 = 5;
const SIDE_LEN: i32 = 1 << SHIFT;
const CAR: u8 = 1;
const BUS: u8 = 2;
const RAIL: u8 = 3;
const START_MODES: u16 = 1 << CAR | 1 << BUS;
const ALL_MODES: u16 = 1 << CAR | 1 << BUS | 1 << RAIL;
/// The cell step of each exit side (-x, -z, +x, +z).
const DX: [i32; 4] = [-1, 0, 1, 0];
const DZ: [i32; 4] = [0, -1, 0, 1];
const WEST: u8 = 0;
const NORTH: u8 = 1;
const EAST: u8 = 2;
const SOUTH: u8 = 3;

/// The SHA-256 of the canonical fixture's encoded baseline pages (epoch 1), pinned: the fixture is frozen.
const CANONICAL_SHA256: &str = "6cec514e94f091536c2995d8f2d95c3a1875280488648da8ce4113155ecfc727";

// ---------------------------------------------------------------------------------------------
// The guests.
// ---------------------------------------------------------------------------------------------

/// The members of the guest workspace and the wasm file each one builds.
const GUESTS: [(&str, &str); 6] = [
    ("time-min", "time_min"),
    ("transfer-min", "transfer_min"),
    ("pricing", "pricing"),
    ("dashboard", "dashboard"),
    ("always-delegate", "always_delegate"),
    ("hardcoded", "hardcoded"),
];

fn guest_dir() -> PathBuf {
    std::env::current_dir().expect("cargo test runs from the package directory").join("tests/fixtures/route-guests")
}

fn guest_target() -> PathBuf {
    std::env::current_dir().expect("cargo test runs from the package directory").join("../../target/route-guests")
}

/// Builds every guest for wasm32 in the debug profile into `target/route-guests` (once per test binary; incremental
/// after the first build) and returns each one's bytes by member name.
fn guests() -> &'static BTreeMap<&'static str, Vec<u8>> {
    static BUILT: OnceLock<BTreeMap<&'static str, Vec<u8>>> = OnceLock::new();
    BUILT.get_or_init(|| {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
        let status = std::process::Command::new(cargo)
            .args(["build", "-q", "-j", "4", "--target", "wasm32-unknown-unknown", "--manifest-path"])
            .arg(guest_dir().join("Cargo.toml"))
            .arg("--target-dir")
            .arg(guest_target())
            .status()
            .expect("cargo runs");
        assert!(status.success(), "the route guests build");
        GUESTS
            .iter()
            .map(|&(member, file)| {
                let path = guest_target().join(format!("wasm32-unknown-unknown/debug/{file}.wasm"));
                (member, std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
            })
            .collect()
    })
}

/// What a package of the proof is.
#[derive(Clone, Copy)]
enum Role {
    /// Replaces the route slot with the `[[providers]]` row `name`.
    Provider(&'static str),
    /// Adjusts route costs (hook 77).
    Pricer,
    /// Observes committed routes (hook 76).
    Observer,
}

/// Writes the wasm package `id` (API 1.3) holding `code`, with the manifest of `role`.
fn package(dir: &Path, id: &str, code: &[u8], role: Role) {
    let mods_dir = paths(dir).mods_dir;
    std::fs::create_dir_all(&mods_dir).expect("the folder is made");
    let tail = match role {
        Role::Provider(name) => format!(
            "capabilities = [\"replace-traffic-routes\"]\n[[providers]]\nname = \"{name}\"\nreplaces = \
             \"traffic.routes@1\"\n"
        ),
        Role::Pricer => "capabilities = [\"transform-traffic-costs\"]\n".to_owned(),
        Role::Observer => "capabilities = [\"traffic\", \"ui\"]\n".to_owned(),
    };
    let manifest =
        format!("id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.3\"\nkind = \"wasm\"\n{tail}");
    let file =
        std::fs::File::create(mods_dir.join(format!("{id}.{}", av_mods::names::PACKAGE_EXTENSION))).expect("create");
    let mut zip = zip::ZipWriter::new(file);
    for (entry, bytes) in [(av_mods::names::MANIFEST_FILE, manifest.as_bytes()), (av_mods::names::WASM_FILE, code)] {
        zip.start_file(entry, zip::write::SimpleFileOptions::default()).expect("start");
        zip.write_all(bytes).expect("write");
    }
    zip.finish().expect("finish");
}

/// The provider packages: member, `[[providers]]` name (the system the guest registers).
fn provider_role(member: &str) -> Role {
    match member {
        "transfer-min" => Role::Provider("fewest-changes"),
        _ => Role::Provider("router"),
    }
}

fn status(mods: &Mods, id: &str) -> ModStatus {
    mods.rows().into_iter().find(|row| row.id.as_str() == id).expect("the row exists").status
}

fn id(text: &str) -> ModId {
    ModId::new(text).expect("a valid id")
}

// ---------------------------------------------------------------------------------------------
// Graphs in projection schema 1.
// ---------------------------------------------------------------------------------------------

/// One cell: per travel type, the connection mask and the published step cost; the transit switch entry cost.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
struct Spec {
    masks: [u16; 9],
    costs: BTreeMap<u8, u32>,
    switch: Option<u32>,
}

/// A synthetic city graph: every exit a cell allows is allowed from every entry side (turns are free; only the
/// type-change rule constrains a path).
#[derive(Clone, Default, PartialEq, Eq, Debug)]
struct Graph {
    cells: BTreeMap<(i32, i32), Spec>,
}

fn key(x: i32, z: i32) -> u32 {
    (x.cast_unsigned() << SHIFT) | z.cast_unsigned()
}

fn xz(key: u32) -> (i32, i32) {
    ((key >> SHIFT).cast_signed(), (key & ((1 << SHIFT) - 1)).cast_signed())
}

/// The request rectangle whose only start or arrival cell is `cell`: a row of three cells along x, whose two end
/// cells are corners (a one-cell rectangle is all corner, and no path may leave from or arrive on a corner).
fn rect(cell: (i32, i32)) -> RouteRect {
    let (x, z) = (i16::try_from(cell.0).expect("small"), i16::try_from(cell.1).expect("small"));
    RouteRect { x1: x - 1, z1: z, x2: x + 1, z2: z }
}

impl Graph {
    /// Lets cell `at` be left by `side` as `mode`, every step of that mode out of the cell costing `cost`.
    fn step(&mut self, at: (i32, i32), mode: u8, side: u8, cost: u32) {
        let spec = self.cells.entry(at).or_default();
        spec.masks[usize::from(mode)] |= 0x1111 << side;
        let known = *spec.costs.entry(mode).or_insert(cost);
        assert_eq!(known, cost, "one cost per cell and mode");
        let to = (at.0 + DX[usize::from(side)], at.1 + DZ[usize::from(side)]);
        assert!((0..SIDE_LEN).contains(&to.0) && (0..SIDE_LEN).contains(&to.1), "inside the city");
        self.cells.entry(to).or_default();
    }

    fn switch(&mut self, at: (i32, i32)) {
        self.cells.entry(at).or_default().switch = Some(0);
    }

    /// Removes the exit `side` of `mode` out of `at`.
    fn remove(&mut self, at: (i32, i32), mode: u8, side: u8) {
        let spec = self.cells.get_mut(&at).expect("the cell exists");
        spec.masks[usize::from(mode)] &= !(0x1111 << side);
        if spec.masks[usize::from(mode)] == 0 {
            spec.costs.remove(&mode);
        }
    }

    /// Sets the cost of every step of `mode` out of every cell that has it.
    fn reprice(&mut self, mode: u8, cost: u32) {
        for spec in self.cells.values_mut() {
            if let Some(known) = spec.costs.get_mut(&mode) {
                *known = cost;
            }
        }
    }

    /// Adds `delta` to the published cost edge `edge` reads (the cost of the cell and type it leaves), as the host
    /// composes a cost transform (projection schema 1 publishes one cost per cell and type).
    fn adjust(&mut self, edge: u32, delta: i32) {
        let GraphEdge::Step { key, travel, .. } = GraphEdge::of(edge) else { panic!("a step edge") };
        let spec = self.cells.get_mut(&xz(key)).expect("the edge's cell is published");
        let cost = spec.costs.get_mut(&travel).expect("the edge's type has a cost");
        *cost = cost.checked_add_signed(delta).expect("a cost in range");
    }

    fn page_of(cell: (i32, i32)) -> u32 {
        let tiles = u32::from(SHIFT) - 4;
        (cell.0.cast_unsigned() >> 4) << tiles | (cell.1.cast_unsigned() >> 4)
    }

    fn local(cell: (i32, i32)) -> u8 {
        u8::try_from((cell.0 & 15) << 4 | (cell.1 & 15)).expect("a local index")
    }

    /// The topology and dynamic bodies of each tile, by page id.
    fn bodies(&self) -> BTreeMap<u32, (Vec<u8>, Vec<u8>)> {
        let mut tiles: BTreeMap<u32, BTreeMap<u8, &Spec>> = BTreeMap::new();
        for (&cell, spec) in &self.cells {
            tiles.entry(Self::page_of(cell)).or_default().insert(Self::local(cell), spec);
        }
        tiles
            .into_iter()
            .map(|(page, cells)| {
                let mut topology = u16::try_from(cells.len()).expect("a tile").to_le_bytes().to_vec();
                let mut costs = Vec::new();
                let mut switches = Vec::new();
                for (&local, spec) in &cells {
                    let types = (0..9u8).filter(|&t| spec.masks[usize::from(t)] != 0).fold(0u16, |b, t| b | 1 << t);
                    topology.push(local);
                    topology.extend(types.to_le_bytes());
                    for t in 0..9 {
                        if types >> t & 1 != 0 {
                            topology.extend(spec.masks[t].to_le_bytes());
                        }
                    }
                    topology.push(0);
                    for (&mode, &cost) in &spec.costs {
                        costs.push((local, mode, cost));
                    }
                    if let Some(entry) = spec.switch {
                        switches.push((local, entry));
                    }
                }
                let mut dynamic = u16::try_from(costs.len()).expect("a tile").to_le_bytes().to_vec();
                for (local, mode, cost) in costs {
                    dynamic.extend([local, mode]);
                    dynamic.extend(cost.to_le_bytes());
                }
                dynamic.extend(u16::try_from(switches.len()).expect("a tile").to_le_bytes());
                for (local, entry) in switches {
                    dynamic.push(local);
                    dynamic.extend(entry.to_le_bytes());
                }
                (page, (topology, dynamic))
            })
            .collect()
    }

    /// The baseline pages of the graph for city generation `epoch`, and the projection digest the seal carries.
    fn pages(&self, epoch: u32) -> (Vec<PageRecord>, u64) {
        let bodies = self.bodies();
        let topology: BTreeMap<u32, u64> = bodies.iter().map(|(&p, (t, _))| (p, tile_digest(t))).collect();
        let dynamic: BTreeMap<u32, u64> = bodies.iter().map(|(&p, (_, d))| (p, tile_digest(d))).collect();
        let digest = projection_digest(topology.iter().chain(dynamic.iter()));
        let mut pages = Vec::new();
        for (page, (t, _)) in &bodies {
            pages.push(PageRecord { kind: PageKind::Topology, page: *page, epoch, body: t.clone() });
        }
        for (page, (_, d)) in &bodies {
            pages.push(PageRecord { kind: PageKind::Dynamic, page: *page, epoch, body: d.clone() });
        }
        (pages, digest)
    }

    /// The dynamic pages only (an inputs-only update), and the digest of the whole revision.
    fn dynamic_pages(&self, epoch: u32) -> (Vec<PageRecord>, u64) {
        let (pages, digest) = self.pages(epoch);
        (pages.into_iter().filter(|page| page.kind == PageKind::Dynamic).collect(), digest)
    }

    /// The graph with every cell, side and mask moved by `t`.
    fn transformed(&self, t: &Transform) -> Graph {
        let cells = self
            .cells
            .iter()
            .map(|(&cell, spec)| {
                let mut moved = spec.clone();
                for (mask, old) in moved.masks.iter_mut().zip(spec.masks) {
                    *mask = (0..16u16)
                        .filter(|bit| old >> bit & 1 != 0)
                        .map(|bit| 1u16 << (t.side((bit % 4) as u8) + t.side((bit / 4) as u8) * 4))
                        .fold(0, |a, b| a | b);
                }
                (t.cell(cell), moved)
            })
            .collect();
        Graph { cells }
    }
}

/// A relabelling of the city: an optional transpose and mirrors, then a translation. It permutes every node and
/// edge id while keeping the logical graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Transform {
    transpose: bool,
    mirror_x: bool,
    mirror_z: bool,
    dx: i32,
    dz: i32,
}

impl Transform {
    /// A transform drawn from `seed` (a fixed LCG), translated so the box `(x1, z1, x2, z2)` stays in the city.
    fn from_seed(seed: u64, bounds: (i32, i32, i32, i32)) -> Transform {
        let mut state = seed;
        let mut next = || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            state >> 33
        };
        let flips = next();
        let mut t =
            Transform { transpose: flips & 1 != 0, mirror_x: flips & 2 != 0, mirror_z: flips & 4 != 0, dx: 0, dz: 0 };
        let corners = [(bounds.0, bounds.1), (bounds.2, bounds.3)].map(|c| t.cell(c));
        let (lo_x, hi_x) = (corners[0].0.min(corners[1].0), corners[0].0.max(corners[1].0));
        let (lo_z, hi_z) = (corners[0].1.min(corners[1].1), corners[0].1.max(corners[1].1));
        let span_x = u64::try_from(SIDE_LEN - (hi_x - lo_x)).expect("fits");
        let span_z = u64::try_from(SIDE_LEN - (hi_z - lo_z)).expect("fits");
        t.dx = i32::try_from(next() % span_x).expect("small") - lo_x;
        t.dz = i32::try_from(next() % span_z).expect("small") - lo_z;
        t
    }

    fn cell(&self, (x, z): (i32, i32)) -> (i32, i32) {
        let (mut x, mut z) = if self.transpose { (z, x) } else { (x, z) };
        if self.mirror_x {
            x = SIDE_LEN - 1 - x;
        }
        if self.mirror_z {
            z = SIDE_LEN - 1 - z;
        }
        (x + self.dx, z + self.dz)
    }

    fn side(&self, side: u8) -> u8 {
        let mut side = if self.transpose { [1, 0, 3, 2][usize::from(side)] } else { side };
        if self.mirror_x {
            side = [2, 1, 0, 3][usize::from(side)];
        }
        if self.mirror_z {
            side = [0, 3, 2, 1][usize::from(side)];
        }
        side
    }
}

/// A route as the cells it leaves and the mode it leaves each one by.
type Legs = Vec<((i32, i32), u8)>;

/// The canonical fixture's places.
const O: (i32, i32) = (2, 4);
const X1: (i32, i32) = (3, 4);
const X2: (i32, i32) = (4, 4);
const D: (i32, i32) = (5, 4);
/// The second origin: its only way out is a bus into O, and O has no switch, so only an A-like route is legal.
const O2: (i32, i32) = (2, 5);
const CANONICAL_BOX: (i32, i32, i32, i32) = (2, 3, 5, 5);

fn canonical() -> Graph {
    let mut g = Graph::default();
    g.step(O, BUS, EAST, 180_000);
    g.step(X1, RAIL, EAST, 240_000);
    g.step(X2, BUS, EAST, 180_000);
    g.switch(X1);
    g.switch(X2);
    g.step(O, CAR, NORTH, 168_000);
    for x in 2..5 {
        g.step((x, 3), CAR, EAST, 168_000);
    }
    g.step((5, 3), CAR, SOUTH, 168_000);
    g.step(O2, BUS, NORTH, 90_000);
    g
}

fn route_a() -> Legs {
    vec![(O, BUS), (X1, RAIL), (X2, BUS)]
}

fn route_b() -> Legs {
    vec![(O, CAR), ((2, 3), CAR), ((3, 3), CAR), ((4, 3), CAR), ((5, 3), CAR)]
}

fn moved(legs: &Legs, t: &Transform) -> Legs {
    legs.iter().map(|&(cell, mode)| (t.cell(cell), mode)).collect()
}

fn request(id: u64, from: (i32, i32), to: (i32, i32), start_types: u16) -> RouteRequest {
    RouteRequest {
        id,
        leg: 0,
        start: rect(from),
        goal: rect(to),
        start_types,
        allowed_types: ALL_MODES,
        max_edges: 64,
        travellers: 1,
        purpose: 0,
    }
}

// ---------------------------------------------------------------------------------------------
// The test's own reading of the published pages.
// ---------------------------------------------------------------------------------------------

/// A sealed cache of `graph`, read independently of any guest.
fn sealed(graph: &Graph) -> GraphCache {
    let (pages, digest) = graph.pages(1);
    let mut cache = GraphCache::new();
    cache.open(&open_record(0, 1));
    let begin = BeginRecord {
        base_graph: 0,
        base_inputs: 0,
        target_graph: 1,
        target_inputs: 1,
        pages: u32::try_from(pages.len()).expect("few"),
        baseline: true,
    };
    cache.begin(&begin).expect("a baseline");
    for page in &pages {
        cache.page(page).expect("a page");
    }
    cache.seal(&SealRecord { graph: 1, inputs: 1, digest }).expect("the digest matches");
    cache
}

/// Where step edge `edge` leads.
fn arrival(edge: u32) -> Option<(i32, i32)> {
    match GraphEdge::of(edge) {
        GraphEdge::Step { key, side, .. } => {
            let (x, z) = xz(key);
            Some((x + DX[usize::from(side)], z + DZ[usize::from(side)]))
        }
        GraphEdge::Jump { .. } => None,
    }
}

/// Whether `(x, z)` may start or end a path of the rectangle `r`: inside it and not one of its four corners.
fn inside(r: &RouteRect, (x, z): (i32, i32)) -> bool {
    (i32::from(r.x1)..=i32::from(r.x2)).contains(&x)
        && (i32::from(r.z1)..=i32::from(r.z2)).contains(&z)
        && !is_corner(r, x, z)
}

/// A checked route: its legs, its cost over the published costs and its changes of travel type.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Walk {
    legs: Legs,
    cost: u64,
    transfers: u16,
}

/// Checks `edges` against the request and the published graph, as the host validator does, and measures it.
fn walk(cache: &GraphCache, request: &RouteRequest, edges: &[u32]) -> Result<Walk, String> {
    let first = *edges.first().ok_or("an empty path")?;
    let mut legs = Legs::new();
    let mut cost = 0u64;
    let mut transfers = 0u16;
    for (i, &edge) in edges.iter().enumerate() {
        let GraphEdge::Step { key, travel, .. } = GraphEdge::of(edge) else { return Err(format!("jump {edge}")) };
        if !cache.outgoing(key).contains(&edge) {
            return Err(format!("edge {edge} does not exist"));
        }
        if request.allowed_types >> travel & 1 == 0 {
            return Err(format!("edge {edge} uses a type the trip may not"));
        }
        if i > 0 {
            if !cache.may_follow(edges[i - 1], edge) {
                return Err(format!("edge {edge} may not follow edge {}", edges[i - 1]));
            }
            transfers += u16::from(legs[i - 1].1 != travel);
        }
        cost += u64::from(cache.cost_ms(key, travel).unwrap_or(0));
        legs.push((xz(key), travel));
    }
    let GraphEdge::Step { key, travel, .. } = GraphEdge::of(first) else { unreachable!() };
    if !inside(&request.start, xz(key)) || request.start_types >> travel & 1 == 0 {
        return Err("the path does not leave the start as a start type".to_owned());
    }
    let end = arrival(*edges.last().expect("non-empty")).ok_or("ends on a jump")?;
    if !inside(&request.goal, end) {
        return Err(format!("the path ends at {end:?}, outside the goal"));
    }
    Ok(Walk { legs, cost, transfers })
}

/// The reference optimum of `request` over the published graph, by exhaustive relaxation over "last edge" states
/// (an independent algorithm: no priority queue, no SDK world). `transfers_first` orders labels by (transfers,
/// cost); otherwise by cost alone. `None` when the goal is unreachable.
fn reference(cache: &GraphCache, request: &RouteRequest, transfers_first: bool) -> Option<(u64, u16)> {
    let rank = |(cost, transfers): (u64, u16)| {
        if transfers_first { (u64::from(transfers), cost) } else { (cost, u64::from(transfers)) }
    };
    let mut best: BTreeMap<u32, (u64, u16)> = BTreeMap::new();
    for x in i32::from(request.start.x1)..=i32::from(request.start.x2) {
        for z in i32::from(request.start.z1)..=i32::from(request.start.z2) {
            if !inside(&request.start, (x, z)) {
                continue;
            }
            for edge in cache.outgoing(key(x, z)) {
                let GraphEdge::Step { key, travel, .. } = GraphEdge::of(edge) else { continue };
                if (request.start_types & request.allowed_types) >> travel & 1 != 0 {
                    best.insert(edge, (u64::from(cache.cost_ms(key, travel).unwrap_or(0)), 0));
                }
            }
        }
    }
    loop {
        let mut changed = false;
        for (&prev, &label) in &best.clone() {
            let Some(at) = arrival(prev) else { continue };
            let GraphEdge::Step { travel: prev_travel, .. } = GraphEdge::of(prev) else { continue };
            for edge in cache.outgoing(key(at.0, at.1)) {
                let GraphEdge::Step { key, travel, .. } = GraphEdge::of(edge) else { continue };
                if request.allowed_types >> travel & 1 == 0 || !cache.may_follow(prev, edge) {
                    continue;
                }
                let next = (
                    label.0 + u64::from(cache.cost_ms(key, travel).unwrap_or(0)),
                    label.1 + u16::from(travel != prev_travel),
                );
                if best.get(&edge).is_none_or(|&known| rank(next) < rank(known)) {
                    best.insert(edge, next);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    best.iter()
        .filter(|&(&edge, _)| arrival(edge).is_some_and(|end| inside(&request.goal, end)))
        .map(|(_, &label)| label)
        .min_by_key(|&label| rank(label))
}

/// The held-out graph: 8 x 8 cells placed across four tiles, cars on most links, buses on even rows, rail on every
/// third column, switches at fixed cells, costs from a fixed LCG. Never shown to either provider's author.
fn held_out() -> Graph {
    let mut state = 0x5eed_u64;
    let mut next = |below: u32| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        u32::try_from(state >> 33).expect("31 bits") % below
    };
    let (ox, oz) = (12, 11);
    let mut g = Graph::default();
    for x in 0..8 {
        for z in 0..8 {
            let at = (ox + x, oz + z);
            let car = 100_000 + next(300_000);
            let bus = 60_000 + next(140_000);
            let rail = 30_000 + next(90_000);
            for side in 0..4u8 {
                let (nx, nz) = (x + DX[usize::from(side)], z + DZ[usize::from(side)]);
                if !(0..8).contains(&nx) || !(0..8).contains(&nz) {
                    continue;
                }
                if next(10) < 7 {
                    g.step(at, CAR, side, car);
                }
                if z % 2 == 0 && (side == WEST || side == EAST) {
                    g.step(at, BUS, side, bus);
                }
                if x % 3 == 0 && (side == NORTH || side == SOUTH) {
                    g.step(at, RAIL, side, rail);
                }
            }
            if (x * 3 + z) % 4 == 0 {
                g.switch(at);
            }
        }
    }
    g
}

fn held_out_requests() -> Vec<RouteRequest> {
    let (ox, oz) = (12, 11);
    [((0, 0), (7, 7)), ((7, 0), (0, 7)), ((3, 6), (6, 1)), ((0, 4), (7, 4)), ((6, 6), (0, 0)), ((2, 2), (5, 3))]
        .into_iter()
        .zip(100u64..)
        .map(|((from, to), id)| request(id, (ox + from.0, oz + from.1), (ox + to.0, oz + to.1), ALL_MODES))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Running providers.
// ---------------------------------------------------------------------------------------------

fn open_record(system: u32, epoch: u32) -> OpenRecord {
    OpenRecord {
        system,
        slot_major: 1,
        schema: 1,
        cell_shift: SHIFT,
        epoch,
        columns: 15,
        max_requests: 32,
        max_path_edges: 16_384,
        page_payload: 61_440,
        reply_pages: 16,
        fuel_per_call: 20_000_000,
        fuel_per_solve: 80_000_000,
        continuations: 16,
        store_bytes: 64 << 20,
    }
}

fn add(total: &mut ProviderStats, more: &ProviderStats) {
    total.instantiations += more.instantiations;
    total.calls += more.calls;
    total.pages += more.pages;
    total.delegated += more.delegated;
    total.results += more.results;
    total.traps += more.traps;
}

/// A city's mods booted from packages, and the route port of the package that holds the slot.
struct Booted {
    _dir: tempfile::TempDir,
    mods: Mods,
    port: ModsRoutePort,
    owner: String,
    epoch: u32,
    revision: (u64, u64),
    closed: ProviderStats,
}

impl Booted {
    /// Boots `packages` (id, guest member, role) with every one enabled; `owner` must end up holding the slot.
    fn new(packages: &[(&str, &str, Role)], owner: &str) -> Booted {
        let dir = tempfile::tempdir().expect("a temp folder");
        for &(id, member, role) in packages {
            package(dir.path(), id, &guests()[member], role);
        }
        let ids: Vec<&str> = packages.iter().map(|p| p.0).collect();
        let mut mods = load(dir.path(), Vec::new(), &ids, Timing::Deterministic);
        mods.bind_base_catalogue();
        for &id in &ids {
            assert_eq!(status(&mods, id), ModStatus::Loaded(av_mods::RunState::Running), "{id} runs");
        }
        let mut cache = ProviderCache::new(Timing::Deterministic, ProviderLimits::default());
        let port = cache.route_port(&mods, SLOT, 1).expect("the slot is held").expect("the holder is admitted");
        assert_eq!(mods.route_provider_owner(SLOT, 1).map(|o| o.owner.to_string()), Some(owner.to_owned()));
        Booted {
            _dir: dir,
            mods,
            port,
            owner: owner.to_owned(),
            epoch: 0,
            revision: (0, 0),
            closed: ProviderStats::default(),
        }
    }

    /// Opens a new city generation and publishes `graph` as its baseline (a city reopen: a fresh instance).
    fn publish(&mut self, graph: &Graph) {
        if let Some(stats) = self.port.close() {
            add(&mut self.closed, &stats);
        }
        self.epoch += 1;
        let ready = self.port.open(&open_record(self.port.system(), self.epoch)).expect("the guest opens");
        assert_eq!(ready.columns, 0b1111);
        let (pages, digest) = graph.pages(self.epoch);
        self.revision = (1, 1);
        let begin = BeginRecord {
            base_graph: 0,
            base_inputs: 0,
            target_graph: 1,
            target_inputs: 1,
            pages: u32::try_from(pages.len()).expect("few"),
            baseline: true,
        };
        self.port.publish(&begin, &pages, &SealRecord { graph: 1, inputs: 1, digest }).expect("the guest seals");
    }

    /// Publishes the costs of `graph` as the next inputs revision of the open city (dynamic pages only).
    fn publish_inputs(&mut self, graph: &Graph) {
        let (pages, digest) = graph.dynamic_pages(self.epoch);
        let (g, i) = self.revision;
        let begin = BeginRecord {
            base_graph: g,
            base_inputs: i,
            target_graph: g,
            target_inputs: i + 1,
            pages: u32::try_from(pages.len()).expect("few"),
            baseline: false,
        };
        self.port.publish(&begin, &pages, &SealRecord { graph: g, inputs: i + 1, digest }).expect("the guest seals");
        self.revision = (g, i + 1);
    }

    fn solve(&mut self, requests: &[RouteRequest]) -> Result<Vec<RouteResult>, String> {
        let mut out = Vec::new();
        self.port.solve(self.revision, requests, &mut out).map_err(|fault| format!("fault: {fault}"))?;
        Ok(out)
    }

    fn stats(&self) -> ProviderStats {
        let mut total = self.closed.clone();
        if let Some(open) = self.port.session_stats() {
            add(&mut total, &open);
        }
        total
    }
}

/// What the proof drives: something that answers route requests over a published graph, and the per-package call
/// counts of every provider package it touched.
trait Runner {
    fn route(&mut self, graph: &Graph, requests: &[RouteRequest]) -> Result<Vec<RouteResult>, String>;
    fn owner(&self) -> String;
    fn calls(&self) -> Vec<(String, ProviderStats)>;
}

impl Runner for Booted {
    fn route(&mut self, graph: &Graph, requests: &[RouteRequest]) -> Result<Vec<RouteResult>, String> {
        self.publish(graph);
        self.solve(requests)
    }

    fn owner(&self) -> String {
        self.owner.clone()
    }

    fn calls(&self) -> Vec<(String, ProviderStats)> {
        vec![(self.owner.clone(), self.stats())]
    }
}

/// A cheating host: it asks the slot's owner and a second provider package, then keeps the owner's answer.
struct RunBothDiscardOne {
    kept: Booted,
    discarded: Booted,
}

impl Runner for RunBothDiscardOne {
    fn route(&mut self, graph: &Graph, requests: &[RouteRequest]) -> Result<Vec<RouteResult>, String> {
        let _thrown_away = self.discarded.route(graph, requests)?;
        self.kept.route(graph, requests)
    }

    fn owner(&self) -> String {
        self.kept.owner()
    }

    fn calls(&self) -> Vec<(String, ProviderStats)> {
        [self.kept.calls(), self.discarded.calls()].concat()
    }
}

/// Which optimum a provider claims.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Objective {
    Time,
    Transfers,
}

/// The proof suite. Every check fails with a reason that starts with its name: `delegated`, `non-owner`, `answers`,
/// `canonical`, `permutation`, `cost change`, `edge removal`, `new origin`, `held-out` or `reload`.
fn proof(objective: Objective, runner: &mut dyn Runner) -> Result<(), String> {
    let mut asked = 0u64;
    let mut ask = |runner: &mut dyn Runner, graph: &Graph, requests: &[RouteRequest]| {
        asked += requests.len() as u64;
        let out = runner.route(graph, requests)?;
        audit(runner, asked)?;
        if out.len() != requests.len() || out.iter().zip(requests).any(|(r, q)| r.request != q.id) {
            return Err(format!("answers: {} answers to {} requests, or out of order", out.len(), requests.len()));
        }
        Ok::<_, String>(out)
    };
    let expect = |stage: &str, graph: &Graph, request: &RouteRequest, result: &RouteResult, legs: &Legs| {
        if result.kind != ResultKind::Path {
            return Err(format!("{stage}: request {} answered {:?}", request.id, result.kind));
        }
        let walk = walk(&sealed(graph), request, &result.edges).map_err(|why| format!("{stage}: {why}"))?;
        if &walk.legs == legs {
            Ok(walk)
        } else {
            Err(format!("{stage}: request {} took {:?}, expected {legs:?}", request.id, walk.legs))
        }
    };
    let best = if objective == Objective::Time { route_a() } else { route_b() };

    // The canonical fixture: A for time, B for transfers.
    let graph = canonical();
    let q = request(1, O, D, START_MODES);
    let first = ask(runner, &graph, std::slice::from_ref(&q))?;
    let canon = expect("canonical", &graph, &q, &first[0], &best)?;
    let expected = if objective == Objective::Time { (600_000, 2) } else { (840_000, 0) };
    if (canon.cost, canon.transfers) != expected {
        return Err(format!(
            "canonical: cost and transfers {:?}, expected {expected:?}",
            (canon.cost, canon.transfers)
        ));
    }

    // Permuted ids: three relabellings of the same logical city give the same logical route.
    for seed in [7, 1_234, 99_991] {
        let t = Transform::from_seed(seed, CANONICAL_BOX);
        let moved_graph = graph.transformed(&t);
        let q = request(2, t.cell(O), t.cell(D), START_MODES);
        let out = ask(runner, &moved_graph, std::slice::from_ref(&q))?;
        expect(&format!("permutation {t:?}"), &moved_graph, &q, &out[0], &moved(&best, &t))?;
    }

    // B made cheaper (5 x 108,000 = 540,000 < 600,000): both objectives pick B.
    let mut cheaper = graph.clone();
    cheaper.reprice(CAR, 108_000);
    let out = ask(runner, &cheaper, std::slice::from_ref(&q))?;
    expect("cost change", &cheaper, &q, &out[0], &route_b())?;

    // The rail leg X1 -> X2 removed: only B is left.
    let mut cut = graph.clone();
    cut.remove(X1, RAIL, EAST);
    let out = ask(runner, &cut, std::slice::from_ref(&q))?;
    expect("edge removal", &cut, &q, &out[0], &route_b())?;

    // A new origin whose only legal route is A-like, for both objectives.
    let q2 = request(3, O2, D, 1 << BUS);
    let out = ask(runner, &graph, std::slice::from_ref(&q2))?;
    let a_like = [vec![(O2, BUS)], route_a()].concat();
    expect("new origin", &graph, &q2, &out[0], &a_like)?;

    // The held-out graph against the reference solver.
    let held = held_out();
    let cache = sealed(&held);
    let requests = held_out_requests();
    let out = ask(runner, &held, &requests)?;
    for (q, result) in requests.iter().zip(&out) {
        let time = reference(&cache, q, false);
        let fewest = reference(&cache, q, true);
        match (result.kind, time) {
            (ResultKind::Unreachable, None) => continue,
            (ResultKind::Path, Some(_)) => {}
            (kind, _) => return Err(format!("held-out: request {} answered {kind:?}, reference {time:?}", q.id)),
        }
        let measured = walk(&cache, q, &result.edges).map_err(|why| format!("held-out: request {}: {why}", q.id))?;
        let want = if objective == Objective::Time { time } else { fewest }.expect("reachable");
        let got = (measured.cost, measured.transfers);
        let ok = match objective {
            Objective::Time => got.0 == want.0,
            Objective::Transfers => got.1 == want.1 && got.0 == want.0,
        };
        if !ok {
            return Err(format!("held-out: request {} measured {got:?}, reference {want:?}", q.id));
        }
    }

    // A reopened city (fresh generation and instance) answers the canonical trip exactly as the first time.
    let again = ask(runner, &graph, std::slice::from_ref(&request(1, O, D, START_MODES)))?;
    if again != first {
        return Err(format!("reload: {again:?} after reopening, {first:?} before"));
    }
    Ok(())
}

/// The per-package call counts after `asked` requests: the owner answered every one itself (nothing delegated) and
/// no other provider package was called at all.
fn audit(runner: &dyn Runner, asked: u64) -> Result<(), String> {
    let owner = runner.owner();
    for (package, stats) in runner.calls() {
        if package != owner {
            if stats.calls != 0 {
                return Err(format!("non-owner: {package} was called {} times next to the owner {owner}", stats.calls));
            }
            continue;
        }
        if stats.delegated != 0 {
            return Err(format!("delegated: the owner {owner} delegated {} of {asked} requests", stats.delegated));
        }
        if stats.results != asked {
            return Err(format!("answers: the owner {owner} answered {} of {asked} requests", stats.results));
        }
    }
    Ok(())
}

fn alone(member: &str) -> Booted {
    Booted::new(&[(member, member, provider_role(member))], member)
}

// ---------------------------------------------------------------------------------------------
// The tests.
// ---------------------------------------------------------------------------------------------

/// Behaviour: the time-minimising package alone, booted as the slot's owner, returns route A on the canonical
/// fixture and passes the whole suite (permutations, cost change, edge removal, new origin, held-out graph against the
/// reference, reopen); it delegated nothing, answered every request itself, and its instance was opened once per
/// published city. Why: the first package of the independent proof.
#[test]
fn time_router_alone_picks_a() {
    let mut runner = alone("time-min");
    proof(Objective::Time, &mut runner).expect("the time router passes the proof");
    let stats = runner.stats();
    assert_eq!(stats.delegated, 0);
    assert_eq!(stats.instantiations, 9, "one instance per published city: 1 + 3 permuted + 4 variants + reopen");
}

/// Behaviour: the transfer-minimising package, written separately against the public SDK only, returns route B on
/// the same canonical fixture and passes the suite with the transfer objective. Why: a second implementation of
/// the same slot proves the contract, not one algorithm.
#[test]
fn transfer_router_alone_picks_b() {
    let mut runner = alone("transfer-min");
    proof(Objective::Transfers, &mut runner).expect("the transfer router passes the proof");
}

/// Behaviour: with the pricing package loaded next to the time router, the host asks the pricing guest (hook 77,
/// through wasm) before publishing the next inputs revision; its +5 min on A's rail edge, composed into the published
/// cost, makes A 900,000 > B 840,000, and the same instance now returns B. Before pricing it returned A. Why:
/// "a third package adds a five-minute penalty to A before selection".
#[test]
fn pricing_moves_the_time_router_to_b() {
    let mut booted = Booted::new(
        &[("time-min", "time-min", provider_role("time-min")), ("pricing", "pricing", Role::Pricer)],
        "time-min",
    );
    let mut graph = canonical();
    let q = request(1, O, D, START_MODES);
    booted.publish(&graph);
    let before = booted.solve(std::slice::from_ref(&q)).expect("answered");
    assert_eq!(walk(&sealed(&graph), &q, &before[0].edges).expect("legal").legs, route_a());

    assert!(booted.mods.wants(Hook::RouteCostTransform));
    let event = RouteCostTransformEvent { city: 1, graph: booted.revision.0, inputs: booted.revision.1 + 1 };
    let answers = booted.mods.route_cost_transform(&Bare, &event, &mut Vec::new());
    assert_eq!(answers.len(), 1, "one pricing package answered");
    assert_eq!(answers[0].0, id("pricing"));
    let rail = key(X1.0, X1.1) * 40 + u32::from(RAIL) * 4 + u32::from(EAST);
    assert_eq!(answers[0].1.iter().map(|d| (d.edge, d.delta_ms)).collect::<Vec<_>>(), [(rail, 300_000)]);
    for delta in &answers[0].1 {
        graph.adjust(delta.edge, delta.delta_ms);
    }
    booted.publish_inputs(&graph);
    let after = booted.solve(std::slice::from_ref(&q)).expect("answered");
    let walk = walk(&sealed(&graph), &q, &after[0].edges).expect("legal");
    assert_eq!(walk.legs, route_b());
    assert_eq!(walk.cost, 840_000);
    let priced_a = walk_cost(&graph, &q, &before[0].edges);
    assert_eq!(priced_a, 900_000, "A now costs 600,000 + 300,000");
    assert_eq!(booted.stats().instantiations, 1, "one instance across the repricing");
}

fn walk_cost(graph: &Graph, q: &RouteRequest, edges: &[u32]) -> u64 {
    walk(&sealed(graph), q, edges).expect("legal").cost
}

/// Behaviour: the dashboard package (hook 76, through wasm) receives exactly one notice per committed result: the
/// host commits the time router's path for request 1 and nothing for request 2, which is unreachable, and the
/// dashboard shows one line (read back through its query lines) carrying request 1's edges, cost and transfers as the
/// host measured them. Why: "a dashboard receives a single committed result".
#[test]
fn dashboard_receives_exactly_one_committed_result_per_request() {
    let mut booted = Booted::new(
        &[("time-min", "time-min", provider_role("time-min")), ("dashboard", "dashboard", Role::Observer)],
        "time-min",
    );
    let graph = canonical();
    booted.publish(&graph);
    let requests = [request(1, O, D, START_MODES), request(2, D, O, START_MODES)];
    let out = booted.solve(&requests).expect("answered");
    assert_eq!(out[1].kind, ResultKind::Unreachable);
    let cache = sealed(&graph);
    let system = SystemId(booted.port.system());
    for (sequence, (q, result)) in (1u64..).zip(requests.iter().zip(&out)) {
        if result.kind != ResultKind::Path {
            continue;
        }
        let walk = walk(&cache, q, &result.edges).expect("legal");
        let mut event = RouteCommittedEvent {
            city: 1,
            sequence,
            request: q.id,
            system,
            edges: u32::try_from(result.edges.len()).expect("short"),
            cost_ms: walk.cost,
            transfers: walk.transfers,
        };
        booted.mods.notify_route_committed(&Bare, &mut event, &mut Vec::new());
    }
    let query = QueryEvent { target: QueryTarget::Lot { id: ObjRef::from_raw(1) }, tooltip: false };
    let lines = booted.mods.query_lines(&Bare, &query, &mut Vec::new());
    let shown: Vec<(&str, &str)> = lines.iter().map(|line| (line.label.as_str(), line.value.as_str())).collect();
    let expected = format!("city=1 sequence=1 system={} edges=3 cost_ms=600000 transfers=2", system.0);
    assert_eq!(shown, [("request 1", expected.as_str())], "one committed result, as the host measured it");
}

/// Behaviour: both routers enabled together claim the slot; both are refused, each naming the other, nothing holds
/// the slot (no route port), in either discovery order. Why: "test each provider alone and then a conflicting pair";
/// the pair is refused visibly, never a silent priority winner.
#[test]
fn two_routers_claiming_the_slot_conflict_visibly() {
    for (first, second) in [("a-fastest", "b-fewest"), ("a-fewest", "b-fastest")] {
        let dir = tempfile::tempdir().expect("a temp folder");
        let member = |id: &str| if id.ends_with("fastest") { "time-min" } else { "transfer-min" };
        for id in [first, second] {
            package(dir.path(), id, &guests()[member(id)], provider_role(member(id)));
        }
        let mut mods = load(dir.path(), Vec::new(), &[first, second], Timing::Deterministic);
        mods.bind_base_catalogue();
        let contested = |name: &str, with: &str| {
            ModStatus::Refused(Refused::SystemContested { name: name.to_owned(), with: vec![id(with)] })
        };
        assert_eq!(status(&mods, first), contested("traffic.routes@1", second), "{first} names {second}");
        assert_eq!(status(&mods, second), contested("traffic.routes@1", first), "{second} names {first}");
        assert!(mods.route_provider_owner(SLOT, 1).is_none());
        let mut cache = ProviderCache::new(Timing::Deterministic, ProviderLimits::default());
        assert!(cache.route_port(&mods, SLOT, 1).is_none(), "nothing holds the slot");
    }
}

/// Behaviour: the suite rejects each cheat with the named reason: an always-delegate guest fails `delegated`, a
/// hardcoded route passes the canonical case and fails `permutation`, and a host that runs the owner and a second
/// provider and discards one answer fails `non-owner` on the per-package call counts. Why: "an always-delegate
/// guest, a hardcoded route or an implementation that runs both providers and discards one answer must fail".
#[test]
fn the_proof_rejects_cheating() {
    let failure = |objective, runner: &mut dyn Runner| proof(objective, runner).expect_err("the cheat is caught");

    let why = failure(Objective::Time, &mut alone("always-delegate"));
    assert!(why.starts_with("delegated:"), "{why}");

    let why = failure(Objective::Time, &mut alone("hardcoded"));
    assert!(why.starts_with("permutation"), "{why}");

    let mut both = RunBothDiscardOne { kept: alone("time-min"), discarded: alone("transfer-min") };
    let why = failure(Objective::Time, &mut both);
    assert!(why.starts_with("non-owner:") && why.contains("transfer-min"), "{why}");
}

/// Behaviour: every guest's manifest depends on `avenue-mod-api` alone (by path, to this worktree's SDK), the
/// resolved dependency graph of the guest workspace holds nothing else, and no guest source names an engine crate.
/// Why: the second implementation must be buildable from the public SDK only.
#[test]
fn guests_depend_only_on_the_public_sdk() {
    let sdk = std::fs::canonicalize(
        std::env::current_dir().expect("cargo test runs from the package directory").join("../mod-api"),
    )
    .expect("the SDK");
    for (member, _) in GUESTS {
        let dir = guest_dir().join(member);
        let text = std::fs::read_to_string(dir.join("Cargo.toml")).expect("a manifest");
        let manifest: toml::Table = text.parse().expect("valid toml");
        for table in ["build-dependencies", "dev-dependencies", "target", "patch", "replace"] {
            assert!(!manifest.contains_key(table), "{member} has [{table}]");
        }
        let deps = manifest["dependencies"].as_table().expect("a dependency table");
        assert_eq!(deps.keys().collect::<Vec<_>>(), ["avenue-mod-api"], "{member}");
        let path = deps["avenue-mod-api"]["path"].as_str().expect("a path dependency");
        assert_eq!(std::fs::canonicalize(dir.join(path)).expect("resolves"), sdk, "{member}");
        let source = std::fs::read_to_string(dir.join("src/lib.rs")).expect("a source");
        for banned in ["av_sim", "av_mods", "avenue::", "extern crate", "#[path"] {
            assert!(!source.contains(banned), "{member} names {banned}");
        }
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let output = std::process::Command::new(cargo)
        .args(["metadata", "-q", "--format-version", "1", "--offline", "--manifest-path"])
        .arg(guest_dir().join("Cargo.toml"))
        .output()
        .expect("cargo runs");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    let members: BTreeSet<&str> =
        metadata["workspace_members"].as_array().expect("members").iter().filter_map(|m| m.as_str()).collect();
    let mut outside = BTreeSet::new();
    for node in metadata["resolve"]["nodes"].as_array().expect("a resolve graph") {
        let node_id = node["id"].as_str().expect("an id");
        if !members.contains(node_id) {
            let name = metadata["packages"]
                .as_array()
                .expect("packages")
                .iter()
                .find(|p| p["id"] == node["id"])
                .and_then(|p| p["name"].as_str())
                .expect("a named package");
            outside.insert(name.to_owned());
        }
    }
    assert_eq!(outside, BTreeSet::from(["avenue-mod-api".to_owned()]), "the only dependency is the SDK");
    assert_eq!(members.len(), GUESTS.len());
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().fold(String::new(), |mut hex, byte| {
        let _ = std::fmt::Write::write_fmt(&mut hex, format_args!("{byte:02x}"));
        hex
    })
}

/// The SHA-256 over every SDK source file (path relative to `mod-api/src`, then its bytes), in path order.
fn sdk_source_hash() -> String {
    let root = std::env::current_dir().expect("cargo test runs from the package directory").join("../mod-api/src");
    let mut files = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                stack.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    let mut hasher = Sha256::new();
    for file in files {
        hasher.update(file.strip_prefix(&root).expect("inside").to_string_lossy().as_bytes());
        hasher.update(std::fs::read(&file).expect("readable"));
    }
    hasher.finalize().iter().fold(String::new(), |mut hex, byte| {
        let _ = std::fmt::Write::write_fmt(&mut hex, format_args!("{byte:02x}"));
        hex
    })
}

/// Behaviour: the canonical fixture's encoding is frozen (its SHA-256 is pinned), and the proof's inputs are
/// recorded in `target/route-guests/proof.json`: the fixture hash, the SDK source hash and each guest's wasm
/// SHA-256 (recorded, not asserted: builds are not guaranteed reproducible). Why: "freeze the engine, SDK and
/// fixture hashes" before comparing the providers.
#[test]
fn the_proof_inputs_are_frozen_and_recorded() {
    let (pages, _) = canonical().pages(1);
    let encoded: Vec<u8> = pages.iter().flat_map(avenue_mod_api::wire::to_bytes).collect();
    let fixture = sha256_hex(&encoded);
    assert_eq!(fixture, CANONICAL_SHA256, "the canonical fixture changed");
    let wasm: serde_json::Map<String, serde_json::Value> =
        guests().iter().map(|(member, bytes)| ((*member).to_owned(), sha256_hex(bytes).into())).collect();
    let record = serde_json::json!({
        "fixture_sha256": fixture,
        "sdk_source_sha256": sdk_source_hash(),
        "guest_wasm_sha256": wasm,
    });
    std::fs::write(guest_target().join("proof.json"), serde_json::to_string_pretty(&record).expect("json"))
        .expect("the record is written");
}
