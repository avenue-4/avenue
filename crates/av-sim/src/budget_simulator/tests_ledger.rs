//! This exists only in Avenue: the mods' balanced ledger in `DoMonthlySimulation`. A transaction posted before the
//! monthly pass moves the funds by the city's side of it exactly once, as income or expense, and its (mod, line)
//! keeps the year to date, which the `avenue.ledger` record carries across a save.
use super::tests_compute_tax::{LandValue, Lots};
use super::*;
use crate::safe_list::SafeList;
use av_testkit::api::{
    FakeHistoryWarehouseInterface, FakeNeighborsSimulatorInterface, FakeOrdinanceSimulatorInterface,
};
use av_testkit::{FakeSimulator, RamSegment, World};
use avenue_mod_api::ledger::{LedgerAccount, LedgerEntry, LedgerLine, LedgerTransaction};

/// Ordinance income and expense of the month.
#[derive(Default)]
struct Ordinances {
    income: Cell<i64>,
}
impl Object for Ordinances {}
impl FakeOrdinanceSimulatorInterface for Ordinances {
    fn get_ordinance_monthly_income(&self) -> i64 {
        self.income.get()
    }
    fn get_ordinance_monthly_expense(&self) -> i64 {
        0
    }
}

/// No neighbor deals.
#[derive(Default)]
struct Neighbors;
impl Object for Neighbors {}
impl FakeNeighborsSimulatorInterface for Neighbors {
    fn get_total_monthly_neighbor_deal_income(&self) -> i64 {
        0
    }
    fn get_total_monthly_neighbor_deal_expense(&self) -> i64 {
        0
    }
}

/// Keeps nothing.
#[derive(Default)]
struct History;
impl Object for History {}
impl FakeHistoryWarehouseInterface for History {
    fn record_history_data(&self, _history_key: u32, _recorded_value: i32) {}
}

/// A city without lots, 12 000 in funds and 500 of ordinance income a month.
struct Env {
    _w: World,
    sim: Rc<BudgetSimulator>,
    clock: Rc<FakeSimulator>,
}

impl Env {
    fn new() -> Env {
        let sim = BudgetSimulator::new();
        let clock = FakeSimulator::new().rc();
        let ord = Rc::new(Ordinances::default());
        ord.income.set(500);
        let w = World::builder()
            .bus()
            .budget_sim(sim.clone())
            .simulator(clock.clone())
            .ordinance_sim(ord.clone())
            .neighbors_sim(Rc::new(Neighbors))
            .history_warehouse(Rc::new(History))
            .lot_manager(Rc::new(Lots(SafeList::new())))
            .land_value_sim(Rc::new(LandValue))
            .build();
        *sim.ms2.borrow_mut() = Some(w.ms2());
        *sim.ordinance_sim.borrow_mut() = Some(ord);
        sim.set_min_allowable_funds(-100_000);
        sim.set_total_funds(12_000);
        sim.set_total_funds_copy(12_000);
        Env { _w: w, sim, clock }
    }
    fn run(&self, year: i32, month: i32) {
        self.clock.year.set(year);
        self.clock.month.set(month);
        self.sim.do_monthly_simulation();
    }
}

/// A transaction on `line` whose city side is `city`, balanced by the mod's account `households`.
fn levy(line: &str, city: i64) -> LedgerTransaction {
    LedgerTransaction {
        line: line.to_owned(),
        entries: vec![
            LedgerEntry { account: LedgerAccount::CityFunds, amount: city },
            LedgerEntry { account: LedgerAccount::Mod { name: "households".to_owned() }, amount: -city },
        ],
    }
}

fn line(owner: &str, line: &str, year_to_date: i64) -> LedgerLine {
    LedgerLine { owner: owner.to_owned(), line: line.to_owned(), year_to_date }
}

/// Behaviour: a levy of 1200 posted before the May pass leaves the funds at the vanilla result plus exactly 1200,
/// adds 1200 to the month's and the year's income (not to the expense), and its line holds 1200 for the year. The
/// next month applies nothing more: the funds move by the vanilla amount only and the line keeps 1200.
/// Why: 6.1d: a mod's custom tax is one balanced income line, applied once at the monthly budget pass.
#[test]
fn a_balanced_levy_adds_one_income_line() {
    let vanilla = Env::new();
    vanilla.run(2005, 5);
    let (funds, income, expense) =
        (vanilla.sim.get_total_funds(), vanilla.sim.total_monthly_income(), vanilla.sim.total_monthly_expense());
    assert_eq!(funds, 12_500, "the vanilla month: 500 of ordinance income");

    let e = Env::new();
    e.sim.post_ledger("housing", &levy("housing_levy", 1200)).expect("a balanced levy is taken");
    e.run(2005, 5);
    assert_eq!(e.sim.get_total_funds(), funds + 1200);
    assert_eq!(e.sim.total_funds_copy(), funds + 1200);
    assert_eq!((e.sim.total_monthly_income(), e.sim.total_monthly_expense()), (income + 1200, expense));
    assert_eq!(e.sim.ytd_income(), income + 1200);
    assert_eq!(e.sim.ledger_lines(), [line("housing", "housing_levy", 1200)]);

    e.run(2005, 6);
    assert_eq!(e.sim.get_total_funds(), funds + 1200 + 500, "the levy is applied once");
    assert_eq!(e.sim.ledger_lines(), [line("housing", "housing_levy", 1200)]);
}

/// Behaviour: a fee the city pays (city side -300) is an expense of 300, not a negative income; the funds drop by
/// it and its line holds -300.
#[test]
fn a_fee_the_city_pays_is_an_expense() {
    let e = Env::new();
    e.sim.post_ledger("heating", &levy("plant_fee", -300)).expect("a balanced fee is taken");
    e.run(2005, 5);
    assert_eq!(e.sim.get_total_funds(), 12_000 + 500 - 300);
    assert_eq!((e.sim.total_monthly_income(), e.sim.total_monthly_expense()), (500, 300));
    assert_eq!(e.sim.ledger_lines(), [line("heating", "plant_fee", -300)]);
}

/// Behaviour: lines are kept per (mod, line): two mods posting to the same line key get a line each, and one mod's
/// two posts to its line add up. The lines read back by mod then line.
/// Why: 6.1d: a mod's ledger never mixes with another's.
#[test]
fn lines_are_namespaced_per_mod_and_line() {
    let e = Env::new();
    e.sim.post_ledger("zeta", &levy("levy", 100)).unwrap();
    e.sim.post_ledger("alpha", &levy("levy", 40)).unwrap();
    e.sim.post_ledger("alpha", &levy("levy", 2)).unwrap();
    e.sim.post_ledger("alpha", &levy("fee", -7)).unwrap();
    e.run(2005, 5);
    assert_eq!(e.sim.ledger_lines(), [line("alpha", "fee", -7), line("alpha", "levy", 42), line("zeta", "levy", 100)]);
    assert_eq!(e.sim.get_total_funds(), 12_000 + 500 + 142 - 7);
}

/// Behaviour: an unbalanced transaction is refused by the simulator too, and the month then runs as vanilla.
/// Why: the host checks the transaction once more where the money moves; it does not rely on the runtime.
#[test]
fn an_unbalanced_transaction_never_reaches_the_month() {
    let e = Env::new();
    let mut tx = levy("levy", 1200);
    tx.entries[1].amount = -1000;
    assert_eq!(e.sim.post_ledger("m", &tx), Err(avenue_mod_api::ledger::UNBALANCED.to_owned()));
    e.run(2005, 5);
    assert_eq!(e.sim.get_total_funds(), 12_500);
    assert!(e.sim.ledger_lines().is_empty());
    assert_eq!(e.sim.ledger_record(), None);
}

/// Behaviour: the December pass (run on January 1st) applies the waiting levy and then clears the year to date
/// with the budget's own year totals.
#[test]
fn the_year_to_date_is_cleared_at_the_turn_of_the_year() {
    let e = Env::new();
    e.sim.post_ledger("m", &levy("levy", 10)).unwrap();
    e.run(2006, 1);
    assert_eq!(e.sim.get_total_funds(), 12_510);
    assert!(e.sim.ledger_lines().is_empty());
    assert_eq!(e.sim.ytd_income(), 0);
}

/// Behaviour: the `avenue.ledger` record of a ledger with a year to date and a waiting transaction, stashed for the
/// next save read, comes back in the simulator that save reads: same lines, and the waiting transaction is applied
/// at its next monthly pass. A save read without a stashed record has an empty ledger, and a simulator no mod
/// posted to has no record at all.
/// Why: 6.1d: the year to date survives a save and reload, and a vanilla save never gains the record.
#[test]
fn the_ledger_round_trips_through_its_record() {
    let e = Env::new();
    assert_eq!(e.sim.ledger_record(), None, "nothing posted, no record");
    e.sim.post_ledger("housing", &levy("housing_levy", 1200)).unwrap();
    e.run(2005, 5);
    e.sim.post_ledger("housing", &levy("housing_levy", 300)).unwrap();
    let record = e.sim.ledger_record().expect("a ledger with lines has a record");

    let key = (0xe990_be01, 0, 1);
    let seg = RamSegment::new();
    assert!(seg.write(&*e.sim, key.0, key.1, key.2));
    let loaded = Env::new();
    stash_ledger_record(Some(record.clone()));
    assert!(seg.read(&*loaded.sim, key.0, key.1, key.2));
    assert_eq!(*loaded.sim.ledger.borrow(), *e.sim.ledger.borrow());
    assert_eq!(loaded.sim.ledger_record(), Some(record));
    loaded.run(2005, 6);
    assert_eq!(loaded.sim.ledger_lines(), [line("housing", "housing_levy", 1500)]);

    let vanilla = Env::new();
    vanilla.sim.post_ledger("stale", &levy("l", 1)).unwrap();
    stash_ledger_record(None);
    assert!(seg.read(&*vanilla.sim, key.0, key.1, key.2));
    assert_eq!(vanilla.sim.ledger_record(), None, "a save without the record reads an empty ledger");
}

/// Behaviour: a damaged record (wrong version, cut short, trailing bytes) restores an empty ledger.
#[test]
fn a_damaged_record_restores_an_empty_ledger() {
    let e = Env::new();
    e.sim.post_ledger("m", &levy("l", 5)).unwrap();
    let record = e.sim.ledger_record().unwrap();
    for bad in [vec![9u8], record[..record.len() - 1].to_vec(), [record.as_slice(), &[0]].concat(), Vec::new()] {
        let target = Env::new();
        target.sim.post_ledger("x", &levy("y", 1)).unwrap();
        target.sim.restore_ledger(Some(&bad));
        assert_eq!(*target.sim.ledger.borrow(), ModLedger::default(), "{bad:?}");
    }
}

/// Behaviour: the ledger applies the same in a deterministic run as in live play: two identical cities, one run
/// under the deterministic clock, end with the same funds and lines.
/// Why: 6.1d: the ledger is authoritative city state, never a live-only effect.
#[test]
fn deterministic_and_live_play_apply_the_same() {
    let run = |deterministic: bool| {
        let _clock = framework::clock::deterministic_on_this_thread(deterministic);
        let e = Env::new();
        e.sim.post_ledger("m", &levy("l", 77)).unwrap();
        e.run(2005, 5);
        (e.sim.get_total_funds(), e.sim.ledger_lines())
    };
    let live = run(false);
    assert_eq!(live, (12_000 + 500 + 77, vec![line("m", "l", 77)]));
    assert_eq!(run(true), live);
}
