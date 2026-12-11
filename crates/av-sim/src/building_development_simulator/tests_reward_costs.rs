//! B0389: the reward advice's `building_initial_cost` and `building_monthly_cost` values come from the event subject built from the building profile for the given guid.
//! The initial cost is the building's initial-cost property, and the monthly cost is the sum of its budget item costs.
//! This code previously passed 0 for both, so the popup showed §0.
use super::*;
use av_testkit::{Dat, World};

/// `CV48x48_larger_elementary_school_0385`: the building exemplar (group 0x07bddf1c) of the
/// high-capacity elementary school of the owner's screenshot.
const LARGER_ELEMENTARY: u32 = 0x0385_0000;

#[test]
fn reward_building_profile_keeps_plop_and_monthly_cost() {
    if !Dat::Game.installed() {
        eprintln!("skip: no game data");
        return;
    }
    let world = World::builder()
        .resources(Dat::Game)
        .dat_readers()
        .budget_sim(crate::budget_simulator::BudgetSimulator::new())
        .build();
    let h = world
        .get_resource::<dyn PropertyHolderInterface>(0x6534_284a, 0x07bd_df1c, LARGER_ELEMENTARY)
        .expect("the larger elementary school exemplar");
    // The shipped values themselves: plop cost 0x49cac341 and the budget items' costs.
    let plop = prop_i64_rc(&h, PROP_PROFILE_F40).expect("the plop cost property");
    let mut items = Vec::new();
    ctx().budget_sim().get_budget_item_info(Some(&h), &mut items);
    let monthly: i64 = items.iter().map(|i| i.cost).sum();
    assert!(plop > 0 && monthly > 0, "plop {plop} monthly {monthly}");

    BuildingDevelopmentSimulator::load_building_properties_static(&h, LARGER_ELEMENTARY, false);
    let bds = BuildingDevelopmentSimulator::new();
    let bds: &dyn BuildingDevelopmentSimulatorInterface = &*bds;
    assert_eq!(bds.get_building_profile_costs(LARGER_ELEMENTARY), Some((plop, monthly)));
    // If there is no building profile for the guid, the trigger passes 0 for both costs.
    assert_eq!(bds.get_building_profile_costs(0x0999_0000), None);
}
