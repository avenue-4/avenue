//! The city UI end to end: every data view, the graphs panel and the budget sheet are opened and
//! closed, the city is saved, left for the region screen and entered again by its tile.
//!
//! Boots its own game in a child process and skips without game data.

use av_e2e::{Game, e2e_test, ids};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
/// Staged under the regional record's name (see tests/big_city.rs).
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

const DATA_VIEW_PANEL: &str = "0x99887755";
const DATA_VIEW_FIRST: u32 = 0x5001;
const DATA_VIEW_LAST: u32 = 0x5011;
const DATA_VIEW_SHRINK: &str = "0x0a32cac3";
const DATA_VIEW_CLOSE: [&str; 2] = ["0xea2871d9", "0xea2871e9"];
/// The Mayor-bar buttons that open the graphs panel (`graphs()` in the 3D view's message handler).
const GRAPH_BUTTONS: [u32; 4] = [701_660_864, 1_238_531_792, 164_789_936, 2_861_699_507];

/// Taps `target` when a player could click it; Ok(false) when it is hidden or covered.
fn try_tap(g: &Game, target: &str) -> Result<bool, String> {
    match g.tap_path(target) {
        Ok(()) => Ok(true),
        Err(e) if e.starts_with(&format!("tap {target}:")) => {
            g.note(format!("tap {target} refused: {}", e.lines().next().unwrap_or("")));
            Ok(false)
        }
        Err(e) => Err(e),
    }
}

fn settle_after_load(g: &Game) -> Result<(), String> {
    g.k.exec("SetPopupModalDialogsEnabled true");
    g.schedule(av_e2e::input::Script::new().wait(2).close_any_modal().wait(5).close_any_modal().ops())?;
    g.frames(60);
    g.k.exec("SetPopupModalDialogsEnabled false");
    g.pause();
    Ok(())
}

/// The window tree has no id twice under one parent and every row's rectangle is well formed.
fn tree_is_valid(g: &Game, what: &str) -> Result<(), String> {
    let rows = g.windows();
    g.ensure(!rows.is_empty(), format!("{what}: the window tree is empty"))?;
    for r in &rows {
        g.ensure(r.rect.2 >= 0 && r.rect.3 >= 0, format!("{what}: window {:#x} has the rectangle {:?}", r.id, r.rect))?;
        g.ensure(r.chain.last() == Some(&r.id), format!("{what}: window {:#x} has the chain {:?}", r.id, r.chain))?;
    }
    g.check_state()
}

e2e_test!(
    /// Each data view button is tapped on screen (traffic, power, water, desirability, pollution,
    /// land value, zones and the rest) and the panel closed back to the plain view; the graphs
    /// panel and the budget sheet open and close; the city is saved, the game goes to the region
    /// screen and enters the same city again with the same population, date and lots.
    fn ui_views_graphs_budget_and_region_round_trip(g) {
        let views = "a view button switches the map's data view; closing the panel returns to the plain city view";
        let load = "entering the tile loads the file saved a moment earlier";
        g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
        settle_after_load(g)?;
        // The panels of the city UI build over the first running days.
        g.run_days(2)?;
        g.frames(10);
        let before = g.snapshot()?;
        tree_is_valid(g, "after the load")?;

        // Data views: the Views tab, the data view panel button, then every view button
        // 0x5001..=0x5011 that is on screen, each tapped once.
        try_tap(g, ids::tab::VIEWS)?;
        g.frames(5);
        if !g.visible(DATA_VIEW_PANEL) {
            try_tap(g, ids::tab::MAYOR)?;
            g.frames(3);
        }
        if g.visible(DATA_VIEW_PANEL) {
            try_tap(g, DATA_VIEW_PANEL)?;
            g.frames(5);
        }
        let mut tapped = 0;
        for id in DATA_VIEW_FIRST..=DATA_VIEW_LAST {
            let t = format!("0x{id:08x}");
            if g.visible(&t) && try_tap(g, &t)? {
                tapped += 1;
                g.frames(6);
                tree_is_valid(g, &format!("data view button {t}"))?;
            }
        }
        g.ensure(tapped >= 7, format!("{views}: only {tapped} data view buttons were on screen (traffic, power, water, desirability, pollution, land value and zones need 7)"))?;
        if g.visible(DATA_VIEW_SHRINK) {
            try_tap(g, DATA_VIEW_SHRINK)?;
            g.frames(5);
        }
        if let Some(close) = DATA_VIEW_CLOSE.iter().find(|c| g.visible(c)) {
            try_tap(g, close)?;
            g.frames(5);
        }
        try_tap(g, ids::tab::MAYOR)?;
        g.frames(5);
        tree_is_valid(g, "after the data views")?;

        // Graphs: the first Mayor-bar graph button on screen.
        let mut graphs_opened = false;
        for id in GRAPH_BUTTONS {
            if g.windows().iter().any(|r| r.id == id) {
                g.tap(id)?;
                g.frames(8);
                graphs_opened = true;
                tree_is_valid(g, &format!("graphs panel via {id:#x}"))?;
                break;
            }
        }
        g.note(format!("graphs panel opened: {graphs_opened}"));
        try_tap(g, ids::tab::MAYOR)?;
        g.frames(5);

        // Budget sheet (the ordinances and taxes pages are modal and not reachable from a script).
        g.ensure(g.visible(ids::budget::BUTTON), "the Mayor tab shows no budget button")?;
        g.tap_path(ids::budget::BUTTON)?;
        g.frames(5);
        if g.visible(ids::budget::EXPAND) {
            g.tap_path(ids::budget::EXPAND)?;
            g.frames(5);
            g.ensure(g.visible(ids::budget::TAXES), "the full budget sheet shows no taxes page button")?;
        }
        tree_is_valid(g, "budget sheet")?;
        try_tap(g, ids::tab::MAYOR)?;
        g.frames(5);
        tree_is_valid(g, "after the budget sheet")?;

        // Region round trip.
        g.pause();
        let date0 = g.date()?;
        g.k.save_city_now()?;
        g.to_region("Timbuktu")?;
        g.ensure(g.on_region_screen(), "no region screen after leaving the city")?;
        g.ensure(!g.in_city(), "a city view is still up on the region screen")?;
        g.enter_city_by_click("E2E Big City")?;
        g.ensure(g.in_city(), format!("{load}: no city view after entering the tile"))?;
        g.ensure(g.k.city_name().as_deref() == Some(CITY), format!("{load}: the city is {:?}", g.k.city_name()))?;
        settle_after_load(g)?;
        let after = g.snapshot()?;
        g.ensure(g.date()? == date0, format!("{load}: date {date0:?} saved, {:?} loaded", g.date()?))?;
        g.ensure(after.lots.population == before.lots.population, format!("{load}: population {} -> {}", before.lots.population, after.lots.population))?;
        g.ensure(after.lots.lot_count == before.lots.lot_count, format!("{load}: lots {} -> {}", before.lots.lot_count, after.lots.lot_count))?;
        tree_is_valid(g, "after the round trip")?;
        g.check_invariants()
    }
);
