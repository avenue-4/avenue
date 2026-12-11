//! Leaving a city for the region screen and entering it again by its tile: what was built, the
//! date and the tile's name survive the save and the reload.
//!
//! Boots its own game in a child process and skips without game data.

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::{Btn, Net, e2e_test, ids, original};

e2e_test!(
    /// A road and a residential zone built in a new city are still there after the city is saved,
    /// the game goes back to the region screen and the tile is entered by clicks; the date is the
    /// one it was saved at and the region tile shows the city's name.
    /// Saving writes the city (and its region record) to its own file;
    /// loading reads it back when the tile is launched.
    fn exit_and_reenter_keeps_the_city(g) {
        let save = original!("cSC4App::SaveCity", "the save writes the city's grid, network and zone state and its region record (name, established) to its own file");
        let load = original!("cSC4App::LoadCity", "launching the tile loads the saved file: the network, the zone grid and the simulator date come back as saved");
        g.enter_new_city_named("Reenter")?;
        g.setup().funds(1_000_000)?;
        g.show_cells(6, 6, 30, 24)?;
        let row = Area::new(10, 10, 20, 10);
        let zone = Area::new(10, 14, 12, 16);
        g.pick_net(Net::Road)?;
        g.drag_cells(&[(10, 10), (20, 10)])?;
        g.cancel()?;
        g.pick_item(ids::zone::RES_LOW)?;
        g.drag_cells(&[(zone.x1, zone.z1), (zone.x2, zone.z2)])?;
        g.cancel()?;
        let road0 = g.net_cells_of(Net::Road, row)?.len();
        let zones0 = g.city().zones_in(zone)?.values().filter(|z| **z == Zone::ResLow).count();
        g.ensure(road0 >= 11, format!("the road drawn has {road0} pieces"))?;
        g.ensure(zones0 > 0, "the zone tool zoned nothing")?;
        g.pause();
        let date0 = g.date()?;

        // The save is the keyboard shortcut. TODO(e2e-ui): the leave itself is `QuitCity 1`
        // (View3DWin command 0x6a935e39, RequestGoToRegionView(false)): the menu's question dialog
        // (0x6a553aa4, "save?") is a modal loop the harness has no id for yet (B0408).
        let files = g.save_by_keys()?;
        g.ensure(!files.is_empty(), format!("{save}: ctrl+s wrote no file"))?;
        // `to_region` leaves the city and then reloads the region through another one:
        // the region lists its tiles only when it is initialised, so a plain quit shows the stale tile list without the new city (B0458, a harness cause).
        g.to_region("Timbuktu")?;
        g.ensure(g.on_region_screen(), "no region screen after leaving the city")?;
        let tiles = g.region_tiles()?;
        g.ensure(
            tiles.iter().any(|t| t.established && t.name.as_deref() == Some("Reenter")),
            format!("{save}: the region shows no founded tile named Reenter; tiles {:?}", tiles.iter().map(|t| (t.established, t.name.clone())).collect::<Vec<_>>()),
        )?;

        g.enter_city_by_click("Reenter")?;
        g.ensure(g.in_city(), format!("{load}: no city view after the double click"))?;
        g.ensure(g.k.city_name().as_deref() == Some("Reenter"), format!("{load}: the city is {:?}", g.k.city_name()))?;
        let road1 = g.net_cells_of(Net::Road, row)?.len();
        let zones1 = g.city().zones_in(zone)?.values().filter(|z| **z == Zone::ResLow).count();
        g.ensure(road1 == road0, format!("{load}: the road has {road1} pieces after the reload, {road0} before"))?;
        g.ensure(zones1 == zones0, format!("{load}: {zones1} residential zone cells after the reload, {zones0} before"))?;
        g.ensure(g.date()? == date0, format!("{load}: the date is {:?} after the reload, saved at {date0:?}", g.date()?))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: leaving a city that holds buildings for the region screen completes and the
    /// region screen comes up.
    /// Why: the original app holds a counted reference on its city, so the simulators' releases
    /// during shutdown never run the city's shutdown a second time; without it the nested
    /// shutdown posted occupant-removed messages the plumbing simulator still received and
    /// panicked on the cleared budget simulator.
    fn leaving_a_city_with_buildings_reaches_the_region(g) {
        let close = original!("cSC4App::PartialCloseCity", "the city shuts down once and the app's release frees it, so leaving a city with buildings never re-enters its shutdown");
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        g.show_cells(4, 4, 30, 20)?;
        g.pick_item(ids::lot::PLAYGROUND)?;
        g.map_click(12, 12, Btn::Left)?;
        g.cancel()?;
        g.frames(2);
        let lots = g.city().lots_in(Area::new(8, 8, 16, 16))?;
        g.ensure(lots.iter().any(|l| l.building.is_some()), "the city holds no building to leave behind")?;
        g.to_region("Timbuktu")?;
        g.ensure(g.on_region_screen(), format!("{close}: no region screen after leaving the city"))
    }
);
