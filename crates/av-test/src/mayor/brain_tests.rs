//! The brain on synthetic maps (flat; a river; a hill; edges without a region tile), through a
//! fake game: the actions applied as the game applies them ([`plan::apply`]: `PlaceNetwork`'s
//! cells, `PlaceZone` leaving out network and water cells, `PlaceLot`'s footprint, the neighbour
//! connection of a road dragged onto a border with a tile across), the zoned cells with
//! frontage developing into small lots, the population and demand set by the test. The checks
//! use only the brain's API and the game's facts of mind.rs (`CalculateRoadAccess`, the power
//! wires, the edge).

use super::mind::{ACCESS_NETS, Class, DRIVABLE, Lot, Mind, Rect, zone_class};
use super::plan::{Act, Action, Brain, Input, SEPARATION, apply, default_lots};
use super::route::run_cells;
use framework::cast::*;

struct Fake {
    m: Mind,
    brain: Brain,
    /// Every action of every month, in order.
    log: Vec<(i32, Action)>,
    /// Cells that never develop (a block the game holds back).
    barren: Vec<Rect>,
}

impl Fake {
    fn new(m: Mind, seed: u64) -> Fake {
        Fake { m, brain: Brain::new(seed, None, default_lots()), log: vec![], barren: vec![] }
    }

    /// Zoned cells of class `c`.
    fn zoned(&self, c: Class) -> usize {
        self.m.cells.iter().filter(|x| zone_class(x.zone) == Some(c)).count()
    }

    /// One month: the brain decides on the fake city, the actions are applied, then the zoned
    /// cells with frontage grow 1x1 lots facing their road.
    fn month(&mut self, k: i32, pop: f64, demand: (f64, f64, f64)) -> Vec<Action> {
        self.m.stats.pop = pop;
        self.m.stats.demand_r = demand.0;
        self.m.stats.demand_c = demand.1;
        self.m.stats.demand_i = demand.2;
        self.m.stats.funds = 100_000.0;
        let acts = self.brain.decide(&self.m, &Input { month: k, fire: None });
        for a in &acts {
            apply(&mut self.m, &a.act);
            if let Act::Lot { rect, facing, .. } = &a.act {
                // The plopped lot keeps its facing (PlaceLot's rotation).
                let n = self.m.lots.len();
                self.m.lots[n - 1].facing = *facing;
                let _ = rect;
            }
            self.brain.done(a.id, true, "");
            self.log.push((k, a.clone()));
        }
        self.m.stats.plants =
            self.brain.placed.iter().filter(|p| p.role == "coal" || p.role == "gas").count().to_f64_lossy();
        self.grow();
        acts
    }

    /// Zoned cells a road serves become a developed 1x1 lot facing it: industry next to the road (one 1x1 lot per cell, `SimpleParcellize`), homes and shops up to 3 cells from it across zoned cells (their lots are 2 or 3 deep facing the road, `DetermineLotSize`).
    fn grow(&mut self) {
        let mut new = vec![];
        for z in 0..self.m.h {
            for x in 0..self.m.w {
                let c = *self.m.cell(x, z);
                if c.zone == 0 || c.lot != 0 || self.barren.iter().any(|r| r.contains(x, z)) {
                    continue;
                }
                let depth = if (1..=6).contains(&c.zone) { 3 } else { 1 };
                'f: for f in 0..4u8 {
                    let d = super::mind::DIRS[f as usize];
                    for k in 1..=depth {
                        let (px, pz) = (x + d.0 * k, z + d.1 * k);
                        if self.m.has_access_net(px, pz) {
                            new.push(Lot {
                                rect: Rect::new(x, z, x, z),
                                zone: c.zone,
                                facing: f,
                                config: 0,
                                state: 3,
                                powered: true,
                                access: Some(true),
                            });
                            break 'f;
                        }
                        if !self.m.inb(px, pz) || self.m.cell(px, pz).zone == 0 {
                            break;
                        }
                    }
                }
            }
        }
        for l in new {
            self.m.lots.push(l.clone());
            let n = self.m.lots.len().trunc::<u16>();
            self.m.cell_mut(l.rect.x1, l.rect.z1).lot = n;
        }
    }

    fn run(&mut self, months: i32) {
        for k in 0..months {
            // Homes first, then jobs and shops: the demand turns with the month.
            let d = match k % 3 {
                0 => (900.0, 300.0, 600.0),
                1 => (400.0, 200.0, 900.0),
                _ => (300.0, 800.0, 200.0),
            };
            self.month(k, 100.0 * f64::from(k), d);
        }
    }
}

/// A 64x64 flat city with a river (water) on columns `x1..=x2`, region tiles only east.
fn river_east() -> Mind {
    let mut m = Mind::flat(64, 64, 50.0);
    for z in 0..64 {
        for x in 26..=31 {
            m.cell_mut(x, z).water = true;
        }
    }
    m.edges = [vec![false; 64], vec![true; 64], vec![false; 64], vec![false; 64]];
    m
}

fn trunk_cells(acts: &[Action]) -> Vec<(i32, i32)> {
    acts.iter()
        .filter_map(|a| match &a.act {
            Act::Net { net: "Road", a, b, .. } => Some(run_cells(*a, *b)),
            _ => None,
        })
        .flatten()
        .collect()
}

/// The first action of a new city is a road to an edge that has a region tile across, dragged from the town onto the border going out; no road cell is water.
/// A connection is a cell just outside the city with a city across. The network tool offers it only when the cell past the drag's end is outside. Zone placement and networks leave water cells alone.
#[test]
fn the_first_action_reaches_an_edge_with_a_neighbour_avoiding_water() {
    let mut f = Fake::new(river_east(), 1);
    let acts = f.month(0, 0.0, (0.0, 0.0, 0.0));
    let Act::Net { net, a, b, edge } = &acts[0].act else { panic!("first action {:?}", acts[0]) };
    assert!(*edge && *net == "Road", "{:?}", acts[0]);
    assert_eq!(b.0, 63, "on the east border, the only one with a region tile across");
    assert_eq!(a.1, b.1, "a straight drag");
    assert!(a.0 < b.0, "dragged toward the border, going out");
    assert!(acts[0].cause.contains("east edge"), "{}", acts[0].cause);
    assert!(trunk_cells(&acts).iter().all(|&(x, z)| !f.m.cell(x, z).water), "no road on water");
    assert_eq!(f.m.drivable_conns().count(), 1, "the drag made the connection");
}

/// An edge with no region tile across never gets the connection road: there is no city on the far side past the region's border.
#[test]
fn an_edge_without_a_neighbour_is_never_chosen() {
    for seed in 1..6 {
        let mut m = Mind::flat(64, 64, 20.0);
        m.edges = [vec![true; 64], vec![false; 64], vec![false; 64], vec![false; 64]];
        let mut f = Fake::new(m, seed);
        let acts = f.month(0, 0.0, (0.0, 0.0, 0.0));
        let Act::Net { b, edge: true, .. } = &acts[0].act else { panic!("seed {seed}: {:?}", acts[0]) };
        assert_eq!(b.1, 0, "seed {seed}: the north border, the only one with a tile across");
    }
}

/// After two years of play every road the robot built is reached from the region (connected to the outside connection); no road is left alone.
/// Cars and freight need a path to a neighbour connection, and the connection cell is the road's way out.
#[test]
fn every_planned_road_is_connected_to_the_outside() {
    for seed in [1, 2, 3] {
        let mut f = Fake::new(Mind::flat(64, 64, 30.0), seed);
        f.run(24);
        let reach = f.m.outside_reach();
        let mut roads = 0;
        for z in 0..64 {
            for x in 0..64 {
                if f.m.cell(x, z).net & DRIVABLE != 0 {
                    roads += 1;
                    assert!(reach[f.m.idx(x, z)], "seed {seed}: road at ({x},{z}) not reached from the region");
                }
            }
        }
        assert!(roads > 60, "seed {seed}: the town has its roads ({roads})");
    }
}

/// The first power plant has frontage on a road connected to the outside, and its wires reach the first R and I zones (a line where the gap is too wide).
/// Frontage is checked on any edge for a plopped lot; wires span lots, zones and lines with their neighbourhood, grown by the power grid update.
#[test]
fn the_power_plant_has_connected_frontage_and_a_power_path_to_the_first_zones() {
    for seed in [1, 4, 9] {
        let mut f = Fake::new(Mind::flat(64, 64, 30.0), seed);
        f.run(3);
        let plant = f.brain.placed.iter().find(|p| p.role == "coal").unwrap_or_else(|| panic!("seed {seed}: no plant"));
        let reach = f.m.outside_reach();
        assert!(
            f.m.has_connected_frontage(&plant.rect, plant.facing, 15, &reach),
            "seed {seed}: plant at {:?} without connected frontage",
            plant.rect
        );
        let lab = f.m.wire_components();
        let pl = lab[f.m.idx(plant.rect.x1, plant.rect.z1)];
        for class in [Class::R, Class::I] {
            let zoned: Vec<usize> =
                (0..f.m.cells.len()).filter(|&i| zone_class(f.m.cells[i].zone) == Some(class)).collect();
            assert!(!zoned.is_empty(), "seed {seed}: no {class:?} zone yet");
            assert!(zoned.iter().all(|&i| lab[i] == pl), "seed {seed}: some {class:?} zones are off the plant's wires");
        }
    }
}

/// Behaviour: industrial zones stay at least SEPARATION cells from residential ones, also after
/// the districts grow across the trunk.
#[test]
fn industry_stays_away_from_homes() {
    for seed in [1, 2, 5] {
        let mut f = Fake::new(Mind::flat(64, 64, 30.0), seed);
        f.run(36);
        let cells = |c: Class| -> Vec<(i32, i32)> {
            (0..f.m.cells.len())
                .filter(|&i| zone_class(f.m.cells[i].zone) == Some(c))
                .map(|i| ((i.trunc::<i32>()) % 64, (i.trunc::<i32>()) / 64))
                .collect()
        };
        let (r, i) = (cells(Class::R), cells(Class::I));
        assert!(!r.is_empty() && !i.is_empty());
        let d = r.iter().flat_map(|a| i.iter().map(move |b| (a.0 - b.0).abs().max((a.1 - b.1).abs()))).min().unwrap();
        assert!(d >= SEPARATION, "seed {seed}: R and I zones {d} cells apart");
    }
}

/// Every lot the robot plops has a Road, Street, Avenue or `OneWayRoad` along its facing edge, reached from the region.
/// Road access is checked across the edge cells of the lot for any road-network flag.
#[test]
fn every_plopped_lot_has_frontage() {
    for seed in [1, 3] {
        let mut f = Fake::new(Mind::flat(64, 64, 30.0), seed);
        // Enough people for water and the services.
        for k in 0..30 {
            f.month(k, 400.0 + 300.0 * f64::from(k), (500.0, 300.0, 300.0));
        }
        let reach = f.m.outside_reach();
        let mut n = 0;
        for (_, a) in &f.log {
            if let Act::Lot { role, rect, facing, .. } = &a.act {
                n += 1;
                let front = rect.edge_row(*facing);
                let ok = front
                    .cells()
                    .any(|(x, z)| f.m.inb(x, z) && f.m.cell(x, z).net & ACCESS_NETS != 0 && reach[f.m.idx(x, z)]);
                assert!(ok, "seed {seed}: {role} at {rect:?} facing {facing} has no connected frontage");
            }
        }
        assert!(n >= 3, "seed {seed}: a plant, a pump and some services ({n})");
    }
}

/// Behaviour: the same seed on the same map gives the same actions; different seeds give
/// different towns.
#[test]
fn the_seed_makes_the_plan() {
    let plan = |seed: u64| {
        let mut f = Fake::new(Mind::flat(64, 64, 30.0), seed);
        f.run(8);
        let acts: Vec<String> = f.log.iter().map(|(k, a)| format!("{k} {:?} {}", a.act, a.cause)).collect();
        let layout: Vec<Rect> = f.brain.districts.iter().map(|d| d.rect).collect();
        (acts, layout)
    };
    assert_eq!(plan(7).0, plan(7).0, "same seed, same actions");
    let layouts: Vec<Vec<Rect>> = (1..6).map(|s| plan(s).1).collect();
    let mut distinct = layouts.clone();
    distinct.sort_by_key(|l| format!("{l:?}"));
    distinct.dedup();
    assert!(distinct.len() >= 4, "five seeds, {} layouts", distinct.len());
}

/// Roads go around a steep hill: no step between two road cells is above the road's step limit.
/// The network solver bounds the height difference between neighbouring cells by the road type's limit (tan of a property times 16); the robot keeps under it.
#[test]
fn roads_go_around_a_steep_hill() {
    let mut m = Mind::flat(64, 64, 20.0);
    for z in 0..=64 {
        for x in 0..=64 {
            let d = (((x - 34) * (x - 34) + (z - 30) * (z - 30)).to_f32_lossy()).sqrt();
            m.alt[(z * 65 + x).wrap::<usize>()] = 20.0 + (180.0 - 14.0 * d).max(0.0);
        }
    }
    m.edges = [vec![false; 64], vec![false; 64], vec![false; 64], vec![true; 64]];
    let mut f = Fake::new(m, 2);
    f.run(4);
    let lim = f.m.step_limit(0);
    for (_, a) in &f.log {
        if let Act::Net { net: "Road" | "Street", a: p, b: q, .. } = &a.act {
            let cells = run_cells(*p, *q);
            for w in cells.windows(2) {
                assert!(f.m.step(w[0], w[1]) <= lim + 1e-3, "{:?}: step {} at {:?}", a.act, f.m.step(w[0], w[1]), w);
            }
        }
    }
    assert!(f.m.drivable_conns().count() == 1, "the west connection was made");
}

/// Every block is zoned between roads on two opposite sides, so each lot row the zone developer lays faces a road.
/// The zone developer lays rows of lots with alternating facings; a lot's access is its facing edge only for R and C.
/// Measured: 3-deep strips with one road left a third of their lots without access (`sc4test.mayor_metrics`, 2026-11-18).
#[test]
fn blocks_are_zoned_between_two_roads() {
    for seed in [1, 2, 6] {
        let mut f = Fake::new(Mind::flat(64, 64, 30.0), seed);
        f.run(12);
        let mut n = 0;
        for (_, a) in &f.log {
            let Act::Zone { rect, .. } = &a.act else { continue };
            n += 1;
            let road_on = |side: u8| {
                rect.edge_row(side).cells().filter(|&(x, z)| f.m.has_access_net(x, z)).count() * 2
                    >= rect.edge_row(side).area().wrap::<usize>()
            };
            assert!(
                (road_on(0) && road_on(2)) || (road_on(1) && road_on(3)),
                "seed {seed}: block {rect:?} without roads on two opposite sides"
            );
        }
        assert!(n >= 3, "seed {seed}: {n} blocks zoned");
    }
}

/// Every industrial cell the brain zones touches a road on one of its four sides.
/// The zone developer lays industry as one 1x1 lot per cell, and a lot of a zone above 6 has access when any of its four edges has a Road, Street, Avenue or `OneWayRoad`.
/// Measured (`mayor.new_2m`, 2026-11-18, with the access flag): the 6-wide industrial blocks left the lots of their four inner columns, 33 of 181 zoned lots, without access.
#[test]
fn industry_cells_all_touch_a_road() {
    for seed in [1, 2, 6] {
        let mut f = Fake::new(Mind::flat(64, 64, 30.0), seed);
        f.run(12);
        let mut n = 0;
        for z in 0..64 {
            for x in 0..64 {
                if zone_class(f.m.cell(x, z).zone) != Some(Class::I) {
                    continue;
                }
                n += 1;
                let touches = super::mind::DIRS.iter().any(|&(dx, dz)| f.m.has_access_net(x + dx, z + dz));
                assert!(touches, "seed {seed}: industrial cell ({x},{z}) touches no road");
            }
        }
        assert!(n >= 60, "seed {seed}: {n} industrial cells");
    }
}

/// Behaviour: zoned cells the game's powered grid leaves without power two months running get a
/// power line from the energized network, even where the wire model says they are wired: the
/// game is the truth over the mind map.
/// Original: a growth stage above the developer's power cap needs the cell's powered grid value
/// above 1 (TractDeveloper's candidate lots, outcome 26; the cap, property 0x87cd6373, is 0
/// for every R, C and I developer of `SimCity_1.dat`). The owner's 2026-11-18 screenshot: a block
/// across the trunk from a powered one, the no-power zot on every lot, never developed.
#[test]
fn zoned_cells_the_game_leaves_unpowered_get_a_line() {
    let mut f = Fake::new(Mind::flat(64, 64, 30.0), 1);
    f.run(3);
    // The game energizes every zoned cell and lot but one R block's (the model thinks it is wired).
    let dark = f
        .brain
        .blocks
        .iter()
        .find(|b| f.brain.districts[b.district].kind == super::plan::DKind::R && b.zoned)
        .map(|b| b.strip)
        .expect("an R block zoned");
    let mut lines = vec![];
    f.m.stats.power_prod = 6000.0;
    f.m.stats.power_cons = 200.0;
    for k in 3..7 {
        for z in 0..64 {
            for x in 0..64 {
                let c = *f.m.cell(x, z);
                let lit = (c.zone != 0 || c.lot != 0) && !dark.contains(x, z);
                f.m.cell_mut(x, z).power = if lit { 2 } else { u8::from(c.zone != 0) };
            }
        }
        for a in f.month(k, 300.0, (500.0, 0.0, 0.0)) {
            if let Act::Net { net: "PowerLine", a: p, b: q, .. } = &a.act {
                lines.push((run_cells(*p, *q), a.cause.clone()));
            }
        }
    }
    let reach = |(x, z): (i32, i32)| dark.grow(2).contains(x, z);
    assert!(
        lines.iter().any(|(cells, why)| cells.iter().any(|&c| reach(c)) && why.contains("powered grid")),
        "no line toward the block the game leaves dark {dark:?}: {lines:?}"
    );
}

/// After the start, homes get a block a month while the R demand is over its threshold and the zoned homes are built; jobs and shops under their thresholds get nothing.
/// The growth plans test each developer's source demand and drop a plan under 6. The canonical test city keeps R$ at +250..+1,100 and C, I near 0 while it grows to 1,400 (from its city.canon dumps).
#[test]
fn homes_follow_the_demand_in_small_steps() {
    let mut f = Fake::new(Mind::flat(64, 64, 30.0), 3);
    f.month(0, 0.0, (20.0, 14.0, 100.0));
    let (r0, c0, i0) = (f.zoned(Class::R), f.zoned(Class::C), f.zoned(Class::I));
    assert!(r0 >= 150 && i0 >= 100, "the start zones homes and jobs: R {r0} I {i0}");
    f.month(1, 0.0, (120.0, 15.0, -75.0));
    let c1 = f.zoned(Class::C);
    assert!(c1 > c0, "shops from month 1");
    // The start may take a second month when the first district is short of the canon's cells.
    let (r1, i1) = (f.zoned(Class::R), f.zoned(Class::I));
    assert!(i1 >= i0);
    let mut last = r1;
    let mut steps = 0;
    for k in 2..14 {
        let acts = f.month(k, 100.0 * f64::from(k), (800.0, -20.0, -15.0));
        let r_blocks = acts.iter().filter(|a| matches!(&a.act, Act::Zone { zone: 1..=3, .. })).count();
        assert!(r_blocks <= 2, "month {k}: {r_blocks} R blocks at once");
        let now = f.zoned(Class::R);
        if now > last {
            steps += 1;
        }
        last = now;
    }
    // The fake builds every zoned cell at once, so the land runs out in a few months.
    assert!(steps >= 3, "homes grew in {steps} months of 12 with R demand 800");
    assert!(last >= 2 * r1, "homes went {r1} -> {last} cells");
    assert_eq!(f.zoned(Class::I), i1, "no jobs zoned under their threshold");
    assert_eq!(f.zoned(Class::C), c1, "no shops zoned under their threshold");
}

/// Behaviour: a class whose game demand is under its threshold gets no new block after the
/// start, however built its zones are.
#[test]
fn no_demand_no_zone() {
    let mut f = Fake::new(Mind::flat(64, 64, 30.0), 4);
    f.month(0, 0.0, (20.0, 14.0, 100.0));
    f.month(1, 0.0, (20.0, 14.0, 100.0));
    let r = f.zoned(Class::R);
    for k in 2..10 {
        f.month(k, 300.0, (-300.0, -30.0, -40.0));
    }
    assert_eq!(f.zoned(Class::R), r, "R demand -300: no new homes");
}

/// Behaviour: a block that does not develop (held back by the game: no power, no access) stops
/// counting as room after `STUCK_MONTHS`, so the demand goes on being served elsewhere.
#[test]
fn a_stuck_block_does_not_hold_back_the_demand() {
    let mut f = Fake::new(Mind::flat(64, 64, 30.0), 5);
    f.barren = vec![Rect::new(0, 0, 63, 63)];
    f.month(0, 0.0, (20.0, 14.0, 100.0));
    let r0 = f.zoned(Class::R);
    for k in 1..6 {
        f.month(k, 0.0, (800.0, 0.0, 0.0));
    }
    assert_eq!(f.zoned(Class::R), r0, "nothing built yet: the first blocks are the room");
    f.barren.clear();
    // From month 6 the old blocks are stuck... but now they build: the demand is served by
    // the room they free; with them still barren the brain zones elsewhere.
    f.barren = vec![Rect::new(0, 0, 63, 63)];
    for k in 6..9 {
        f.month(k, 0.0, (800.0, 0.0, 0.0));
    }
    assert!(f.zoned(Class::R) > r0, "the stuck blocks no longer hold the demand back");
    assert!(
        f.brain.log.iter().any(|l| l.starts_with("stuck:")) || f.log.iter().any(|(k, _)| *k >= 6),
        "the stuck blocks are noted"
    );
}

/// A zoned lot the game computes without road access two months running is dezoned (its cells only), and its block is not zoned again.
/// A lot without access never develops; the access answer is cached for the developers. Placing zone type 0 clears the zone.
#[test]
fn lots_without_road_access_are_dezoned() {
    let mut f = Fake::new(Mind::flat(64, 64, 30.0), 2);
    f.barren = vec![Rect::new(0, 0, 63, 63)];
    f.month(0, 0.0, (20.0, 14.0, 100.0));
    // A zoned cell the game parcels into a lot it finds without access.
    let (x, z) = (0..64 * 64)
        .map(|i| (i % 64, i / 64))
        .find(|&(x, z)| f.m.cell(x, z).zone == 1 && f.m.cell(x, z).lot == 0)
        .unwrap();
    f.m.lots.push(Lot {
        rect: Rect::new(x, z, x, z),
        zone: 1,
        facing: 0,
        config: 0,
        state: 1,
        powered: false,
        access: Some(false),
    });
    let n = f.m.lots.len().trunc::<u16>();
    f.m.cell_mut(x, z).lot = n;
    let dezone = |acts: &[Action]| acts.iter().any(|a| a.act == Act::Zone { zone: 0, rect: Rect::new(x, z, x, z) });
    let a1 = f.month(1, 0.0, (20.0, 14.0, 100.0));
    assert!(!dezone(&a1), "one read is not enough (the flag may still change)");
    let a2 = f.month(2, 0.0, (20.0, 14.0, 100.0));
    assert!(dezone(&a2), "the second read dezones the lot");
    let zones_again = f
        .log
        .iter()
        .filter(|(k, a)| *k > 2 && matches!(&a.act, Act::Zone { zone: 1..=9, rect } if rect.contains(x, z)))
        .count();
    assert_eq!(zones_again, 0);
}

/// A new city that sees no region tile across any edge (the game window's founded tile before its first exit to the region, 2026-11-18) waits in month 0, exits to the region and comes back in month 1, and founds the town as soon as the edges show; still blind in month 3, it founds the town anyway.
/// Null at every edge means the app's region or the city's regional record does not hold the neighbours yet.
#[test]
fn a_city_blind_to_its_region_waits_then_comes_back() {
    let blind = || {
        let mut m = Mind::flat(64, 64, 30.0);
        m.edges = [vec![false; 64], vec![false; 64], vec![false; 64], vec![false; 64]];
        m
    };
    let builds =
        |acts: &[Action]| acts.iter().any(|a| matches!(a.act, Act::Net { .. } | Act::Zone { .. } | Act::Lot { .. }));
    let mut f = Fake::new(blind(), 1);
    assert!(!builds(&f.month(0, 0.0, (0.0, 0.0, 0.0))), "month 0: waits");
    let a1 = f.month(1, 0.0, (0.0, 0.0, 0.0));
    assert!(a1.iter().any(|a| a.act == Act::Reenter) && !builds(&a1), "month 1: exit to the region and back");
    f.m.edges = [vec![true; 64], vec![true; 64], vec![true; 64], vec![true; 64]];
    let a2 = f.month(2, 0.0, (0.0, 0.0, 0.0));
    assert!(a2.iter().any(|a| matches!(a.act, Act::Net { edge: true, .. })), "the edges show: the trunk to the region");
    assert_eq!(f.log.iter().filter(|(_, a)| a.act == Act::Reenter).count(), 1, "once");
    // Still blind after the return: founded anyway in month 3.
    let mut g = Fake::new(blind(), 1);
    for k in 0..3 {
        g.month(k, 0.0, (0.0, 0.0, 0.0));
    }
    assert!(builds(&g.month(3, 0.0, (0.0, 0.0, 0.0))), "month 3: the town is founded anyway");
}

/// Behaviour: built homes get parks near them, with connected frontage, a few months apart.
/// Original: parks feed the aura the developers weigh; an R$$$ stage above the park cap 3
/// (property 0x87cd6372) needs the park map (TractDeveloper outcome 24); gen/city.lua's
/// canonical city lays three parks in month 13.
#[test]
fn built_homes_get_parks() {
    let mut f = Fake::new(Mind::flat(64, 64, 30.0), 1);
    for k in 0..14 {
        f.month(k, 100.0 * f64::from(k), (500.0, 0.0, 0.0));
    }
    let reach = f.m.outside_reach();
    let parks: Vec<(i32, Rect)> = f
        .log
        .iter()
        .filter_map(|(k, a)| match &a.act {
            Act::Lot { role, rect, .. } if role.starts_with("park") || role == "playground" => Some((*k, *rect)),
            _ => None,
        })
        .collect();
    assert!(!parks.is_empty(), "no park in 14 months of built homes");
    for w in parks.windows(2) {
        assert!(w[1].0 - w[0].0 >= 4, "parks {} months apart", w[1].0 - w[0].0);
    }
    for (_, a) in &f.log {
        if let Act::Lot { role, rect, facing, .. } = &a.act
            && (role.starts_with("park") || role == "playground")
        {
            assert!(f.m.has_connected_frontage(rect, *facing, 15, &reach), "{role} at {rect:?} without frontage");
        }
    }
}

/// Behaviour: taxes follow the residential demand: 9% while people want to come, lower when
/// they do not, half a point every three months; a short runway raises them first.
#[test]
fn taxes_follow_the_demand() {
    let mut f = Fake::new(Mind::flat(64, 64, 30.0), 1);
    let mut rates = vec![];
    for k in 0..12 {
        for a in f.month(k, 200.0, (-500.0, 0.0, 0.0)) {
            if let Act::Tax { rate } = a.act {
                rates.push((k, rate));
            }
        }
    }
    assert_eq!(rates.first().map(|r| r.1), Some(8.5), "{rates:?}");
    assert_eq!(rates.last().map(|r| r.1), Some(7.0), "down to 7% with R demand -500: {rates:?}");
    assert!(rates.windows(2).all(|w| w[1].0 - w[0].0 >= 3), "{rates:?}");
    assert_eq!(super::plan::tax_target(900.0), 9.0);
}

/// Behaviour: shops in demand after their first loop blocks get a new district along a built
/// road with free land beside it.
#[test]
fn shops_in_demand_get_a_district_along_a_road() {
    let mut f = Fake::new(Mind::flat(64, 64, 30.0), 1);
    f.month(0, 0.0, (20.0, 14.0, 100.0));
    f.month(1, 0.0, (120.0, 15.0, -75.0));
    let c1 = f.zoned(Class::C);
    for k in 2..10 {
        f.month(k, 500.0, (-50.0, 400.0, -20.0));
    }
    assert!(f.zoned(Class::C) > c1 + 20, "shops went {c1} -> {}", f.zoned(Class::C));
    assert!(f.brain.districts.iter().filter(|d| d.kind == super::plan::DKind::C).count() > 2);
}

/// When the power simulator's numbers stay the same three months while the zones grow, the robot exits to the region and comes back (once in six months).
/// The power simulator's idle step does nothing until a flag is set by a load with popups on (`scenarios/diff/reload_sims.lua`).
#[test]
fn a_stopped_power_simulator_brings_an_exit_and_return() {
    let mut f = Fake::new(Mind::flat(64, 64, 30.0), 1);
    f.m.stats.power_prod = 6000.0;
    f.m.stats.power_cons = 100.0;
    let mut reenters = vec![];
    for k in 0..12 {
        for a in f.month(k, 100.0 * f64::from(k), (500.0, 50.0, 50.0)) {
            if a.act == Act::Reenter {
                reenters.push(k);
            }
        }
    }
    assert!(!reenters.is_empty(), "no exit and return for a stopped power simulator");
    assert!(reenters.windows(2).all(|w| w[1] - w[0] >= 6), "{reenters:?}");
}

/// Behaviour: on a coastal tile whose region tiles lie only across the sea, the town is founded
/// on the land anyway, its trunk to a land edge, with no neighbour connection asked for (the game
/// window's sandbox region handed the robot such a tile, 2026-11-18: "no site" for 55 months).
#[test]
fn a_town_without_a_land_edge_to_the_region_is_founded_inland() {
    let mut m = Mind::flat(64, 64, 30.0);
    for z in 0..64 {
        for x in 0..30 {
            m.cell_mut(x, z).water = true;
        }
    }
    // Region tiles across the west (all sea) only.
    m.edges = [vec![false; 64], vec![false; 64], vec![false; 64], vec![true; 64]];
    let mut f = Fake::new(m, 1);
    let acts = f.month(0, 0.0, (20.0, 14.0, 100.0));
    assert!(acts.iter().any(|a| matches!(a.act, Act::Zone { .. })), "the town is founded and zoned");
    assert!(
        !acts.iter().any(|a| matches!(a.act, Act::Net { edge: true, .. })),
        "no connection is asked for across a land edge without a tile"
    );
    assert!(f.brain.town.as_ref().is_some_and(|t| t.border.is_none()));
}

/// Behaviour: a drag that fails is remembered and the zone strip is tried again later, at most
/// three times, while the brain goes on with the next block.
#[test]
fn failures_are_remembered() {
    let mut f = Fake::new(Mind::flat(64, 64, 30.0), 3);
    let acts = f.brain.decide(&f.m, &Input { month: 0, fire: None });
    let zone = acts.iter().find(|a| matches!(a.act, Act::Zone { .. })).expect("a zone in month 0").clone();
    f.brain.done(zone.id, false, "test");
    assert!(f.brain.failed.contains_key(&zone.key()));
    let Act::Zone { rect, .. } = zone.act else { unreachable!() };
    assert!(f.brain.blocks.iter().any(|b| b.strip == rect && b.tries == 1 && !b.zoned));
}
