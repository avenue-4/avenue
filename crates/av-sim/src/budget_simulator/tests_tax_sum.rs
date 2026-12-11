//! The total tax income and the per-type incomes round at different points, so they need not add up.
use super::tests_compute_tax::{LandValue, Lot, Lots};
use super::*;
use crate::safe_list::SafeList;
use av_testkit::{FakeCity, World, original};
use framework::libcxx::ByAddress;

/// Two lots of different tax types (types 0 and 8), each paying 60 * 12 / 1200 = 0.6 a month.
/// The total adds the unrounded lot taxes and truncates once (1.2 gives 1), while the income of one
/// type is truncated on its own (0.6 gives 0), so the types add up to 0.
#[test]
fn total_tax_income_truncates_once_and_each_type_truncates_alone() {
    let fact = original!(
        "cSC4BudgetSimulator::ComputeTax / GetTaxIncome",
        "taxIncome is the truncated sum of the unrounded lot taxes; GetTaxIncome(type) truncates that type alone"
    );
    let list = SafeList::new();
    for purpose in [1, 5] {
        list.push_back_node(ByAddress(Rc::new(Lot { purpose, wealth: 1 }) as Rc<dyn LotInterface>));
    }
    let _w = World::builder().lot_manager(Rc::new(Lots(list))).land_value_sim(Rc::new(LandValue)).build();
    let b = BudgetSimulator::new();
    *b.city.borrow_mut() = Some(Rc::new(FakeCity::new()) as Rc<dyn CityInterface>);
    b.st.borrow_mut().vector_858 = vec![1.0];
    b.st.borrow_mut().tax_multipliers = vec![1.0];
    for ty in 0..12 {
        BudgetSimulatorInterface::set_tax_rate(&*b, ty, 12.0);
    }
    let total = b.compute_tax();
    let by_type: Vec<i64> = (0..12).map(|ty| BudgetSimulatorInterface::get_tax_income_by_type(&*b, ty)).collect();
    assert_eq!(total, 1, "{fact}");
    assert_eq!(by_type.iter().sum::<i64>(), 0, "{fact}: {by_type:?}");
}
