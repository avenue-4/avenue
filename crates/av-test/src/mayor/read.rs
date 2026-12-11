//! The mayor robot's eyes: the current city read into a [`Mind`] through the game's own interfaces, the way the other sensors read it (the occupant walk for the networks, the zone grid, the lot manager, the simulators' grids), plus the terrain, the region's tiles across each edge and the neighbour connections.
//! Nothing here changes the city: a lot's road access is the game's cached answer (never computed here, since the calculation caches its result), and the neighbour lookups are const.
//! Test-only code.

use av_iface::prelude::ctx;
use std::ffi::c_void;
use std::fmt::Write as _;
use std::rc::Rc;

use av_iface::lib_api::OccupantInterface;
use framework::cast::*;

use super::mind::{Conn, Lot, Mind, Rect};

/// Occupant type of automata (left out, as the dump does: `avenue::city_dump::AUTOMATON_TYPE`).
const AUTOMATON_TYPE: u32 = avenue::city_dump::AUTOMATON_TYPE;

struct Walk {
    w: i32,
    h: i32,
    net: Vec<u16>,
    links: Vec<u8>,
}

/// Edge indices for `ConnectsToNeighbor`: 0 west, 1 north, 2 east, 3 south, mapped to indices of [`mind::DIRS`] (north, east, south, west).
const EDGE_TO_DIR: [u8; 4] = [3, 0, 1, 2];

fn occ_cb(occ: &Rc<dyn OccupantInterface>, ctx: *mut c_void) -> bool {
    // SAFETY: ctx is the &mut Walk read_mind passes to IterateOccupants, alive for the call.
    let w = unsafe { &mut *(ctx.cast::<Walk>()) };
    let ty = occ.get_type();
    if ty == AUTOMATON_TYPE {
        return true;
    }
    // Power lines and poles are their own occupants, not network ones: the power simulator takes them by type (line 0x0990b2ea, pole 0x2890d4de).
    let mut line_cell = None;
    if ty == av_sim::power_simulator::POWER_LINE_OCCUPANT_TYPE {
        if let Some(l) = occ.as_power_line_occupant() {
            let (mut x, mut z) = (0u32, 0u32);
            l.get_cell(&mut x, &mut z);
            line_cell = Some((x.cast_signed(), z.cast_signed()));
        }
    } else if ty == av_sim::power_simulator::POWER_POLE_OCCUPANT_TYPE
        && let Some(p) = occ.as_power_pole_occupant()
    {
        let (mut x, mut z) = (0i32, 0i32);
        p.get_cell(&mut x, &mut z);
        line_cell = Some((x, z));
    }
    if let Some((x, z)) = line_cell {
        if x >= 0 && z >= 0 && x < w.w && z < w.h {
            w.net[(z * w.w + x).wrap::<usize>()] |= super::mind::POWERLINE;
        }
        return true;
    }
    if let Some(n) = occ.as_network_occupant() {
        let (mut x, mut z) = (0u32, 0u32);
        n.get_occupied_cell(&mut x, &mut z);
        let (x, z) = (x.cast_signed(), z.cast_signed());
        if x >= 0 && z >= 0 && x < w.w && z < w.h {
            let mut bits = 0u16;
            let mut links = 0u8;
            for ty in 0..13u32 {
                let t = av_iface::networks::NetworkManager_eNetworkType(ty);
                if n.is_of_type(t) {
                    bits |= 1 << ty;
                    if super::mind::DRIVABLE & (1 << ty) != 0 {
                        for e in 0..4i32 {
                            if n.connects_to_neighbor(e, t) {
                                links |= 1 << EDGE_TO_DIR[e.wrap::<usize>()];
                            }
                        }
                    }
                }
            }
            let i = (z * w.w + x).wrap::<usize>();
            w.net[i] |= bits;
            w.links[i] |= links;
        }
    }
    true
}

/// The current city as a mind map. Err without a city.
pub fn read_mind() -> Result<Mind, String> {
    let city = ctx().try_city().ok_or("no city")?;
    let (w, h) = (city.cell_count_x(), city.cell_count_z());
    if w <= 0 || h <= 0 {
        return Err("no cells".into());
    }
    let mut m = Mind::flat(w, h, 0.0);
    if let Some(t) = city.get_terrain() {
        for z in 0..=h {
            for x in 0..=w {
                m.alt[(z * (w + 1) + x).wrap::<usize>()] = t.get_altitude_at_vertex(x, z);
            }
        }
        for z in 0..h {
            for x in 0..w {
                m.cell_mut(x, z).water = t.cell_has_water(x.cast_unsigned(), z.cast_unsigned());
            }
        }
    }
    if let Some(g) = city.get_zone_manager().and_then(|z| z.get_zone_grid()) {
        for z in 0..h {
            for x in 0..w {
                let v = i32::from(g.get_tract_value(x, z));
                m.cell_mut(x, z).zone = if (0..16).contains(&v) { v.trunc::<u8>() } else { 0 };
            }
        }
    }
    let mut walk = Walk { w, h, net: vec![0; (w * h).wrap::<usize>()], links: vec![0; (w * h).wrap::<usize>()] };
    if let Some(om) = city.get_occupant_manager() {
        om.iterate_occupants(occ_cb, (&raw mut walk).cast::<c_void>(), None, None, 0);
    }
    let any_road = walk.net.iter().any(|n| n & super::mind::DRIVABLE != 0);
    let any_link = walk.links.iter().any(|l| *l != 0);
    // Pieces that report no joins at all (none read): fall back to neighbouring cells.
    m.links_known = !any_road || any_link;
    for (i, n) in walk.net.into_iter().enumerate() {
        m.cells[i].net = n;
        m.cells[i].links = walk.links[i];
    }
    if let Some(lm) = city.get_lot_manager() {
        let mut lots = Vec::new();
        lm.get_lots_in_cell_rect(&mut lots, 0, 0, w - 1, h - 1, false);
        let mut seen: Vec<*const ()> = vec![];
        for l in lots {
            let p = Rc::as_ptr(&l).cast::<()>();
            if seen.contains(&p) {
                continue;
            }
            seen.push(p);
            let mut r = av_iface::GridRect::<i32>::default();
            l.get_bounding_rect(&mut r);
            let access = framework::object::role::<av_sim::lot::LotImpl, _>(&l)
                .and_then(|s| s.road_access.borrow().get(&0).copied());
            let lot = Lot {
                rect: Rect::new(r.x1, r.y1, r.x2, r.y2),
                zone: l.get_zone_type().clamp(0, 255).trunc::<u8>(),
                facing: (l.get_facing() & 3).trunc::<u8>(),
                config: l.get_lot_configuration().map_or(0, |c| c.get_id().cast_unsigned()),
                state: l.get_state().0.min(255) as u8,
                powered: l.get_has_power(),
                access,
            };
            m.lots.push(lot);
        }
        m.lots.sort_by_key(|l| (l.rect.z1, l.rect.x1, l.rect.z2, l.rect.x2));
        for (i, l) in m.lots.iter().enumerate() {
            for (x, z) in l.rect.cells() {
                if x >= 0 && z >= 0 && x < w && z < h {
                    m.cells[(z * w + x).wrap::<usize>()].lot = (i + 1).trunc::<u16>();
                }
            }
        }
    }
    for (name, which) in [("powered", 0), ("water", 1), ("congestion", 2), ("fire", 3), ("police", 4)] {
        if let Ok(g) = super::grid_of(name) {
            for z in 0..h {
                for x in 0..w {
                    let v = g.cell(x, z);
                    let c = &mut m.cells[(z * w + x).wrap::<usize>()];
                    let b = v.clamp(0.0, 255.0).trunc_sat::<u8>();
                    match which {
                        0 => c.power = b,
                        1 => c.watered = b != 0,
                        2 => c.congestion = b,
                        3 => c.fire = b,
                        _ => c.police = b,
                    }
                }
            }
        }
    }
    if let Some(g) = city
        .get_pollution_simulator()
        .and_then(|p| p.get_pollution_grid(av_iface::sim::PollutionSimulator_PollutionType(1)))
    {
        for z in 0..h {
            for x in 0..w {
                m.cells[(z * w + x).wrap::<usize>()].water_pollution = g.get_cell_value(x, z);
            }
        }
    }
    // The region's tiles across each edge, and the connections made.
    if let Some(ns) = ctx().try_neighbors_sim() {
        for x in 0..w {
            m.edges[0][x.wrap::<usize>()] = ns.find_city_on_other_side_of_connection(x, -1).is_some();
            m.edges[2][x.wrap::<usize>()] = ns.find_city_on_other_side_of_connection(x, h).is_some();
        }
        for z in 0..h {
            m.edges[3][z.wrap::<usize>()] = ns.find_city_on_other_side_of_connection(-1, z).is_some();
            m.edges[1][z.wrap::<usize>()] = ns.find_city_on_other_side_of_connection(w, z).is_some();
        }
        let mut v = Vec::new();
        ns.get_all_connections(&mut v);
        for c in v {
            let (mut x, mut z) = (0, 0);
            c.get_connection_cell(&mut x, &mut z);
            m.conns.push(Conn { ty: c.get_type().cast_unsigned(), x, z });
        }
    } else {
        for e in &mut m.edges {
            for b in e.iter_mut() {
                *b = false;
            }
        }
    }
    if let Some(p) = city.get_power_simulator() {
        m.stats.power_prod = f64::from(p.get_monthly_production());
        m.stats.power_cons = f64::from(p.get_monthly_consumption());
        m.stats.plants = f64::from(p.get_power_plant_count());
        if let Some(ps) = av_sim::power_simulator::PowerSimulator::concrete(&p) {
            m.power_reach = ps.neighborhood_radius.get().min(8).cast_signed();
        }
    }
    if let Some(p) = city.get_plumbing_simulator() {
        m.stats.water_cap = f64::from(p.get_water_production_capacity());
        m.stats.water_used = f64::from(p.get_water_consumed());
        // The water lots (the pump 0x03000002 and the tower 0x03000001 of the catalog): the plumbing simulator's own record of their building, which is what its production update last computed for them.
        // Both buildings are source type 2 (property 0x48f23a7e = 2, the ground-water type that takes the capacity without a nearest-water test), so their production depends only on the lot's power, the cell's water pollution and the department's funding curve.
        if let Some(lm) = city.get_lot_manager() {
            for l in m.lots.iter().filter(|l| l.config == 0x0300_0002 || l.config == 0x0300_0001) {
                let (x, z) = (l.rect.x1, l.rect.z1);
                let mut w = super::mind::WaterLot { x, z, config: l.config, ..Default::default() };
                if let Some(lot) = lm.get_lot(x, z, false) {
                    w.needs_power = lot.get_needs_power();
                    w.has_power = lot.get_has_power();
                    if let Some(b) = lot.get_building() {
                        let occ = b.as_occupant();
                        let (mut prod, mut cap, mut eff, mut pol, mut extra) =
                            (0u32, 0u32, av_iface::Percentage(0.0), false, 0u32);
                        w.listed = p.get_water_producer_info(
                            Some(&occ),
                            Some(&mut prod),
                            Some(&mut cap),
                            Some(&mut eff),
                            Some(&mut pol),
                            Some(&mut extra),
                        );
                        (w.production, w.capacity, w.efficiency, w.polluted) = (prod, cap, eff.0, pol);
                    }
                }
                m.stats.water_lots.push(w);
            }
        }
        if let Some(b) = city.get_budget_simulator() {
            m.stats.water_funding =
                b.get_department_budget(0xaa40_14b4).map(|d| f64::from(d.get_funding_percentage().0));
        }
    }
    if let Some(b) = city.get_budget_simulator() {
        m.stats.funds = b.get_total_funds().to_f64_lossy();
        m.stats.income = b.get_total_monthly_income().to_f64_lossy();
        m.stats.expense = b.get_total_monthly_expense().to_f64_lossy();
        m.stats.tax = f64::from(b.get_tax_rate(0));
    }
    if let Some(r) = city.get_residential_simulator() {
        m.stats.pop = f64::from(r.get_population());
    }
    // The demand the growth plans test: each growth developer's source demand.
    // R$ grows on 0x21010 (the growth plan drops it below 6), not on 0x1010, whose active value is the residents' supply with no demand side (always negative).
    if let Some(bds) = city.get_building_development_simulator() {
        for (_, dev) in bds.get_developers() {
            let sub = dev.get_sub_type().cast_unsigned();
            if let Some(d) = dev.get_source_demand() {
                m.stats.source.push(super::mind::SourceDemand {
                    sub,
                    id: d.get_id().cast_unsigned(),
                    active: f64::from(d.query_active_demand_value()),
                    cap: f64::from(d.get_demand_cap().0),
                    max: f64::from(d.query_active_demand_max()),
                });
            }
        }
        m.stats.source.sort_by_key(|s| s.sub);
        m.stats.sum_source_demands();
    }
    m.stats.region = region_note(&*city);
    av_networks::network_tool::with_s_network_type_info(|v| {
        for t in 0..13usize {
            if let Some(ti) = v.get(t) {
                let s = ti.tan_scaled_80;
                m.max_step[t] = if s.is_finite() && s > 0.5 { s.min(40.0) } else { 0.0 };
            }
        }
    });
    Ok(m)
}

/// What the other-side-of-connection lookup stands on, for the notes: the app's region, the city's regional record (the position and size the edge cell is added to when converting to the neighbouring region's cell), and the region's own answer for that position.
fn region_note(city: &dyn av_iface::CityInterface) -> String {
    let Some(app) = av_iface::prelude::ctx().try_sc4() else { return "region: no spSC4".into() };
    let region = app.get_region();
    let rc = app.get_regional_city();
    let mut s = format!("region: GetRegion {}", if region.is_some() { "yes" } else { "null" });
    match &rc {
        None => s.push_str(", GetRegionalCity null"),
        Some(c) => {
            let (mut x, mut z, mut w, mut h) = (0, 0, 0, 0);
            c.get_position(&mut x, &mut z);
            c.get_city_size(&mut w, &mut h);
            let _ = write!(s, ", GetRegionalCity at ({x},{z}) size {w}x{h}");
            if let Some(r) = &region {
                let own = r.get_city(x, z);
                let same =
                    own.as_ref().is_some_and(|o| std::ptr::addr_eq(std::rc::Rc::as_ptr(o), std::rc::Rc::as_ptr(c)));
                let _ = write!(
                    s,
                    ", the region's GetCity there {}",
                    if own.is_none() {
                        "null"
                    } else if same {
                        "is this city"
                    } else {
                        "is another record"
                    }
                );
            }
        }
    }
    let _ = write!(s, ", city {}x{}", city.cell_count_x(), city.cell_count_z());
    s
}

/// The drivable neighbour connections, without the rest of the mind (the hands' check after the
/// edge drag).
pub fn drivable_connections() -> usize {
    let Some(ns) = ctx().try_neighbors_sim() else { return 0 };
    let mut v = Vec::new();
    ns.get_all_connections(&mut v);
    v.iter().filter(|c| super::mind::drivable_connection(c.get_type().cast_unsigned())).count()
}
