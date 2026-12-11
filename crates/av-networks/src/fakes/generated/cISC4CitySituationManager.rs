// Generated fake of the `CitySituationManagerInterface` interface (av_iface), which logs calls and returns preset values.
// Use: `let f = FakeCitySituationManagerInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_citysituationmanager; struct FakeCitySituationManagerInterface: dyn av_iface::CitySituationManagerInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "GetMissionSuccessCount", "GetActiveSituation", "GetCurrentStatus", "GetActiveAuto", "GetCurrentTarget", "GetCurrentTargetIndex", "GetNumTargets", "GetNumTargetsRemaining", "GetCurrentTimeLimitSeconds", "GetCurrentSituationTime", "GetCurrentTimeRemainingSeconds", "GetCurrentTargetName", "GetSituationAura", "GetSituationMoney", "IsSituationAvailable", "IsSituationAvailable_2", "InitiateSituationByGuid", "InitiateSituationForOccupant", "InitiateSituationByAutomataGroup", "StartJoyride", "TreatAutomatonAsGroup", "SetMaxCSI", "GetMaxCSI", "GetTrackedAutomataCount", "SetCSIVisible", "GetCSIVisible", "HandleTuningParametersChanged", "CountdownIsInProgress", "ResetTutorials", "Dtor", "DeletingDtor", "Write", "Read", "GetGZCLSID", "DoMessage", "DoMessage_2", "InitiatePlayerDriveMode", "InitiateSituation", "ActivateSituation", "DeactivateSituation", "EndSituation", "DoWinProcMessage"];
    iid Some(0x6bb1437a);
    impl av_iface::CitySituationManagerInterface {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn get_mission_success_count(p0: u32) -> i32 [Arg::Int(u64::from(p0), 4)] |v| v.int() as i32;
        6 fn get_active_situation() -> Option<Rc<dyn CitySituationAdviceInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn CitySituationAdviceInterface>>::new(v)).value();
        7 fn get_current_status() -> i32 [] |v| v.int() as i32;
        8 fn get_active_auto() -> Option<Rc<dyn AutomatonInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn AutomatonInterface>>::new(v)).value();
        9 fn get_current_target() -> Option<Rc<dyn OccupantInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn OccupantInterface>>::new(v)).value();
        10 fn get_current_target_index() -> i32 [] |v| v.int() as i32;
        11 fn get_num_targets() -> i32 [] |v| v.int() as i32;
        12 fn get_num_targets_remaining() -> i32 [] |v| v.int() as i32;
        13 fn get_current_time_limit_seconds() -> f32 [] |v| v.f32();
        14 fn get_current_situation_time() -> f32 [] |v| v.f32();
        15 fn get_current_time_remaining_seconds() -> f32 [] |v| v.f32();
        16 fn get_current_target_name() -> EngineString [] |v| (&&&&&crate::fakes::ret::Ret::<EngineString>::new(v, "cISC4CitySituationManager::GetCurrentTargetName")).value();
        17 fn get_situation_aura(p0: &mut f32, p1: &mut f32) -> bool [Arg::Out(&mut *p0), Arg::Out(&mut *p1)] |v| v.int() as u8 != 0;
        18 fn get_situation_money(p0: &mut i64) -> bool [Arg::Out(&mut *p0)] |v| v.int() as u8 != 0;
        19 fn is_situation_available(p0: Option<&Rc<dyn OccupantInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        20 fn is_situation_available_by_guid(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        21 fn initiate_situation_by_guid(p0: u32, p1: bool, p2: u32) -> bool [Arg::Int(u64::from(p0), 4), Arg::Bool(p1), Arg::Int(u64::from(p2), 4)] |v| v.int() as u8 != 0;
        22 fn initiate_situation_for_occupant(p0: Option<&Rc<dyn OccupantInterface>>, p1: Option<&Rc<dyn CitySituationAdviceInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, match p1 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        23 fn initiate_situation_by_automata_group(p0: u32, p1: bool, p2: bool) -> bool [Arg::Int(u64::from(p0), 4), Arg::Bool(p1), Arg::Bool(p2)] |v| v.int() as u8 != 0;
        24 fn start_joyride(p0: Option<&Rc<dyn AutomatonInterface>>, p1: bool, p2: Option<&framework::message2::TargetRef>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Bool(p1), match p2 { Some(x) => Arg::Ref(crate::fakes::addr(x), x), None => Arg::Ptr(0) }];
        25 fn treat_automaton_as_group(p0: Option<&Rc<dyn AutomatonInterface>>, p1: u32) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(u64::from(p1), 4)];
        26 fn set_max_csi(p0: u8) [Arg::Int(u64::from(p0), 1)];
        27 fn get_max_csi() -> u8 [] |v| v.int() as u8;
        28 fn get_tracked_automata_count() -> i32 [] |v| v.int() as i32;
        29 fn set_csi_visible(p0: bool) [Arg::Bool(p0)];
        30 fn get_csi_visible() -> bool [] |v| v.int() as u8 != 0;
        31 fn handle_tuning_parameters_changed() -> bool [] |v| v.int() as u8 != 0;
        32 fn countdown_is_in_progress() -> bool [] |v| v.int() as u8 != 0;
        33 fn reset_tutorials() [];
    }
}
