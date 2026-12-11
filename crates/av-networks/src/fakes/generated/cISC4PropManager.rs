// Test fake of the `PropManagerInterface` interface. It records calls and returns canned values.
// Use: `let f = FakePropManagerInterface::new("label");`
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
pub mod fake_propmanager {
    use crate::fakes::ret::*;
    use av_iface::*;
    use std::any::Any;
    use std::ffi::c_void;
    use std::rc::Rc;
    /// Slot names of PropManager's vtable group for PropManagerInterface, as in the C table.
    pub const SLOTS: &[&str] = &[
        "InterfaceLookup",
        "AddRef",
        "Release",
        "Init",
        "Shutdown",
        "GetAllPropTypes",
        "GetAllPropFamilyTypes",
        "GetPropKeyFromType",
        "IsPropTypeValid",
        "GetPropTypesByFamily",
        "IsPropInFamily",
        "IsPropFamilyTypeValid",
        "GetPropName",
        "GetPropProfile",
        "GetPropProfilePtr",
        "CreateProp",
        "CreateGenericProp",
        "GetCityProps",
        "GetCityProps_2",
        "AddCityProp",
        "AddCityProp_2",
        "RemoveCityProps",
        "RemoveCityProps_2",
        "GetLotProps",
        "GetLotProps_2",
        "AddLotProp",
        "AddLotProp_2",
        "RemoveLotProps",
        "RemoveLotProps_2",
        "RemovePropA",
        "GetStreetProps",
        "GetStreetProps_2",
        "AddStreetProp",
        "RemoveStreetPropsFromTile",
        "GetBuildingProps",
        "GetBuildingProps_2",
        "AddBuildingProp",
        "RemoveBuildingProps",
        "RemoveBuildingProps_2",
        "RemoveBuildingProp",
        "Dtor",
        "DeletingDtor",
        "Write",
        "Read",
        "GetGZCLSID",
        "DoMessage",
    ];
    pub const IID: Option<u32> = Some(0x28326f3e);
    pub struct FakePropManagerInterface {
        pub core: crate::fakes::Core,
        me: ::std::rc::Weak<FakePropManagerInterface>,
    }
    impl FakePropManagerInterface {
        /// A fake whose log lines start with `label.`; its address prints as `label`.
        pub fn new(label: &str) -> ::std::rc::Rc<FakePropManagerInterface> {
            let rc = ::std::rc::Rc::new_cyclic(|me| FakePropManagerInterface {
                core: crate::fakes::Core::new(label, SLOTS, IID),
                me: me.clone(),
            });
            crate::fakes::name_ptr(::std::rc::Rc::as_ptr(&rc).cast::<()>() as usize, label);
            rc
        }
    }
    impl ::std::ops::Drop for FakePropManagerInterface {
        /// The name `new` gave this address goes with the fake (`fake::forget_ptr`; `oracle_fake`! has the same).
        fn drop(&mut self) {
            crate::fakes::forget_ptr(std::ptr::from_ref::<FakePropManagerInterface>(self) as usize);
        }
    }
    impl ::std::ops::Deref for FakePropManagerInterface {
        type Target = crate::fakes::Core;
        fn deref(&self) -> &crate::fakes::Core {
            &self.core
        }
    }
    impl ::framework::Object for FakePropManagerInterface {
        // the fake plays its own interface
        fn sync_role(self: ::std::rc::Rc<Self>, handle: *const (), want: ::std::any::TypeId) -> bool {
            if want != ::std::any::TypeId::of::<dyn av_iface::PropManagerInterface>() {
                return false;
            }
            let me: ::std::rc::Rc<dyn av_iface::PropManagerInterface> = self;
            ::framework::concrete_slot::set_role_at::<dyn av_iface::PropManagerInterface>(handle, Some(&me));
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
    impl av_iface::PropManagerInterface for FakePropManagerInterface {
        /// Initialises the prop manager.
        fn init(&self) -> bool {
            let v = self.core.call(3, &mut []);
            v.int() as u8 != 0
        }
        /// Shuts down the prop manager.
        fn shutdown(&self) -> bool {
            let v = self.core.call(4, &mut []);
            v.int() as u8 != 0
        }
        /// Fills the list with every prop type ID.
        fn get_all_prop_types(&self, p0: &mut Vec<u32>) {
            self.core.call(5, &mut [crate::fakes::Arg::Mut(crate::fakes::addr(&*p0), p0)]);
        }
        /// Fills the list with every prop family type ID.
        fn get_all_prop_family_types(&self, p0: &mut Vec<u32>) {
            self.core.call(6, &mut [crate::fakes::Arg::Mut(crate::fakes::addr(&*p0), p0)]);
        }
        /// Writes the resource key for a prop type into the output parameter.
        fn get_prop_key_from_type(&self, p0: u32, p1: &mut PersistResourceKey) -> bool {
            let v = self.core.call(
                7,
                &mut [crate::fakes::Arg::Int(u64::from(p0), 4), crate::fakes::Arg::Mut(crate::fakes::addr(&*p1), p1)],
            );
            v.int() as u8 != 0
        }
        /// Returns whether a prop type ID is valid.
        fn is_prop_type_valid(&self, p0: u32) -> bool {
            let v = self.core.call(8, &mut [crate::fakes::Arg::Int(u64::from(p0), 4)]);
            v.int() as u8 != 0
        }
        /// Fills the list with the prop types in a family and returns an `i32`.
        fn get_prop_types_by_family(&self, p0: &mut Vec<u32>, p1: u32) -> i32 {
            let v = self.core.call(
                9,
                &mut [crate::fakes::Arg::Mut(crate::fakes::addr(&*p0), p0), crate::fakes::Arg::Int(u64::from(p1), 4)],
            );
            v.int() as i32
        }
        /// Returns whether a prop type belongs to a family.
        fn is_prop_in_family(&self, p0: u32, p1: u32) -> bool {
            let v = self
                .core
                .call(10, &mut [crate::fakes::Arg::Int(u64::from(p0), 4), crate::fakes::Arg::Int(u64::from(p1), 4)]);
            v.int() as u8 != 0
        }
        /// Returns whether a prop family type ID is valid.
        fn is_prop_family_type_valid(&self, p0: u32) -> bool {
            let v = self.core.call(11, &mut [crate::fakes::Arg::Int(u64::from(p0), 4)]);
            v.int() as u8 != 0
        }
        /// Returns the name of a prop type.
        fn get_prop_name(&self, p0: u32) -> EngineString {
            let v = self.core.call(12, &mut [crate::fakes::Arg::Int(u64::from(p0), 4)]);
            (&&&&&crate::fakes::ret::Ret::<EngineString>::new(v, "cISC4PropManager::GetPropName")).value()
        }
        /// Returns the profile of a prop type.
        fn get_prop_profile(&self, p0: u32) -> PropOccupant_PropProfile {
            let v = self.core.call(13, &mut [crate::fakes::Arg::Int(u64::from(p0), 4)]);
            (&&&&&crate::fakes::ret::Ret::<PropOccupant_PropProfile>::new(v, "cISC4PropManager::GetPropProfile"))
                .value()
        }
        /// Returns the profile of a prop type as an optional value.
        fn get_prop_profile_ptr(&self, p0: u32) -> Option<PropOccupant_PropProfile> {
            let v = self.core.call(14, &mut [crate::fakes::Arg::Int(u64::from(p0), 4)]);
            (&&crate::fakes::ret::RetOpt::<PropOccupant_PropProfile>::new(v)).value()
        }
        /// Creates a prop of the given type and stores it in the output parameter.
        fn create_prop(&self, p0: u32, p1: &mut Option<Rc<dyn PropOccupantInterface>>) -> bool {
            let v = self.core.call(
                15,
                &mut [crate::fakes::Arg::Int(u64::from(p0), 4), crate::fakes::Arg::Mut(crate::fakes::addr(&*p1), p1)],
            );
            v.int() as u8 != 0
        }
        /// Creates a generic prop from a resource key and stores it in the output parameter.
        fn create_generic_prop(
            &self,
            p0: &mut PersistResourceKey,
            p1: &mut Option<Rc<dyn PropOccupantInterface>>,
        ) -> bool {
            let v = self.core.call(
                16,
                &mut [
                    crate::fakes::Arg::Mut(crate::fakes::addr(&*p0), p0),
                    crate::fakes::Arg::Mut(crate::fakes::addr(&*p1), p1),
                ],
            );
            v.int() as u8 != 0
        }
        /// Fills the list with the props inside the given integer rectangle.
        fn get_city_props(&self, p0: &mut Vec<Rc<dyn OccupantInterface>>, p1: &GridRect<i32>) -> bool {
            let v = self.core.call(
                17,
                &mut [
                    crate::fakes::Arg::Mut(crate::fakes::addr(&*p0), p0),
                    crate::fakes::Arg::Ref(crate::fakes::addr(p1), p1),
                ],
            );
            v.int() as u8 != 0
        }
        /// Fills the list with the props inside the given floating-point rectangle.
        fn get_city_props_rect_f32(&self, p0: &mut Vec<Rc<dyn OccupantInterface>>, p1: &GridRect<f32>) -> bool {
            let v = self.core.call(
                18,
                &mut [
                    crate::fakes::Arg::Mut(crate::fakes::addr(&*p0), p0),
                    crate::fakes::Arg::Ref(crate::fakes::addr(p1), p1),
                ],
            );
            v.int() as u8 != 0
        }
        /// Adds a city prop of the given type at the position given by three floats.
        fn add_city_prop(&self, p0: u32, p1: &[f32; 3], p2: i32) -> bool {
            let v = self.core.call(
                19,
                &mut [
                    crate::fakes::Arg::Int(u64::from(p0), 4),
                    crate::fakes::Arg::Ptr(p1.as_ptr() as usize),
                    crate::fakes::Arg::Int(p2 as u64, 4),
                ],
            );
            v.int() as u8 != 0
        }
        /// Adds an existing occupant as a city prop.
        fn add_city_prop_occupant(&self, p0: Option<&Rc<dyn OccupantInterface>>) -> bool {
            let v = self.core.call(
                20,
                &mut [match p0 {
                    Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                    None => crate::fakes::Arg::Ptr(0),
                }],
            );
            v.int() as u8 != 0
        }
        /// Removes the city props inside the given integer rectangle.
        fn remove_city_props(&self, p0: &GridRect<i32>) -> bool {
            let v = self.core.call(21, &mut [crate::fakes::Arg::Ref(crate::fakes::addr(p0), p0)]);
            v.int() as u8 != 0
        }
        /// Removes the city props inside the given floating-point rectangle.
        fn remove_city_props_rect_f32(&self, p0: &GridRect<f32>) -> bool {
            let v = self.core.call(22, &mut [crate::fakes::Arg::Ref(crate::fakes::addr(p0), p0)]);
            v.int() as u8 != 0
        }
        /// Fills the list with the props on the given lot.
        fn get_lot_props(&self, p0: &mut Vec<Rc<dyn OccupantInterface>>, p1: Option<&Rc<dyn LotInterface>>) -> bool {
            let v = self.core.call(
                23,
                &mut [
                    crate::fakes::Arg::Mut(crate::fakes::addr(&*p0), p0),
                    match p1 {
                        Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                        None => crate::fakes::Arg::Ptr(0),
                    },
                ],
            );
            v.int() as u8 != 0
        }
        /// Fills the list with the props on the lot at the given cell coordinates.
        fn get_lot_props_cell(&self, p0: &mut Vec<Rc<dyn OccupantInterface>>, p1: i32, p2: i32) -> bool {
            let v = self.core.call(
                24,
                &mut [
                    crate::fakes::Arg::Mut(crate::fakes::addr(&*p0), p0),
                    crate::fakes::Arg::Int(p1 as u64, 4),
                    crate::fakes::Arg::Int(p2 as u64, 4),
                ],
            );
            v.int() as u8 != 0
        }
        /// Adds a prop of the given type at the given position on a lot.
        fn add_lot_prop(&self, p0: u32, p1: &[f32; 3], p2: i32) -> bool {
            let v = self.core.call(
                25,
                &mut [
                    crate::fakes::Arg::Int(u64::from(p0), 4),
                    crate::fakes::Arg::Ptr(p1.as_ptr() as usize),
                    crate::fakes::Arg::Int(p2 as u64, 4),
                ],
            );
            v.int() as u8 != 0
        }
        /// Adds an occupant as a prop on the given lot.
        fn add_lot_prop_occupant(
            &self,
            p0: Option<&Rc<dyn LotInterface>>,
            p1: Option<&Rc<dyn OccupantInterface>>,
        ) -> bool {
            let v = self.core.call(
                26,
                &mut [
                    match p0 {
                        Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                        None => crate::fakes::Arg::Ptr(0),
                    },
                    match p1 {
                        Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                        None => crate::fakes::Arg::Ptr(0),
                    },
                ],
            );
            v.int() as u8 != 0
        }
        /// Removes all props from the given lot.
        fn remove_lot_props(&self, p0: Option<&Rc<dyn LotInterface>>) -> bool {
            let v = self.core.call(
                27,
                &mut [match p0 {
                    Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                    None => crate::fakes::Arg::Ptr(0),
                }],
            );
            v.int() as u8 != 0
        }
        /// Removes all props from the lot at the given cell coordinates.
        fn remove_lot_props_cell(&self, p0: i32, p1: i32) -> bool {
            let v =
                self.core.call(28, &mut [crate::fakes::Arg::Int(p0 as u64, 4), crate::fakes::Arg::Int(p1 as u64, 4)]);
            v.int() as u8 != 0
        }
        /// Removes the given prop.
        fn remove_prop_a(&self, p0: Option<&Rc<dyn OccupantInterface>>) -> bool {
            let v = self.core.call(
                29,
                &mut [match p0 {
                    Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                    None => crate::fakes::Arg::Ptr(0),
                }],
            );
            v.int() as u8 != 0
        }
        /// Fills the list with the street props at the given tile coordinates.
        fn get_street_props(&self, p0: &mut Vec<Rc<dyn OccupantInterface>>, p1: i32, p2: i32) -> bool {
            let v = self.core.call(
                30,
                &mut [
                    crate::fakes::Arg::Mut(crate::fakes::addr(&*p0), p0),
                    crate::fakes::Arg::Int(p1 as u64, 4),
                    crate::fakes::Arg::Int(p2 as u64, 4),
                ],
            );
            v.int() as u8 != 0
        }
        /// Fills the list with the street props inside the given rectangle.
        fn get_street_props_rect(&self, p0: &mut Vec<Rc<dyn OccupantInterface>>, p1: &GridRect<i32>) -> bool {
            let v = self.core.call(
                31,
                &mut [
                    crate::fakes::Arg::Mut(crate::fakes::addr(&*p0), p0),
                    crate::fakes::Arg::Ref(crate::fakes::addr(p1), p1),
                ],
            );
            v.int() as u8 != 0
        }
        /// Adds a street prop of the given type at the given position and returns it, or `None`.
        fn add_street_prop(&self, p0: u32, p1: &[f32; 3], p2: i32) -> Option<Rc<dyn OccupantInterface>> {
            let v = self.core.call(
                32,
                &mut [
                    crate::fakes::Arg::Int(u64::from(p0), 4),
                    crate::fakes::Arg::Ptr(p1.as_ptr() as usize),
                    crate::fakes::Arg::Int(p2 as u64, 4),
                ],
            );
            (&&crate::fakes::ret::RetOpt::<Rc<dyn OccupantInterface>>::new(v)).value()
        }
        /// Removes all street props from the tile at the given coordinates.
        fn remove_street_props_from_tile(&self, p0: i32, p1: i32) {
            self.core.call(33, &mut [crate::fakes::Arg::Int(p0 as u64, 4), crate::fakes::Arg::Int(p1 as u64, 4)]);
        }
        /// Fills the list with the props belonging to the given building.
        fn get_building_props(
            &self,
            p0: &mut Vec<Rc<dyn OccupantInterface>>,
            p1: Option<&Rc<dyn OccupantInterface>>,
        ) -> bool {
            let v = self.core.call(
                34,
                &mut [
                    crate::fakes::Arg::Mut(crate::fakes::addr(&*p0), p0),
                    match p1 {
                        Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                        None => crate::fakes::Arg::Ptr(0),
                    },
                ],
            );
            v.int() as u8 != 0
        }
        /// Fills the list with the props of the building at the given cell coordinates.
        fn get_building_props_cell(&self, p0: &mut Vec<Rc<dyn OccupantInterface>>, p1: i32, p2: i32) -> bool {
            let v = self.core.call(
                35,
                &mut [
                    crate::fakes::Arg::Mut(crate::fakes::addr(&*p0), p0),
                    crate::fakes::Arg::Int(p1 as u64, 4),
                    crate::fakes::Arg::Int(p2 as u64, 4),
                ],
            );
            v.int() as u8 != 0
        }
        /// Adds a prop occupant to the given building.
        fn add_building_prop(
            &self,
            p0: Option<&Rc<dyn OccupantInterface>>,
            p1: Option<&Rc<dyn OccupantInterface>>,
        ) -> bool {
            let v = self.core.call(
                36,
                &mut [
                    match p0 {
                        Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                        None => crate::fakes::Arg::Ptr(0),
                    },
                    match p1 {
                        Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                        None => crate::fakes::Arg::Ptr(0),
                    },
                ],
            );
            v.int() as u8 != 0
        }
        /// Removes all props belonging to the given building.
        fn remove_building_props(&self, p0: Option<&Rc<dyn OccupantInterface>>) -> bool {
            let v = self.core.call(
                37,
                &mut [match p0 {
                    Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                    None => crate::fakes::Arg::Ptr(0),
                }],
            );
            v.int() as u8 != 0
        }
        /// Removes the props of the building at the given cell coordinates.
        fn remove_building_props_cell(&self, p0: i32, p1: i32) -> bool {
            let v =
                self.core.call(38, &mut [crate::fakes::Arg::Int(p0 as u64, 4), crate::fakes::Arg::Int(p1 as u64, 4)]);
            v.int() as u8 != 0
        }
        /// Removes the given prop from the given building.
        fn remove_building_prop(
            &self,
            p0: Option<&Rc<dyn OccupantInterface>>,
            p1: Option<&Rc<dyn OccupantInterface>>,
        ) -> bool {
            let v = self.core.call(
                39,
                &mut [
                    match p0 {
                        Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                        None => crate::fakes::Arg::Ptr(0),
                    },
                    match p1 {
                        Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                        None => crate::fakes::Arg::Ptr(0),
                    },
                ],
            );
            v.int() as u8 != 0
        }
        /// Writes the prop manager state to the stream.
        fn write(&self, p0: &dyn OStream) -> bool {
            let v = self.core.call(42, &mut [crate::fakes::Arg::Ptr(crate::fakes::addr(p0))]);
            v.int() as u8 != 0
        }
        /// Reads the prop manager state from the stream.
        fn read(&self, p0: &dyn IStream) -> bool {
            let v = self.core.call(43, &mut [crate::fakes::Arg::Ptr(crate::fakes::addr(p0))]);
            v.int() as u8 != 0
        }
        /// Returns the CLSID for this prop manager. The method takes `&self` and does not modify state.
        fn get_gzclsid(&self) -> i32 {
            let v = self.core.call(44, &mut []);
            v.int() as i32
        }
        /// Entry point for incoming `Message2` messages. Returns a `bool` indicating the outcome.
        fn do_message(&self, p0: Option<&Rc<dyn Message2>>) -> bool {
            let v = self.core.call(
                45,
                &mut [match p0 {
                    Some(x) => crate::fakes::Arg::Ref(crate::fakes::addr(&**x), x),
                    None => crate::fakes::Arg::Ptr(0),
                }],
            );
            v.int() as u8 != 0
        }
    }
}
pub use fake_propmanager::FakePropManagerInterface;
