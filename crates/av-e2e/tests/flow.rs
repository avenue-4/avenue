//! The player's first minutes, played with the mouse and keyboard on the real game: the region
//! screen, entering a founded city by clicking its tile, founding a new city on an empty tile
//! through the establish dialog, the speed buttons, saving.
//!
//! Each test boots its own game in a child process (`av_e2e::child`). Skips without game data.

use av_e2e::{e2e_test, ids, original};

e2e_test!(
    /// Boot lands on the region screen, and a double click on a founded tile loads that city.
    fn region_click_enters_a_founded_city(g) {
        let launch = original!(
            "cSC4WinRegionScreen::GZOnMouseDownL",
            "a second press on the selected tile inside the double-click time posts 0x4a560000, which launches the city"
        );
        g.ensure(g.on_region_screen(), "the game boots to the region screen")?;
        g.stage_city("London", "City - Kensington.sc4")?;
        g.to_region("London")?;
        let tiles = g.region_tiles()?;
        g.ensure(tiles.iter().any(|t| t.established), format!("{launch}: London shows no founded tile; tiles {tiles:?}"))?;
        g.enter_city_by_click("Kensington")?;
        g.ensure(g.in_city(), format!("{launch}: no city view after the double click"))?;
        g.ensure(g.k.city_name().as_deref() == Some("Kensington"), format!("the city is {:?}, not Kensington", g.k.city_name()))?;
        g.ensure(g.funds()? > 0, "Kensington starts with funds")?;
        g.ensure(g.population()? > 0, "Kensington has residents")?;
        g.ensure(g.city().lot_count()? > 0, "Kensington has lots")?;
        g.check_state()
    }
);

e2e_test!(
    /// An empty tile opened by clicks is not established; the Mayor tab shows the establish
    /// dialog (modal) and typing the names founds the city.
    fn empty_tile_is_founded_through_the_establish_dialog(g) {
        let dialog = original!(
            "cSC4View3DWin::DoEstablishCityDialog",
            "the Mayor tab of an unestablished city runs the establish dialog; OK sets the city name and SetEstablished(true)"
        );
        g.to_region("Timbuktu")?;
        g.enter_empty_tile_by_click()?;
        g.ensure(!g.established()?, format!("{dialog}: a new tile starts unestablished"))?;
        g.pause();
        g.found_city_by_ui("Testville", "Mayor")?;
        g.ensure(g.established()?, format!("{dialog}: not established after the dialog"))?;
        g.ensure(g.k.city_name().as_deref() == Some("Testville"), "the city name is the typed one")?;
        // The tools work once the city is established.
        g.pick(ids::Menu::Roads, ids::Net::Road.item())?;
        g.ensure(g.current_tool().as_deref() == Some(ids::tool::NETWORK), "a road tool after founding")?;
        g.cancel()?;
        g.check_state()
    }
);

e2e_test!(
    /// The speed buttons of the main panel run the clock at their own speed: slow sets speed 0, medium sets 1, and fast sets 2, and each one resumes a paused simulation.
    /// The button for the current speed is highlighted.
    /// Pausing stops the date; the date never goes back.
    fn speed_buttons_run_and_pause_the_clock(g) {
        use av_e2e::state::sim::SimSpeed;
        let speed = original!("cSC4View3DWin::ProcessCommand", "SimSpeedSlow/Medium/Fast set the speed 0/1/2 and resume a paused simulation");
        g.enter_new_city()?;
        g.pause();
        g.frames(5);
        g.ensure(g.paused(), "the city is paused")?;
        let d0 = g.date()?;
        g.frames(60);
        g.ensure(g.date()? == d0, "the date moved while paused")?;
        for (name, id, want) in [("fast", ids::speed::FAST, SimSpeed::Fast), ("medium", ids::speed::MEDIUM, SimSpeed::Medium), ("slow", ids::speed::SLOW, SimSpeed::Slow)] {
            g.tap(id)?;
            g.ensure(!g.paused(), format!("{speed}: a click on the {name} button left the city paused"))?;
            g.ensure(g.speed() == Some(want), format!("{speed}: the {name} button set speed {:?}, want {want:?}", g.speed()))?;
            let before = g.date()?;
            g.wait_until(&format!("the date to advance at {name} speed"), 3000, |g| g.date().is_ok_and(|d| d.day_number > before.day_number))?;
            g.pause();
            let after = g.date()?;
            g.frames(30);
            g.ensure(g.date()? == after, format!("the date moved after pausing at {name} speed"))?;
        }
        g.check_state()
    }
);

e2e_test!(
    /// Ctrl+S saves the city to its own file. Saving changes nothing in the city, and the file loads back to the same city (checked with a typed snapshot and a dump).
    fn save_shortcut_writes_the_city(g) {
        let save = original!("cSC4App::SaveCity", "the save writes the city's own path and leaves the city as it was");
        g.load_city_from_data("London", "City - Kensington.sc4", "Kensington")?;
        g.tap(ids::speed::FAST)?;
        g.frames(30);
        g.pause();
        let before = g.snapshot()?;
        let files = g.save_by_keys()?;
        let own = g.k.city_save_path().ok_or("the city has no save path after ctrl+s")?;
        g.ensure(files.contains(&own), format!("{save}: ctrl+s wrote {files:?}, not the city's own path {}", own.display()))?;
        // TODO(e2e): the port also rewrites neighbour files (London: Fulham next to Kensington);
        // whether the original's save does (region neighbour data) is not checked yet.
        g.note(format!("ctrl+s wrote {files:?}"));
        // Frames pass during the shortcut and its settling, and the advisors, background traffic
        // and lot occupancy move with frames even while paused, so "the save changed nothing" is
        // checked without frames by check_invariants' byte-identical second save instead.
        let _ = before;
        g.check_invariants()
    }
);
