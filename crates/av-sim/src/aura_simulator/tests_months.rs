//! Three monthly cycles of the aura simulator end to end, driven the way the game drives them: the
//! monthly message starts a cycle and each daily message runs one state. Expected values worked
//! out by hand from the original's `AuraSimulator::DoIdle`, `ComputeTaxRateChangeEffect`,
//! `UpdateAuraGrid` and `DoMessage`.

use super::tests_support::*;
use super::*;
use av_testkit::api::{
    FakeBudgetSimulatorInterface, FakeDepartmentBudgetInterface, FakeHistoryWarehouseInterface,
    FakeOrdinanceSimulatorInterface, FakeResidentialSimulatorInterface, FakeSimulatorInterface,
};
use av_testkit::{Msg, World};
use std::cell::{Cell, RefCell};

/// A virtual clock that does not move on this thread for the guard's life, so the lot pass never
/// runs out of time.
struct FrozenClock;
impl FrozenClock {
    fn install() -> Self {
        framework::clock::uninstall_virtual();
        framework::clock::install_virtual(0);
        FrozenClock
    }
}
impl Drop for FrozenClock {
    fn drop(&mut self) {
        framework::clock::uninstall_virtual();
    }
}

/// Today's day number, moved on by the test.
struct Date(Cell<i32>);
impl Object for Date {}
impl FakeSimulatorInterface for Date {
    fn get_sim_date_number(&self) -> i32 {
        self.0.get()
    }
}

struct Dept;
impl Object for Dept {}
impl FakeDepartmentBudgetInterface for Dept {
    fn get_funding_percentage(&self) -> Percentage {
        Percentage(1.0)
    }
}

/// The R$ tax rate (index 0) is `0`; every other rate is 9. The park department exists.
struct Budget(Cell<f32>);
impl Object for Budget {}
impl FakeBudgetSimulatorInterface for Budget {
    fn get_department_budget(&self, id: u32) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        (id == 0x8a42_60a6).then(|| Rc::new(Dept) as Rc<dyn DepartmentBudgetInterface>)
    }
    fn get_tax_rate(&self, i: i32) -> f32 {
        if i == 0 { self.0.get() } else { 9.0 }
    }
}

/// The ordinances' cumulative aura offset, moved by the test.
struct Ordinances(Cell<i32>);
impl Object for Ordinances {}
impl FakeOrdinanceSimulatorInterface for Ordinances {
    fn get_cumulative_offset(&self, id: u32, _index: u32) -> i32 {
        assert_eq!(id, 0xaa5b_8407);
        self.0.get()
    }
}

/// The three population grids by wealth, handed out with a reference added as the original's
/// `GetPopulationGrids` does.
struct Residents([Rc<dyn SimGridInterface<u16>>; 3]);
impl Object for Residents {}
impl FakeResidentialSimulatorInterface for Residents {
    fn get_population_grids(
        &self,
        a: &mut Option<Rc<dyn SimGridInterface<u16>>>,
        b: &mut Option<Rc<dyn SimGridInterface<u16>>>,
        c: &mut Option<Rc<dyn SimGridInterface<u16>>>,
    ) {
        for g in &self.0 {
            framework::refcount::add_ref(&**g);
        }
        *a = Some(self.0[0].clone());
        *b = Some(self.0[1].clone());
        *c = Some(self.0[2].clone());
    }
}

#[derive(Default)]
struct History(RefCell<Vec<(u32, i32)>>);
impl Object for History {}
impl FakeHistoryWarehouseInterface for History {
    fn record_history_data(&self, key: u32, value: i32) {
        self.0.borrow_mut().push((key, value));
    }
}

/// What one month left behind.
#[derive(Debug, PartialEq)]
struct Month {
    /// The idle states the daily messages ran, in order.
    states: Vec<i32>,
    /// The long-term aura of tracts (0,0), (1,0) and (1,1).
    long_term: (i8, i8, i8),
    /// The transient aura of tract (1,1) after the cycle's decay.
    transient: i8,
    rating: i32,
    /// The lowest and the highest aura and the tract centres where they were found.
    min: (i16, GridPoint<i32>),
    max: (i16, GridPoint<i32>),
}

fn at(x: i32, y: i32) -> GridPoint<i32> {
    GridPoint { x, y }
}

/// Behaviour: on an 8 x 8 cell city with 4-cell tracts, an R$ lot (10 residents) in tract (0,0)
/// and an R$$ lot (30 residents) in tract (1,1), base auras 20 and 30, a transient -10 on (1,1), a
/// tax curve of 10 points per tax point and a blend weight of 0.6, three monthly cycles give:
/// month 1 (rates stored, nothing blended yet): long-term 20 and 30, rating (10*20 + 30*20) / 40 =
/// 20; month 2 (R$ tax 9 -> 10, so R$ base aura 30): (0,0) moves ceil(10 * 0.4) = 4 to 24, rating
/// (240 + 30*26) / 40 = 25; month 3 (same tax, ordinance offset -10): the R$ aura stays 30 because
/// the change is still measured from the first stored rate, (0,0) moves floor(-4 * 0.4) = -2 to 22
/// and (1,1) floor(-10 * 0.4) = -4 to 26, rating (220 + 30*25) / 40 = 24. The transient decays
/// -10, -4, -1, 0; tract (1,0) never has an aura. Each month runs states 1 to 17 once, one per day,
/// and records its rating.
/// Why: the monthly message moves state 0 to 1 and each daily message runs one `DoIdle` step;
/// `ComputeTaxRateChangeEffect` stores a rate only while it is -1 and never updates it; state 14
/// adds the ordinance offset to the tract average and moves an old aura by (new - old) * (1 -
/// 0.6) rounded away from zero; `UpdateAuraGrid` weights long-term + transient by population and
/// records the rating under 0xa5cbf37; state 17 multiplies the transient grid by 0.4 and truncates.
#[test]
fn three_monthly_cycles_blend_the_aura_and_record_the_rating() {
    let _clock = FrozenClock::install();
    set_base_auras(20, 30, 0);
    let lots = Lots::new(vec![
        Lot { pops: vec![(0x1010, 10)], rect: GridRect { x1: 0, y1: 0, x2: 1, y2: 1 }, ..Lot::default() },
        Lot { pops: vec![(0x1020, 30)], rect: GridRect { x1: 4, y1: 4, x2: 4, y2: 4 }, ..Lot::default() },
    ]);
    let pops = [grid::<u16>(4, 8, 0), grid::<u16>(4, 8, 0), grid::<u16>(4, 8, 0)];
    put(&pops[0], 0, 0, 10);
    put(&pops[1], 1, 1, 30);
    let date = Rc::new(Date(Cell::new(100)));
    let budget = Rc::new(Budget(Cell::new(9.0)));
    let ordinances = Rc::new(Ordinances(Cell::new(0)));
    let history = Rc::new(History::default());
    let w = World::builder()
        .bus()
        .simulator(date.clone())
        .budget_sim(budget.clone())
        .ordinance_sim(ordinances.clone())
        .lot_manager(lots)
        .residential_sim(Rc::new(Residents(pops)))
        .history_warehouse(history.clone())
        .build();

    let s = AuraSimulator::new();
    s.set_initialized(true);
    *s.ms2.borrow_mut() = Some(w.ms2());
    *s.aura_grid.borrow_mut() = Some(grid::<i8>(4, 8, 0));
    *s.grid_68.borrow_mut() = Some(grid::<i8>(4, 8, -128));
    *s.transient_aura_grid.borrow_mut() = Some(grid::<i8>(4, 8, 0));
    *s.grid_60.borrow_mut() = Some(grid::<i8>(1, 8, -128));
    *s.grid_78.borrow_mut() = Some(grid::<i8>(4, 8, 0));
    *s.grid_80.borrow_mut() = Some(grid::<i16>(4, 8, 0));
    *s.park_map.borrow_mut() = Some(grid::<i16>(4, 8, 0));
    s.st.borrow_mut().curve_150 = Some(Box::new(curve(&[(0.0, 0.0), (100.0, 0.0)])));
    s.st.borrow_mut().tax_curve = Some(Box::new(curve(&[(-10.0, -100.0), (10.0, 100.0)])));
    s.set_blend_weight(0.6);
    put(&s.transient_aura_grid.borrow().clone().expect("transient grid"), 1, 1, -10);

    let month = || {
        assert!(s.do_message_impl(&Msg::new().message(0x6695_6816)));
        let mut states = Vec::new();
        while s.idle_state() != 0 && states.len() < 40 {
            states.push(s.idle_state());
            date.0.set(date.0.get() + 1);
            assert!(s.do_message_impl(&Msg::new().message(0x6695_6814)), "the cycle keeps up with the days");
        }
        let long_term = s.grid_68.borrow().clone().expect("long-term grid");
        let transient = s.transient_aura_grid.borrow().clone().expect("transient grid");
        Month {
            states,
            long_term: (get(&long_term, 0, 0), get(&long_term, 1, 0), get(&long_term, 1, 1)),
            transient: get(&transient, 1, 1),
            rating: s.mayor_rating(),
            min: (s.min_rating(), s.st.borrow().min_rating_point),
            max: (s.max_rating(), s.st.borrow().max_rating_point),
        }
    };
    let all: Vec<i32> = (1..=17).collect();

    let m1 = month();
    assert_eq!(
        m1,
        Month {
            states: all.clone(),
            long_term: (20, -128, 30),
            transient: -4,
            rating: 20,
            min: (20, at(2, 2)),
            max: (20, at(2, 2)),
        }
    );

    budget.0.set(10.0);
    let m2 = month();
    assert_eq!(
        m2,
        Month {
            states: all.clone(),
            long_term: (24, -128, 30),
            transient: -1,
            rating: 25,
            min: (24, at(2, 2)),
            max: (26, at(6, 6)),
        }
    );

    ordinances.0.set(-10);
    let m3 = month();
    assert_eq!(
        m3,
        Month {
            states: all,
            long_term: (22, -128, 26),
            transient: 0,
            rating: 24,
            min: (22, at(2, 2)),
            max: (25, at(6, 6)),
        }
    );
    assert_eq!(s.st.borrow().tax_rates[0], 9.0, "the first stored rate is kept");
    assert_eq!(*history.0.borrow(), [(0x0a5c_bf37, 20), (0x0a5c_bf37, 25), (0x0a5c_bf37, 24)]);
    assert_eq!(w.sent().iter().filter(|m| m.id == 0x2a09_b21a).count(), 3);
}
