// Test double for the `DemandSimulatorInterface` interface (av_iface) that records calls and returns fixed values. This file is generated, so regenerate it rather than editing it by hand.
// Use: `let f = FakeDemandSimulatorInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_demandsimulator; struct FakeDemandSimulatorInterface: dyn av_iface::DemandSimulatorInterface;
    uses { use av_iface::*; use std::any::Any; use std::collections::BTreeMap; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "GetSimulatorType", "GetDemand", "UpdateOccupantEffects", "CalculateJobsPerUnitOfDemand", "GetJobsBySensus", "GetNeutralTaxRate", "GetLocalPopulationSummary", "Dtor", "DeletingDtor", "Write", "Read", "GetGZCLSID", "DoMessage", "AddDemandToSimulator"];
    iid Some(0x47967e16);
    impl av_iface::DemandSimulatorInterface {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn get_simulator_type() -> i32 [] |v| v.int() as i32;
        6 fn get_demand(p0: u32, p1: u32) -> Option<Rc<dyn DemandInterface>> [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn DemandInterface>>::new(v)).value();
        7 fn update_occupant_effects(p0: u32, p1: &Percentage, p2: &Percentage) [Arg::Int(u64::from(p0), 4), Arg::Ref(crate::fakes::addr(p1), p1), Arg::Ref(crate::fakes::addr(p2), p2)];
        8 fn calculate_jobs_per_unit_of_demand(p0: &mut [f32; 4], p1: u32, p2: u32) [Arg::Ptr(p0.as_ptr() as usize), Arg::Int(u64::from(p1), 4), Arg::Int(u64::from(p2), 4)];
        9 fn get_jobs_by_sensus(p0: u32) -> i64 [Arg::Int(u64::from(p0), 4)] |v| v.int() as i64;
        10 fn get_neutral_tax_rate() -> f32 [] |v| v.f32();
        11 fn get_local_population_summary(p0: &mut BTreeMap<u32, i32>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
    }
}
