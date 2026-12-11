//! Global service pointers (`SL::spCity`, `SL::spRM`...), set by `SL::OnAppInit1`, `SL::OnCityInit` and the other `SL::On*` functions and read everywhere. Every crate reads them from here, not from a local stand-in.
//! The storage is the game context (`crate::services`, see docs/ARCHITECTURE-TARGET.md section 2): `x()` is `ctx().try_x()` and `set_sp_x(v)` is `ctx().set_x(v)`, so these functions and the context always agree. They stay as the old spelling until the codemod of step S2 rewrites the readers to `ctx()`.
//! They are not process globals. They are the slots of the current thread's context, typed `Option<Rc<dyn ...>>`, because the COM objects are `Rc` and live on the game thread (docs/reference/rodadas.md, decision 2). The game reads them only from that thread, so the behavior is the same.

use crate::*;
use std::cell::RefCell;
use std::rc::Rc;

/// One SL global pointer (the context's slot type).
pub use av_core::Slot as SlSlot;

/// The cheat-code manager interface, slots 3..8: the ones the game directors call. `SL::spCCM` holds the implementation directly.
#[av_derive::fakeable]
pub trait CheatCodeManagerInterface {
    /// Registers the cheat code text `code` under `id`.
    fn register_cheat_code(&self, id: u32, code: &str) -> bool;
    /// Removes the cheat code registered under `id`.
    fn unregister_cheat_code(&self, id: u32) -> bool;
    /// Subscribes `target` to notifications with message id `id`.
    fn add_notification(&self, target: &Rc<dyn av_win::rz::MessageTarget>, id: u32) -> bool;
    /// Unsubscribes `target` from notifications with message id `id`.
    fn remove_notification(&self, target: &Rc<dyn av_win::rz::MessageTarget>, id: u32) -> bool;
    /// Same as `add_notification`, for targets that implement the second message interface.
    fn add_notification2(&self, target: &framework::message2::TargetRef, id: u32) -> bool;
    /// Same as `remove_notification`, for targets that implement the second message interface.
    fn remove_notification2(&self, target: &framework::message2::TargetRef, id: u32) -> bool;
    /// Clears the recorded cheat-code history.
    fn clear_cheat_code_history(&self);
    /// Writes the cheat-code save data into `buf`. With `buf` None it only reports the size needed in `len`. `len` is in/out.
    fn get_cheat_code_save_data(&self, buf: Option<&mut [u8]>, len: &mut u32) -> bool;
    /// Loads cheat-code state from `data`.
    fn set_cheat_code_save_data(&self, save_data: &[u8]) -> bool;
    /// Lists cheat code names. With `*count == 0` it only returns the number of codes and leaves `out` untouched (`out` None is the null array). Otherwise it pushes at most `*count` names into `out`, writes the number written back to `*count`, and returns it.
    fn get_list_of_all_cheat_strings(&self, out: Option<&mut Vec<String>>, count: &mut u32) -> u32;
    /// Runs default cheat-code matching on `text`. `id` is set to 0 first, then to the matched code's id.
    fn do_default_cheat_code_processing(&self, text: &str, id: &mut u32) -> bool;
}

/// The realtime debug display service, looked up in `SL::OnAppInit1`. This port has no realtime debug display, so the slot is typed but stays null, as it does when the service is absent.
#[av_derive::fakeable]
pub trait RealtimeDebugDisplay: Object {
    /// Shows the debug display.
    fn show(&self) -> bool;
    /// Hides the debug display.
    fn hide(&self) -> bool;
    /// Adds `line` to the debug display.
    fn add_line(&self, line: Option<&Rc<dyn framework::string::StringInterface>>) -> bool;
    /// Removes `line` from the debug display.
    fn remove_line(&self, line: Option<&Rc<dyn framework::string::StringInterface>>) -> bool;
}
framework::interface_id!(dyn RealtimeDebugDisplay = crate::ids::IID_IGZREALTIMEDEBUGDISPLAY);

/// The graphics system interface: the slots the game reads.
/// The port's graphic system is `graphic::simgl::graphic_system::GraphicSystemImpl`.
/// Unlike the original game, `av_win::draw::GraphicSystemInterface` is the UI slice of the same interface
/// over av_win's own buffer face; the game code needs the Graphic crate's `BufferInterface` and
/// Draw/PauseDraw, so this one is the face of the graphics system service.
#[av_derive::fakeable]
pub trait GraphicSystemInterface {
    /// Creates a new buffer; always succeeds.
    fn create_buffer(&self) -> Option<Rc<dyn graphic::BufferInterface>>;
    fn active_draw_buffer(&self) -> Option<Rc<dyn graphic::BufferInterface>>;
    /// Reports whether full-screen mode is active.
    fn is_full_screen_mode(&self) -> bool;
    /// Draws a frame.
    fn draw(&self) -> bool;
    fn pause_draw(&self) -> i32;
    fn unpause_draw(&self) -> i32;
    /// Shows or hides the cursor.
    fn show_cursor(&self, show: bool);
    /// Sets the cursor image to `buffer` with the given hot spot. Passing None clears it. The software cursor uses this call to hand over its image.
    fn set_cursor_buffer(&self, buffer: Option<&Rc<dyn graphic::BufferInterface>>, hot_x: i32, hot_y: i32);
    fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32;
    fn convert_native_value_to_rgb(&self, value: u32) -> (u8, u8, u8);
}

impl GraphicSystemInterface for graphic::simgl::graphic_system::GraphicSystemImpl {
    fn create_buffer(&self) -> Option<Rc<dyn graphic::BufferInterface>> {
        Some(graphic::simgl::graphic_system::GraphicSystemImpl::create_buffer(self) as Rc<dyn graphic::BufferInterface>)
    }
    fn active_draw_buffer(&self) -> Option<Rc<dyn graphic::BufferInterface>> {
        graphic::simgl::graphic_system::GraphicSystemImpl::active_draw_buffer(self)
    }
    fn is_full_screen_mode(&self) -> bool {
        graphic::simgl::graphic_system::GraphicSystemImpl::is_full_screen_mode(self)
    }
    fn draw(&self) -> bool {
        graphic::simgl::graphic_system::GraphicSystemImpl::draw(self)
    }
    fn pause_draw(&self) -> i32 {
        graphic::simgl::graphic_system::GraphicSystemImpl::pause_draw(self)
    }
    fn unpause_draw(&self) -> i32 {
        graphic::simgl::graphic_system::GraphicSystemImpl::unpause_draw(self)
    }
    fn show_cursor(&self, show: bool) {
        graphic::simgl::graphic_system::GraphicSystemImpl::show_cursor(self, show);
    }
    fn set_cursor_buffer(&self, buffer: Option<&Rc<dyn graphic::BufferInterface>>, hot_x: i32, hot_y: i32) {
        graphic::simgl::graphic_system::GraphicSystemImpl::set_cursor_buffer(self, buffer.cloned(), hot_x, hot_y);
    }
    fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32 {
        graphic::simgl::graphic_system::GraphicSystemImpl::convert_rgb_value_to_native(self, r, g, b)
    }
    fn convert_native_value_to_rgb(&self, value: u32) -> (u8, u8, u8) {
        graphic::simgl::graphic_system::GraphicSystemImpl::convert_native_value_to_rgb(self, value).unwrap_or((0, 0, 0))
    }
}

/// The command server service (`SL::spCommandServer`). The implementation is `av_lib::gz_command::CommandServerImpl`. Every slot is required; test fakes answer `unreachable!` for the slots they never see. One trait serves all readers.
#[av_derive::fakeable]
pub trait CommandServerInterface {
    /// Creates a new command parameter set.
    fn create_command_parameter_set(&self) -> Rc<dyn CommandParameterSetInterface>;
    fn register_command(&self, id: u32, name: &str, description: Option<&str>) -> bool;
    /// Registers the `(id, name, description)` entries of `table`, up to `count` of them or the first with id 0 or an empty name.
    fn register_commands(&self, table: &[(u32, &str, Option<&str>)], count: u32) -> bool;
    /// Registers parameter info text for command `id`.
    fn register_command_parameter_info(&self, id: u32, info: Option<&str>) -> bool;
    fn unregister_command(&self, id: u32) -> bool;
    /// Unregisters the commands listed in `table`. Callers do not read the result, so none is returned.
    fn unregister_commands(&self, table: &[(u32, &str)]);
    fn get_command_info(&self, id: u32, name: &mut EngineString, description: Option<&mut EngineString>) -> bool;
    /// Returns the id of the command named `name`, or 0 if none matches.
    fn get_command_id(&self, name: &EngineString) -> u32;
    /// Appends the ids of all registered commands to `out`.
    fn enumerate_commands(&self, out: &mut Vec<u32>);
    /// Registers command generator `g`.
    fn register_command_generator(&self, g: Option<Rc<dyn CommandGeneratorInterface>>) -> bool;
    /// Unregisters command generator `g`.
    fn unregister_command_generator(&self, g: Option<Rc<dyn CommandGeneratorInterface>>) -> bool;
    /// Returns the current command dispatcher, if any.
    fn get_command_dispatcher(&self) -> Option<Rc<dyn CommandDispatcher>>;
    /// Sets the command dispatcher to `d`.
    fn set_command_dispatcher(&self, d: Option<Rc<dyn CommandDispatcher>>) -> bool;
    /// Executes command `id` with the given parameter sets and returns the dispatcher's result. Returns 2 when no dispatcher is set.
    fn execute_command_params(
        &self,
        id: u32,
        params: Option<Rc<dyn CommandParameterSetInterface>>,
        output: Option<Rc<dyn CommandParameterSetInterface>>,
    ) -> i32;
    /// With two null parameter sets, as every caller does; they ignore the result
    /// (here `!= 0`).
    fn execute_command_id(&self, id: u32) -> bool {
        self.execute_command_params(id, None, None) != 0
    }
    fn execute_command(&self, cmd: &str, len: u32, params: Option<&Rc<dyn CommandParameterSetInterface>>) -> i32;
    /// Runs the formatted command. The integer
    /// varargs in `args`, in order.
    fn execute_command_formatted(
        &self,
        fmt: &str,
        params: Option<&Rc<dyn CommandParameterSetInterface>>,
        args: &[i32],
    ) -> i32;
    fn convert_command_to_string(
        &self,
        id: u32,
        params: &dyn CommandParameterSetInterface,
        out: &mut EngineString,
    ) -> bool;
}
// The command server interface, retrieved through its system service id.
framework::interface_id!(dyn CommandServerInterface = 0xcb90_253a);

/// Command dispatcher interface.
#[av_derive::fakeable]
pub trait CommandDispatcher {
    fn init(&self) -> bool;
    fn shutdown(&self) -> bool;
    fn execute_command(
        &self,
        id: u32,
        params: Option<Rc<dyn CommandParameterSetInterface>>,
        output: Option<Rc<dyn CommandParameterSetInterface>>,
    ) -> i32;
}

/// Command generator interface (slots 3..6): the methods the command server calls on each registered generator.
#[av_derive::fakeable]
pub trait CommandGeneratorInterface {
    fn init(&self) -> bool;
    fn shutdown(&self) -> bool;
    fn command_registered(&self, id: u32, name: &EngineString, info: &EngineString) -> bool;
    fn command_unregistered(&self, id: u32, name: &EngineString, info: &EngineString) -> bool;
}

/// Interface id of the command face of a command-dispatcher message. Message handlers query for it to tell a command from a plain message. The same object also answers the query for 0x0b903cc5.
pub const IID_IGZ_COMMAND_MESSAGE: u32 = 0x4b99446a;
/// CommandDispatcherObject (the other IID the message answers).
pub const IID_IGZ_COMMAND_DISPATCHER_OBJECT: u32 = 0x0b903cc5;

/// The command message face: the two parameter sets the dispatcher put in the message, read by
/// the receivers via `command_parameters`.
#[av_derive::fakeable]
pub trait CommandMessage {
    /// `GetVoid1()`: the input parameter set.
    fn command_parameters(&self) -> Rc<dyn CommandParameterSetInterface>;
    /// `GetVoid2()`: the output parameter set.
    fn command_output(&self) -> Rc<dyn CommandParameterSetInterface>;
}
framework::interface_id!(dyn CommandMessage = IID_IGZ_COMMAND_MESSAGE);

/// `msg->the interface lookup (0x4b99446a, &p)` on a Message2: the command face, if the message is
/// a command (Message2CommandDispatcherMessage).
pub fn command_message_face(m: &framework::message2::MessageRef) -> Option<Rc<dyn CommandMessage>> {
    framework::object::RoleLookup::role::<dyn CommandMessage>(&m.query_message_face(IID_IGZ_COMMAND_MESSAGE)?)
}

/// Fetches the resource for `key` from `SL::spRM` and returns it as `I`, through the resource manager's `GetResource` and the interface query. Panics if `SL::spRM` is null.
pub fn get_resource<I: framework::object::InterfaceId + ?Sized>(key: &PersistResourceKey) -> Option<Rc<I>> {
    let rm = crate::services::ctx().try_rm().expect("SL::spRM is null (the original does not check)");
    rm_get::<I>(&*rm, key)
}

/// `rm->GetResource(key, I::IID, &out, 0, 0)` typed, on a resource manager the caller kept.
pub fn rm_get<I: framework::object::InterfaceId + ?Sized>(
    rm: &dyn persist::iface::PersistResourceManagerInterface,
    key: &PersistResourceKey,
) -> Option<Rc<I>> {
    let mut out = None;
    if !rm.get_resource(key, I::IID, &mut out, 0, None) {
        return None;
    }
    framework::object::RoleLookup::role::<I>(&out?)
}

/// Typed lookup of a private resource by key, returning it as the requested interface `I`.
pub fn get_private_resource<I: framework::object::InterfaceId + ?Sized>(key: &PersistResourceKey) -> Option<Rc<I>> {
    let rm = crate::services::ctx().try_rm().expect("SL::spRM is null (the original does not check)");
    let mut out = None;
    if !rm.get_private_resource(key, I::IID, &mut out, 0, None) {
        return None;
    }
    framework::object::RoleLookup::role::<I>(&out?)
}

/// A typed `GetResource` closure of [`FnResourceManager`]: the resource as a COM object, which the
/// manager then queries for the asked IID (the interface lookup the real one does).
pub type FnGetResourceTyped = Box<dyn Fn(&PersistResourceKey, u32) -> Option<Rc<dyn framework::Object>>>;

/// A `GetResource`-style closure of [`FnResourceManager`]: the resource of a key and type.
/// The `GetAvailableResourceList` key-listing closure of [`FnResourceManager`].
type AvailableKeysFn = Box<dyn Fn() -> Vec<PersistResourceKey>>;
type ResourceFn = Box<dyn Fn(&PersistResourceKey, u32) -> Option<framework::DynObj>>;
/// The `FindDBSegment` closure of [`FnResourceManager`].
type FindSegmentFn = Box<dyn Fn(&PersistResourceKey) -> Option<Rc<dyn persist::iface::PersistDBSegment>>>;
/// The read `OpenDBRecord` closure of [`FnResourceManager`].
type OpenRecordFn = Box<dyn Fn(&PersistResourceKey) -> Option<Rc<dyn persist::iface::PersistDBRecord>>>;
/// The write-flag `OpenDBRecord` closure of [`FnResourceManager`].
type OpenRecordRwFn = Box<dyn Fn(&PersistResourceKey, bool) -> Option<Rc<dyn persist::iface::PersistDBRecord>>>;

/// A resource manager made of closures, for the tests of the crates below `av_res`
/// (whose fakes used to sit in the `dyn Any` slot): `get_resource_typed` and the segment lookup by key.
/// Every other slot, and a slot without its closure, is `unreachable!` with the address
/// (a test fake: no test reaches it).
#[derive(Default)]
pub struct FnResourceManager {
    pub get_resource: Option<ResourceFn>,
    /// `get_resource_typed`: used when `get_resource` is None; the object is queried for
    /// the IID (the interface lookup), so a resource that does not answer it fails as in the original.
    pub get_resource_typed: Option<FnGetResourceTyped>,
    /// `get_private_resource`, e.g. the string loader's LTEXT fetch.
    pub get_private_resource: Option<ResourceFn>,
    pub find_db_segment: Option<FindSegmentFn>,
    /// Every key the closure lists, kept when the filter's `IsKeyIncluded` (or the type) accepts
    /// it, in the closure's order.
    pub available_keys: Option<AvailableKeysFn>,
    /// The record of the key for reading, None when there is none.
    pub open_db_record: Option<OpenRecordFn>,
    /// The record opened with its write flag: used when `open_db_record` is None (or the
    /// call writes); None is the false return.
    pub open_db_record_rw: Option<OpenRecordRwFn>,
}

impl FnResourceManager {
    /// Only `GetResource`.
    pub fn get_resource(f: impl Fn(&PersistResourceKey, u32) -> Option<framework::DynObj> + 'static) -> Rc<Self> {
        Rc::new(FnResourceManager { get_resource: Some(Box::new(f)), ..Default::default() })
    }
    /// Only `GetResource`, typed.
    pub fn get_resource_typed(
        f: impl Fn(&PersistResourceKey, u32) -> Option<Rc<dyn framework::Object>> + 'static,
    ) -> Rc<Self> {
        Rc::new(FnResourceManager { get_resource_typed: Some(Box::new(f)), ..Default::default() })
    }
}

mod fn_rm {
    use super::FnResourceManager;
    use persist::iface::*;
    use std::rc::Rc;

    // A test fake: no face, no count (the Object defaults).
    impl Object for FnResourceManager {}

    impl PersistResourceManagerInterface for FnResourceManager {
        fn get_resource(
            &self,
            key: &PersistResourceKey,
            iid: u32,
            out: ResourceOut,
            flags: u32,
            outer: Option<&Rc<dyn Object>>,
        ) -> bool {
            let _ = (flags, outer);
            if let Some(f) = &self.get_resource {
                *out = f(key, iid);
                return out.is_some();
            }
            match &self.get_resource_typed {
                // the object's interface lookup (a boundary: the IID is the caller's)
                Some(f) => {
                    *out = f(key, iid).and_then(|u| u.by_id(iid));
                    out.is_some()
                }
                None => unreachable!("FnResourceManager without GetResource (+0x18): {key:?} {iid:#x}"),
            }
        }
        fn get_resource_unknown(&self, key: &PersistResourceKey, iid: u32) -> Option<Rc<dyn Object>> {
            match &self.get_resource_typed {
                Some(f) if self.get_resource.is_none() => f(key, iid).filter(|u| u.clone().by_id(iid).is_some()),
                _ => {
                    // the object the closure hands out for the interface
                    let mut out = None;
                    if !self.get_resource(key, iid, &mut out, 0, None) {
                        return None;
                    }
                    out
                }
            }
        }
        fn get_private_resource(
            &self,
            key: &PersistResourceKey,
            iid: u32,
            out: ResourceOut,
            flags: u32,
            outer: Option<&Rc<dyn Object>>,
        ) -> bool {
            match &self.get_private_resource {
                Some(f) => {
                    *out = f(key, iid);
                    let _ = (flags, outer);
                    out.is_some()
                }
                None => {
                    unreachable!("FnResourceManager without GetPrivateResource (+0x020): {key:?} {iid:#x}")
                }
            }
        }
        fn get_new_resource(
            &self,
            key: &PersistResourceKey,
            iid: u32,
            out: ResourceOut,
            flags: u32,
            outer: Option<&Rc<dyn Object>>,
        ) -> bool {
            let _ = (key, iid, out, flags, outer);
            unreachable!("FnResourceManager has no GetNewResource (+0x028)")
        }
        fn get_new_resource_2(
            &self,
            type_id: u32,
            iid: u32,
            out: ResourceOut,
            flags: u32,
            outer: Option<&Rc<dyn Object>>,
        ) -> bool {
            let _ = (type_id, iid, out, flags, outer);
            unreachable!("FnResourceManager has no GetNewResource (+0x030)")
        }
        fn register_resource(&self, key: &PersistResourceKey, res: &Rc<dyn PersistResourceInterface>) -> bool {
            let _ = (key, res);
            unreachable!("FnResourceManager has no RegisterResource (+0x038)")
        }
        fn register_resource_2(&self, res: Option<&Rc<dyn PersistResourceInterface>>) -> bool {
            let _ = (res,);
            unreachable!("FnResourceManager has no RegisterResource (+0x040)")
        }
        fn unregister_resource(&self, key: &PersistResourceKey) -> bool {
            let _ = (key,);
            unreachable!("FnResourceManager has no UnregisterResource (+0x048)")
        }
        fn has_registered_resource(&self, key: &PersistResourceKey) -> bool {
            let _ = (key,);
            unreachable!("FnResourceManager has no HasRegisteredResource (+0x050)")
        }
        fn save(&self, key: &PersistResourceKey, seg: &Rc<dyn PersistDBSegment>) -> bool {
            let _ = (key, seg);
            unreachable!("FnResourceManager has no Save (+0x058)")
        }
        fn save_2(&self, keys: &Rc<dyn PersistResourceKeyListInterface>, seg: &Rc<dyn PersistDBSegment>) -> bool {
            let _ = (keys, seg);
            unreachable!("FnResourceManager has no Save (+0x060)")
        }
        fn save_resource(
            &self,
            res: Option<&Rc<dyn PersistResourceInterface>>,
            key: &PersistResourceKey,
            seg: &Rc<dyn PersistDBSegment>,
        ) -> bool {
            let _ = (res, key, seg);
            unreachable!("FnResourceManager has no SaveResource (+0x068)")
        }
        fn test_for_key(&self, key: &PersistResourceKey) -> bool {
            let _ = (key,);
            unreachable!("FnResourceManager has no TestForKey (+0x070)")
        }
        fn get_resource_list(
            &self,
            filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
        ) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
            let _ = (filter,);
            unreachable!("FnResourceManager has no GetResourceList (+0x078)")
        }
        fn get_resource_list_for_type(&self, type_id: u32) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
            let _ = (type_id,);
            unreachable!("FnResourceManager has no GetResourceListForType (+0x080)")
        }
        fn get_available_resource_list(
            &self,
            filter: Option<&Rc<dyn PersistResourceKeyFilter>>,
        ) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
            let Some(keys) = &self.available_keys else {
                unreachable!("FnResourceManager has no GetAvailableResourceList (+0x088)")
            };
            let list = PersistResourceKeyList::new();
            for k in keys() {
                if filter.is_none_or(|f| f.is_key_included(&k)) {
                    list.insert(&k);
                }
            }
            Some(list as Rc<dyn PersistResourceKeyListInterface>)
        }
        fn get_available_resource_list_for_type(
            &self,
            type_id: u32,
        ) -> Option<Rc<dyn PersistResourceKeyListInterface>> {
            let Some(keys) = &self.available_keys else {
                unreachable!("FnResourceManager has no GetAvailableResourceListForType (+0x090)")
            };
            let list = PersistResourceKeyList::new();
            for k in keys().into_iter().filter(|k| k.type_id == type_id) {
                list.insert(&k);
            }
            Some(list as Rc<dyn PersistResourceKeyListInterface>)
        }
        fn register_object_factory(
            &self,
            clsid: u32,
            type_id: u32,
            factory: Option<&Rc<dyn PersistResourceFactory>>,
        ) -> bool {
            let _ = (clsid, type_id, factory);
            unreachable!("FnResourceManager has no RegisterObjectFactory (+0x098)")
        }
        fn unregister_object_factory(&self, clsid: u32) -> bool {
            let _ = (clsid,);
            unreachable!("FnResourceManager has no UnregisterObjectFactory (+0x0a0)")
        }
        fn find_object_factory(&self, res: &dyn PersistResourceInterface) -> Option<Rc<dyn PersistResourceFactory>> {
            let _ = (res,);
            unreachable!("FnResourceManager has no FindObjectFactory (+0x0a8)")
        }
        fn find_object_factory_2(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistResourceFactory>> {
            let _ = (key,);
            unreachable!("FnResourceManager has no FindObjectFactory (+0x0b0)")
        }
        fn find_object_factory_3(&self, type_id: u32) -> Option<Rc<dyn PersistResourceFactory>> {
            let _ = (type_id,);
            unreachable!("FnResourceManager has no FindObjectFactory (+0x0b8)")
        }
        fn get_factory_count(&self) -> u32 {
            unreachable!("FnResourceManager has no GetFactoryCount (+0x0c0)")
        }
        fn get_factory_by_index(&self, i: u32) -> Option<Rc<dyn PersistResourceFactory>> {
            let _ = (i,);
            unreachable!("FnResourceManager has no GetFactoryByIndex (+0x0c8)")
        }
        fn register_db_segment(&self, seg: &Rc<dyn PersistDBSegment>) -> bool {
            let _ = (seg,);
            unreachable!("FnResourceManager has no RegisterDBSegment (+0x0d0)")
        }
        fn register_db_segment_front(&self, seg: &Rc<dyn PersistDBSegment>) -> bool {
            let _ = (seg,);
            unreachable!("FnResourceManager has no RegisterDBSegmentFront (+0x0d8)")
        }
        fn register_db_segment_back(&self, seg: &Rc<dyn PersistDBSegment>) -> bool {
            let _ = (seg,);
            unreachable!("FnResourceManager has no RegisterDBSegmentBack (+0x0e0)")
        }
        fn unregister_db_segment(&self, seg: &Rc<dyn PersistDBSegment>) -> bool {
            let _ = (seg,);
            unreachable!("FnResourceManager has no UnregisterDBSegment (+0x0e8)")
        }
        fn test_db_segment(&self, seg: &Rc<dyn PersistDBSegment>) -> bool {
            let _ = (seg,);
            unreachable!("FnResourceManager has no TestDBSegment (+0x0f0)")
        }
        fn find_db_segment(&self, key: &PersistResourceKey) -> Option<Rc<dyn PersistDBSegment>> {
            match &self.find_db_segment {
                Some(f) => f(key),
                None => unreachable!("FnResourceManager without FindDBSegment(key) (+0xf8): {key:?}"),
            }
        }
        fn find_db_segment_2(&self, segment_id: u32) -> Option<Rc<dyn PersistDBSegment>> {
            let _ = (segment_id,);
            unreachable!("FnResourceManager has no FindDBSegment (+0x100)")
        }
        fn get_segment_count(&self) -> u32 {
            unreachable!("FnResourceManager has no GetSegmentCount (+0x108)")
        }
        fn get_segment_by_index(&self, i: u32) -> Option<Rc<dyn PersistDBSegment>> {
            let _ = (i,);
            unreachable!("FnResourceManager has no GetSegmentByIndex (+0x110)")
        }
        fn enumerate_db_segments(&self, out: Option<&mut Vec<Rc<dyn PersistDBSegment>>>, count: &mut u32) -> u32 {
            let _ = (out, count);
            unreachable!("FnResourceManager has no EnumerateDBSegments (+0x118)")
        }
        fn enumerate_db_segments_2(&self, f: &mut dyn FnMut(&Rc<dyn PersistDBSegment>) -> bool) -> u32 {
            let _ = (f,);
            unreachable!("FnResourceManager has no EnumerateDBSegments (+0x120)")
        }
        fn open_db_record(
            &self,
            key: &PersistResourceKey,
            out: &mut Option<Rc<dyn PersistDBRecord>>,
            write: bool,
        ) -> bool {
            match (&self.open_db_record, &self.open_db_record_rw) {
                (Some(f), _) if !write => {
                    *out = f(key);
                    out.is_some()
                }
                (_, Some(f)) => {
                    *out = f(key, write);
                    out.is_some()
                }
                _ => unreachable!("FnResourceManager has no OpenDBRecord (+0x128) for {key:?} (write {write})"),
            }
        }
        fn close_db_record(&self, key: &PersistResourceKey, rec: &mut Option<Rc<dyn PersistDBRecord>>) -> bool {
            let _ = (key, rec);
            unreachable!("FnResourceManager has no CloseDBRecord (+0x130)")
        }
        fn add_cache_strategy(&self, s: Option<&Rc<dyn PersistCacheStrategy>>) -> bool {
            let _ = (s,);
            unreachable!("FnResourceManager has no AddCacheStrategy (+0x138)")
        }
        fn remove_cache_strategy(&self, s: Option<&Rc<dyn PersistCacheStrategy>>) -> bool {
            let _ = (s,);
            unreachable!("FnResourceManager has no RemoveCacheStrategy (+0x140)")
        }
        fn is_garbage_collection_active(&self) -> bool {
            unreachable!("FnResourceManager has no IsGarbageCollectionActive (+0x148)")
        }
        fn set_garbage_collection_active(&self, on: bool) -> bool {
            let _ = (on,);
            unreachable!("FnResourceManager has no SetGarbageCollectionActive (+0x150)")
        }
        fn force_garbage_collection(&self) -> bool {
            unreachable!("FnResourceManager has no ForceGarbageCollection (+0x158)")
        }
    }
}

/// A second `GetSystemService(sid, iid, &p)` source after the game context, for unit tests that
/// answer a pair with a closure. It answers the face (`(Rc<T> as framework::DynObj)`) when the pair is
/// known, and `None` otherwise. The game installs none: the app's services and
/// their faces are in the context (`ctx().service`, the one registry; avenue `rz` writes there).
/// A test bridge: its one user left logs each lookup into a fixture recorded from the original
/// (av_lib `command_support` `tests_tool`), which a registered face cannot do.
pub type SystemServiceLookup = Rc<dyn Fn(u32, u32) -> Option<framework::DynObj>>;

thread_local! {
    static SYSTEM_SERVICE_LOOKUP: RefCell<Option<SystemServiceLookup>> = const { RefCell::new(None) };
}

/// Installs the [`SystemServiceLookup`] (`None` = no framework).
pub fn set_system_service_lookup(f: Option<SystemServiceLookup>) {
    let old = SYSTEM_SERVICE_LOOKUP.try_with(|c| c.replace(f)).ok();
    drop(old);
}

/// `GetSystemService(sid, iid)` typed: `None` without a framework (`GetFramework()` null), for an
/// unknown pair, or when the face is not an `Rc<T>` (a failed the interface lookup).
///
/// A shim over the one registry, the context (`ctx().service_any`: what the app's
/// `crate::services::ctx().add_service_face_any`, the test World and the typed registrations fill), then a test's
/// [`SystemServiceLookup`].
pub fn get_system_service<T: framework::concrete_slot::Role + ?Sized>(sid: u32, iid: u32) -> Option<Rc<T>> {
    if let Some(r) = crate::services::ctx().service_any::<T>(sid, iid) {
        return Some(r);
    }
    test_system_service::<T>(sid, iid)
}

/// Typed shim over the single service registry. Resolution order: first the context's service registry (the face registered for the id, then that service's the interface lookup), then a test's [`SystemServiceLookup`] (the face of the id, then the id's `Rc<dyn Object>` queried for `I`). New code should query `ctx().service` directly.
pub fn system_service<I: framework::object::InterfaceId + framework::concrete_slot::Role + ?Sized>(
    sid: u32,
) -> Option<Rc<I>> {
    if let Some(r) = crate::services::ctx().service::<I>(sid) {
        return Some(r);
    }
    if let Some(r) = test_system_service::<I>(sid, I::IID) {
        return Some(r);
    }
    framework::object::role::<I, _>(&test_system_service::<dyn framework::Object>(sid, I::IID)?)
}

// the test bridge above: its face read back as `T` (the caller names the type and the IID apart)
pub(crate) fn test_system_service<T: framework::concrete_slot::Role + ?Sized>(sid: u32, iid: u32) -> Option<Rc<T>> {
    let f = SYSTEM_SERVICE_LOOKUP.try_with(|c| c.borrow().clone()).ok().flatten()?;
    framework::object::RoleLookup::role::<T>(&f(sid, iid)?)
}

/// The sound system interface, the type of the sound service and the global sound accessor: one
/// trait for the interface (av_win's, with the methods the readers use: event dispatch, posting
/// events, and creating events).
pub use av_win::services::{SndEventStd, SndSysInterface};

/// The engine's SndSys (`sound` crate) seen as SndSysInterface: what `SL::spSS` and `SS()` hold.
pub struct SndSysFace(pub Rc<sound::gzsound::sys::SndSys>);

impl SndSysInterface for SndSysFace {
    /// Creates a standard sound event with the given id and four data values, and returns it as the requested interface `iid`. Returns `None` when no event is produced.
    fn event_create(&self, id: u32, iid: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> Option<Rc<dyn SndEventStd>> {
        let e = self.0.event_create(id, d1, d2, d3, d4);
        if !sound::gzsound::event::SndEvent::answers(iid) {
            return None;
        }
        Some(e as Rc<dyn SndEventStd>)
    }
    /// Returns this sound system viewed as the 3D listener interface, since the sound system implements it.
    fn as_snd3d_listener_object(&self) -> Option<Rc<sound::gzsound::sys::SndSys>> {
        Some(self.0.clone())
    }
    /// Performs the given sound event directly, as opposed to posting it.
    fn do_event(&self, event: &Rc<dyn SndEventStd>) -> bool {
        let e = event.clone().snd_event().unwrap_or_else(|| panic!("DoEvent: not a cGZSndEventStd"));
        self.0.do_event(&e)
    }
    /// Performs a sound event built from the id and four data values directly.
    fn do_event_data(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> bool {
        self.0.do_event_data(id, d1, d2, d3, d4)
    }
    /// Posts the given sound event without checking for null; it is dereferenced unconditionally.
    fn post_event(&self, event: Option<&Rc<dyn SndEventStd>>) -> bool {
        let e = event.expect("PostEvent(nullptr): the original dereferences the event").clone();
        let e = e.snd_event().unwrap_or_else(|| panic!("PostEvent: not a cGZSndEventStd"));
        self.0.post_event(e)
    }
    /// Posts a sound event built from the id and four data values.
    fn post_event_data(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> bool {
        self.0.post_event_data(id, d1, d2, d3, d4)
    }
}

/// Posts event `id` with four data values (`d1` to `d4`) to the sound system `ss`.
pub fn ss_post_event_data(ss: &dyn SndSysInterface, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> bool {
    ss.post_event_data(id, d1, d2, d3, d4)
}

#[cfg(test)]
mod typed_resource_tests;
