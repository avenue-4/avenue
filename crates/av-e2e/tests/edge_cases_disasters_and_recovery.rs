//! Bug hunt: disasters on a built city, triggered from the god tab's disaster menu with the mouse, then the player's recovery: the bulldozer over the ruins and roads and zones drawn again.
//! The menu path is the player's: the god tab of the main panel, its disaster button, and a click on the disaster's catalog row (`UIR.MENU.disasters`, `UIR.DISASTER`). The row invokes the disaster by its id (`DisasterKind::menu_id`). Effect disasters make the effect input control current, and a left click on the map starts them. The fire makes the torch tool current.
//! What must hold whatever the dice do: no panic and no dialog left open; the date only moves forward; the funds stay finite; the bulldozer clears the hit lots; a road and a zone can be laid again on the cleared ground. Not `check_invariants`: its reload compares the disaster layer's cost, which is never saved (the disaster layer has no save or load; see tests/fire_disaster_burns.rs), so the double save is checked instead.
//! Each test boots its own game in a child process and skips without game data.

mod common;

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::state::disasters::DisasterKind;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Game, Net, e2e_test, ids, original};
use av_test::ui;
use common::{bulldoze, click_cell, draw, hover_path, lot_area, lots_desc, zone_box};

/// The god tab of the main panel (`UIR.MENU.disasters[1]`).
const GOD_TAB: &str = "0x0987b48f/0x2988bc85";
/// The god panel's disaster button (`UIR.MENU.disasters[2]`).
const DISASTER_BUTTON: &str = "0x0a78827a/0x69b9324a";
/// The tool an effect disaster's row makes current (`UIR.EFFECT_DISASTER_TOOL`).
const EFFECT_TOOL: &str = "cSC4ViewInputControlEffectDisaster";

/// True when the disaster catalog is on screen (its meteor row is listed).
fn disaster_menu_shown(g: &Game) -> bool {
    let meteor = DisasterKind::Meteor.menu_id();
    g.catalog().iter().any(|c| c.id == meteor)
}

/// Shows the disaster catalog with clicks: the god tab when its disaster button is hidden, then
/// the button (a toggle: a second click when the first one closed a catalog already open).
fn open_disaster_menu(g: &Game) -> Result<(), String> {
    if disaster_menu_shown(g) {
        return Ok(());
    }
    if !g.visible(DISASTER_BUTTON) {
        g.tap_path(GOD_TAB)?;
        g.frames(3);
    }
    for _ in 0..2 {
        if disaster_menu_shown(g) {
            return Ok(());
        }
        if !g.visible(DISASTER_BUTTON) {
            return g.err("the god tab shows no disaster button");
        }
        g.tap_path(DISASTER_BUTTON)?;
        g.frames(5);
    }
    g.ensure(disaster_menu_shown(g), "the disaster button showed no disaster catalog")
}

/// Clicks the catalog row of `kind` (scrolled into view first), as a player picks a disaster.
fn pick_disaster(g: &Game, kind: DisasterKind) -> Result<(), String> {
    let invoke =
        original!("cSC4View3DWin::InvokeDisaster", "a disaster row of the god menu makes the disaster's tool current");
    open_disaster_menu(g)?;
    let id = kind.menu_id();
    let Some(row) = g.catalog().into_iter().find(|c| c.id == id) else {
        return g.err(format!("{invoke}: the disaster catalog has no row 0x{id:08x} for {kind:?}"));
    };
    g.ensure(row.enabled, format!("{invoke}: the {kind:?} row ({}) is disabled", row.name))?;
    if row.point.is_none() {
        let (_, ops) = ui::scroll_item_ops(id)?;
        g.schedule(ops)?;
        g.settle(3)?;
    }
    let (x, y) = match ui::catalog_item_point(id) {
        Ok(p) => p,
        Err(e) => return g.err(format!("{invoke}: {kind:?} row: {e}")),
    };
    g.note(format!("pick disaster {kind:?} at {x},{y}"));
    g.schedule(ui::item_click_ops(x, y))?;
    g.settle(5)?;
    let tool = g.current_tool();
    let want_effect = !matches!(kind, DisasterKind::Fire);
    if want_effect {
        g.wait_until(&format!("the effect disaster tool after the {kind:?} row"), 30, |g| {
            g.current_tool().as_deref() == Some(EFFECT_TOOL)
        })
    } else {
        g.ensure(tool.is_some(), format!("{invoke}: no tool after the torch row"))
    }
}

/// The date now, checked against the last one: it never goes back.
fn date_forward(g: &Game, last: &mut i64) -> Result<(), String> {
    let d = g.date()?;
    g.ensure(d.day_number >= *last, format!("the date went back: day {} -> {} ({d:?})", *last, d.day_number))?;
    *last = d.day_number;
    let f = g.funds()?;
    g.ensure(f.abs() < 1_000_000_000_000, format!("funds out of range after a disaster: {f}"))
}

/// The built lots of the city (a building on them), spread over the map: every `n`-th one in x
/// order, `k` of them.
fn spread_targets(g: &Game, k: usize) -> Result<Vec<LotInfo>, String> {
    let mut lots: Vec<LotInfo> = g.city().lots()?.into_iter().filter(|l| l.building.is_some()).collect();
    lots.sort_by_key(|l| (l.x, l.z));
    g.ensure(lots.len() >= k, format!("the city has {} built lots, the test needs {k}", lots.len()))?;
    let step = lots.len() / k;
    Ok((0..k).map(|i| lots[i * step].clone()).collect())
}

/// Frames until no disaster is ongoing. The first disaster's start emergency-pauses the clock, after which Resume does nothing until an emergency resume. Only the last disaster's end lets it run again, so no sim day passes while a disaster plays out; the time helpers would otherwise wait on a clock that cannot move.
fn wait_disasters_over(g: &Game, what: &str) -> Result<(), String> {
    let ended = original!(
        "cSC4DisasterLayer::DisasterHasEnded",
        "the last disaster's end emergency-resumes the clock the first one's start emergency-paused"
    );
    let f0 = g.frame_count();
    g.wait_until(&format!("{ended}: the disasters to end after {what}"), 6000, |g| {
        !g.city().disaster_ongoing().unwrap_or(true)
    })?;
    g.note(format!("disasters over after {what}: {} frames", g.frame_count() - f0));
    Ok(())
}

/// The bulldozer over each lot's whole footprint, then no lot with a building is left there. A zoned lot keeps its empty parcel: demolishing it removes the building and its configuration (`config` 0) and leaves the zoned parcel to regrow.
fn clear_ruins(g: &Game, hit: &[LotInfo]) -> Result<(), String> {
    let demolish = original!(
        "cSC4ViewInputControlDemolish::OnMouseUpL",
        "a bulldozer drag over a lot (burning, rubble or standing) demolishes its building"
    );
    for l in hit {
        let a = lot_area(l);
        bulldoze(g, a)?;
        let left: Vec<LotInfo> =
            g.city().lots_in(a)?.into_iter().filter(|o| o.building.is_some() || o.config != 0).collect();
        g.ensure(left.is_empty(), format!("{demolish}: the bulldozer left {:?} at {},{}", lots_desc(&left), l.x, l.z))?;
    }
    Ok(())
}

/// Whether the building on the lot at (x, z) is held by a fire: it cannot be removed (`CanRemove(2)` is false) because the fire has set its removal flag on it.
fn on_fire(x: i32, z: i32) -> bool {
    use av_iface::prelude::ctx;
    ctx()
        .try_lot_manager()
        .and_then(|m| m.get_lot(x, z, false))
        .and_then(|l| l.get_building())
        .is_some_and(|b| !b.as_occupant().can_remove(2))
}

/// A road along the middle row of `a` and a low-density residential strip beside it, drawn with
/// the tools; then the road has pieces there.
fn rebuild(g: &Game, a: Area) -> Result<(), String> {
    let road = original!(
        "cSC4ViewInputControlNetworkTool::OnMouseUpL",
        "a drag with the road tool over cleared ground lays the road"
    );
    let (x1, x2) = (a.x1 - 1, a.x2 + 1);
    let z = (a.z1 + a.z2) / 2;
    // The ground a disaster left (a meteor crater) is levelled first, as a player would.
    let alt = g.altitude(x1, z)?;
    g.setup().flatten(x1, a.z1 - 1, x2, a.z2 + 1, alt)?;
    g.show_cells(x1 - 2, a.z1 - 2, x2 + 2, a.z2 + 2)?;
    draw(g, Net::Road, &[(x1, z), (x2, z)])?;
    let pieces = g.net_cells_of(Net::Road, Area::new(x1, z, x2, z))?.len();
    g.ensure(pieces > 0, format!("{road}: no road piece on the cleared row {z} ({x1}..{x2})"))?;
    zone_box(g, ids::zone::RES_LOW, (x1, z + 1), (x2, z + 1))?;
    let zoned = g.zones(Area::new(x1, z + 1, x2, z + 1))?.values().filter(|v| **v == Zone::ResLow).count();
    g.note(format!("rebuilt row {z}: {pieces} road pieces, {zoned} residential cells"));
    Ok(())
}

e2e_test!(
    /// Meteor, robot, UFO and tornado from the god menu, each clicked on a different built lot,
    /// the clock run between them; then the bulldozer over every hit lot and a road and zone drawn
    /// on one of the cleared sites. A second disaster is picked while the first one's tool is still
    /// current (no Escape in between), as an impatient player does.
    fn effect_disasters_hit_a_built_city_and_it_rebuilds(g) {
        let start = original!("cSC4ViewInputControlEffectDisaster::OnMouseUpL", "a left click on the map with an effect disaster's tool starts it there (StartDisasterEffect)");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        let kinds = [DisasterKind::Meteor, DisasterKind::RobotAttack, DisasterKind::Ufo, DisasterKind::Tornado];
        let targets = spread_targets(g, kinds.len())?;
        let mut last = g.date()?.day_number;
        // The effects need the clock: the meteor falls and the robot walks in sim time.
        g.resume();
        for (i, (kind, l)) in kinds.iter().zip(&targets).enumerate() {
            let a = lot_area(l);
            g.show_cells(a.x1 - 3, a.z1 - 3, a.x2 + 3, a.z2 + 3)?;
            pick_disaster(g, *kind)?;
            if i == 1 {
                // Switch to another disaster without dropping the robot's tool first, then back.
                pick_disaster(g, DisasterKind::Ufo)?;
                pick_disaster(g, *kind)?;
            }
            hover_path(g, &[(a.x1, a.z1), (l.x, l.z)])?;
            click_cell(g, l.x, l.z)?;
            g.note(format!("{start}: {kind:?} on lot 0x{:08x} at {},{}", l.config, l.x, l.z));
            // Click the developed area again while the disaster runs (a second strike or nothing).
            click_cell(g, a.x2, a.z2)?;
            g.cancel()?;
            g.frames(30);
            wait_disasters_over(g, &format!("the {kind:?}"))?;
            g.run_days(5)?;
            date_forward(g, &mut last)?;
            g.check_state()?;
        }
        g.run_months(1)?;
        date_forward(g, &mut last)?;
        let layer = g.city().disasters()?;
        g.note(format!("after the disasters: {layer:?}"));
        clear_ruins(g, &targets)?;
        g.run_days(3)?;
        date_forward(g, &mut last)?;
        rebuild(g, lot_area(&targets[0]))?;
        g.run_months(1)?;
        date_forward(g, &mut last)?;
        g.check_state()?;
        g.check_second_save_identical()?;
        g.finish()
    }
);

e2e_test!(
    /// The torch from the god menu clicked on several residential lots (the fire's start is a dice
    /// roll against the fire protection), the clock run while it burns, the bulldozer dragged over
    /// the burning lots before the fire is out, then the cleared ground rebuilt.
    fn fire_from_the_menu_bulldozed_while_burning_then_rebuilt(g) {
        let ignite = original!("cSC4DisasterManagerFire::IgniteCell", "the torch's click ignites the cell under it; a fire on a lot spreads or burns it down");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        let mut res: Vec<LotInfo> = g
            .city()
            .lots()?
            .into_iter()
            .filter(|l| l.zone.is_residential() && l.building.is_some())
            .collect();
        res.sort_by_key(|l| (l.x, l.z));
        g.ensure(!res.is_empty(), "the Basic city has no built residential lot")?;
        res.truncate(6);
        let mut last = g.date()?.day_number;
        // The fire's ignition refuses to start while the sim is paused unless forced, so the clock runs.
        g.resume();
        let all = Area::around(&res.iter().map(|l| (l.x, l.z)).collect::<Vec<_>>(), 4);
        g.show_cells(all.x1, all.z1, all.x2, all.z2)?;
        pick_disaster(g, DisasterKind::Fire)?;
        for l in &res {
            click_cell(g, l.x, l.z)?;
            if g.city().disaster_ongoing()? {
                break;
            }
        }
        g.cancel()?;
        let lit = g.city().disaster_ongoing()?;
        g.note(format!("{ignite}: fire ongoing after the torch clicks: {lit}"));
        // The fire burns in frames while the clock is emergency-paused (wait_disasters_over), so
        // it is given frames, not sim days, before the bulldozer.
        g.frames(60);
        date_forward(g, &mut last)?;
        // The bulldozer while the fire may still burn: a building on fire is not demolishable, since its removal flag makes the demolish filter reject it via `CanRemove(2)`. The drag therefore leaves a burning lot standing; it must not panic either way.
        let refuse = original!(
            "cSC4DemolishableOccupantFilter::IsOccupantIncluded",
            "a building whose fire set its removal flag 2 (cSC4FireOccupant::SetTarget) is not demolishable until the fire's Shutdown clears it"
        );
        let first = &res[0];
        let burning = on_fire(first.x, first.z);
        g.note(format!("{refuse}: lot at {},{} burning before the bulldozer: {burning}", first.x, first.z));
        bulldoze(g, lot_area(first))?;
        let left = g.city().lots_in(lot_area(first))?.into_iter().any(|o| o.x == first.x && o.z == first.z);
        if burning {
            g.ensure(left, format!("{refuse}: the bulldozer removed the lot at {},{} while it burned", first.x, first.z))?;
        }
        wait_disasters_over(g, "the fire")?;
        g.run_days(10)?;
        date_forward(g, &mut last)?;
        // The fire is out: every hit lot, the first one included, now goes.
        clear_ruins(g, &res)?;
        rebuild(g, lot_area(&res[0]))?;
        g.run_months(1)?;
        date_forward(g, &mut last)?;
        g.check_state()?;
        g.check_second_save_identical()?;
        g.finish()
    }
);

e2e_test!(
    /// Every disaster row of the god menu picked in turn and cancelled with Escape before any
    /// click, then the same rows picked with the city paused and clicked on empty ground at the
    /// map's corner: nothing must panic, the tool must drop on Escape, and the date of a city that
    /// is still paused has not moved.
    fn every_disaster_row_picked_cancelled_and_clicked_while_paused(g) {
        let invoke = original!("cSC4View3DWin::InvokeDisaster", "each row makes its disaster's tool current; Escape drops it");
        g.basic_city()?;
        g.pause();
        open_disaster_menu(g)?;
        let rows: Vec<u32> = g.catalog().iter().map(|c| c.id).collect();
        let kinds: Vec<DisasterKind> =
            DisasterKind::ALL.iter().copied().filter(|k| rows.contains(&k.menu_id())).collect();
        g.note(format!("disaster rows on screen: {kinds:?} of {} rows", rows.len()));
        g.ensure(kinds.contains(&DisasterKind::Meteor), format!("{invoke}: no meteor row in the disaster menu"))?;
        for k in &kinds {
            if pick_disaster(g, *k).is_err() {
                // A row the game shows disabled (a disaster the city cannot have) is skipped.
                g.note(format!("{k:?}: row not usable"));
                continue;
            }
            g.cancel()?;
            g.ensure(g.current_tool().as_deref() != Some(EFFECT_TOOL), format!("{invoke}: Escape left the {k:?} tool current"))?;
        }
        let d0 = g.date()?;
        let (w, h) = g.city_size()?;
        let corner = (w as i32 - 3, h as i32 - 3);
        g.show_cells(corner.0 - 4, corner.1 - 4, corner.0, corner.1)?;
        for k in [DisasterKind::Meteor, DisasterKind::Tornado] {
            if !kinds.contains(&k) {
                continue;
            }
            pick_disaster(g, k)?;
            click_cell(g, corner.0, corner.1)?;
            g.cancel()?;
            g.frames(20);
        }
        // While the city stays paused its date must not move (a click that resumes the clock is
        // the game's call, so only the paused case is checked).
        if g.paused() {
            g.ensure(g.date()? == d0, format!("the date moved while paused: {d0:?} -> {:?}", g.date()?))?;
        }
        wait_disasters_over(g, "the clicks at the corner")?;
        g.run_days(5)?;
        g.check_state()?;
        g.finish()
    }
);
