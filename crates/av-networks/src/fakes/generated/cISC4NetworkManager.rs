// Test fake of the NetworkManagerInterface interface that records calls and returns canned values.
// Usage: `let f = FakeNetworkManagerInterface::new("label");`
#[allow(
    non_snake_case,
    non_camel_case_types,
    unused_imports,
    unused_variables,
    unused_mut,
    dead_code,
    unreachable_code,
    clippy::all
)]
pub mod fake_networkmanager {
    use crate::fakes::ret::*;
    use av_iface::*;
    use framework::libcxx::ByAddress;
    use std::any::Any;
    use std::ffi::c_void;
    use std::rc::Rc;
    /// Slot names of NetworkManager's vtable group for NetworkManagerInterface, as in the C table.
    pub const SLOTS: &[&str] = &[
        "InterfaceLookup",
        "AddRef",
        "Release",
        "Init",
        "Shutdown",
        "GetNetworkTool",
        "DestroyNetworkOccupants",
        "QueueRemovals",
        "RemoveOrReplaceOccupant",
        "IsOccupantSubwayStation",
        "FindPipeOccupant",
        "FindPipeConnectionOccupant",
        "GetAllIntersectionPieces",
        "MapPreviewTexture",
        "MapShadowTexture",
        "MapPath",
        "RegisterConstructionCrew",
        "UnregisterConstructionCrew",
        "GetWaterOccupantFilter",
        "GetSubwayOccupantFilter",
        "CreateConnectionNode",
        "AutoconnectLotNodes",
        "GetEnglishNetworkName",
        "AddToRetrofitList",
        "Dtor",
        "DeletingDtor",
        "Read",
        "Write",
        "GetGZCLSID",
        "DoMessage",
    ];
    pub const IID: Option<u32> = None;
    pub struct FakeNetworkManagerInterface {
        pub core: crate::fakes::Core,
        me: ::std::rc::Weak<FakeNetworkManagerInterface>,
    }
    impl FakeNetworkManagerInterface {
        /// A fake whose log lines start with `label.`; its address prints as `label`.
        pub fn new(label: &str) -> ::std::rc::Rc<FakeNetworkManagerInterface> {
            let rc = ::std::rc::Rc::new_cyclic(|me| FakeNetworkManagerInterface {
                core: crate::fakes::Core::new(label, SLOTS, IID),
                me: me.clone(),
            });
            crate::fakes::name_ptr(::std::rc::Rc::as_ptr(&rc).cast::<()>() as usize, label);
            rc
        }
    }
    impl ::std::ops::Drop for FakeNetworkManagerInterface {
        /// The name `new` gave this address goes with the fake (`fake::forget_ptr`; `oracle_fake`! has the same).
        fn drop(&mut self) {
            crate::fakes::forget_ptr(std::ptr::from_ref::<FakeNetworkManagerInterface>(self) as usize);
        }
    }
    impl ::std::ops::Deref for FakeNetworkManagerInterface {
        type Target = crate::fakes::Core;
        fn deref(&self) -> &crate::fakes::Core {
            &self.core
        }
    }
    impl ::framework::Object for FakeNetworkManagerInterface {
        // the fake plays its own interface
        fn sync_role(self: ::std::rc::Rc<Self>, handle: *const (), want: ::std::any::TypeId) -> bool {
            if want != ::std::any::TypeId::of::<dyn av_iface::NetworkManagerInterface>() {
                return false;
            }
            let me: ::std::rc::Rc<dyn av_iface::NetworkManagerInterface> = self;
            ::framework::concrete_slot::set_role_at::<dyn av_iface::NetworkManagerInterface>(handle, Some(&me));
            true
        }
        fn by_id(self: ::std::rc::Rc<Self>, iid: u32) -> Option<::framework::DynObj> {
            Some(self.core.query(iid)?.unwrap_or(self))
        }
        // the fake's recorded count (the original's AddRef/Release on it are logged)
        fn count_op(&self, op: ::framework::refcount::Op) -> u32 {
            match op {
                ::framework::refcount::Op::AddRef => self.core.add_ref(),
                ::framework::refcount::Op::Release => self.core.release(),
                ::framework::refcount::Op::Get => self.core.refs() as u32,
            }
        }
    }
    impl av_iface::NetworkManagerInterface for FakeNetworkManagerInterface {
        /// Vtable slot 3: `Init()`.
        fn init(&self) -> bool {
            let v = self.core.call(3, &mut []);
            v.int() as u8 != 0
        }
        /// Vtable slot 4: `Shutdown()`.
        fn shutdown(&self) -> bool {
            let v = self.core.call(4, &mut []);
            v.int() as u8 != 0
        }
        /// Vtable slot 5: `GetNetworkTool()`.
        fn get_network_tool(&self, p0: NetworkManager_eNetworkType, p1: bool) -> Option<Rc<NetworkTool>> {
            let v = self.core.call(5, &mut [crate::fakes::Arg::Int(u64::from(p0.0), 4), crate::fakes::Arg::Bool(p1)]);
            (&&crate::fakes::ret::RetOpt::<Rc<NetworkTool>>::new(v)).value()
        }
        /// Vtable slot 6: `DestroyNetworkOccupants()`.
        fn destroy_network_occupants(&self, p0: &[Rc<dyn OccupantInterface>]) {
            self.core.call(6, &mut [crate::fakes::Arg::Ptr(p0.as_ptr() as usize)]);
        }
        /// Vtable slot 7: `QueueRemovals()`.
        fn queue_removals(&self, p0: bool) {
            self.core.call(7, &mut [crate::fakes::Arg::Bool(p0)]);
        }
        /// Vtable slot 8: `RemoveOrReplaceOccupant()`.
        fn remove_or_replace_occupant(
            &self,
            p0: &NetworkTool,
            p1: Option<&Rc<dyn OccupantInterface>>,
            p2: &mut bool,
        ) -> bool {
            let v = self.core.call(
                8,
                &mut [
                    crate::fakes::Arg::Ref(crate::fakes::addr(&*p0), p0),
                    match p1 {
                        Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                        None => crate::fakes::Arg::Ptr(0),
                    },
                    crate::fakes::Arg::Out(&mut *p2),
                ],
            );
            v.int() as u8 != 0
        }
        /// Vtable slot 9: `IsOccupantSubwayStation()`.
        fn is_occupant_subway_station(&self, p0: Option<&Rc<dyn OccupantInterface>>) -> bool {
            let v = self.core.call(
                9,
                &mut [match p0 {
                    Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                    None => crate::fakes::Arg::Ptr(0),
                }],
            );
            v.int() as u8 != 0
        }
        /// Vtable slot 10: `FindPipeOccupant()`.
        fn find_pipe_occupant(&self, p0: i32, p1: i32) -> Option<Rc<PipeOccupant>> {
            let v =
                self.core.call(10, &mut [crate::fakes::Arg::Int(p0 as u64, 4), crate::fakes::Arg::Int(p1 as u64, 4)]);
            (&&crate::fakes::ret::RetOpt::<Rc<PipeOccupant>>::new(v)).value()
        }
        /// Vtable slot 11: `FindPipeConnectionOccupant()`.
        fn find_pipe_connection_occupant(&self, p0: i32, p1: i32) -> Option<Rc<PipeConnectionOccupant>> {
            let v =
                self.core.call(11, &mut [crate::fakes::Arg::Int(p0 as u64, 4), crate::fakes::Arg::Int(p1 as u64, 4)]);
            (&&crate::fakes::ret::RetOpt::<Rc<PipeConnectionOccupant>>::new(v)).value()
        }
        /// Vtable slot 12: `GetAllIntersectionPieces()`.
        fn get_all_intersection_pieces(
            &self,
            p0: Option<&Rc<dyn NetworkOccupantInterface>>,
            p1: &mut Vec<Rc<dyn OccupantInterface>>,
            p2: Option<&Rc<dyn OccupantManagerInterface>>,
            p3: Option<&Rc<dyn NetworkOccupantInterface>>,
        ) -> bool {
            let v = self.core.call(
                12,
                &mut [
                    match p0 {
                        Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                        None => crate::fakes::Arg::Ptr(0),
                    },
                    crate::fakes::Arg::Mut(crate::fakes::addr(&*p1), p1),
                    match p2 {
                        Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                        None => crate::fakes::Arg::Ptr(0),
                    },
                    match p3 {
                        Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                        None => crate::fakes::Arg::Ptr(0),
                    },
                ],
            );
            v.int() as u8 != 0
        }
        /// Vtable slot 13: `MapPreviewTexture()`.
        fn map_preview_texture(&self, p0: u32, p1: &mut u8) -> u32 {
            let v =
                self.core.call(13, &mut [crate::fakes::Arg::Int(u64::from(p0), 4), crate::fakes::Arg::Out(&mut *p1)]);
            v.int() as u32
        }
        /// Vtable slot 14: `MapShadowTexture()`.
        fn map_shadow_texture(&self, p0: u32, p1: &mut u8, p2: u32, p3: u32) -> u32 {
            let v = self.core.call(
                14,
                &mut [
                    crate::fakes::Arg::Int(u64::from(p0), 4),
                    crate::fakes::Arg::Out(&mut *p1),
                    crate::fakes::Arg::Int(u64::from(p2), 4),
                    crate::fakes::Arg::Int(u64::from(p3), 4),
                ],
            );
            v.int() as u32
        }
        /// Vtable slot 15: `MapPath()`.
        fn map_path(&self, p0: u32) -> u32 {
            let v = self.core.call(15, &mut [crate::fakes::Arg::Int(u64::from(p0), 4)]);
            v.int() as u32
        }
        /// Vtable slot 16: `RegisterConstructionCrew()`.
        fn register_construction_crew(&self, p0: Option<&Rc<NetworkConstructionCrew>>) {
            self.core.call(
                16,
                &mut [match p0 {
                    Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                    None => crate::fakes::Arg::Ptr(0),
                }],
            );
        }
        /// Vtable slot 17: `UnregisterConstructionCrew()`.
        fn unregister_construction_crew(&self, p0: Option<&Rc<NetworkConstructionCrew>>) {
            self.core.call(
                17,
                &mut [match p0 {
                    Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                    None => crate::fakes::Arg::Ptr(0),
                }],
            );
        }
        /// Vtable slot 18: `GetWaterOccupantFilter()`.
        fn get_water_occupant_filter(&self) -> Rc<dyn OccupantFilterInterface> {
            let v = self.core.call(18, &mut []);
            (&&&&&crate::fakes::ret::Ret::<Rc<dyn OccupantFilterInterface>>::new(
                v,
                "cISC4NetworkManager::GetWaterOccupantFilter",
            ))
                .value()
        }
        /// Vtable slot 19: `GetSubwayOccupantFilter()`.
        fn get_subway_occupant_filter(&self) -> Rc<dyn OccupantFilterInterface> {
            let v = self.core.call(19, &mut []);
            (&&&&&crate::fakes::ret::Ret::<Rc<dyn OccupantFilterInterface>>::new(
                v,
                "cISC4NetworkManager::GetSubwayOccupantFilter",
            ))
                .value()
        }
        /// Vtable slot 20: `CreateConnectionNode()`.
        fn create_connection_node(
            &self,
            p0: &mut Option<Rc<dyn OccupantInterface>>,
            p1: NetworkManager_eNetworkType,
            p2: &GridPoint<i32>,
            p3: u32,
            p4: u32,
            p5: u32,
            p6: u8,
        ) -> bool {
            let v = self.core.call(
                20,
                &mut [
                    crate::fakes::Arg::Mut(crate::fakes::addr(&*p0), p0),
                    crate::fakes::Arg::Int(u64::from(p1.0), 4),
                    crate::fakes::Arg::Ref(crate::fakes::addr(p2), p2),
                    crate::fakes::Arg::Int(u64::from(p3), 4),
                    crate::fakes::Arg::Int(u64::from(p4), 4),
                    crate::fakes::Arg::Int(u64::from(p5), 4),
                    crate::fakes::Arg::Int(u64::from(p6), 1),
                ],
            );
            v.int() as u8 != 0
        }
        /// Vtable slot 21: `AutoconnectLotNodes()`.
        fn autoconnect_lot_nodes(&self, p0: Option<&Rc<dyn LotInterface>>, p1: &[Rc<dyn OccupantInterface>]) {
            self.core.call(
                21,
                &mut [
                    match p0 {
                        Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                        None => crate::fakes::Arg::Ptr(0),
                    },
                    crate::fakes::Arg::Ptr(p1.as_ptr() as usize),
                ],
            );
        }
        /// Vtable slot 22: `GetEnglishNetworkName()`.
        fn get_english_network_name(&self, p0: NetworkManager_eNetworkType) -> &'static str {
            let v = self.core.call(22, &mut [crate::fakes::Arg::Int(u64::from(p0.0), 4)]);
            ""
        }
        /// Vtable slot 23: `AddToRetrofitList()`.
        fn add_to_retrofit_list(&self, p0: Option<&Rc<dyn NetworkOccupantInterface>>) {
            self.core.call(
                23,
                &mut [match p0 {
                    Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                    None => crate::fakes::Arg::Ptr(0),
                }],
            );
        }
        /// Vtable slot 26: `Read()`.
        fn read(&self, p0: &dyn IStream) -> bool {
            let v = self.core.call(26, &mut [crate::fakes::Arg::Ptr(crate::fakes::addr(p0))]);
            v.int() as u8 != 0
        }
        /// Vtable slot 27: `Write()`.
        fn write(&self, p0: &dyn OStream) -> bool {
            let v = self.core.call(27, &mut [crate::fakes::Arg::Ptr(crate::fakes::addr(p0))]);
            v.int() as u8 != 0
        }
        /// Vtable slot 28: `GetCLSID()`.
        fn get_gzclsid(&self) -> i32 {
            let v = self.core.call(28, &mut []);
            v.int() as i32
        }
        /// Vtable slot 29: `DoMessage()`.
        fn do_message(&self, p0: Option<&Rc<dyn Message2>>) -> bool {
            let v = self.core.call(
                29,
                &mut [match p0 {
                    Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                    None => crate::fakes::Arg::Ptr(0),
                }],
            );
            v.int() as u8 != 0
        }
    }
}
pub use fake_networkmanager::FakeNetworkManagerInterface;
