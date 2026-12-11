// Generated fake of the traffic source interface, with paths set for this module.
// Fake of the `TrafficSource` interface that records its calls and returns canned values. Use: `let f = FakeTrafficSource::new("label");`
crate::fakes::recording_fake! {
    mod fake_trafficsource; struct FakeTrafficSource: dyn av_iface::TrafficSource;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "GetTripDataList", "UpdateTrafficVolume", "GetSourceCells"];
    iid None;
    impl av_iface::TrafficSource {
        3 fn get_trip_data_list() -> Rc<std::cell::RefCell<Vec<Rc<TripData>>>> [] |v| (&&&&&crate::fakes::ret::Ret::<Rc<std::cell::RefCell<Vec<Rc<TripData>>>>>::new(v, "cISC4TrafficSource::GetTripDataList")).value();
        4 fn update_traffic_volume() [];
        5 fn get_source_cells() -> GridRect<i32> [] |v| (&&&&&crate::fakes::ret::Ret::<GridRect<i32>>::new(v, "cISC4TrafficSource::GetSourceCells")).value();
    }
}
