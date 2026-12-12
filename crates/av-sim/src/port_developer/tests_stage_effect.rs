//! With a mod answering `PortStageSwap` yes, a staged port (airport, seaport) takes out of the demand simulator exactly what each stage put in. When a lot changes stage, the usage applied by the old stage is removed under the old stage's building type. The original removes it under the new type, leaving the old type's jobs and capacity relief in place and driving the new type negative.
//! The fake demand simulator keeps the net effect per building type, matching how occupant effects are applied per type.
use super::*;
use av_iface::prelude::{Ctx, enter};
use av_testkit::api::{
    FakeBuildingDevelopmentSimulatorInterface, FakeLotConfigurationManagerInterface, FakeLotDeveloperInterface,
    FakeLotInterface, FakeLotManager,
};
use std::collections::BTreeMap;

#[derive(Default)]
struct Ledger {
    net: RefCell<BTreeMap<u32, f32>>,
    /// Every `UpdateOccupantEffects` call: (building type, old usage, new usage).
    calls: RefCell<Vec<(u32, f32, f32)>>,
}

impl Object for Ledger {
    fn by_id(self: std::rc::Rc<Self>, _iid: u32) -> Option<framework::DynObj> {
        None
    }
}

impl DemandSimulatorInterface for Ledger {
    fn init(&self) -> bool {
        unreachable!()
    }
    fn shutdown(&self) -> bool {
        unreachable!()
    }
    fn get_simulator_type(&self) -> i32 {
        unreachable!()
    }
    fn get_demand(&self, _: u32, _: u32) -> Option<Rc<dyn DemandInterface>> {
        unreachable!()
    }
    fn update_occupant_effects(&self, building_type: u32, old: &Percentage, new: &Percentage) {
        self.calls.borrow_mut().push((building_type, old.0, new.0));
        if old.0 == new.0 {
            return;
        }
        *self.net.borrow_mut().entry(building_type).or_default() += new.0 - old.0;
    }
    fn calculate_jobs_per_unit_of_demand(&self, _: &mut [f32; 4], _: u32, _: u32) {
        unreachable!()
    }
    fn get_jobs_by_sensus(&self, _: u32) -> i64 {
        unreachable!()
    }
    fn get_neutral_tax_rate(&self) -> f32 {
        unreachable!()
    }
    fn get_local_population_summary(&self, _: &mut BTreeMap<u32, i32>) {
        unreachable!()
    }
}

impl Ledger {
    fn of(&self, building_type: u32) -> f32 {
        self.net.borrow().get(&building_type).copied().unwrap_or(0.0)
    }
}

const STAGE_TYPES: [u32; 3] = [0x1001, 0x1002, 0x1003];

#[test]
fn upgrade_retires_old_stage_effect_under_old_type() {
    let demand = Ledger::default();
    let pl: PortLotRef = Rc::new(RefCell::new(PortLot::default()));
    let usages = [0.25f32, 0.5, 0.75];
    for (stage, (&ty, &usage)) in STAGE_TYPES.iter().zip(&usages).enumerate() {
        if stage > 0 {
            // swap_lot with the mod's yes: the previous stage's effect leaves under the previous stage's type.
            retire_stage_effect(&demand, STAGE_TYPES[stage - 1], &pl);
            assert_eq!(demand.of(STAGE_TYPES[stage - 1]), 0.0, "old stage {stage} left an effect behind");
            assert_eq!(pl.borrow().f28 & 0xffff_ffff, 0);
        }
        // Two months at this stage: the second one must replace, not accumulate.
        apply_stage_effect(&demand, ty, &pl, usage * 0.5);
        apply_stage_effect(&demand, ty, &pl, usage);
        assert_eq!(demand.of(ty), usage, "stage {stage} effect under its own type");
    }
    // Only the last stage's effect is left, nothing drifted on the earlier types.
    assert_eq!(demand.of(STAGE_TYPES[0]), 0.0);
    assert_eq!(demand.of(STAGE_TYPES[1]), 0.0);
    assert_eq!(demand.of(STAGE_TYPES[2]), 0.75);
    // Removing the lot then takes out the remainder, leaving zero everywhere.
    retire_stage_effect(&demand, STAGE_TYPES[2], &pl);
    assert!(demand.net.borrow().values().all(|v| *v == 0.0));
}

#[test]
fn without_the_retire_step_the_original_drifts() {
    // The original: after a stage swap, the stored usage is removed under the new building type.
    let demand = Ledger::default();
    let pl: PortLotRef = Rc::new(RefCell::new(PortLot::default()));
    apply_stage_effect(&demand, STAGE_TYPES[0], &pl, 0.5);
    apply_stage_effect(&demand, STAGE_TYPES[1], &pl, 0.5);
    assert_eq!(demand.of(STAGE_TYPES[0]), 0.5, "the old type keeps its effect");
    assert_eq!(demand.of(STAGE_TYPES[1]), 0.0, "the new type gets nothing (same usage cancels out)");
}

/// The lot being upgraded: building type 0x1001, a 2x3 rect at (4, 7).
struct OldStageLot;
impl Object for OldStageLot {}
impl FakeLotInterface for OldStageLot {
    fn get_building_type(&self, _use_configuration: bool) -> i32 {
        0x1001
    }
    fn get_facing(&self) -> i32 {
        0
    }
    fn get_bounding_rect(&self, out: &mut GridRect<i32>) {
        *out = GridRect { x1: 4, y1: 7, x2: 5, y2: 9 };
    }
}

/// Demolition is a no-op; the test only looks at the demand effects.
struct Demolisher;
impl Object for Demolisher {}
impl FakeLotDeveloperInterface for Demolisher {
    fn start_demolish_lot(&self, _lot: Option<&Rc<dyn LotInterface>>) {}
    fn end_demolish_lot(&self, _lot: Option<&Rc<dyn LotInterface>>) {}
}

struct Development(Rc<Demolisher>);
impl Object for Development {}
impl FakeBuildingDevelopmentSimulatorInterface for Development {
    fn get_lot_developer(&self) -> Option<Rc<dyn LotDeveloperInterface>> {
        Some(self.0.clone())
    }
}

struct NoConfigurations;
impl Object for NoConfigurations {}
impl FakeLotConfigurationManagerInterface for NoConfigurations {
    fn get_lot_configuration(&self, _id: u32) -> Option<Rc<dyn LotConfigurationInterface>> {
        None
    }
}

/// The new lot cannot be created, so `swap_lot` stops right after the demolition.
struct NoRoom;
impl Object for NoRoom {}
impl FakeLotManager for NoRoom {
    fn create_lot(&self, _x: i32, _z: i32, _w: i32, _h: i32, _f: i32, _out: &mut Option<Rc<dyn LotInterface>>) -> bool {
        false
    }
}

/// Runs `swap_lot` on a port lot whose last monthly pass stored a usage of 0.5, and returns the demand
/// simulator's calls and the stored usage afterwards.
fn swap_with_stored_usage() -> (Vec<(u32, f32, f32)>, u64) {
    let _ctx = enter(Rc::new(Ctx::new()));
    let demand = Rc::new(Ledger::default());
    ctx().set_demand_sim(Some(demand.clone()));
    ctx().set_lot_configuration_manager(Some(Rc::new(NoConfigurations)));
    ctx().set_building_development_sim(Some(Rc::new(Development(Rc::new(Demolisher)))));
    let dev = PortDeveloperImpl::new();
    *dev.lot_manager.borrow_mut() = Some(Rc::new(NoRoom));
    let pl: PortLotRef = Rc::new(RefCell::new(PortLot::default()));
    *pl.borrow().lot.borrow_mut() = Some(Rc::new(OldStageLot));
    pl.borrow_mut().f28 = u64::from(0.5f32.to_bits());
    assert!(!dev.swap_lot(&pl, 0x101));
    assert_eq!(pl.borrow().swapped & 0xff, 1, "swap flag set");
    let calls = demand.calls.borrow().clone();
    let stored = pl.borrow().f28 & 0xffff_ffff;
    (calls, stored)
}

/// Behaviour: with no mod answering `PortStageSwap`, a stage swap leaves the demand effects alone and keeps the stored
/// usage, so the next monthly pass moves the old usage under the NEW building type.
/// Why: the original `PortDeveloperImpl::swapLot` only sets the swap flag, demolishes the lot and creates the
/// next stage's lot; it never calls `UpdateOccupantEffects` nor clears the stored usage.
#[test]
fn swap_lot_keeps_the_stored_effect_without_a_mod() {
    let (calls, stored) = swap_with_stored_usage();
    assert!(calls.is_empty(), "no UpdateOccupantEffects in swapLot: {calls:?}");
    assert_eq!(stored, u64::from(0.5f32.to_bits()), "stored usage unchanged");
}
