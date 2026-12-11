//! The utilities of the big city the ORIGINAL built (scenarios/fixtures/E2E-Big-City-10y.sc4):
//! after a month the port's power and water simulators report the original's steady numbers.

use av_e2e::{e2e_test, original};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

e2e_test!(
    /// A month after loading the big city nothing is unpowered or unwatered, power production is
    /// about 10720 (the original drifted 10786 -> 10720 over its last year) and the water capacity 69464: the values of the original's yearly summaries, which
    /// did not change across the last year. Production is plant capacity times efficiency.
    fn big_city_utilities_hold_the_originals_numbers(g) {
        let prod = original!("cISC4PowerSimulator::GetMonthlyProduction", "power production is the plants' capacity times their efficiency; the original's summaries show 10720 steady");
        let unpowered = original!("cISC4PowerSimulator::GetUnpoweredConsumerCount", "every consumer was powered in each yearly summary of the original");
        let unwatered = original!("cISC4PlumbingSimulator::GetNumUnwateredBuildings", "every building was watered in each yearly summary of the original");
        let cap = original!("cISC4PlumbingSimulator::GetWaterProductionCapacity", "the water capacity of the pumps and towers was 69464 steady in the original's summaries");
        g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
        g.k.exec("SetPopupModalDialogsEnabled true");
        g.schedule(av_e2e::input::Script::new().wait(2).close_any_modal().wait(5).close_any_modal().ops())?;
        g.frames(60);
        g.k.exec("SetPopupModalDialogsEnabled false");
        g.pause();
        g.run_months(1)?;
        let up = g.city().power_unpowered_consumers()?;
        g.ensure(up == 0, format!("{unpowered}: {up} unpowered consumers a month after loading"))?;
        let uw = g.city().water_unwatered_buildings()?;
        g.ensure(uw == 0, format!("{unwatered}: {uw} unwatered buildings a month after loading"))?;
        let p = g.city().power_monthly_production()?;
        // The original's own summaries drift (10786 on 2009-1-8, 10720 on 2010-1-1): efficiency
        // moves a little from month to month, so only a band of 2% around 10720 is asserted.
        g.ensure((10506..=10934).contains(&p), format!("{prod}: the original's power production is about 10720 (+-2%); the port reads {p}"))?;
        let w = g.city().water_production()?;
        g.ensure(w == 69464, format!("{cap}: the original's water capacity is 69464; the port reads {w}"))?;
        g.check_invariants()
    }
);
