use super::*;
use framework::Object;
use std::ffi::{c_char, c_void};

#[derive(Default)]
pub(super) struct Log(pub(super) RefCell<Vec<String>>);
impl Log {
    fn push(&self, s: String) {
        self.0.borrow_mut().push(s);
    }
}

struct Ms2(Rc<Log>);
impl MessageServer2Interface for Ms2 {
    fn message_send(&self, _: &MessageRef) -> bool {
        unreachable!()
    }
    fn message_post(&self, _: &MessageRef, _: bool) -> bool {
        unreachable!()
    }
    fn add_notification(&self, _: &TargetRef, t: u32) -> bool {
        self.0.push(format!("add {t:#x}"));
        true
    }
    fn remove_notification(&self, _: &TargetRef, t: u32) -> bool {
        self.0.push(format!("remove {t:#x}"));
        true
    }
    fn general_message_post_to_target(&self, _: &MessageRef, _: &TargetRef) -> bool {
        unreachable!()
    }
    fn cancel_general_message_posts_to_target(&self, _: &TargetRef) -> bool {
        unreachable!()
    }
    fn on_tick(&self, _: u32) -> bool {
        unreachable!()
    }
    fn get_message_queue_size(&self) -> u32 {
        unreachable!()
    }
    fn set_always_clear_queue_on_tick(&self, _: bool) {
        unreachable!()
    }
}

struct Cs(Rc<Log>);
impl CommandServerReg for Cs {
    fn register_command(&self, id: u32, _: &str, d: Option<&str>) -> bool {
        assert!(d.is_none());
        self.0.push(format!("reg {id:#x}"));
        true
    }
    fn unregister_command(&self, id: u32) -> bool {
        self.0.push(format!("unreg {id:#x}"));
        true
    }
    fn convert_command_to_string(
        &self,
        _: u32,
        _: &(dyn av_iface::CommandParameterSetInterface + 'static),
        _: &mut framework::EngineString,
    ) -> bool {
        unreachable!("test fake: convert_command_to_string outside this test")
    }
    fn create_command_parameter_set(&self) -> std::rc::Rc<dyn av_iface::CommandParameterSetInterface + 'static> {
        unreachable!("test fake: create_command_parameter_set outside this test")
    }
    fn enumerate_commands(&self, _: &mut Vec<u32>) {
        unreachable!("test fake: enumerate_commands outside this test")
    }
    fn execute_command(
        &self,
        _: &str,
        _: u32,
        _: Option<&std::rc::Rc<dyn av_iface::CommandParameterSetInterface>>,
    ) -> i32 {
        unreachable!("test fake: execute_command outside this test")
    }
    fn execute_command_formatted(
        &self,
        _: &str,
        _: Option<&std::rc::Rc<dyn av_iface::CommandParameterSetInterface>>,
        _: &[i32],
    ) -> i32 {
        unreachable!("test fake: execute_command_formatted outside this test")
    }
    fn execute_command_params(
        &self,
        _: u32,
        _: Option<std::rc::Rc<dyn av_iface::CommandParameterSetInterface + 'static>>,
        _: Option<std::rc::Rc<dyn av_iface::CommandParameterSetInterface + 'static>>,
    ) -> i32 {
        unreachable!("test fake: execute_command_params outside this test")
    }
    fn get_command_dispatcher(&self) -> Option<std::rc::Rc<dyn av_iface::sl::CommandDispatcher + 'static>> {
        unreachable!("test fake: get_command_dispatcher outside this test")
    }
    fn get_command_id(&self, _: &framework::EngineString) -> u32 {
        unreachable!("test fake: get_command_id outside this test")
    }
    fn get_command_info(
        &self,
        _: u32,
        _: &mut framework::EngineString,
        _: Option<&mut framework::EngineString>,
    ) -> bool {
        unreachable!("test fake: get_command_info outside this test")
    }
    fn register_command_generator(
        &self,
        _: Option<std::rc::Rc<dyn av_iface::sl::CommandGeneratorInterface + 'static>>,
    ) -> bool {
        unreachable!("test fake: register_command_generator outside this test")
    }
    fn register_command_parameter_info(&self, _: u32, _: Option<&str>) -> bool {
        unreachable!("test fake: register_command_parameter_info outside this test")
    }
    fn register_commands(&self, _: &[(u32, &str, Option<&str>)], _: u32) -> bool {
        unreachable!("test fake: register_commands outside this test")
    }
    fn set_command_dispatcher(&self, _: Option<std::rc::Rc<dyn av_iface::sl::CommandDispatcher + 'static>>) -> bool {
        unreachable!("test fake: set_command_dispatcher outside this test")
    }
    fn unregister_command_generator(
        &self,
        _: Option<std::rc::Rc<dyn av_iface::sl::CommandGeneratorInterface + 'static>>,
    ) -> bool {
        unreachable!("test fake: unregister_command_generator outside this test")
    }
    fn unregister_commands(&self, _: &[(u32, &str)]) {
        unreachable!("test fake: unregister_commands outside this test")
    }
}

pub(super) struct Fw(pub(super) Rc<Log>);
impl CommandSupportFramework for Fw {
    fn get_win_mgr(&self) -> Option<Rc<dyn CommandWinMgr>> {
        unreachable!()
    }
    fn get_canvas(&self) -> Option<Rc<dyn CommandCanvas>> {
        unreachable!()
    }
    fn get_command_server(&self) -> Option<Rc<dyn CommandServerReg>> {
        self.0.push("svc cs".into());
        Some(Rc::new(Cs(self.0.clone())))
    }
    fn get_graphic_system2(&self) -> Option<Rc<dyn CommandGraphicSystem>> {
        unreachable!()
    }
    fn get_message_server2(&self) -> Option<Rc<dyn MessageServer2Interface>> {
        self.0.push("svc ms2".into());
        Some(Rc::new(Ms2(self.0.clone())))
    }
    fn create_window_from_script(
        &self,
        _: &PersistResourceKey,
        _: &Rc<dyn CommandWin>,
        _: u32,
    ) -> Option<Rc<dyn CommandWin>> {
        unreachable!()
    }
    fn game_delay(&self, _: u32, _: bool) {
        unreachable!()
    }
    fn make_variant_sint32(&self, _: i32) -> Rc<dyn VariantInterface> {
        unreachable!()
    }
    fn set_debug_level(&self, _: i32) {
        unreachable!()
    }
    fn get_lua_script_server(&self) -> Option<Rc<dyn CommandLuaScriptServer>> {
        unreachable!()
    }
    fn with_utility_services(&self, _: &mut dyn FnMut(&crate::utility::UtilityServices<'_>)) {
        unreachable!()
    }
}

/// Shutdown is expected to emit `RemoveNotification` for each key of the map in ascending key order, followed by `RemoveAllNotifications`, and the map ends up empty. `MessageWaitInfo` copies the two sets.
#[test]
fn misc_shutdown_removes_waited_messages_first() {
    let log = Rc::new(Log::default());
    let sup = MiscCommandSystemSupport::new(Some(Rc::new(Fw(log.clone()))));
    sup.init();
    let mut info = MessageWaitInfo::default();
    info.pending.insert("b".into());
    info.pending.insert("a".into());
    info.received.insert("z".into());
    let copy = info.clone();
    assert_eq!(copy, info);
    assert_eq!(copy.pending.iter().cloned().collect::<Vec<_>>(), ["a", "b"]);
    sup.wait_infos.borrow_mut().insert(0x30, info.clone());
    sup.wait_infos.borrow_mut().insert(0x10, MessageWaitInfo::default());
    log.0.borrow_mut().clear();
    sup.shutdown();
    let l = log.0.borrow();
    assert_eq!(&l[..3], ["remove 0x10", "remove 0x30", "svc ms2"]);
    assert_eq!(l.iter().filter(|s| s.starts_with("remove")).count(), 2 + 34);
    assert_eq!(l.iter().filter(|s| s.starts_with("unreg")).count(), 33);
    assert!(sup.wait_infos.borrow().is_empty());
    assert!(sup.message_server.borrow().is_none());
    assert!(sup.command_server.borrow().is_some());
}

struct Var(String);
struct Params(Vec<u32>, RefCell<Vec<u32>>);
// Generated fakes of the `fn` lines of the av_iface traits (gz.rs).
impl Object for Var {}
impl VariantInterface for Var {
    fn get_type(&self) -> u32 {
        unreachable!("get_type")
    }
    fn get_count(&self) -> u32 {
        unreachable!("get_count")
    }
    fn erase(&self) -> bool {
        unreachable!("erase")
    }
    fn copy_from(&self, _a0: &dyn VariantInterface) -> bool {
        unreachable!("copy_from")
    }
    fn create_copy(&self, _a0: &mut Option<Rc<dyn VariantInterface>>) -> bool {
        unreachable!("create_copy")
    }
    fn can_get_val(&self, _a0: u32) -> bool {
        unreachable!("can_get_val")
    }
    fn get_val_bool(&self, _a0: &mut bool) -> u32 {
        unreachable!("get_val_bool")
    }
    fn get_val_bool_2(&self) -> bool {
        unreachable!("get_val_bool_2")
    }
    fn set_val_bool(&self, _a0: bool) -> u32 {
        unreachable!("set_val_bool")
    }
    fn get_val_uint8(&self, _a0: &mut u8) -> u32 {
        unreachable!("get_val_uint8")
    }
    fn get_val_uint8_2(&self) -> u8 {
        unreachable!("get_val_uint8_2")
    }
    fn set_val_uint8(&self, _a0: u8) -> u32 {
        unreachable!("set_val_uint8")
    }
    fn get_val_sint8(&self, _a0: &mut i8) -> u32 {
        unreachable!("get_val_sint8")
    }
    fn get_val_sint8_2(&self) -> i8 {
        unreachable!("get_val_sint8_2")
    }
    fn set_val_sint8(&self, _a0: i8) -> u32 {
        unreachable!("set_val_sint8")
    }
    fn get_val_uint16(&self, _a0: &mut u16) -> u32 {
        unreachable!("get_val_uint16")
    }
    fn get_val_uint16_2(&self) -> u16 {
        unreachable!("get_val_uint16_2")
    }
    fn set_val_uint16(&self, _a0: u16) -> u32 {
        unreachable!("set_val_uint16")
    }
    fn get_val_sint16(&self, _a0: &mut i16) -> u32 {
        unreachable!("get_val_sint16")
    }
    fn get_val_sint16_2(&self) -> i16 {
        unreachable!("get_val_sint16_2")
    }
    fn set_val_sint16(&self, _a0: i16) -> u32 {
        unreachable!("set_val_sint16")
    }
    fn get_val_uint32(&self, _a0: &mut u32) -> u32 {
        unreachable!("get_val_uint32")
    }
    fn get_val_uint32_2(&self) -> u32 {
        unreachable!("get_val_uint32_2")
    }
    fn set_val_uint32(&self, _a0: u32) -> u32 {
        unreachable!("set_val_uint32")
    }
    fn get_val_sint32(&self, _a0: &mut i32) -> u32 {
        unreachable!("get_val_sint32")
    }
    fn get_val_sint32_2(&self) -> i32 {
        unreachable!("get_val_sint32_2")
    }
    fn set_val_sint32(&self, _a0: i32) -> u32 {
        unreachable!("set_val_sint32")
    }
    fn get_val_uint64(&self, _a0: &mut u64) -> u32 {
        unreachable!("get_val_uint64")
    }
    fn get_val_uint64_2(&self) -> u64 {
        unreachable!("get_val_uint64_2")
    }
    fn set_val_uint64(&self, _a0: u64) -> u32 {
        unreachable!("set_val_uint64")
    }
    fn get_val_sint64(&self, _a0: &mut i64) -> u32 {
        unreachable!("get_val_sint64")
    }
    fn get_val_sint64_2(&self) -> i64 {
        unreachable!("get_val_sint64_2")
    }
    fn set_val_sint64(&self, _a0: i64) -> u32 {
        unreachable!("set_val_sint64")
    }
    fn get_val_uint_ptr(&self, _a0: &mut usize) -> u32 {
        unreachable!("get_val_uint_ptr")
    }
    fn get_val_uint_ptr_2(&self) -> usize {
        unreachable!("get_val_uint_ptr_2")
    }
    fn set_val_uint_ptr(&self, _a0: usize) -> u32 {
        unreachable!("set_val_uint_ptr")
    }
    fn get_val_float32(&self, _a0: &mut f32) -> u32 {
        unreachable!("get_val_float32")
    }
    fn get_val_float32_2(&self) -> f32 {
        unreachable!("get_val_float32_2")
    }
    fn set_val_float32(&self, _a0: f32) {
        unreachable!("set_val_float32")
    }
    fn get_val_float64(&self, _a0: &mut f64) -> u32 {
        unreachable!("get_val_float64")
    }
    fn get_val_float64_2(&self) -> f64 {
        unreachable!("get_val_float64_2")
    }
    fn set_val_float64(&self, _a0: f64) {
        unreachable!("set_val_float64")
    }
    fn get_val_char(&self, _a0: &mut i8) -> u32 {
        unreachable!("get_val_char")
    }
    fn get_val_char_2(&self) -> i8 {
        unreachable!("get_val_char_2")
    }
    fn set_val_char(&self, _a0: i8) -> u32 {
        unreachable!("set_val_char")
    }
    fn get_val_rz_unicode_char(&self, _a0: &mut u16) -> u32 {
        unreachable!("get_val_rz_unicode_char")
    }
    fn get_val_rz_unicode_char_2(&self) -> u16 {
        unreachable!("get_val_rz_unicode_char_2")
    }
    fn set_val_rz_unicode_char(&self, _a0: u16) -> u32 {
        unreachable!("set_val_rz_unicode_char")
    }
    fn get_val_rz_char(&self, _a0: &mut i8) -> u32 {
        unreachable!("get_val_rz_char")
    }
    fn get_val_rz_char_2(&self) -> i8 {
        unreachable!("get_val_rz_char_2")
    }
    fn set_val_rz_char(&self, _a0: i8) -> u32 {
        unreachable!("set_val_rz_char")
    }
    fn get_val_void_ptr(&self, _a0: &mut *mut c_void) -> bool {
        unreachable!("get_val_void_ptr")
    }
    fn get_val_void_ptr_2(&self) -> *mut c_void {
        unreachable!("get_val_void_ptr_2")
    }
    fn set_val_void_ptr(&self, _a0: *mut c_void) -> u32 {
        unreachable!("set_val_void_ptr")
    }
    fn create_val_string(&self, _a0: &mut Option<EngineString>) -> bool {
        unreachable!("create_val_string")
    }
    fn get_val_string(&self, out_string: &mut EngineString) {
        out_string.copy_from(&EngineString::from_str(&self.0));
    }
    fn set_val_string(&self, _a0: &EngineString) {
        unreachable!("set_val_string")
    }
    fn get_val_void(&self, _a0: *mut c_void, _a1: &mut u32) -> bool {
        unreachable!("get_val_void")
    }
    fn set_val_void(&self, _a0: *const c_void, _a1: u32) {
        unreachable!("set_val_void")
    }
    fn get_val_unknown(&self, _a0: u32, _a1: &mut Option<Rc<dyn Object>>) -> bool {
        unreachable!("get_val_unknown")
    }
    fn get_val_unknown_2(&self) -> Option<Rc<dyn Object>> {
        unreachable!("get_val_unknown_2")
    }
    fn set_val_unknown(&self, _a0: Option<&std::rc::Rc<dyn Object>>) -> u32 {
        unreachable!("set_val_unknown")
    }
    fn as_bool(&self) -> *mut bool {
        unreachable!("as_bool")
    }
    fn as_bool_2(&self) -> bool {
        unreachable!("as_bool_2")
    }
    fn as_uint8(&self) -> *mut u8 {
        unreachable!("as_uint8")
    }
    fn as_uint8_2(&self) -> u8 {
        unreachable!("as_uint8_2")
    }
    fn as_sint8(&self) -> *mut i8 {
        unreachable!("as_sint8")
    }
    fn as_sint8_2(&self) -> i8 {
        unreachable!("as_sint8_2")
    }
    fn as_uint16(&self) -> *mut u16 {
        unreachable!("as_uint16")
    }
    fn as_uint16_2(&self) -> u16 {
        unreachable!("as_uint16_2")
    }
    fn as_sint16(&self) -> *mut i16 {
        unreachable!("as_sint16")
    }
    fn as_sint16_2(&self) -> i16 {
        unreachable!("as_sint16_2")
    }
    fn as_uint32(&self) -> *mut u32 {
        unreachable!("as_uint32")
    }
    fn as_uint32_2(&self) -> u32 {
        unreachable!("as_uint32_2")
    }
    fn as_sint32(&self) -> *mut i32 {
        unreachable!("as_sint32")
    }
    fn as_sint32_2(&self) -> i32 {
        unreachable!("as_sint32_2")
    }
    fn as_uint64(&self) -> *mut u64 {
        unreachable!("as_uint64")
    }
    fn as_uint64_2(&self) -> u64 {
        unreachable!("as_uint64_2")
    }
    fn as_sint64(&self) -> *mut i64 {
        unreachable!("as_sint64")
    }
    fn as_sint64_2(&self) -> i64 {
        unreachable!("as_sint64_2")
    }
    fn as_uint_ptr(&self) -> *mut usize {
        unreachable!("as_uint_ptr")
    }
    fn as_uint_ptr_2(&self) -> usize {
        unreachable!("as_uint_ptr_2")
    }
    fn as_float32(&self) -> *mut f32 {
        unreachable!("as_float32")
    }
    fn as_float32_2(&self) -> f32 {
        unreachable!("as_float32_2")
    }
    fn as_float64(&self) -> *mut f64 {
        unreachable!("as_float64")
    }
    fn as_float64_2(&self) -> f64 {
        unreachable!("as_float64_2")
    }
    fn as_char(&self) -> *mut c_char {
        unreachable!("as_char")
    }
    fn as_char_2(&self) -> i8 {
        unreachable!("as_char_2")
    }
    fn as_rz_unicode_char(&self) -> *mut u16 {
        unreachable!("as_rz_unicode_char")
    }
    fn as_rz_unicode_char_2(&self) -> u16 {
        unreachable!("as_rz_unicode_char_2")
    }
    fn as_rz_char(&self) -> *mut c_char {
        unreachable!("as_rz_char")
    }
    fn as_rz_char_2(&self) -> i8 {
        unreachable!("as_rz_char_2")
    }
    fn as_void_ptr(&self) -> *mut c_void {
        unreachable!("as_void_ptr")
    }
    fn as_void_ptr_2(&self) -> *mut c_void {
        unreachable!("as_void_ptr_2")
    }
    fn ref_bool(&self) -> *mut bool {
        unreachable!("ref_bool")
    }
    fn ref_bool_2(&self, _a0: *const bool, _a1: u32) {
        unreachable!("ref_bool_2")
    }
    fn ref_uint8(&self) -> *mut u8 {
        unreachable!("ref_uint8")
    }
    fn ref_uint8_2(&self, _a0: *const u8, _a1: u32) {
        unreachable!("ref_uint8_2")
    }
    fn ref_sint8(&self) -> *mut i8 {
        unreachable!("ref_sint8")
    }
    fn ref_sint8_2(&self, _a0: *const i8, _a1: u32) {
        unreachable!("ref_sint8_2")
    }
    fn ref_uint16(&self) -> *mut u16 {
        unreachable!("ref_uint16")
    }
    fn ref_uint16_2(&self, _a0: *const u16, _a1: u32) {
        unreachable!("ref_uint16_2")
    }
    fn ref_sint16(&self) -> *mut i16 {
        unreachable!("ref_sint16")
    }
    fn ref_sint16_2(&self, _a0: *const i16, _a1: u32) {
        unreachable!("ref_sint16_2")
    }
    fn ref_uint32(&self) -> *mut u32 {
        unreachable!("ref_uint32")
    }
    fn ref_uint32_2(&self, _a0: *const u32, _a1: u32) {
        unreachable!("ref_uint32_2")
    }
    fn ref_sint32(&self) -> *mut i32 {
        unreachable!("ref_sint32")
    }
    fn ref_sint32_2(&self, _a0: *const i32, _a1: u32) {
        unreachable!("ref_sint32_2")
    }
    fn ref_uint64(&self) -> *mut u64 {
        unreachable!("ref_uint64")
    }
    fn ref_uint64_2(&self, _a0: *const u64, _a1: u32) {
        unreachable!("ref_uint64_2")
    }
    fn ref_uint_ptr(&self) -> *mut usize {
        unreachable!("ref_uint_ptr")
    }
    fn ref_uint_ptr_2(&self, _a0: *const usize, _a1: u32) {
        unreachable!("ref_uint_ptr_2")
    }
    fn ref_sint64(&self) -> *mut i64 {
        unreachable!("ref_sint64")
    }
    fn ref_sint64_2(&self, _a0: *const i64, _a1: u32) {
        unreachable!("ref_sint64_2")
    }
    fn ref_float32(&self) -> *mut f32 {
        unreachable!("ref_float32")
    }
    fn ref_float32_2(&self, _a0: *const f32, _a1: u32) {
        unreachable!("ref_float32_2")
    }
    fn ref_float64(&self) -> *mut f64 {
        unreachable!("ref_float64")
    }
    fn ref_float64_2(&self, _a0: *const f64, _a1: u32) {
        unreachable!("ref_float64_2")
    }
    fn ref_char(&self) -> *mut c_char {
        unreachable!("ref_char")
    }
    fn ref_char_2(&self, _a0: *const c_char, _a1: u32) {
        unreachable!("ref_char_2")
    }
    fn ref_rz_unicode_char(&self) -> *mut u16 {
        unreachable!("ref_rz_unicode_char")
    }
    fn ref_rz_unicode_char_2(&self, _a0: *const u16, _a1: u32) {
        unreachable!("ref_rz_unicode_char_2")
    }
    fn ref_rz_char(&self) -> *mut c_char {
        unreachable!("ref_rz_char")
    }
    fn ref_rz_char_2(&self, _a0: *const c_char, _a1: u32) {
        unreachable!("ref_rz_char_2")
    }
    fn ref_void_ptr(&self) -> *mut c_void {
        unreachable!("ref_void_ptr")
    }
    fn ref_void_ptr_2(&self, _a0: *mut *const c_void, _a1: u32) {
        unreachable!("ref_void_ptr_2")
    }
    fn ref_void(&self) -> *mut c_void {
        unreachable!("ref_void")
    }
    fn ref_void_2(&self, _a0: *mut c_void, _a1: u32) {
        unreachable!("ref_void_2")
    }
    fn ref_igz_unknown(&self) -> *mut c_void {
        unreachable!("ref_igz_unknown")
    }
    fn ref_igz_unknown_2(&self, _a0: u32, _a1: &mut Option<Rc<dyn Object>>) -> bool {
        unreachable!("ref_igz_unknown_2")
    }
    fn ref_igz_unknown_3(&self, _a0: Option<&std::rc::Rc<dyn Object>>) -> u32 {
        unreachable!("ref_igz_unknown_3")
    }
}
impl Object for Params {}
impl CommandParameterSetInterface for Params {
    fn get_parameter_count(&self) -> u32 {
        unreachable!("get_parameter_count")
    }
    fn set_parameter_count(&self, _a0: u32) -> u64 {
        unreachable!("set_parameter_count")
    }
    fn index(&self, param_id: u32) -> Option<Rc<dyn VariantInterface>> {
        self.1.borrow_mut().push(param_id);
        Some(Rc::new(Var(format!("v{param_id}"))))
    }
    fn get_parameter(&self, _a0: u32) -> Option<Rc<dyn VariantInterface>> {
        unreachable!("get_parameter")
    }
    fn set_parameter(&self, _a0: u32, _a1: &dyn VariantInterface) -> Option<Rc<dyn VariantInterface>> {
        unreachable!("set_parameter")
    }
    fn append_parameter(&self, _a0: &dyn VariantInterface) -> u64 {
        unreachable!("append_parameter")
    }
    fn remove_parameter(&self, _a0: u32) -> bool {
        unreachable!("remove_parameter")
    }
    fn set_status_parameter_value(&self, _a0: i32) -> u32 {
        unreachable!("set_status_parameter_value")
    }
    fn compare_parameter_string(&self, _a0: u32, _a1: *const c_char, _a2: bool) -> u32 {
        unreachable!("compare_parameter_string")
    }
    fn validate_parameter(&self, _a0: u32, _a1: u32) -> bool {
        unreachable!("validate_parameter")
    }
    fn get_first_parameter_id(&self) -> u32 {
        self.0.first().copied().unwrap_or(u32::MAX)
    }
    fn get_next_parameter_id(&self, param_id: u32) -> u32 {
        let i = self.0.iter().position(|&x| x == param_id).unwrap();
        self.0.get(i + 1).copied().unwrap_or(u32::MAX)
    }
}

/// `ConvertCommandParametersToStringArray` takes IDs from `GetFirstParameterID`/`GetNextParameterID` until -1, keeps only those >= `first` (unsigned), and appends each one to the end of a vector that already holds a string.
#[test]
fn convert_command_parameters_appends_ids_from_first() {
    let p = Params(vec![0, 3, 1, 7, 0xffff_fffe], RefCell::new(Vec::new()));
    let mut out = vec![EngineString::from_str("keep")];
    convert_command_parameters_to_string_array(&p, 1, &mut out);
    let s: Vec<&str> = out.iter().map(av_iface::EngineString::as_str).collect();
    assert_eq!(s, ["keep", "v3", "v1", "v7", "v4294967294"]);
    assert_eq!(*p.1.borrow(), [3, 1, 7, 0xffff_fffe]);
    let mut none = Vec::new();
    convert_command_parameters_to_string_array(&Params(vec![], RefCell::new(Vec::new())), 0, &mut none);
    assert!(none.is_empty());
}

/// `GetProcessMemInfo` memsets 20 bytes and returns `true`.
#[test]
fn get_process_mem_info_zeroes() {
    assert_eq!(process_mem_info(), ProcessMemInfo::default());
}
