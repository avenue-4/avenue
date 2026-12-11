//! Checks `ComputeTax` over one lot of a given purpose and wealth. A High-Tech purpose (8) once panicked on an 8-row table.
use super::*;
use crate::safe_list::SafeList;
use av_testkit::api::{
    FakeBuildingOccupantInterface, FakeLandValueSimulatorInterface, FakeLotInterface, FakeLotManager,
    FakeOccupantInterface, FakePropertyHolderInterface,
};
use av_testkit::{FakeCity, World, original};
use framework::libcxx::ByAddress;

struct Holder;
impl Object for Holder {}
impl FakePropertyHolderInterface for Holder {
    fn get_property(&self, _id: u32) -> Option<Rc<dyn PropertyInterface>> {
        None
    }
}
struct Occupant;
impl Object for Occupant {}
impl FakeOccupantInterface for Occupant {
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(Rc::new(Holder))
    }
}
struct Building(BuildingProfile);
impl Object for Building {}
impl FakeBuildingOccupantInterface for Building {
    fn as_occupant(&self) -> Rc<dyn OccupantInterface> {
        Rc::new(Occupant)
    }
    fn get_building_profile(&self) -> Rc<BuildingOccupant_BuildingProfile> {
        Rc::new(self.0.clone())
    }
}
/// A livable 2x3 lot at (5, 7) whose building has this purpose and wealth.
pub(super) struct Lot {
    pub(super) purpose: u32,
    pub(super) wealth: u32,
}
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn get_building(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        // The wealth is stored at the base, so the table entry at base minus wealth is entry 0.
        Some(Rc::new(Building(BuildingProfile { purpose: self.purpose, wealth: self.wealth, ..Default::default() })))
    }
    fn is_in_livable_state(&self) -> bool {
        true
    }
    fn get_occupant_wealth(&self) -> BuildingOccupant_WealthType {
        BuildingOccupant_WealthType(self.wealth)
    }
    fn get_size(&self, x: &mut u8, z: &mut u8) {
        (*x, *z) = (2, 3);
    }
    fn get_location(&self, x: &mut i32, z: &mut i32) {
        (*x, *z) = (5, 7);
    }
}
pub(super) struct Lots(pub(super) SafeList<ByAddress<Rc<dyn LotInterface>>>);
impl Object for Lots {}
impl FakeLotManager for Lots {
    fn get_safe_lot_iterator(&self) -> Rc<SafeListIterator_Lot> {
        self.0.get_iterator()
    }
}
/// Land value 255 everywhere.
pub(super) struct LandValue;
impl Object for LandValue {}
impl FakeLandValueSimulatorInterface for LandValue {
    fn get_land_value(&self, _x: i32, _z: i32) -> u8 {
        255
    }
}

/// Runs `ComputeTax` over one lot (purpose, wealth): the all-1.0 table and the curve
/// (0,0)-(255,10) of `new`, land value 255 on a 2x3 lot (v = 3 * (10 * 2) = 60), the table
/// [100], the difficulty multiplier [1] and every rate 12.0. Returns (total, per-type totals).
fn run(purpose: u32, wealth: u32) -> (i64, Vec<i64>) {
    let list = SafeList::new();
    list.push_back_node(ByAddress(Rc::new(Lot { purpose, wealth }) as Rc<dyn LotInterface>));
    let _w = World::builder().lot_manager(Rc::new(Lots(list))).land_value_sim(Rc::new(LandValue)).build();
    let b = BudgetSimulator::new();
    *b.city.borrow_mut() = Some(Rc::new(FakeCity::new()) as Rc<dyn CityInterface>);
    b.st.borrow_mut().vector_858 = vec![100.0];
    b.st.borrow_mut().tax_multipliers = vec![1.0];
    for ty in 0..12 {
        BudgetSimulatorInterface::set_tax_rate(&*b, ty, 12.0);
    }
    let total = b.compute_tax();
    let f70 = b.st.borrow().taxes.iter().map(|e| e.taxable_value).collect();
    (total, f70)
}

/// A High-Tech lot (purpose 8) with wealth 1..3 is taxed as tax type 11, and with wealth 0 it is not taxed.
/// The table has 9 rows, so purpose 8 is a valid row, not past the end. Row 8 is {-1, 11, 11, 11}.
/// Why: High-Tech industry pays the twelfth tax (IH). An 8-row table panicked in every city with a High-Tech lot.
#[test]
fn high_tech_lots_pay_tax_type_11() {
    let fact = original!(
        "cSC4BudgetSimulator::ComputeTax",
        "kTaxTypeByPurposeAndWealth has 9 rows; row 8 (High-Tech) is {-1, 11, 11, 11}"
    );
    for wealth in 1..=3 {
        let (total, f70) = run(8, wealth);
        // f = 1.0 * 60 * 100 = 6000; tax = 6000 * (12 * 1) / 1200 = 60.
        assert_eq!(f70[11], 6000, "{fact} (wealth {wealth})");
        assert_eq!(total, 60, "{fact} (wealth {wealth})");
        assert!(f70[..11].iter().all(|&v| v == 0), "{fact} (wealth {wealth})");
    }
    let (total, f70) = run(8, 0);
    assert_eq!((total, f70.iter().sum::<i64>()), (0, 0), "{fact} (wealth 0: -1, no tax)");
}

/// The 9 rows map purpose and wealth to tax types 0..11, with -1 meaning untaxed.
/// Why: the tax type picks the rate and the budget lines a lot pays into.
#[test]
fn tax_type_rows_match_the_binary() {
    let fact = original!("cSC4BudgetSimulator::ComputeTax", "kTaxTypeByPurposeAndWealth bytes");
    let expected: [[i16; 4]; 9] = [
        [-1, -1, -1, -1],
        [-1, 0, 1, 2],
        [-1, 3, 4, 5],
        [-1, -1, 6, 7],
        [-1, 3, 4, 5],
        [-1, 8, 8, 8],
        [-1, 9, 9, 9],
        [-1, 10, 10, 10],
        [-1, 11, 11, 11],
    ];
    assert_eq!(TAX_TYPE_BY_PURPOSE_AND_WEALTH.len(), expected.len(), "{fact}");
    for (p, row) in TAX_TYPE_BY_PURPOSE_AND_WEALTH.iter().enumerate() {
        assert_eq!(*row, expected[p], "{fact} (purpose {p})");
    }
    let (total, f70) = run(5, 2);
    assert_eq!((total, f70[8]), (60, 6000), "{fact} (agriculture: type 8)");
}
