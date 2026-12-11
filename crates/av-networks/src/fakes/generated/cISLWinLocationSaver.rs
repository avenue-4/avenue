// Generated test fake of the ISLWinLocationSaver interface (av_iface::ISLWinLocationSaver).
// Records each call to the interface in a log and returns configured return values.
// Use: let f = FakeISLWinLocationSaver::new("label");
crate::fakes::recording_fake! {
    mod fake_cislwinlocationsaver; struct FakeISLWinLocationSaver: dyn av_iface::ISLWinLocationSaver;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "SaveWindowLocation", "SaveWindowLocation_2", "GetWindowRestoreLocation", "GetWindowRestoreLocation_2", "RestoreWindowLocation", "RestoreWindowLocation_2", "Dtor", "DeletingDtor"];
    iid Some(0xaa601692);
    impl av_iface::ISLWinLocationSaver {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn save_window_location(p0: Option<&Rc<dyn WinInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        6 fn save_window_location_by_id(p0: u32, p1: i32, p2: i32) -> bool [Arg::Int(u64::from(p0), 4), Arg::Int(p1 as u64, 4), Arg::Int(p2 as u64, 4)] |v| v.int() as u8 != 0;
        7 fn get_window_restore_location(p0: Option<&Rc<dyn WinInterface>>, p1: &mut i32, p2: &mut i32, p3: bool) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Out(&mut *p1), Arg::Out(&mut *p2), Arg::Bool(p3)] |v| v.int() as u8 != 0;
        8 fn get_window_restore_location_by_id(p0: u32, p1: &mut i32, p2: &mut i32, p3: bool) -> bool [Arg::Int(u64::from(p0), 4), Arg::Out(&mut *p1), Arg::Out(&mut *p2), Arg::Bool(p3)] |v| v.int() as u8 != 0;
        9 fn restore_window_location(p0: Option<&Rc<dyn WinInterface>>, p1: bool) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Bool(p1)] |v| v.int() as u8 != 0;
        10 fn restore_window_location_by_id(p0: u32, p1: bool) -> bool [Arg::Int(u64::from(p0), 4), Arg::Bool(p1)] |v| v.int() as u8 != 0;
    }
}
