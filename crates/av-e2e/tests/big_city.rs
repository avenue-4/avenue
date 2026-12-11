//! The big city the ORIGINAL built and simulated for ten years (scenarios/fixtures/README.md,
//! E2E-Big-City-10y.sc4: Timbuktu, 128x128, 2010-1, its summary in the .result.txt beside it).
//! What the original saved must read back the same in the port, and the port must keep it
//! running: power and water reach the city a month later, and a save and reload keep it.

use av_e2e::{e2e_test, original};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
/// The fixture's regional record (type 0xca027edb) puts it on the tile at (0, 0), size 2, which
/// GameData/Regions/Timbuktu holds as the unfounded "City - New City (24).sc4": staged under that
/// name the user dir's copy replaces it (under another name the region keeps listing the
/// unfounded tile there and LaunchCity finds no "E2E Big City").
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

e2e_test!(
    /// The original's own probe of the saved city (`SUMMARY final` in E2E-Big-City-10y.result.txt:
    /// date 2010-1-3, pop 18811) is what the port reads after loading the file.
    fn big_city_loads_as_the_original_saved_it(g) {
        let pop = original!("cSC4ResidentialSimulator::GetPopulation", "the residential population is read from the city file");
        g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
        g.ensure(g.city().name()? == CITY, format!("the loaded city is {:?}", g.city().name()?))?;
        let d = g.city().date()?;
        g.ensure((d.year, d.month) == (2010, 1), format!("the original saved the city in 2010-1; the port reads {d:?}"))?;
        let p = g.city().population()?;
        g.ensure(p == 18811, format!("{pop}: the original's population at the save is 18811; the port reads {p}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A month of the grown city: the original ran it with every building powered and watered
    /// (unpowered=0, unwatered=0 in each yearly summary), so a month later the port's power and
    /// plumbing simulators reach cells too, and a save and reload keep the city.
    fn big_city_runs_a_month_with_power_and_water(g) {
        let power = original!("cSC4PowerSimulator::GetPoweredGrid", "the plants' grids reach the city's cells through lots and lines");
        let water = original!("cSC4PlumbingSimulator::GetNumWateredBuildings", "the pipes and pumps water the buildings");
        g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
        // Enables popup modal dialogs for a few frames, as a live player's game does. The simulators wait for the edge reconcile message, and a scheduled answer is provided for the dialog.
        g.k.exec("SetPopupModalDialogsEnabled true");
        g.schedule(av_e2e::input::Script::new().wait(2).close_any_modal().wait(5).close_any_modal().ops())?;
        g.frames(60);
        g.k.exec("SetPopupModalDialogsEnabled false");
        g.pause();
        let st = g.run_months(1)?;
        eprintln!("TIME big city: {} frames, {} ms, {} days, {:.0} ms per sim month", st.frames, st.wall_ms, st.days, st.ms_per_month());
        g.ensure(g.city().powered_cell_count()? > 0, format!("{power}: no powered cell a month after loading the big city"))?;
        g.ensure(g.city().watered_cell_count()? > 0, format!("{water}: no watered cell a month after loading the big city"))?;
        g.ensure(g.city().population()? > 0, "the big city lost its population")?;
        g.check_save_reload()
    }
);
