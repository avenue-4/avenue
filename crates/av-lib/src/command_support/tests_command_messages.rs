use super::*;
use av_iface::msg::{self, MessageId};
use framework::Object;
use std::ffi::{c_char, c_void};

pub(super) type Log = Rc<RefCell<Vec<String>>>;

struct Var(String);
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
    fn get_val_bool(&self, out_bool: &mut bool) -> u32 {
        *out_bool = self.0 == "1";
        1
    }
    fn get_val_bool_2(&self) -> bool {
        self.0 == "1"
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
        self.0.parse().unwrap_or(0)
    }
    fn set_val_uint32(&self, _a0: u32) -> u32 {
        unreachable!("set_val_uint32")
    }
    fn get_val_sint32(&self, _a0: &mut i32) -> u32 {
        unreachable!("get_val_sint32")
    }
    fn get_val_sint32_2(&self) -> i32 {
        self.0.parse().unwrap_or(0)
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
        self.0.parse().unwrap_or(0.0)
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
    fn set_val_unknown(&self, _a0: Option<&Rc<dyn Object>>) -> u32 {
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
    fn ref_igz_unknown_3(&self, _a0: Option<&Rc<dyn Object>>) -> u32 {
        unreachable!("ref_igz_unknown_3")
    }
}

pub(super) struct PSet(pub(super) Vec<String>, pub(super) Log);
impl Object for PSet {}
impl CommandParameterSetInterface for PSet {
    fn get_parameter_count(&self) -> u32 {
        unreachable!("get_parameter_count")
    }
    fn set_parameter_count(&self, _a0: u32) -> u64 {
        unreachable!("set_parameter_count")
    }
    fn index(&self, index: u32) -> Option<Rc<dyn VariantInterface>> {
        Some(Rc::new(Var(self.0.get(index as usize).cloned().unwrap_or_default())))
    }
    fn get_parameter(&self, _a0: u32) -> Option<Rc<dyn VariantInterface>> {
        unreachable!("get_parameter")
    }
    fn set_parameter(&self, id: u32, variant: &dyn VariantInterface) -> Option<Rc<dyn VariantInterface>> {
        let mut s = EngineString::new();
        variant.get_val_string(&mut s);
        self.1.borrow_mut().push(format!("set {id} {}", s.as_str()));
        None
    }
    fn append_parameter(&self, _a0: &dyn VariantInterface) -> u64 {
        unreachable!("append_parameter")
    }
    fn remove_parameter(&self, _a0: u32) -> bool {
        unreachable!("remove_parameter")
    }
    fn set_status_parameter_value(&self, status_value: i32) -> u32 {
        self.1.borrow_mut().push(format!("status {status_value}"));
        1
    }
    fn compare_parameter_string(&self, index: u32, expected: *const c_char, _a2: bool) -> u32 {
        // SAFETY: the caller passes a NUL-terminated C string (arg 1), live for the call.
        let s = unsafe { std::ffi::CStr::from_ptr(expected) }.to_str().unwrap().to_string();
        let hit = |v: &String| v.eq_ignore_ascii_case(&s);
        u32::from(if index == u32::MAX - 1 {
            self.0.iter().any(hit)
        } else {
            self.0.get(index as usize).is_some_and(hit)
        })
    }
    fn validate_parameter(&self, _a0: u32, _a1: u32) -> bool {
        unreachable!("validate_parameter")
    }
    fn get_first_parameter_id(&self) -> u32 {
        unreachable!("get_first_parameter_id")
    }
    fn get_next_parameter_id(&self, _a0: u32) -> u32 {
        unreachable!("get_next_parameter_id")
    }
}

struct Ms2(Log);
impl MessageServer2Interface for Ms2 {
    fn message_send(&self, _: &MessageRef) -> bool {
        unreachable!()
    }
    fn message_post(&self, _: &MessageRef, _: bool) -> bool {
        unreachable!()
    }
    fn add_notification(&self, _: &TargetRef, t: u32) -> bool {
        self.0.borrow_mut().push(format!("add {t:#x}"));
        true
    }
    fn remove_notification(&self, _: &TargetRef, t: u32) -> bool {
        self.0.borrow_mut().push(format!("remove {t:#x}"));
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

/// O texto de um VariantValue do resultado: tipo e valor.
fn show(v: &VariantValue) -> String {
    format!("{:#x}:{}", v.type_id(), v.get_string())
}

pub(super) struct Fw(pub(super) Log);
impl CommandSupportFramework for Fw {
    fn get_win_mgr(&self) -> Option<Rc<dyn CommandWinMgr>> {
        unreachable!()
    }
    fn get_canvas(&self) -> Option<Rc<dyn CommandCanvas>> {
        unreachable!()
    }
    fn get_command_server(&self) -> Option<Rc<dyn CommandServerReg>> {
        unreachable!()
    }
    fn get_graphic_system2(&self) -> Option<Rc<dyn CommandGraphicSystem>> {
        unreachable!()
    }
    fn get_message_server2(&self) -> Option<Rc<dyn MessageServer2Interface>> {
        unreachable!()
    }
    fn create_window_from_script(
        &self,
        _: &PersistResourceKey,
        _: &Rc<dyn CommandWin>,
        _: u32,
    ) -> Option<Rc<dyn CommandWin>> {
        unreachable!()
    }
    fn game_delay(&self, ms: u32, wait_for_input: bool) {
        self.0.borrow_mut().push(format!("delay {ms} {}", u8::from(wait_for_input)));
    }
    fn make_variant_sint32(&self, _: i32) -> Rc<dyn VariantInterface> {
        unreachable!()
    }
    fn make_variant(&self, v: VariantValue) -> Rc<dyn VariantInterface> {
        Rc::new(Var(show(&v)))
    }
    fn set_debug_level(&self, level: i32) {
        self.0.borrow_mut().push(format!("debug {level}"));
    }
    fn get_lua_script_server(&self) -> Option<Rc<dyn CommandLuaScriptServer>> {
        None
    }
    fn with_utility_services(&self, _: &mut dyn FnMut(&crate::utility::UtilityServices<'_>)) {
        unreachable!("SC4UtilityServices: this test's cases do not get there")
    }
}

fn setup() -> (Rc<MiscCommandSystemSupport>, Log) {
    let log: Log = Rc::default();
    let sup = MiscCommandSystemSupport::new(Some(Rc::new(Fw(log.clone()))));
    *sup.message_server.borrow_mut() = Some(Rc::new(Ms2(log.clone())));
    (sup, log)
}

/// Sends the command `ty` with the parameters in text and returns the log (results, status,
/// notifications) of this message.
fn send(sup: &MiscCommandSystemSupport, log: &Log, ty: u32, vals: &[&str]) -> Vec<String> {
    let pi: Rc<dyn CommandParameterSetInterface> =
        Rc::new(PSet(vals.iter().map(std::string::ToString::to_string).collect(), log.clone()));
    let po: Rc<dyn CommandParameterSetInterface> = Rc::new(PSet(Vec::new(), log.clone()));
    let msg: MessageRef = crate::command::Message2CommandDispatcherMessage::with_sets(ty, pi, po);
    assert!(sup.do_message_impl(&msg));
    std::mem::take(&mut *log.borrow_mut())
}

fn state(sup: &MiscCommandSystemSupport, t: u32) -> Option<(Vec<String>, Vec<String>)> {
    sup.wait_infos.borrow().get(&t).map(|i| (i.pending.iter().cloned().collect(), i.received.iter().cloned().collect()))
}

/// GetVoid1/GetVoid2 come from the command face of the dispatcher's message: a command message gives both sets; a plain message (data 1/2 holding anything) gives none. The Misc `DoMessage` still handles it as a waited message without touching them, while `ListCommands` (no parameters used) returns true as well.
#[test]
fn plain_messages_reach_do_message_without_parameter_sets() {
    let (sup, log) = setup();
    let pi: Rc<dyn CommandParameterSetInterface> = Rc::new(PSet(vec!["1".into()], log.clone()));
    let po: Rc<dyn CommandParameterSetInterface> = Rc::new(PSet(Vec::new(), log.clone()));
    let cmd: MessageRef = crate::command::Message2CommandDispatcherMessage::for_test(0x55, pi.clone(), po.clone());
    let (a, b) = cmd_params(&cmd);
    assert!(std::ptr::addr_eq(std::ptr::from_ref::<dyn CommandParameterSetInterface>(&*a), Rc::as_ptr(&pi)));
    assert!(std::ptr::addr_eq(std::ptr::from_ref::<dyn CommandParameterSetInterface>(&*b), Rc::as_ptr(&po)));
    let plain = framework::message2::StandardMessage::new();
    plain.set_type(0x77);
    plain.set_data(1, 0xdead_beef);
    plain.set_data(2, 1);
    let plain: MessageRef = plain;
    let (a, b) = cmd_params(&plain);
    assert!(a.0.is_none() && b.0.is_none());
    let mut info = MessageWaitInfo::default();
    info.pending.insert("w".into());
    sup.wait_infos.borrow_mut().insert(0x77, info);
    assert!(sup.do_message_impl(&plain));
    assert_eq!(state(&sup, 0x77), Some((vec![], vec!["w".to_string()])));
    plain.set_type(<msg::Msgabac4ee4 as MessageId>::ID);
    assert!(sup.do_message_impl(&plain), "ListCommands");
    // A case that reads its parameters cannot run on a plain message (the original reads
    // garbage there): the set's deref panics.
    plain.set_type(<msg::Msg8bb14dd6 as MessageId>::ID);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sup.do_message_impl(&plain)));
    assert!(r.is_err());
    log.borrow_mut().clear();
}

/// `WaitForMessage2` and `CancelWaitForMessage2`, and the arrival: a new Wait creates the entry and
/// adds a notification before status 1; a repeated Wait gives 1 without notifying; the arrival
/// moves the first set's entry to the second set; the next Wait finds it there, gives 0, and,
/// with the first set empty, removes the notification and erases the entry (its remaining fields
/// are cleared). Cancel without an entry gives 0; type 0 or an empty name do nothing.
#[test]
fn wait_cancel_and_arrival_follow_the_machine_code() {
    let (sup, log) = setup();
    let w = WAIT_FOR_MESSAGE2;
    let c = CANCEL_WAIT_FOR_MESSAGE2;
    assert_eq!(send(&sup, &log, w, &["4660", "a"]), ["add 0x1234", "status 1"]);
    assert_eq!(state(&sup, 0x1234), Some((vec!["a".into()], vec![])));
    assert_eq!(send(&sup, &log, w, &["4660", "a"]), ["status 1"]);
    assert_eq!(send(&sup, &log, w, &["4660", "b"]), ["status 1"]);
    assert_eq!(send(&sup, &log, 0x1234, &[]), Vec::<String>::new());
    assert_eq!(state(&sup, 0x1234), Some((vec![], vec!["a".into(), "b".into()])));
    // Already arrived: removes it from the second set; with the first set empty, removes the
    // notification; the second set still has "b".
    assert_eq!(send(&sup, &log, w, &["4660", "a"]), ["status 0", "remove 0x1234"]);
    assert_eq!(state(&sup, 0x1234), Some((vec![], vec!["b".into()])));
    assert_eq!(send(&sup, &log, w, &["4660", "b"]), ["status 0", "remove 0x1234"]);
    assert_eq!(state(&sup, 0x1234), None);
    assert_eq!(send(&sup, &log, c, &["4660", "b"]), ["status 0"]);
    assert_eq!(send(&sup, &log, w, &["0", "x"]), Vec::<String>::new());
    assert_eq!(send(&sup, &log, w, &["5", ""]), Vec::<String>::new());
    assert!(sup.wait_infos.borrow().is_empty());
    // Cancel with an entry: removes it from both sets; with the first set empty, removes the
    // notification and erases the entry.
    send(&sup, &log, w, &["7", "a"]);
    send(&sup, &log, w, &["7", "b"]);
    assert_eq!(send(&sup, &log, c, &["7", "a"]), ["status 0"]);
    assert_eq!(state(&sup, 7), Some((vec!["b".into()], vec![])));
    assert_eq!(send(&sup, &log, c, &["7", "b"]), ["status 0", "remove 0x7"]);
    assert_eq!(state(&sup, 7), None);
}

/// `GetMemInfo`: empty gives the six VariantValue(unsigned int) (heap >> 10 = 0 and the zeroed process memory info on the Mac) and, without a `return`, continues into the arrival handling. An uppercase selector goes through `MakeLower`; an unknown one gives nothing.
#[test]
fn get_mem_info_sets_six_values_and_falls_through() {
    let (sup, log) = setup();
    send(&sup, &log, WAIT_FOR_MESSAGE2, &["3426104935", "m"]);
    let z = show(&VariantValue::from(0u32));
    let all: Vec<String> = (0..6).map(|i| format!("set {i} {z}")).collect();
    assert_eq!(send(&sup, &log, 0xcc363667, &[""]), all);
    assert_eq!(state(&sup, 0xcc363667), Some((vec![], vec!["m".into()])));
    assert_eq!(send(&sup, &log, 0xcc363667, &["RAM_max"]), [format!("set 0 {z}")]);
    assert_eq!(send(&sup, &log, 0xcc363667, &["swap"]), Vec::<String>::new());
}

/// Commands without a service: `SetDebugLevel` chooses 0/1/2; `GameDelay` "frames" uses parameter 1 and false, "time" 1 and true, otherwise 0 and true; `ExecuteScript` without Lua only gives status 2; `GetPath`* only the status; Read/WriteRegistry and the ones without effect do not answer.
#[test]
fn simple_commands_follow_the_machine_code() {
    let (sup, log) = setup();
    assert_eq!(send(&sup, &log, 0x2bb40833, &["none"]), ["debug 0"]);
    assert_eq!(send(&sup, &log, 0x2bb40833, &["Logging"]), ["debug 1"]);
    assert_eq!(send(&sup, &log, 0x2bb40833, &["x"]), ["debug 2"]);
    assert_eq!(send(&sup, &log, 0xcbb17c11, &["frames", "12"]), ["delay 12 0"]);
    assert_eq!(send(&sup, &log, 0xcbb17c11, &["time", "34"]), ["delay 34 1"]);
    assert_eq!(send(&sup, &log, 0xcbb17c11, &["56", "78"]), ["delay 56 1"]);
    assert_eq!(send(&sup, &log, 0xabac067c, &["x.lua"]), ["status 2"]);
    assert_eq!(send(&sup, &log, 0x0bbc1580, &[""]), ["status 2"]);
    assert_eq!(send(&sup, &log, 0x0bbc1580, &["/a/b"]), ["status 0"]);
    assert_eq!(send(&sup, &log, 0xebbc158b, &["/a/b", "1"]), ["status 0"]);
    assert_eq!(send(&sup, &log, 0x0ba12d1b, &[]), Vec::<String>::new());
    for t in [0xabac4ee4, 0x8ba12d18, 0x8bbd797f, 0x4bc4581c, 0x0bc24f90, 0x6bb9bbe3] {
        assert_eq!(send(&sup, &log, t, &["1", "1"]), Vec::<String>::new());
    }
}
