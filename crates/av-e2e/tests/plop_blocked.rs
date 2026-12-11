//! Plopping where a lot cannot go: on top of another lot and on a road cell. The refused clicks
//! change nothing. Boots its own game and skips without game data.

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Btn, Game, Menu, Net, e2e_test, ids, original};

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

/// Picks a catalog lot, clicks cell (x, z) with the place-lot tool and drops the tool.
fn click_plop(g: &Game, it: (Menu, u32), x: i32, z: i32) -> Result<(), String> {
    g.pick_item(it)?;
    g.ensure(
        g.current_tool().as_deref() == Some(ids::tool::PLACE_LOT),
        format!("the tool is {:?} after picking 0x{:08x}", g.current_tool(), it.1),
    )?;
    g.map_click(x, z, Btn::Left)?;
    g.cancel()
}

e2e_test!(
    /// A coal plant clicked on top of a water tower, and a police kiosk clicked on a road cell, are
    /// refused: no lot is added, no money is spent and the tower stays.
    fn plop_on_a_lot_or_a_road_is_refused(g) {
        let can = original!("cSC4LotManager::CanPlaceLot", "a lot is refused when its footprint overlaps another lot or a network cell, so the place-lot click does nothing");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        g.show_cells(6, 6, 30, 30)?;
        click_plop(g, ids::lot::WATER_TOWER, 12, 12)?;
        let tower = lot_of(g, ids::lot::WATER_TOWER.1, Area::new(4, 4, 20, 20))?;
        let (lots0, funds0) = (g.city().lot_count()?, g.funds()?);

        // The coal plant, centred on the tower's cell.
        click_plop(g, ids::lot::COAL_POWER, tower.x, tower.z)?;
        g.frames(3);
        g.ensure(g.city().lot_count()? == lots0, format!("{can}: the lot count went {lots0} -> {} after a coal plant on the tower", g.city().lot_count()?))?;
        g.ensure(g.funds()? == funds0, format!("{can}: funds {funds0} -> {} after the refused coal plant", g.funds()?))?;
        lot_of(g, ids::lot::WATER_TOWER.1, Area::new(4, 4, 20, 20))
            .map_err(|e| format!("{can}: the water tower is gone after the refused click: {e}"))?;

        // A road along row 24, then the kiosk on one of its cells.
        g.pick_net(Net::Road)?;
        g.drag_cells(&[(20, 24), (28, 24)])?;
        g.cancel()?;
        let road = g.net_cells_of(Net::Road, Area::new(20, 24, 28, 24))?.len();
        g.ensure(road >= 5, format!("the road drawn has {road} pieces"))?;
        let (lots1, funds1) = (g.city().lot_count()?, g.funds()?);
        click_plop(g, ids::lot::POLICE_KIOSK, 24, 24)?;
        g.frames(3);
        g.ensure(g.city().lot_count()? == lots1, format!("{can}: the lot count went {lots1} -> {} after a kiosk on a road", g.city().lot_count()?))?;
        g.ensure(g.funds()? == funds1, format!("{can}: funds {funds1} -> {} after the refused kiosk", g.funds()?))?;
        g.ensure(
            g.city().lots_in(Area::new(22, 22, 26, 26))?.iter().all(|l| l.config != ids::lot::POLICE_KIOSK.1),
            format!("{can}: a kiosk lot exists on the road"),
        )?;
        g.check_invariants()
    }
);
