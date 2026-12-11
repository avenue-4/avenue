//! Behaviour of the legalized gambling ordinance: its constant income, and what repealing it does
//! to the casinos, the casino's conditional building status and the casino placement tool.
use super::*;
use crate::safe_list::{LotElement, SafeList};
use av_testkit::World;
use av_testkit::api::{
    FakeCivicBuildingSimulatorInterface, FakeDemolitionInterface, FakeLotInterface, FakeLotManager,
    FakeResidentialSimulatorInterface, FakeView3DWinInterface, FakeViewInputControlInterface,
};
use framework::libcxx::ByAddress;
use std::cell::RefCell;

/// A lot with a fixed building type.
struct Lot(u32);
impl framework::Object for Lot {}
impl FakeLotInterface for Lot {
    fn get_building_type(&self, _use_configuration: bool) -> i32 {
        self.0.cast_signed()
    }
}

/// The lot manager: its lots in a safe list, and how many iterators are still registered.
struct Lots {
    list: SafeList<LotElement>,
}
impl framework::Object for Lots {}
impl FakeLotManager for Lots {
    fn get_safe_lot_iterator(&self) -> Rc<SafeListIterator> {
        self.list.get_iterator()
    }
}

/// One `DemolishLots` call: the first-pass flag, the lots, the privilege, the flags and the water flag.
type DemolishCall = (bool, Vec<*const ()>, u64, u32, bool);

#[derive(Default)]
struct Demolition {
    calls: RefCell<Vec<DemolishCall>>,
}
impl framework::Object for Demolition {}
impl FakeDemolitionInterface for Demolition {
    fn demolish_lots(
        &self,
        first_pass: bool,
        lots: &[Rc<dyn LotInterface>],
        privilege: Demolition_PrivilegeType,
        flags: u32,
        allow_water: bool,
        _filter: Option<&Rc<dyn OccupantFilterInterface>>,
        _cost: Option<&mut i64>,
        _out: Option<&mut std::collections::BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>>,
    ) -> bool {
        let addrs = lots.iter().map(|l| Rc::as_ptr(l).cast::<()>()).collect();
        self.calls.borrow_mut().push((first_pass, addrs, privilege.0, flags, allow_water));
        true
    }
}

/// The civic simulator: an optional stored casino status and the updates it receives.
#[derive(Default)]
struct Civic {
    status: RefCell<Option<CivicBuildingSimulator_ConditionalBuildingStatus>>,
    updates: RefCell<Vec<(u32, u8, u16, String)>>,
}
impl framework::Object for Civic {}
impl FakeCivicBuildingSimulatorInterface for Civic {
    fn get_conditional_building_status(&self, key: u32) -> Option<CivicBuildingSimulator_ConditionalBuildingStatus> {
        if key != CASINO_BUILDING_TYPE {
            return None;
        }
        self.status.borrow().as_ref().map(|s| CivicBuildingSimulator_ConditionalBuildingStatus {
            category: s.category,
            _pad1: s._pad1,
            value_u16_2: s.value_u16_2,
            _pad2: s._pad2,
            name: EngineString::from_str(s.name.as_str()),
        })
    }
    fn update_conditional_building_status(&self, key: u32, status: &CivicBuildingSimulator_ConditionalBuildingStatus) {
        self.updates.borrow_mut().push((key, status.category, status.value_u16_2, status.name.as_str().to_string()));
    }
}

struct Control(u32);
impl framework::Object for Control {}
impl FakeViewInputControlInterface for Control {
    fn get_id(&self) -> u32 {
        self.0
    }
}

/// The 3D view: an optional current input control and the removals asked of it.
#[derive(Default)]
struct View {
    control: RefCell<Option<Rc<Control>>>,
    removed: RefCell<Vec<bool>>,
}
impl framework::Object for View {}
impl FakeView3DWinInterface for View {
    fn get_current_view_input_control(&self) -> Option<Rc<dyn ViewInputControlInterface>> {
        self.control.borrow().clone().map(|c| c as Rc<dyn ViewInputControlInterface>)
    }
    fn remove_current_view_input_control(&self, keep: bool) -> bool {
        self.removed.borrow_mut().push(keep);
        true
    }
}

struct Population(i32);
impl framework::Object for Population {}
impl FakeResidentialSimulatorInterface for Population {
    fn get_population(&self) -> i32 {
        self.0
    }
}

struct Rig {
    _w: World,
    lots: Rc<Lots>,
    lot_handles: Vec<Rc<dyn LotInterface>>,
    demolition: Rc<Demolition>,
    civic: Rc<Civic>,
    view: Rc<View>,
}

/// A world with a lot manager holding lots of the given building types, a demolition utility, a
/// civic simulator and a 3D view.
fn rig(types: &[u32]) -> Rig {
    let list = SafeList::new();
    let mut lot_handles = Vec::new();
    for &t in types {
        let l: Rc<dyn LotInterface> = Rc::new(Lot(t));
        list.push_back_node(ByAddress(l.clone()));
        lot_handles.push(l);
    }
    let lots = Rc::new(Lots { list });
    let demolition = Rc::new(Demolition::default());
    let civic = Rc::new(Civic::default());
    let view = Rc::new(View::default());
    let w = World::builder()
        .no_resources()
        .lot_manager(lots.clone())
        .demolition(demolition.clone())
        .civic_building_sim(civic.clone())
        .view3d(view.clone())
        .build();
    Rig { _w: w, lots, lot_handles, demolition, civic, view }
}

/// An ordinance that is on, with the given retracment income and adjusted income.
fn enacted(retracment: i64, adjusted: i64) -> Rc<OrdinanceLegalizeGambling> {
    let o = OrdinanceLegalizeGambling::new();
    o.base.put_available(true);
    o.base.put_on(true);
    o.base.put_retracment_income(retracment);
    o.base.put_monthly_adjusted_income(adjusted);
    o
}

fn addr(l: &Rc<dyn LotInterface>) -> *const () {
    Rc::as_ptr(l).cast::<()>()
}

/// Behaviour: the ordinance reports its own class id.
/// Why: the original's `GetCLSID` returns 0xa0d07129, the id a version-1 save also uses to mark the income ordinance.
#[test]
fn class_id_is_the_gambling_id() {
    let o = OrdinanceLegalizeGambling::new();
    assert_eq!(Serializable::get_gzclsid(&*o), CLSID_ORDINANCE_LEGALIZE_GAMBLING);
    assert_eq!(CLSID_ORDINANCE_LEGALIZE_GAMBLING, 0xa0d0_7129);
}

/// Behaviour: the monthly income is the constant alone, whatever the population and factor.
/// Why: the original overrides `GetCurrentMonthlyIncome` with `GetMonthlyConstantIncome`, so casinos pay a flat amount.
#[test]
fn monthly_income_is_the_constant_only() {
    let _w = World::builder().no_resources().residential_sim(Rc::new(Population(250_000))).build();
    let o = OrdinanceLegalizeGambling::new();
    o.base.put_monthly_constant_income(1_500);
    o.base.put_monthly_income_factor(3.0);
    assert_eq!(Ordinance::get_current_monthly_income(&*o), 1_500);
    o.base.put_monthly_constant_income(-42);
    assert_eq!(Ordinance::get_current_monthly_income(&*o), -42);
}

/// Behaviour: a month of simulation stores the constant income as the adjusted income.
/// Why: the base `Simulate` reads the income through the overridden virtual.
#[test]
fn simulate_stores_the_constant_income() {
    let o = OrdinanceLegalizeGambling::new();
    o.base.put_monthly_constant_income(800);
    o.base.put_monthly_adjusted_income(-5);
    assert!(Ordinance::simulate(&*o));
    assert_eq!(Ordinance::get_monthly_adjusted_income(&*o), 800);
}

/// Behaviour: enacting the ordinance only adds the enactment income; no lot is looked at.
/// Why: the original returns the base result at once when the new state is on.
#[test]
fn enacting_touches_no_casino() {
    let r = rig(&[CASINO_BUILDING_TYPE]);
    let o = OrdinanceLegalizeGambling::new();
    o.base.put_enactment_income(-2_000);
    assert!(Ordinance::set_on(&*o, true));
    assert_eq!(Ordinance::get_monthly_adjusted_income(&*o), 2_000);
    assert!(o.base.on());
    assert!(r.demolition.calls.borrow().is_empty());
    assert!(r.civic.updates.borrow().is_empty());
    assert!(r.view.removed.borrow().is_empty());
}

/// Behaviour: repealing with no lot manager only charges the retracment income.
/// Why: the original returns early when `SL::spLotManager` is null, before the demolition, civic and view steps.
#[test]
fn repealing_without_a_lot_manager_only_charges() {
    let _w = World::builder().no_resources().build();
    let o = enacted(-700, 1_000);
    assert!(Ordinance::set_on(&*o, false));
    assert_eq!(Ordinance::get_monthly_adjusted_income(&*o), 300);
    assert!(!o.base.on());
}

/// Behaviour: repealing demolishes exactly the casino lots, in list order, with one first-pass call using privilege 0, flags 1 and no water.
/// Why: the original collects every lot whose building type is 0x033a0000 and passes the list to `DemolishLots(true, list, 0, 1, false)`.
#[test]
fn repealing_demolishes_only_the_casinos() {
    let r = rig(&[0x1000, CASINO_BUILDING_TYPE, 0x033a_0001, CASINO_BUILDING_TYPE, 0]);
    *r.view.control.borrow_mut() = Some(Rc::new(Control(1)));
    let o = enacted(100, 0);
    assert!(Ordinance::set_on(&*o, false));
    let calls = r.demolition.calls.borrow();
    assert_eq!(calls.len(), 1);
    let (first, lots, privilege, flags, water) = &calls[0];
    assert!(*first);
    assert_eq!(*lots, vec![addr(&r.lot_handles[1]), addr(&r.lot_handles[3])]);
    assert_eq!((*privilege, *flags, *water), (0, 1, false));
    assert_eq!(Ordinance::get_monthly_adjusted_income(&*o), -100);
}

/// Behaviour: a city without casinos asks for no demolition at all.
/// Why: the original only calls `DemolishLots` when the collected list is not empty.
#[test]
fn repealing_without_casinos_demolishes_nothing() {
    let r = rig(&[0x1000, 0x2000]);
    let o = enacted(0, 0);
    assert!(Ordinance::set_on(&*o, false));
    assert!(r.demolition.calls.borrow().is_empty());
}

/// Behaviour: the lot iterator is released after the scan.
/// Why: the original releases its safe-list iterator before demolishing, so the list keeps no stale iterator.
#[test]
fn repealing_releases_the_lot_iterator() {
    let r = rig(&[CASINO_BUILDING_TYPE]);
    let o = enacted(0, 0);
    assert!(Ordinance::set_on(&*o, false));
    assert!(r.lots.list.iterators.borrow().is_empty());
}

/// Behaviour: repealing marks the casino's conditional building status with category 1, keeping its value and name.
/// Why: the original copies the status, sets its first byte to 1 and passes it to `UpdateConditionalBuildingStatus`.
#[test]
fn repealing_marks_the_casino_status() {
    let r = rig(&[]);
    *r.civic.status.borrow_mut() = Some(CivicBuildingSimulator_ConditionalBuildingStatus {
        category: 0,
        _pad1: 0,
        value_u16_2: 0x1234,
        _pad2: 0,
        name: EngineString::from_str("Casino"),
    });
    let o = enacted(0, 0);
    assert!(Ordinance::set_on(&*o, false));
    let updates = r.civic.updates.borrow();
    assert_eq!(*updates, vec![(CASINO_BUILDING_TYPE, 1, 0x1234, "Casino".to_string())]);
}

/// Behaviour: with no casino status stored, nothing is updated.
/// Why: the original only updates when the lookup returns a status.
#[test]
fn repealing_without_a_casino_status_updates_nothing() {
    let r = rig(&[]);
    let o = enacted(0, 0);
    assert!(Ordinance::set_on(&*o, false));
    assert!(r.civic.updates.borrow().is_empty());
}

/// Behaviour: when the casino placement tool is the current view control, repealing removes it (without keeping it); any other control stays.
/// Why: the original compares the current control's id with 0x88f154fb and calls `RemoveCurrentViewInputControl(false)`.
#[test]
fn repealing_leaves_the_casino_tool() {
    for (control, removed) in
        [(Some(CASINO_VIEW_INPUT_CONTROL_ID), vec![false]), (Some(0x1234), vec![]), (None, vec![])]
    {
        let r = rig(&[]);
        *r.view.control.borrow_mut() = control.map(|id| Rc::new(Control(id)));
        let o = enacted(0, 0);
        assert!(Ordinance::set_on(&*o, false));
        assert_eq!(*r.view.removed.borrow(), removed, "{control:x?}");
    }
}

/// Behaviour: asking to repeal an ordinance that is already off charges nothing again but still clears the casinos.
/// Why: the base `SetOn` returns early, yet the subclass only skips the sweep when the request is "on".
#[test]
fn repeated_repeal_still_sweeps_the_casinos() {
    let r = rig(&[CASINO_BUILDING_TYPE]);
    let o = OrdinanceLegalizeGambling::new();
    o.base.put_retracment_income(500);
    o.base.put_monthly_adjusted_income(10);
    assert!(Ordinance::set_on(&*o, false));
    assert_eq!(Ordinance::get_monthly_adjusted_income(&*o), 10);
    assert_eq!(r.demolition.calls.borrow().len(), 1);
}
