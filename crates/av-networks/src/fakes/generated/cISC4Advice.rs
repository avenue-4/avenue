// Fake of `AdviceInterface` (`av_iface::AdviceInterface`) that records its calls to a log and returns configured values.
// Use: let f = FakeAdviceInterface::new("label");
crate::fakes::recording_fake! {
    mod fake_advice; struct FakeAdviceInterface: dyn av_iface::AdviceInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "Clone", "GetMood", "GetPriority", "GetTrigger", "GetTriggerString", "GetGUID", "GetAdvisorID", "SetAdvisorID", "GetSessionID", "SetFlags", "CheckFlags", "GetFrequencyInDays", "GetTimeOutInDays", "GetTextTitle", "GetTextTitleGUID", "GetTextMessage", "GetTextMessageGUID", "DoLink", "NotifyGlobalEffectTriggerChanged", "SetEventSubject", "GetEventSubject", "GetEventID", "GetCommandID", "UpdateText"];
    iid Some(0x2b722c71);
    impl av_iface::AdviceInterface {
        3 fn init(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn clone() -> Option<Rc<dyn AdviceInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn AdviceInterface>>::new(v)).value();
        6 fn get_mood() -> i32 [] |v| v.int() as i32;
        7 fn get_priority() -> i32 [] |v| v.int() as i32;
        8 fn get_trigger() -> bool [] |v| v.int() as u8 != 0;
        9 fn get_trigger_string() -> EngineString [] |v| (&&&&&crate::fakes::ret::Ret::<EngineString>::new(v, "cISC4Advice::GetTriggerString")).value();
        10 fn get_guid() -> i32 [] |v| v.int() as i32;
        11 fn get_advisor_id() -> i32 [] |v| v.int() as i32;
        12 fn set_advisor_id(p0: i32) [Arg::Int(p0 as u64, 4)];
        13 fn get_session_id() -> i32 [] |v| v.int() as i32;
        14 fn set_flags(p0: i32, p1: bool) -> bool [Arg::Int(p0 as u64, 4), Arg::Bool(p1)] |v| v.int() as u8 != 0;
        15 fn check_flags(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        16 fn get_frequency_in_days() -> i32 [] |v| v.int() as i32;
        17 fn get_time_out_in_days() -> i32 [] |v| v.int() as i32;
        18 fn get_text_title() -> EngineString [] |v| (&&&&&crate::fakes::ret::Ret::<EngineString>::new(v, "cISC4Advice::GetTextTitle")).value();
        19 fn get_text_title_guid() -> i32 [] |v| v.int() as i32;
        20 fn get_text_message() -> EngineString [] |v| (&&&&&crate::fakes::ret::Ret::<EngineString>::new(v, "cISC4Advice::GetTextMessage")).value();
        21 fn get_text_message_guid() -> i32 [] |v| v.int() as i32;
        22 fn do_link(p0: &EngineString) -> bool [Arg::Ref(crate::fakes::addr(p0), p0)] |v| v.int() as u8 != 0;
        23 fn notify_global_effect_trigger_changed() [];
        24 fn set_event_subject(p0: Option<&Rc<dyn AdviceSubjectInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        25 fn get_event_subject() -> Option<Rc<dyn AdviceSubjectInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn AdviceSubjectInterface>>::new(v)).value();
        26 fn get_event_id() -> i32 [] |v| v.int() as i32;
        27 fn get_command_id() -> i32 [] |v| v.int() as i32;
        28 fn update_text() -> bool [] |v| v.int() as u8 != 0;
        raw {
            av_iface::advice_accessors_by_interface_id!(self, self.me.upgrade()?);
        }
    }
}
