//! The policy the ORIGINAL set while building the big city (scenarios/fixtures/big_city.lua, cases
//! 02 and 08; its probe values are in E2E-Big-City-1y.result.txt) reads back the same in the port
//! after loading the saved file: tax rates per class, the seven ordinances, one bond.

use av_e2e::state::ordinances::OrdinanceId;
use av_e2e::{e2e_test, original};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
/// The name the fixture's regional record gives the tile (see tests/big_city.rs).
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

e2e_test!(
    /// Taxes per class, as case 02 set them (R$ R$$ R$$$ = 9 9 9.5, Cs 10 10 10, Co 11 11, farms 7,
    /// IR/ID/IM/IHT 9 9 10 per tax index 8..11): the budget simulator saves them in the city file.
    fn big_city_tax_rates_read_back(g) {
        let tax = original!("cISC4BudgetSimulator::GetTaxRate", "the tax rate per tax type is budget simulator state saved with the city, so the loaded value is the one the original set");
        g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
        // big_city.lua: rates = { [0] = 9, 9, 9.5, 10, 10, 10, 11, 11, 7, 9, 9, 10 }
        let want: [f32; 12] = [9.0, 9.0, 9.5, 10.0, 10.0, 10.0, 11.0, 11.0, 7.0, 9.0, 9.0, 10.0];
        for (i, w) in want.iter().enumerate() {
            let got = g.city().tax_rate_type(i as i32)?;
            g.ensure((got - w).abs() < 0.01, format!("{tax}: tax type {i} is {got} %, the original set {w} %"))?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// The seven ordinances case 08 enacted (Neighborhood Watch, Smoke Detectors, Pro-reading,
    /// Free Clinics, Junior Sports, Water Conservation, Power Conservation) are on after loading.
    fn big_city_ordinances_read_back_on(g) {
        let on = original!("cISC4OrdinanceSimulator::IsOrdinanceOn", "the ordinance's on flag is saved with the ordinance simulator, so the seven the original enacted are on after the load");
        g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
        let seven = [
            ("Neighborhood Watch", OrdinanceId::NEIGHBORHOOD_WATCH),
            ("Smoke Detectors", OrdinanceId::SMOKE_DETECTORS),
            ("Pro-reading", OrdinanceId::PRO_READING_CAMPAIGN),
            ("Free Clinics", OrdinanceId::FREE_CLINICS),
            ("Junior Sports", OrdinanceId::JUNIOR_SPORTS),
            ("Water Conservation", OrdinanceId::WATER_CONSERVATION),
            ("Power Conservation", OrdinanceId::POWER_CONSERVATION),
        ];
        for (name, id) in seven {
            g.ensure(g.city().ordinance_is_on(id)?, format!("{on}: {name} ({:#010x}) is off; the original enacted it", id.0))?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// The one bond case 02 issued (100000, `bond true borrowed=100000` in the 1y result file) has a
    /// loan term of 120 months (BudgetSimulatorInterface init, loanTimeInMonths = 120); the fixture is
    /// the city ten years later (2010-1), so the original has repaid it: no loans, nothing borrowed.
    fn big_city_bond_is_repaid_after_its_ten_year_term(g) {
        let loans = original!("cISC4BudgetSimulator::GetAllLoans", "the loan list is budget simulator state saved with the city; a bond is removed when its 120 month term ends");
        let borrowed = original!("cISC4BudgetSimulator::GetTotalBorrowed", "the total borrowed is the sum of the remaining loans' amounts");
        g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
        let all = g.city().loans()?;
        g.ensure(all.is_empty(), format!("{loans}: {} loans after the load, the 10-year bond is repaid in the original: {all:?}", all.len()))?;
        let total = g.city().total_borrowed()?;
        g.ensure(total == 0, format!("{borrowed}: total borrowed is {total}, the original's bond is repaid"))?;
        g.check_invariants()
    }
);
