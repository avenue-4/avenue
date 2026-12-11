//! BLOCKED: reading the police kiosk exemplar's Item Cost from the `.dat` needs a reader that finds
//! the exemplar {type 0x6534284a, group, instance 0x6bb942d7} in the game's archives. av_testkit::dat
//! only parses the bytes of an exemplar it is handed (`dat::exemplar(key, bytes)`); no helper reachable
//! from av_e2e opens the `.dat` index. Until the orchestrator adds one, the test asserts the funds drop
//! is positive and equal to the charge of a second kiosk plop (same lot, same cost); the exact
//! "drop == exemplar Item Cost" comparison is the part left.

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Btn, Game, Menu, e2e_test, ids, original};

/// The lot with configuration `config` touching `area`.
fn lot_of(g: &Game, config: u32, area: Area) -> Result<LotInfo, String> {
    let lots = g.city().lots_in(area)?;
    match lots.iter().find(|l| l.config == config) {
        Some(l) => Ok(l.clone()),
        None => g.err(format!(
            "no lot 0x{config:08x} in {area:?}; lots there: {:?}",
            lots.iter().map(|l| (l.config, l.x, l.z)).collect::<Vec<_>>()
        )),
    }
}

/// Picks a catalog lot, clicks cell (x, z) with the place-lot tool, drops the tool and returns the
/// placed lot.
fn plop(g: &Game, it: (Menu, u32), x: i32, z: i32) -> Result<LotInfo, String> {
    let place = original!(
        "cSC4ViewInputControlPlaceLot::OnMouseDownL",
        "a left click with the place-lot tool plops the lot of the picked catalog item on the cell under the cursor"
    );
    g.pick_item(it)?;
    g.ensure(
        g.current_tool().as_deref() == Some(ids::tool::PLACE_LOT),
        format!("{place}: the tool is {:?} after picking 0x{:08x}", g.current_tool(), it.1),
    )?;
    g.map_click(x, z, Btn::Left)?;
    g.cancel()?;
    lot_of(g, it.1, Area::new(x - 8, z - 8, x + 8, z + 8))
}

e2e_test!(
    /// Plopping a police kiosk takes its building's cost from the funds, and the same kiosk costs
    /// the same again on a second plop (the cost is the exemplar's, not a running price).
    /// TODO: compare with the exemplar's Item Cost once a `.dat` reader is reachable (BLOCKED above).
    fn plop_charges_the_buildings_cost(g) {
        let charge = original!(
            "cSC4ViewInputControlPlaceLot::OnMouseDownL",
            "the place-lot tool charges the building's cost (the exemplar's Item Cost) from the city funds when the lot is plopped"
        );
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        g.show_cells(10, 14, 40, 28)?;
        let f0 = g.funds()?;
        plop(g, ids::lot::POLICE_KIOSK, 18, 21)?;
        let f1 = g.funds()?;
        let first = f0 - f1;
        g.ensure(first > 0, format!("{charge}: plopping a police kiosk dropped the funds by {first}"))?;
        plop(g, ids::lot::POLICE_KIOSK, 30, 21)?;
        let second = f1 - g.funds()?;
        g.ensure(second == first, format!("{charge}: the second kiosk cost {second}, the first {first}"))?;
        g.check_invariants()
    }
);
