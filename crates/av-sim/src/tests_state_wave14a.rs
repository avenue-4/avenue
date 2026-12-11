//! Plain-data state of the simulators converted in Lot 3 wave 14A: the state structs must be
//! `Send + Sync`, start at the values the constructors always used, and round-trip through the
//! generated accessors.

use crate::crime_simulator::{CrimeSimulator, CrimeSimulatorState};
use crate::department_budget::{DepartmentBudget, DepartmentBudgetState, LineItem, LineItemState};
use crate::flammability_simulator::{FlammabilitySimulator, FlammabilitySimulatorState};
use crate::land_value_simulator::{LandValueSimulator, LandValueSimulatorState};
use crate::landfill_developer::{LandfillDeveloper, LandfillDeveloperState};
use crate::ordinance_simple::{OrdinanceSimple, OrdinanceSimpleState};
use crate::port_developer::{PortDeveloperImpl, PortDeveloperState};
use crate::protection_simulator::{ProtectionSimulator, ProtectionSimulatorState};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn every_state_struct_is_send_and_sync() {
    assert_send_sync::<CrimeSimulatorState>();
    assert_send_sync::<DepartmentBudgetState>();
    assert_send_sync::<LineItemState>();
    assert_send_sync::<FlammabilitySimulatorState>();
    assert_send_sync::<LandValueSimulatorState>();
    assert_send_sync::<LandfillDeveloperState>();
    assert_send_sync::<OrdinanceSimpleState>();
    assert_send_sync::<PortDeveloperState>();
    assert_send_sync::<ProtectionSimulatorState>();
}

#[test]
fn crime_simulator_starts_with_the_documented_defaults() {
    let c = CrimeSimulator::new();
    assert_eq!(c.idle_state(), 6);
    assert_eq!(c.crime_factor(), 1.0);
    assert_eq!(c.decay(), 0.5);
    assert_eq!(c.unjailed_factor(), 1.0);
    assert!(!c.initialized() && !c.loaded_from_save());
    c.put_hotspot_x(7);
    assert_eq!(c.st.borrow().hotspot_x, 7);
}

#[test]
fn department_budget_starts_fully_funded() {
    let d = DepartmentBudget::new();
    assert_eq!(d.funding_percentage(), 1.0);
    assert_eq!(d.max_allowed_funding_percentage(), 1.0);
    assert!(!d.initialized() && !d.is_fixed_funding());
    d.put_total_spending(-5);
    assert_eq!(d.total_spending(), -5);
    let item = LineItem::new();
    item.put_income(9);
    assert_eq!(item.st.borrow().income, 9);
}

#[test]
fn state_accessors_round_trip_for_the_other_simulators() {
    let f = FlammabilitySimulator::new();
    f.put_sum(3);
    assert_eq!(f.st.borrow().sum, 3);
    let l = LandValueSimulator::new();
    l.put_average_land_value(42);
    assert_eq!(l.st.borrow().average_land_value, 42);
    let fill = LandfillDeveloper::new();
    fill.put_used_capacity(11);
    assert_eq!(fill.st.borrow().used_capacity, 11);
    let o = OrdinanceSimple::new();
    o.put_on(true);
    assert!(o.st.borrow().on);
    let p = PortDeveloperImpl::new();
    p.put_zone_type(11);
    assert_eq!(p.st.borrow().zone_type, 11);
    let pr = ProtectionSimulator::new();
    pr.put_value_ec(5);
    assert_eq!(pr.st.borrow().value_ec, 5);
}
