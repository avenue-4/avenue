//! Behaviour tests of the finance advisor (AdvisorFinance over AdvisorBase) through the
//! test facade only (docs/CONTRACT-TESTS.md): the real class created by CLSID, the real bus, and
//! fakes by interface for the budget, the neighbours and the advisor system (the Lua globals the
//! advice triggers read). Inventory: tests/BEHAVIOURS.md.

use std::cell::Cell;
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::original;

use crate::behaviour_support::*;
use framework::cast::*;

/// A budget whose every reading is a distinct number, so each global shows where it came from.
pub struct Budget {
    pub funds: Cell<i64>,
}
impl Object for Budget {}
impl FakeBudgetSimulatorInterface for Budget {
    fn get_total_funds(&self) -> i64 {
        self.funds.get()
    }
    fn get_total_monthly_income(&self) -> i64 {
        1_200
    }
    fn get_total_monthly_expense(&self) -> i64 {
        3_400
    }
    fn get_tax_rate(&self, tax_type: i32) -> f32 {
        // 0.5 + index: the twelve rates in GetTaxRate(0..11) order.
        tax_type.to_f32_lossy() + 0.5
    }
    fn get_tax_income(&self) -> i64 {
        900
    }
    fn get_total_borrowed(&self) -> i64 {
        25_000
    }
    fn get_current_borrowing_limit(&self) -> i64 {
        50_000
    }
    fn get_total_monthly_bond_payments(&self) -> i64 {
        310
    }
}

pub struct Neighbors;
impl Object for Neighbors {}
impl FakeNeighborsSimulatorInterface for Neighbors {
    fn get_total_monthly_neighbor_deal_income(&self) -> i64 {
        77
    }
    fn get_total_monthly_neighbor_deal_expense(&self) -> i64 {
        88
    }
}

fn finance_world(funds: i64) -> (World, Rc<FakeAdvisorSystem>, Rc<dyn AdvisorInterface>) {
    let sys = FakeAdvisorSystem::rc();
    let w = World::builder()
        .classes(av_advisors::CLASSES)
        .bus()
        .advisor_system(sys.clone())
        .budget_sim(Rc::new(Budget { funds: Cell::new(funds) }))
        .neighbors_sim(Rc::new(Neighbors))
        .build();
    let a = w.create::<dyn AdvisorInterface>(CLSID_ADVISOR_FINANCE).expect("cSC4AdvisorFinance by CLSID");
    (w, sys, a)
}

/// Behaviour: when the city finishes loading (`CityPostInit` 0x26d31ec1) the finance advisor publishes the budget to the advisor system as Lua globals: `g_funds`, `g_income_monthly`, `g_expense_monthly`, the twelve `g_tax_rate`_* in GetTaxRate(0..11) order, `g_tax_income`, `g_borrowed`, `g_borrowing_limit`, `g_bond_payments_monthly`, `g_nd_income` and `g_nd_expense`, in that order, with negative funds kept negative.
/// The post-init handler refreshes these globals by calling `update_variables`, which sets each one through `SetGlobalValue` with the budget figure converted from integer to double.
/// Why: the finance advice scripts ("you are in debt", "raise taxes") test these globals; a missing or misordered one silences or misfires them.
#[test]
fn city_post_init_publishes_the_budget_as_lua_globals() {
    let (w, sys, a) = finance_world(-4_500);
    let fact =
        original!("cSC4AdvisorFinance::update_variables", "the budget readings become the g_* globals in this order");
    let route = original!("cSC4AdvisorBase::DoMessage", "CityPostInit runs update_variables");
    deliver(&a, MSG_CITY_POST_INIT, Msg::new());
    let mut want: Vec<&str> = vec!["g_funds", "g_income_monthly", "g_expense_monthly"];
    want.extend(TAX_RATE_GLOBALS);
    want.extend([
        "g_tax_income",
        "g_borrowed",
        "g_borrowing_limit",
        "g_bond_payments_monthly",
        "g_nd_income",
        "g_nd_expense",
    ]);
    assert_eq!(sys.global_names(), want, "{fact}; {route}");
    assert_eq!(sys.global("g_funds"), Some(-4_500.0), "{fact}: negative funds stay negative");
    assert_eq!(sys.global("g_income_monthly"), Some(1_200.0), "{fact}");
    assert_eq!(sys.global("g_expense_monthly"), Some(3_400.0), "{fact}");
    for (i, name) in TAX_RATE_GLOBALS.iter().enumerate() {
        assert_eq!(sys.global(name), Some(i.to_f64_lossy() + 0.5), "{fact}: {name} is GetTaxRate({i})");
    }
    assert_eq!(sys.global("g_tax_income"), Some(900.0), "{fact}");
    assert_eq!(sys.global("g_borrowed"), Some(25_000.0), "{fact}");
    assert_eq!(sys.global("g_borrowing_limit"), Some(50_000.0), "{fact}");
    assert_eq!(sys.global("g_bond_payments_monthly"), Some(310.0), "{fact}");
    assert_eq!(sys.global("g_nd_income"), Some(77.0), "{fact}");
    assert_eq!(sys.global("g_nd_expense"), Some(88.0), "{fact}");
    drop(w);
}

/// Behaviour: a building placed or removed (occupant inserted 0x99ef1142 / removed 0x99ef1143 of type 0x278128a0) makes the finance advisor post one self-update (0xca8f3db6, data1 0, data2 0) to itself; more buildings before the self-update arrives post nothing more; once it arrives the next building posts again. Other occupant types post nothing.
/// A pending flag gates the post: the self-update is queued only while the flag is clear, the flag is then set, and receiving the self-update clears it. The queued message is a standard message of that type, with data1 and data2 taken from the call arguments (0 and 0 here).
/// Why: the coalescing keeps a city of many buildings from re-reading the budget once per building; without it the advisor floods the queue on load.
#[test]
fn building_changes_coalesce_into_one_self_update() {
    let (w, _sys, a) = finance_world(0);
    let fact = original!("cSC4AdvisorFinance::DoMessage", "+0x144 gates one self-update per burst of building changes");
    let post =
        original!("cSC4AdvisorBase::post_self_update", "the self-update is a post of 0xca8f3db6 with data1/data2");
    let building = || Msg::new().unknown(FakeOccupant::at_cell(OCCUPANT_BUILDING, 1, 1).occupant());
    let self_updates =
        |w: &World| w.sent().iter().filter(|s| s.id == MSG_ADVISOR_SELF_UPDATE).cloned().collect::<Vec<_>>();

    deliver(&a, MSG_OCCUPANT_INSERTED, building());
    let s = self_updates(&w);
    assert_eq!(s.len(), 1, "{fact}");
    assert!(s[0].posted, "{post}");
    assert_eq!((s[0].data(1), s[0].data(2)), (0, 0), "{post}");

    deliver(&a, MSG_OCCUPANT_REMOVED, building());
    deliver(&a, MSG_OCCUPANT_INSERTED, building());
    assert_eq!(self_updates(&w).len(), 1, "{fact}: no second post while one is pending");

    deliver(&a, MSG_ADVISOR_SELF_UPDATE, Msg::new().data(1, 0));
    deliver(&a, MSG_OCCUPANT_REMOVED, building());
    assert_eq!(self_updates(&w).len(), 2, "{fact}: the self-update clears the gate");

    deliver(&a, MSG_ADVISOR_SELF_UPDATE, Msg::new().data(1, 0));
    deliver(&a, MSG_OCCUPANT_INSERTED, Msg::new().unknown(FakeOccupant::at_cell(OCCUPANT_FLORA, 1, 1).occupant()));
    assert_eq!(self_updates(&w).len(), 2, "{fact}: only buildings (GetType 0x278128a0) count");
}

/// Behaviour: the first simulated day after Init re-reads the budget (`update_variables` once), and later days do not; every simulated month re-reads it.
/// Init sets a flag that makes the first daily tick call `update_variables` and then clear the flag. The monthly tick always calls `update_variables`. Simulation kind 0 is the daily tick and kind 1 is the monthly tick.
/// Why: the globals must be fresh when the month's advice is judged; a day-by-day re-read would cost a budget walk per advisor per day.
#[test]
fn simulate_month_rereads_the_budget() {
    let sim = FakeSimulator::new().rc();
    let sys = FakeAdvisorSystem::rc();
    let w = World::builder()
        .classes(av_advisors::CLASSES)
        .bus()
        .simulator(sim)
        .advisor_system(sys.clone())
        .budget_sim(Rc::new(Budget { funds: Cell::new(10) }))
        .neighbors_sim(Rc::new(Neighbors))
        .build();
    let a = w.create::<dyn AdvisorInterface>(CLSID_ADVISOR_FINANCE).unwrap();
    let month = original!("cSC4AdvisorBase::simulate_month", "every month runs update_variables");
    let funds = || sys.globals.borrow().iter().filter(|(n, _)| n == "g_funds").count();
    a.simulate(1);
    assert_eq!(funds(), 1, "{month}");
    a.simulate(1);
    assert_eq!(funds(), 2, "{month}");
    drop(w);
}
