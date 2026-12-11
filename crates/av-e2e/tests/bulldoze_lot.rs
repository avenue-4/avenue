//! The bulldozer over plopped lots: both go, the funds pay the demolish cost, the cells are free.

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Btn, Game, Menu, e2e_test, ids, original};

/// The tool class the bulldozer button makes current (crates/av-view/src/view3_d_win.rs).
const DEMOLISH_TOOL: &str = "cSC4ViewInputControlDemolish";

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
    /// A bulldozer drag over a plopped playground and a kiosk removes both lots, costs money, and
    /// leaves the cells free for the same lots again.
    fn bulldozer_removes_plopped_lots(g) {
        let doze = original!("cSC4ViewInputControlDemolish::OnMouseUpL", "releasing the demolish tool over a region demolishes the lots' occupants in it and charges the demolish cost from the funds");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        g.show_cells(4, 4, 34, 24)?;
        let park = plop(g, ids::lot::PLAYGROUND, 10, 10)?;
        let kiosk = plop(g, ids::lot::POLICE_KIOSK, 24, 10)?;
        let all = Area::new(2, 2, 36, 22);
        g.ensure(g.city().lots_in(all)?.len() >= 2, format!("{doze}: fewer than two lots after two plops"))?;
        let f0 = g.funds()?;
        g.pick_tool_button(Menu::Bulldoze, DEMOLISH_TOOL)?;
        g.drag_cells(&[(8, 8), (30, 14)])?;
        g.cancel()?;
        let left = g.city().lots_in(all)?;
        g.ensure(left.is_empty(), format!("{doze}: lots left after the bulldozer: {:?}", left.iter().map(|l| (l.config, l.x, l.z)).collect::<Vec<_>>()))?;
        let f1 = g.funds()?;
        g.ensure(f1 < f0, format!("{doze}: funds {f0} -> {f1}, the demolish cost was not charged"))?;
        // The cells are free: the same lots plop again where they were.
        plop(g, ids::lot::PLAYGROUND, park.x, park.z)?;
        plop(g, ids::lot::POLICE_KIOSK, kiosk.x, kiosk.z)?;
        g.check_invariants()
    }
);
