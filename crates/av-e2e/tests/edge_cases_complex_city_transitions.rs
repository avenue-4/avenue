//! Bug hunt: transitions on a developed city, the grown Basic template (road x = 11, low-density
//! residential x 12..15 and medium industry x 7..10, z 6..40, twelve months grown).
//!
//! 1. Rezoning over developed blocks: commercial over residential, industry over that commercial,
//!    then dezoning, all on the same developed block. Zoning never adds money, a change of cells
//!    costs money, every cell without a lot takes the new zone (none after dezoning), the lot
//!    manager's count matches its list (no orphan lot), the state reads clean after each step,
//!    and after two months the invariants hold.
//! 2. Make Historical: the query tool on a built residential lot opens the query dialog; the
//!    "Make Historical" check (0x0000107a) is clicked and the dialog closed with its Close button
//!    (the values are applied only for result 0). The lot reads historical; the blocks north and
//!    south of it are upzoned to medium density; after three months the lot is still there with
//!    the same building and still historical; the invariants hold.
//! 3. Road backbone: the bulldozer over the whole road x = 11 leaves no road piece and no lot is
//!    lost; three months run with the city cut off; the road is drawn again on every cell it had;
//!    four months run; traffic flows again, the city still has people and the invariants hold.
//!
//! Each test boots its own game in a child process and skips without game data.

mod common;

use av_e2e::input::Script;
use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Btn, Game, Net, Op, e2e_test, ids, original};
use av_test::ui;
use common::{QUERY_TOOL, bulldoze, draw, hover_path, lot_area, lots_desc, lots_in, zone_box};

/// The developed residential block every rezoning step paints over.
const BLOCK: Area = Area { x1: 12, z1: 8, x2: 15, z2: 14 };
/// The Basic city's road.
const SPINE: Area = Area { x1: 11, z1: 6, x2: 11, z2: 40 };
/// Both zone strips beside the road.
const ZONES: Area = Area { x1: 7, z1: 6, x2: 15, z2: 40 };
/// The query dialog's "Make Historical" check (UI scripts 0x4a5672bf, 0x2a567dc1, 0xca56783a).
const HISTORICAL_CHECK: &str = "0x0000107a";

/// The Basic city, paused, with money for every step.
fn city(g: &Game) -> Result<(), String> {
    g.basic_city()?;
    g.setup().funds(5_000_000)?;
    g.pause();
    g.frames(3);
    Ok(())
}

/// The lot manager's count against its list: a lot in one and not the other is an orphan.
fn no_orphans(g: &Game, what: &str) -> Result<(), String> {
    let count = g.city().lot_count()?;
    let listed = g.city().lots()?.len();
    g.ensure(count as usize == listed, format!("after {what}: the lot manager counts {count} lots but lists {listed}"))
}

/// The lot whose min corner is `lot`'s, as the lot manager reads it now.
fn lot_at(g: &Game, lot: &LotInfo) -> Result<Option<LotInfo>, String> {
    Ok(lots_in(g, lot_area(lot))?.into_iter().find(|l| l.x == lot.x && l.z == lot.z))
}

/// Whether a lot covers cell (x, z), asked of the lot manager via `GetLotsInCellRect` over that single cell.
/// This is not computed from the lot's anchor plus its size. The anchor is not always the minimum corner: a lot facing away from the origin extends the other way, so the Basic city's 1x3 lot anchored at 12,15 covers 12,13..15.
fn covered(g: &Game, x: i32, z: i32) -> Result<bool, String> {
    Ok(!lots_in(g, Area::new(x, z, x, z))?.is_empty())
}

/// One rezoning step over `BLOCK` with the zone item `it`: funds never rise, they fall when a
/// cell changed, every cell without a lot satisfies `want`, no orphan lot, clean state.
fn rezone_step(g: &Game, label: &str, it: (av_e2e::Menu, u32), want: impl Fn(Zone) -> bool) -> Result<(), String> {
    let place = original!(
        "cISC4ZoneManager::PlaceZone",
        "a zone drag charges the zoning cost of the cells it changes and never pays money back"
    );
    let up = original!(
        "cSC4ViewInputControlZone::OnMouseUpL",
        "the zone tool's release applies the dragged rectangle's zone"
    );
    let f0 = g.funds()?;
    let z0 = g.zones(BLOCK)?;
    zone_box(g, it, (BLOCK.x1, BLOCK.z1), (BLOCK.x2, BLOCK.z2))?;
    g.frames(4);
    let f1 = g.funds()?;
    let z1 = g.zones(BLOCK)?;
    let changed = z0.iter().filter(|&(c, z)| z1.get(c) != Some(z)).count();
    let lots = lots_in(g, BLOCK)?;
    g.note(format!("{label}: {changed} cells changed, funds {f0} -> {f1}, lots {:?}", lots_desc(&lots)));
    g.ensure(f1 <= f0, format!("{place}: {label} raised the funds {f0} -> {f1}"))?;
    if changed > 0 {
        g.ensure(f1 < f0, format!("{place}: {label} changed {changed} cells for free"))?;
    }
    for (&(x, z), &zone) in &z1 {
        if !covered(g, x, z)? {
            g.ensure(want(zone), format!("{up}: {label}: free cell {x},{z} is {zone:?}"))?;
        }
    }
    no_orphans(g, label)?;
    g.check_state()
}

e2e_test!(
    /// Commercial over developed residential, industry over that, then dezoning, on one block of
    /// the grown city: no money made, money spent on changed cells, the free cells take each new
    /// zone, no orphan lot, and two months later the invariants hold.
    fn rezone_over_a_developed_block(g) {
        city(g)?;
        let built = lots_in(g, BLOCK)?.into_iter().filter(|l| l.building.is_some()).count();
        g.ensure(built > 0, "the Basic city's residential block 12..15 x 8..14 has no building")?;
        rezone_step(g, "C over R", ids::zone::COM_LOW, |z| z.is_commercial())?;
        rezone_step(g, "I over C", ids::zone::IND_MEDIUM, |z| z.is_industrial())?;
        rezone_step(g, "dezone", ids::zone::DEZONE, |z| z == Zone::None)?;
        let pop0 = g.city().population()?;
        let d0 = g.date()?;
        g.run_months(2)?;
        let d1 = g.date()?;
        g.ensure(d1.day_number > d0.day_number, format!("the date did not move: {d0:?} -> {d1:?}"))?;
        // Nothing grows on dezoned cells: a lot there now must have been there before.
        let lots = lots_in(g, BLOCK)?;
        let zones = g.zones(BLOCK)?;
        for l in &lots {
            let a = lot_area(l);
            let on_dezoned = zones.iter().filter(|&(c, _)| a.contains(c.0, c.1)).all(|(_, zone)| *zone == Zone::None);
            g.ensure(
                !(on_dezoned && l.zone.is_rci() && l.building.is_none()),
                format!("an empty {:?} lot at {},{} sits on dezoned cells", l.zone, l.x, l.z),
            )?;
        }
        g.note(format!("population {pop0} -> {}; block lots {:?}", g.city().population()?, lots_desc(&lots)));
        no_orphans(g, "two months")?;
        g.check_invariants()?;
        g.finish()
    }
);

e2e_test!(
    /// The query dialog's Make Historical check on a built residential lot: the lot reads
    /// historical, and three months after upzoning the blocks around it the same building is
    /// still there and still historical.
    fn historical_lot_survives_rezoning_around_it(g) {
        let dialog = original!(
            "cSC4ViewInputControlQuery::DoQueryDialog",
            "the query dialog is modal; its check values are applied (EnumFuncGetValue) only when it ends with result 0"
        );
        let set = original!(
            "cSC4ViewInputControlQuery::SetOrGetOccupantIsHistorical",
            "the Make Historical check sets the lot's historical flag"
        );
        let kept = original!(
            "cSC4Lot::IsHistorical",
            "a historical lot is never redeveloped: its building stays when the zone around it changes"
        );
        city(g)?;
        let candidates: Vec<LotInfo> = lots_in(g, Area::new(12, 18, 15, 30))?
            .into_iter()
            .filter(|l| l.zone.is_residential() && l.building.is_some() && !l.historical)
            .collect();
        let Some(lot) = candidates.first().cloned() else {
            return g.err("the Basic city has no built, non-historical residential lot in 12..15 x 18..30");
        };
        g.note(format!("target lot {},{} config 0x{:08x}", lot.x, lot.z, lot.config));
        let r = g.k.exec("QueryTool");
        g.ensure(r.status == 0, format!("QueryTool: status {}", r.status))?;
        g.frames(3);
        g.ensure(
            g.current_tool().as_deref() == Some(QUERY_TOOL),
            format!("the tool is {:?} after QueryTool", g.current_tool()),
        )?;
        hover_path(g, &[(lot.x - 1, lot.z), (lot.x, lot.z)])?;
        // The click opens the modal dialog: the check and the Close button go in the same schedule.
        // Close first (a button that reads like a way out), Esc only as the last resort, since a
        // non-zero result drops the values.
        let (px, py) = g.cell_point(lot.x, lot.z)?;
        let mut ops = vec![(0, Op::Move(px, py)), (1, Op::Move(px, py))];
        ops.extend(ui::click_ops(px, py, Btn::Left));
        ops.extend(Script::new().wait(8).tap(HISTORICAL_CHECK).wait(4).ops());
        ops.extend([(10, Op::CloseModal { any: false }), (10, Op::CloseModal { any: true }), (10, Op::EscIfModal)]);
        g.schedule(ops)?;
        g.settle(10)?;
        g.cancel()?;
        g.frames(3);
        let now = lot_at(g, &lot)?;
        g.ensure(
            now.as_ref().is_some_and(|l| l.historical),
            format!("{dialog} / {set}: after the Make Historical check the lot reads {now:?}"),
        )?;
        // Upzone the residential strip north and south of the lot, not over it.
        let fp = lot_area(&lot);
        let north = ((12, (fp.z1 - 4).max(6)), (15, fp.z1 - 1));
        let south = ((12, fp.z2 + 1), (15, (fp.z2 + 4).min(40)));
        for (a, b) in [north, south] {
            if a.1 <= b.1 {
                zone_box(g, ids::zone::RES_MEDIUM, a, b)?;
            }
        }
        g.check_state()?;
        g.run_months(3)?;
        let after = lot_at(g, &lot)?;
        let Some(after) = after else {
            return g.err(format!("{kept}: the historical lot at {},{} is gone after three months", lot.x, lot.z));
        };
        g.ensure(after.historical, format!("{kept}: the lot at {},{} lost its historical flag", lot.x, lot.z))?;
        g.ensure(
            after.config == lot.config && after.building.is_some(),
            format!("{kept}: the historical lot changed: 0x{:08x} -> {after:?}", lot.config),
        )?;
        no_orphans(g, "three months")?;
        g.check_invariants()?;
        g.finish()
    }
);

e2e_test!(
    /// The whole road bulldozed: no road piece left, no lot lost; three months cut off; the road
    /// drawn again on every cell it had; four months later traffic flows, people live there and
    /// the invariants hold.
    fn road_backbone_cut_and_rebuilt(g) {
        let demolish = original!(
            "cSC4ViewInputControlDemolish::OnMouseUpL",
            "a bulldozer drag over a road removes its pieces and charges the demolition"
        );
        let road = original!(
            "cSC4ViewInputControlNetworkTool::OnMouseUpL",
            "a drag with the road tool over cleared ground lays the road and charges it"
        );
        let traffic = original!(
            "cSC4TrafficSimulator::DoConnectionsChanged",
            "a network change re-runs the trips, so traffic comes back once the road is there again"
        );
        city(g)?;
        let cells0: Vec<i32> = g.net_cells_of(Net::Road, SPINE)?.iter().map(|c| c.z).collect();
        g.ensure(cells0.len() >= 30, format!("the Basic city's road has {} pieces on x = 11", cells0.len()))?;
        let lots0 = lots_in(g, ZONES)?.len();
        let pop0 = g.city().population()?;
        let cong0 = g.city().congestion()?;
        let f0 = g.funds()?;
        bulldoze(g, SPINE)?;
        g.frames(4);
        let left = g.net_cells_of(Net::Road, SPINE)?;
        g.ensure(left.is_empty(), format!("{demolish}: {} road pieces left on x = 11", left.len()))?;
        let lots1 = lots_in(g, ZONES)?.len();
        g.ensure(lots1 == lots0, format!("{demolish}: the road drag took lots: {lots0} -> {lots1}"))?;
        let f1 = g.funds()?;
        g.ensure(f1 <= f0, format!("{demolish}: bulldozing the road raised the funds {f0} -> {f1}"))?;
        no_orphans(g, "the cut")?;
        g.check_state()?;
        g.run_months(3)?;
        let pop1 = g.city().population()?;
        let cong1 = g.city().congestion()?;
        g.note(format!("cut off: population {pop0} -> {pop1}, congestion {cong0:?} -> {cong1:?}"));
        g.check_state()?;
        let f2 = g.funds()?;
        draw(g, Net::Road, &[(SPINE.x1, SPINE.z1), (SPINE.x2, SPINE.z2)])?;
        g.frames(4);
        let cells2: Vec<i32> = g.net_cells_of(Net::Road, SPINE)?.iter().map(|c| c.z).collect();
        let missing: Vec<i32> = cells0.iter().copied().filter(|z| !cells2.contains(z)).collect();
        g.ensure(missing.is_empty(), format!("{road}: the redrawn road misses z {missing:?}"))?;
        let f3 = g.funds()?;
        g.ensure(f3 < f2, format!("{road}: the redrawn road cost nothing ({f2} -> {f3})"))?;
        g.run_months(4)?;
        let pop2 = g.city().population()?;
        let cong2 = g.city().congestion()?;
        g.note(format!("rebuilt: population {pop1} -> {pop2}, congestion {cong1:?} -> {cong2:?}"));
        g.ensure(pop2 > 0, format!("the city has no people four months after the rebuild ({pop0} at the start)"))?;
        if cong0.nonzero > 0 {
            g.ensure(cong2.nonzero > 0, format!("{traffic}: no traffic four months after the rebuild ({cong0:?} before)"))?;
        }
        no_orphans(g, "the rebuild")?;
        g.check_invariants()?;
        g.finish()
    }
);
