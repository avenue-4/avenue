//! `BudgetRecalculating` from the monthly budget: a mod hears it once per month before the department lines are
//! recalculated, so a line it edits counts in that month's expense; with no listener nothing is called and the month
//! is the original's. Native mods are installed on the site; the calls are counted by the runtime itself.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use super::tests_compute_tax::{LandValue, Lots};
use super::*;
use crate::safe_list::SafeList;
use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline};
use av_testkit::api::{
    FakeHistoryWarehouseInterface, FakeNeighborsSimulatorInterface, FakeOrdinanceSimulatorInterface,
};
use av_testkit::{FakeSimulator, World};
use avenue_mod_api::{
    API, BudgetRecalculatingEvent, CellXZ, Command, Date, EconomyCommand, Hook, Hooks, Money, MonthEvent, NativeMod,
    ObjRef, Registrar, SimHost, ZoneType,
};

/// The site's session lives on the test's thread, but whether a hook is wanted is process-wide: the tests of this
/// module take turns.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// The department and line the tests edit, and the full expense the mod gives the line.
const DEPARTMENT: u32 = 3;
const ITEM: u32 = 1;
const MOD_EXPENSE: i64 = 2000;

/// No ordinance income or expense.
struct Ordinances;
impl Object for Ordinances {}
impl FakeOrdinanceSimulatorInterface for Ordinances {
    fn get_ordinance_monthly_income(&self) -> i64 {
        0
    }
    fn get_ordinance_monthly_expense(&self) -> i64 {
        0
    }
}

/// No neighbour deal.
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

/// Drops the recorded histories.
struct History;
impl Object for History {}
impl FakeHistoryWarehouseInterface for History {
    fn record_history_data(&self, _history_key: u32, _recorded_value: i32) {}
}

/// Raises the line's full expense to [`MOD_EXPENSE`] whenever the budget is about to be recalculated, and logs the
/// event's department and month.
#[derive(Default)]
struct Raiser;

impl Hooks for Raiser {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::BudgetRecalculating);
    }
    fn budget_recalculating(&self, host: &mut dyn SimHost, e: &mut BudgetRecalculatingEvent) {
        host.log(&format!("department {:?} {}/{}", e.department, e.date.month, e.date.year));
        host.command(Command::Economy(EconomyCommand::SetLineItemFullExpenses {
            department: DEPARTMENT,
            item: ITEM,
            amount: Money(MOD_EXPENSE),
        }));
    }
}

/// Listens to the month only.
#[derive(Default)]
struct Idle;

impl Hooks for Idle {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }
    fn month(&self, _host: &mut dyn SimHost, _e: &mut MonthEvent) {}
}

/// The game side of the session: a line edit lands on the budget as the city adapter lands it (the line's full
/// expense, then the department's lines recalculated).
struct Game {
    budget: Rc<BudgetSimulator>,
}

impl WorldView for Game {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(self.budget.get_total_funds())
    }
    fn residential_population(&self) -> u32 {
        0
    }
    fn city_cells(&self) -> (u32, u32) {
        (64, 64)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, _object: ObjRef) -> Option<u64> {
        None
    }
    fn apply_command(&self, _owner: &str, command: &Command) -> Result<(), String> {
        let Command::Economy(EconomyCommand::SetLineItemFullExpenses { department, item, amount }) = command else {
            return Err("unsupported".to_owned());
        };
        let d = self.budget.get_department_budget(*department).ok_or("no department")?;
        let line = d.get_line_item(*item).ok_or("no line")?;
        line.set_full_expenses(amount.0);
        d.recalculate_all_line_item_current_expenses();
        Ok(())
    }
}

/// A budget with one department line of full expense 1000 at full funding, funds 12000, and the world around it.
struct Env {
    _w: World,
    budget: Rc<BudgetSimulator>,
    clock: Rc<FakeSimulator>,
}

impl Env {
    fn new() -> Env {
        let budget = BudgetSimulator::new();
        let clock = FakeSimulator::new().rc();
        let w = World::builder()
            .bus()
            .budget_sim(budget.clone())
            .simulator(clock.clone())
            .ordinance_sim(Rc::new(Ordinances))
            .neighbors_sim(Rc::new(Neighbors))
            .history_warehouse(Rc::new(History))
            .lot_manager(Rc::new(Lots(SafeList::new())))
            .land_value_sim(Rc::new(LandValue))
            .build();
        *budget.ms2.borrow_mut() = Some(w.ms2());
        *budget.ordinance_sim.borrow_mut() = Some(Rc::new(Ordinances));
        budget.set_min_allowable_funds(-100_000);
        let dept = budget.create_department_budget(DEPARTMENT, 8).expect("a department");
        let line = dept.create_line_item(ITEM, false).expect("a line");
        line.set_full_expenses(1000);
        dept.set_funding_percentage(&Percentage(1.0), 0);
        budget.set_total_funds(12_000);
        budget.set_total_funds_copy(12_000);
        Env { _w: w, budget, clock }
    }

    /// The month-end budget of May 2005.
    fn run_may(&self) {
        self.clock.year.set(2005);
        self.clock.month.set(5);
        self.budget.do_monthly_simulation();
    }

    /// The month's (expense, funds after it).
    fn outcome(&self) -> (i64, i64) {
        (self.budget.total_monthly_expense(), self.budget.get_total_funds())
    }
}

/// An installed site session; dropping it uninstalls the session and lets the next test in.
struct Installed {
    _turn: MutexGuard<'static, ()>,
    _dir: tempfile::TempDir,
}

impl Drop for Installed {
    fn drop(&mut self) {
        av_mods::site::uninstall();
    }
}

/// The entry of a native mod of type `H`.
fn entry<H: Hooks + Default + 'static>() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(H::default()) } }
}

/// A native mod `id` that may edit the budget, whose hooks are `H`.
fn linked<H: Hooks + Default + 'static>(id: &str) -> Linked {
    let text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"native\"\ncapabilities = \
         [\"sim-write\"]\n[native]\nbuild = \"test\"\n"
    );
    Linked { manifest: Box::leak(text.into_boxed_str()), entry: entry::<H>, locales: &[] }
}

/// Loads the mod `id` of hooks `H`, on and trusted, and installs it on this thread's site with `budget` as the game.
fn install<H: Hooks + Default + 'static>(id: &str, budget: &Rc<BudgetSimulator>) -> Installed {
    let turn = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    av_mods::site::uninstall();
    let dir = tempfile::tempdir().expect("a temp folder");
    let mods = load(dir.path(), linked::<H>(id), id);
    av_mods::site::install(av_mods::site::Session { mods, world: Box::new(Game { budget: budget.clone() }) });
    Installed { _turn: turn, _dir: dir }
}

fn load(dir: &Path, linked: Linked, id: &str) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new(id).expect("a valid id"), true);
    choices.set_trusted(format!("{id}@1.0.0"), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    let mods = Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![linked],
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    });
    assert!(mods.is_running(id), "{id}: {:?}", mods.problems());
    mods
}

/// The calls the mod `id` has run so far, and its log.
fn calls_and_log(id: &str) -> (u64, Vec<String>) {
    av_mods::site::with_mods(|mods| {
        let calls = mods.stats(id).expect("loaded").calls;
        (calls, mods.log_lines(id).iter().map(|l| (*l).to_owned()).collect())
    })
    .expect("a session is installed")
}

/// Behaviour: the monthly budget asks the mods once, for the monthly pass (no department), before it recalculates
/// the department lines: the line the mod raises to 2000 is charged at 2000 in that same month, not at the 1000 it
/// had. Why: a mod that adjusts a line in `BudgetRecalculating` must see it in the recalculation that follows.
#[test]
fn the_monthly_budget_asks_the_mods_before_recalculating() {
    let env = Env::new();
    let _site = install::<Raiser>("raiser", &env.budget);
    env.run_may();
    assert_eq!(env.outcome(), (MOD_EXPENSE, 12_000 - MOD_EXPENSE));
    let (calls, log) = calls_and_log("raiser");
    assert_eq!(calls, 1, "one call per monthly pass");
    assert!(log.last().is_some_and(|l| l.ends_with("department None 5/2005")), "{log:?}");
}

/// Behaviour: with a running mod that does not listen to `BudgetRecalculating`, the monthly budget calls no mod and
/// its month is the same as with no mod at all. Why: a run where nobody listens must stay the original game.
#[test]
fn no_budget_hook_without_a_listener() {
    let plain = Env::new();
    plain.run_may();
    assert_eq!(plain.outcome(), (1000, 11_000));
    let env = Env::new();
    let _site = install::<Idle>("idle", &env.budget);
    env.run_may();
    assert_eq!(env.outcome(), plain.outcome());
    assert_eq!(calls_and_log("idle").0, 0);
}

/// Behaviour: the player's edit of a department's funding asks the mods once, naming the department, before the
/// department's lines are recalculated for the new funding: the line the mod raises to 2000 shows at 1000 at 50%
/// (not at the 500 its old full expense gives), and the monthly pass that follows still asks once more, with no
/// department. An edit that changes nothing asks nobody. Why: a mod that adjusts a line in `BudgetRecalculating` must
/// see it in the actual line the budget window shows right after the edit, not only at the month's end.
#[test]
fn a_department_edit_asks_the_mods_once_before_its_lines_are_recalculated() {
    let env = Env::new();
    let _site = install::<Raiser>("raiser", &env.budget);
    env.clock.year.set(2005);
    env.clock.month.set(4);
    let department = env.budget.get_department_budget(DEPARTMENT).expect("the department");
    department.set_funding_percentage(&Percentage(0.5), 0);
    let line = department.get_line_item(ITEM).expect("the line");
    assert_eq!(line.get_current_expenses(), MOD_EXPENSE / 2, "the mod's line counts at the new funding");
    let (calls, log) = calls_and_log("raiser");
    assert_eq!(calls, 1, "one call per edit");
    assert!(log.last().is_some_and(|l| l.ends_with(&format!("department Some({DEPARTMENT}) 4/2005"))), "{log:?}");

    department.set_funding_percentage(&Percentage(0.5), 0);
    assert_eq!(calls_and_log("raiser").0, 1, "an edit that changes nothing asks nobody");
    env.run_may();
    assert_eq!(calls_and_log("raiser").0, 2, "the monthly pass still asks once");
}

/// Behaviour: with no listener, a department edit gives the original's line (full 1000 at 50% is 500) and calls no
/// mod. Why: a run where nobody listens must stay the original game.
#[test]
fn a_department_edit_without_a_listener_is_the_original() {
    let env = Env::new();
    let _site = install::<Idle>("idle", &env.budget);
    let department = env.budget.get_department_budget(DEPARTMENT).expect("the department");
    department.set_funding_percentage(&Percentage(0.5), 0);
    assert_eq!(department.get_line_item(ITEM).expect("the line").get_current_expenses(), 500);
    assert_eq!(calls_and_log("idle").0, 0);
}
