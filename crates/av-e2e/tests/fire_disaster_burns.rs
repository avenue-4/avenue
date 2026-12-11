//! A fire started on a residential lot of the Basic city is ongoing, has an active instance, and
//! within ten days burns something down or dies out.
//!
//! The test boots its own game in a child process and skips without game data. Thresholds are
//! directional; the exact outcome is the differential scenario D06's job. The start goes through
//! `g.setup()` (the menu path is a torch tool, not the manager's AttemptDisasterStart), so the
//! step is a precondition, not the step under test.

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::state::disasters::DisasterKind;
use av_e2e::{e2e_test, original};

e2e_test!(
    /// Fire on a residential lot: the layer reports a disaster, the fire manager holds an active
    /// instance, and after ten days a lot changed or the instance count fell.
    fn fire_on_a_residential_lot_burns(g) {
        let spread = original!("cSC4DisasterInstanceFire::ChooseSpreadCell", "an active fire picks a neighbouring cell to spread to each tick, so it keeps burning or consumes buildings");
        let burn = original!("cSC4DisasterInstanceFire::BurnDownFire", "a fire that burns down removes the occupant of the cell, so the lot's building changes or the instance ends");
        g.basic_city()?;
        let (w, h) = g.city().size_cells()?;
        let lots = g.city().lots_in(Area::new(0, 0, w as i32 - 1, h as i32 - 1))?;
        let res: Vec<_> = lots
            .iter()
            .filter(|l| matches!(l.zone, Zone::ResLow | Zone::ResMedium | Zone::ResHigh) && l.building.is_some())
            .cloned()
            .collect();
        if res.is_empty() {
            return g.err("the Basic city has no residential lot with a building");
        }
        let before: Vec<_> = lots.iter().map(|l| (l.x, l.z, l.config, l.state, l.building.clone().map(|b| b.building_type))).collect();
        // The load leaves the sim paused, and fire ignition refuses a paused, non-emergency sim unless forced: resume first. The start is also a dice roll (driven by the fire-protection curve; `AttemptDisasterStart(x, z)` ignites unforced), so try the residential lots in turn until one catches.
        g.resume();
        g.frames(5);
        let mut lit = None;
        for l in res.iter().take(60) {
            g.setup().start_disaster(DisasterKind::Fire, l.x, l.z)?;
            if g.city().disaster_ongoing()? {
                lit = Some((l.x, l.z));
                break;
            }
        }
        let Some((lx, lz)) = lit else {
            return g.err(format!("{spread}: no disaster ongoing after igniting {} residential lots", res.len().min(60)));
        };
        g.note(format!("fire caught at ({lx}, {lz})"));
        let active0 = g.city().active_disasters(DisasterKind::Fire)?;
        g.ensure(active0 > 0, format!("{spread}: the fire manager has {active0} active instances after the start"))?;
        g.run_days(10)?;
        let active1 = g.city().active_disasters(DisasterKind::Fire)?;
        let after_lots = g.city().lots_in(Area::new(0, 0, w as i32 - 1, h as i32 - 1))?;
        let after: Vec<_> = after_lots.iter().map(|l| (l.x, l.z, l.config, l.state, l.building.clone().map(|b| b.building_type))).collect();
        g.note(format!("fire instances {active0} -> {active1}; lots changed: {}", before != after));
        g.ensure(before != after || active1 < active0, format!("{burn}: after ten days nothing burned (instances {active0} -> {active1}) and no lot changed"))?;
        // Not check_invariants: its save -> reload step compares the whole snapshot, which includes the layer's disaster cost (count, total). The disaster layer is never saved, so the cost is runtime-only and resets to 0 on load, and a burned lot always differs there. The state and the double save still hold.
        g.check_state()?;
        g.check_second_save_identical()
    }
);
