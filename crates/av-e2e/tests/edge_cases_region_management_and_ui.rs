//! Bug hunt: the region screen played with the mouse across several shipped regions.
//! The regions of GameData/Regions (Timbuktu, London, Berlin) are opened one after the other with `LoadRegion`; on each, the city tiles are read from the region view's own hit test.
//! On London the region view options are toggled with clicks (the panel button, the map-mode buttons, the grid and labels buttons), a founded tile and an empty tile are selected with a single click (showing the signpost), an empty tile is opened with a double click and left again, and two founded cities are entered back to back, then a city of another region.
//! What must hold: no panic and no modal window left open; every region shows tiles; the founded tiles staged into the user dir are listed with their names; a single click selects the tile under the cursor and shows its signpost; leaving a city with `QuitCity 1` (no save) and entering it again gives the same city (the file was not rewritten); the last city passes the invariants.

use av_e2e::region::Tile;
use av_e2e::{Game, e2e_test, original};

/// The signpost of the selected tile, set with type `173349968` (`0x0a551c50`) and refreshed on update; checked by the golden region_view scenario.
const SIGNPOST: &str = "0x0a551c50";
/// The region screen's "Region View Options" button, the first entry in the panel's button list.
const VIEW_OPTIONS_BUTTON: &str = "0x09ebf2bd";
/// The map-mode buttons (`REGION_SCREEN_MAP_MODE_BUTTON_IDS`): mode 0 is the plain view, 1 and 2 the overlays.
const MAP_MODE_BUTTONS: [&str; 3] = ["0xaba290e1", "0xcba290ec", "0xaba290f6"];
/// The grid and city-label toggles the region screen syncs with the preferences
/// (WinRegionScreen, win_region_screen.rs: set_btn(0xea5a96e6, grid), set_btn(0xca5cfee2, labels)).
const GRID_BUTTON: &str = "0xea5a96e6";
const LABELS_BUTTON: &str = "0xca5cfee2";

/// The shipped founded cities staged into the user dir before their region is opened; the region lists a city file only from its init.
const STAGED: [(&str, &str); 4] = [
    ("London", "City - Kensington.sc4"),
    ("London", "City - Fulham.sc4"),
    ("London", "City - Sydenham.sc4"),
    ("Berlin", "City - Spandau.sc4"),
];

fn stage_all(g: &Game) -> Result<(), String> {
    for (region, file) in STAGED {
        g.stage_city(region, file)?;
    }
    Ok(())
}

/// `(rx, rz, established, name)` of each tile, for failure messages.
fn tiles_desc(tiles: &[Tile]) -> Vec<(i32, i32, bool, Option<String>)> {
    tiles.iter().map(|t| (t.rx, t.rz, t.established, t.name.clone())).collect()
}

/// Opens `region` and checks the screen: the region screen is up, the nation's active region is
/// `region`, no city is open and at least one tile shows.
fn open_region(g: &Game, region: &str) -> Result<Vec<Tile>, String> {
    let load = original!(
        "cSC4WinRegionScreen::LoadRegion",
        "LoadRegion makes the named region active and rebuilds the region screen for it"
    );
    g.to_region(region)?;
    g.ensure(g.on_region_screen(), format!("{load}: no region screen after opening {region}"))?;
    g.ensure(!g.in_city(), format!("{load}: a city view is still up on the region screen of {region}"))?;
    let active = g.k.region_name();
    g.ensure(active.as_deref() == Some(region), format!("{load}: the active region is {active:?}, not {region}"))?;
    let tiles = g.region_tiles()?;
    g.ensure(!tiles.is_empty(), format!("{load}: {region} shows no city tile on screen"))?;
    g.note(format!(
        "{region}: {} tiles on screen, {} founded",
        tiles.len(),
        tiles.iter().filter(|t| t.established).count()
    ));
    Ok(tiles)
}

/// An unfounded tile in the open middle of the screen (the region panel and the edges get no
/// hover; the same filter as `Game::enter_empty_tile_by_click`).
fn open_empty_tile(tiles: &[Tile]) -> Option<Tile> {
    tiles
        .iter()
        .filter(|t| !t.established)
        .filter(|t| (120..=900).contains(&t.point.0) && (80..=600).contains(&t.point.1))
        .max_by_key(|t| t.hits)
        .cloned()
}

/// Clicks `target` twice when it is on screen (a toggle turned on and back off); a note otherwise.
fn toggle_twice(g: &Game, target: &str, what: &str) -> Result<(), String> {
    if !g.visible(target) {
        g.note(format!("{what} ({target}) is not on screen: skipped"));
        return Ok(());
    }
    g.tap_path(target)?;
    g.frames(4);
    g.tap_path(target)?;
    g.frames(4);
    Ok(())
}

e2e_test!(
    /// Timbuktu, London and Berlin opened in turn (and London again), the region view options
    /// toggled, a founded and an empty tile selected by single clicks, and an empty tile opened by a
    /// double click and left without founding it.
    fn regions_switch_overlays_and_tile_clicks(g) {
        let select = original!(
            "cSC4WinRegionView::SelectCity",
            "the cursor over a tile selects it; the first press shows the selected tile's signpost"
        );
        let launch = original!(
            "cSC4WinRegionScreen::LaunchRegionalCity",
            "a double click on an unfounded tile opens it as an unestablished city"
        );
        stage_all(g)?;

        // Every region at least once; London twice (back from Berlin).
        for region in ["Timbuktu", "London", "Berlin", "London"] {
            let tiles = open_region(g, region)?;
            if region == "London" {
                g.ensure(
                    tiles.iter().any(|t| t.established && t.name.as_deref() == Some("Kensington")),
                    format!("London shows no founded tile named Kensington; tiles {:?}", tiles_desc(&tiles)),
                )?;
            }
        }

        // The region view options: the panel, each map mode, the grid and the labels, then the
        // plain view again.
        let tiles0 = g.region_tiles()?;
        if g.visible(VIEW_OPTIONS_BUTTON) {
            g.tap_path(VIEW_OPTIONS_BUTTON)?;
            g.frames(6);
            for (i, b) in MAP_MODE_BUTTONS.iter().enumerate().rev() {
                if g.visible(b) {
                    g.tap_path(b)?;
                    g.frames(6);
                    g.ensure(g.on_region_screen(), format!("map mode {i} ({b}) left the region screen"))?;
                } else {
                    g.note(format!("map mode button {i} ({b}) is not on screen"));
                }
            }
            toggle_twice(g, GRID_BUTTON, "the grid toggle")?;
            toggle_twice(g, LABELS_BUTTON, "the labels toggle")?;
        } else {
            g.note(format!("the region view options button {VIEW_OPTIONS_BUTTON} is not on screen"));
        }
        let tiles1 = g.region_tiles()?;
        g.ensure(
            tiles1.iter().filter(|t| t.established).count() == tiles0.iter().filter(|t| t.established).count(),
            format!("the view options changed the founded tiles: {:?} -> {:?}", tiles_desc(&tiles0), tiles_desc(&tiles1)),
        )?;

        // A single click on a founded tile: selected, with its signpost.
        let founded = tiles1.iter().find(|t| t.established).cloned().ok_or_else(|| g.explain("London has no founded tile on screen"))?;
        g.click_tile(&founded, false)?;
        g.frames(10);
        g.ensure(g.on_region_screen(), format!("{select}: a single click on {:?} left the region screen", founded.name))?;
        g.ensure(g.selected_tile()? == Some((founded.rx, founded.rz)), format!("{select}: tile {},{} is not selected after its click", founded.rx, founded.rz))?;
        g.ensure(g.visible(SIGNPOST), format!("{select}: no signpost {SIGNPOST} after a click on {:?}", founded.name))?;

        // A single click on an empty tile moves the selection there.
        if let Some(empty) = open_empty_tile(&tiles1) {
            g.click_tile(&empty, false)?;
            g.frames(10);
            g.ensure(g.on_region_screen(), format!("{select}: a single click on the empty tile {},{} left the region screen", empty.rx, empty.rz))?;
            g.ensure(g.selected_tile()? == Some((empty.rx, empty.rz)), format!("{select}: the empty tile {},{} is not selected after its click", empty.rx, empty.rz))?;
        } else {
            g.note("no empty tile in the open middle of London's screen: the empty-tile click is skipped");
        }

        // A double click on an empty tile opens it unfounded; leaving it (QuitCity 1, no save)
        // brings the same region back without a new founded tile.
        let founded_before = g.region_tiles()?.iter().filter(|t| t.established).count();
        g.enter_empty_tile_by_click()?;
        g.ensure(g.in_city(), format!("{launch}: no city view after the double click on an empty tile"))?;
        g.ensure(!g.established()?, format!("{launch}: the empty tile opened as an established city"))?;
        g.pause();
        g.check_state()?;
        let tiles2 = open_region(g, "London")?;
        let founded_after = tiles2.iter().filter(|t| t.established).count();
        g.ensure(
            founded_after == founded_before,
            format!("leaving an unfounded tile without founding it changed the founded tiles: {founded_before} -> {founded_after}; tiles {:?}", tiles_desc(&tiles2)),
        )?;
        g.finish()
    }
);

e2e_test!(
    /// Two founded London cities entered back to back by double clicks, then a Berlin city, then
    /// the first London city again: each comes up with its own name, and the city left without a
    /// save comes back as it was loaded the first time.
    fn enter_two_cities_back_to_back_then_another_region(g) {
        let load = original!(
            "cSC4App::LoadCity",
            "launching a founded tile loads its saved file: the city comes up with the name and population saved"
        );
        stage_all(g)?;
        let tiles = open_region(g, "London")?;
        let mut founded: Vec<String> = tiles.iter().filter(|t| t.established).filter_map(|t| t.name.clone()).collect();
        founded.sort();
        founded.dedup();
        g.ensure(
            founded.iter().any(|n| n == "Kensington") && founded.len() >= 2,
            format!("London should list Kensington and another founded city; tiles {:?}", tiles_desc(&tiles)),
        )?;
        let first = "Kensington".to_string();
        let second = founded.iter().find(|n| **n != first).cloned().expect("checked above");

        // The first city.
        g.enter_city_by_click(&first)?;
        g.ensure(g.k.city_name().as_deref() == Some(first.as_str()), format!("{load}: the city is {:?}, not {first}", g.k.city_name()))?;
        g.check_state()?;
        let pop1 = g.population()?;
        let lots1 = g.city().lot_count()?;
        let date1 = g.date()?;
        g.ensure(pop1 > 0 && lots1 > 0, format!("{load}: {first} came up with population {pop1} and {lots1} lots"))?;

        // Back to the region (no save) and straight into the second one.
        open_region(g, "London")?;
        g.enter_city_by_click(&second)?;
        g.ensure(g.k.city_name().as_deref() == Some(second.as_str()), format!("{load}: the city is {:?}, not {second}", g.k.city_name()))?;
        g.check_state()?;

        // A city of another region.
        let berlin = open_region(g, "Berlin")?;
        let other = berlin
            .iter()
            .find(|t| t.established && t.name.is_some())
            .and_then(|t| t.name.clone())
            .ok_or_else(|| g.explain(&format!("Berlin shows no founded tile; tiles {:?}", tiles_desc(&berlin))))?;
        g.enter_city_by_click(&other)?;
        g.ensure(g.k.city_name().as_deref() == Some(other.as_str()), format!("{load}: the city is {:?}, not {other}", g.k.city_name()))?;
        g.check_state()?;

        // The first city again: QuitCity 1 never saved it, so its file is the one loaded first.
        open_region(g, "London")?;
        g.enter_city_by_click(&first)?;
        g.ensure(g.k.city_name().as_deref() == Some(first.as_str()), format!("{load}: the city is {:?}, not {first}", g.k.city_name()))?;
        let (pop2, lots2, date2) = (g.population()?, g.city().lot_count()?, g.date()?);
        g.ensure(
            pop2 == pop1 && lots2 == lots1 && date2 == date1,
            format!("{load}: {first} entered again without a save differs: population {pop1} -> {pop2}, lots {lots1} -> {lots2}, date {date1:?} -> {date2:?}"),
        )?;
        g.finish()?;
        g.check_invariants()
    }
);
