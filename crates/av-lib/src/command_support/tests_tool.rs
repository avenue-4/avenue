use super::*;
use av_iface::sl;
use framework::Object;
use framework::message2::StandardMessage;
use std::ffi::c_char;

thread_local! {
    /// The doubles' log of this test (libtest runs each test on its own thread).
    static TL: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// What the next PlaceLot control answers: (Init, PlaceLot).
    static PLACE_LOT: Cell<(bool, bool)> = const { Cell::new((true, true)) };
    /// The camera control's view target position and the result of setting it.
    static CAM: Cell<([f32; 3], bool)> = const { Cell::new(([0.0; 3], true)) };
}

fn note(s: impl Into<String>) {
    TL.with(|t| t.borrow_mut().push(s.into()));
}
fn take() -> Vec<String> {
    TL.with(|t| std::mem::take(&mut *t.borrow_mut()))
}

// ---- parameter sets and the command message -------------------------------------------

/// The input set: operator[] gives a VariantValue of the stored value; `CompareParameterString`
/// compares the string values without case (-2: any parameter).
struct InSet(Vec<VariantValue>);
impl Object for InSet {}
impl CommandParameterSetInterface for InSet {
    fn get_parameter_count(&self) -> u32 {
        unreachable!("get_parameter_count")
    }
    fn set_parameter_count(&self, _a0: u32) -> u64 {
        unreachable!("set_parameter_count")
    }
    fn index(&self, id: u32) -> Option<Rc<dyn VariantInterface>> {
        Some(variant_com(self.0.get(id as usize).cloned().unwrap_or(VariantValue::Sint32(0))))
    }
    fn get_parameter(&self, _a0: u32) -> Option<Rc<dyn VariantInterface>> {
        unreachable!("get_parameter")
    }
    fn set_parameter(&self, _a0: u32, _a1: &dyn VariantInterface) -> Option<Rc<dyn VariantInterface>> {
        unreachable!("set_parameter in")
    }
    fn append_parameter(&self, _a0: &dyn VariantInterface) -> u64 {
        unreachable!("append_parameter")
    }
    fn remove_parameter(&self, _a0: u32) -> bool {
        unreachable!("remove_parameter")
    }
    fn set_status_parameter_value(&self, _a0: i32) -> u32 {
        unreachable!("status in")
    }
    fn compare_parameter_string(&self, index: u32, expected: *const c_char, _a2: bool) -> u32 {
        // SAFETY: the caller passes a NUL-terminated C string (arg 1), live for the call.
        let s = unsafe { std::ffi::CStr::from_ptr(expected) }.to_str().unwrap().to_string();
        note(format!("cmp {} {s}", index.cast_signed()));
        let hit = |v: &VariantValue| matches!(v, VariantValue::String(x) if x.eq_ignore_ascii_case(&s));
        u32::from(if index == 0xfffffffe {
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

/// The output set: `SetParameter` logs id, VariantValue type and value; the status is logged.
struct OutSet;
impl Object for OutSet {}
impl CommandParameterSetInterface for OutSet {
    fn get_parameter_count(&self) -> u32 {
        unreachable!("get_parameter_count")
    }
    fn set_parameter_count(&self, _a0: u32) -> u64 {
        unreachable!("set_parameter_count")
    }
    fn index(&self, _a0: u32) -> Option<Rc<dyn VariantInterface>> {
        unreachable!("index out")
    }
    fn get_parameter(&self, _a0: u32) -> Option<Rc<dyn VariantInterface>> {
        unreachable!("get_parameter")
    }
    fn set_parameter(&self, id: u32, variant: &dyn VariantInterface) -> Option<Rc<dyn VariantInterface>> {
        let t = variant.get_type();
        let v = match t {
            7 => variant.get_val_sint32_2().to_string(),
            9 => variant.get_val_sint64_2().to_string(),
            10 => variant.get_val_float32_2().to_string(),
            _ => panic!("unexpected cRZVariant type {t}"),
        };
        note(format!("set {id} t{t} {v}"));
        None
    }
    fn append_parameter(&self, _a0: &dyn VariantInterface) -> u64 {
        unreachable!("append_parameter")
    }
    fn remove_parameter(&self, _a0: u32) -> bool {
        unreachable!("remove_parameter")
    }
    fn set_status_parameter_value(&self, status_value: i32) -> u32 {
        note(format!("status {status_value}"));
        1
    }
    fn compare_parameter_string(&self, _a0: u32, _a1: *const c_char, _a2: bool) -> u32 {
        unreachable!("cmp out")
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

/// A command message (Message2CommandDispatcherMessage): GetVoid1/GetVoid2 through its
/// command face (the interface lookup 0x4b99446a).
struct CmdMsg {
    me: Weak<CmdMsg>,
    base: Rc<StandardMessage>,
    pi: Rc<dyn CommandParameterSetInterface>,
    po: Rc<dyn CommandParameterSetInterface>,
}
impl Object for CmdMsg {
    framework::interfaces! { CmdMsg { dyn Message2, dyn sl::CommandMessage } }
}
impl Message2 for CmdMsg {
    fn get_type(&self) -> u32 {
        self.base.get_type()
    }
    fn set_type(&self, t: u32) {
        self.base.set_type(t);
    }
    fn get_has_data(&self, n: usize) -> bool {
        self.base.get_has_data(n)
    }
    fn get_data(&self, n: usize) -> u64 {
        self.base.get_data(n)
    }
    fn set_data(&self, n: usize, v: u64) {
        self.base.set_data(n, v);
    }
    fn get_string(&self) -> Option<String> {
        self.base.get_string()
    }
    fn set_string(&self, s: Option<String>) {
        self.base.set_string(s);
    }
    fn get_unknown(&self) -> Option<Rc<dyn framework::Object>> {
        self.base.get_unknown()
    }
    fn set_unknown(&self, u: Option<Rc<dyn framework::Object>>) {
        self.base.set_unknown(u);
    }
    fn query_message_face(&self, iid: u32) -> Option<framework::DynObj> {
        (iid == sl::IID_IGZ_COMMAND_MESSAGE)
            .then(|| framework::answer!(dyn sl::CommandMessage, self.me.upgrade().unwrap()))
    }
}
impl sl::CommandMessage for CmdMsg {
    fn command_parameters(&self) -> Rc<dyn CommandParameterSetInterface> {
        self.pi.clone()
    }
    fn command_output(&self) -> Rc<dyn CommandParameterSetInterface> {
        self.po.clone()
    }
}

/// Sends command `ty` with `vals` and returns the doubles' log of this message.
fn send(sup: &ToolCommandSystemSupport, ty: u32, vals: Vec<VariantValue>) -> Vec<String> {
    let base = StandardMessage::new();
    base.set_type(ty);
    let msg: MessageRef =
        Rc::new_cyclic(|me| CmdMsg { me: me.clone(), base, pi: Rc::new(InSet(vals)), po: Rc::new(OutSet) });
    assert!(sup.do_message_impl(&msg));
    take()
}

fn i(v: i32) -> VariantValue {
    VariantValue::Sint32(v)
}
fn u(v: u32) -> VariantValue {
    VariantValue::Uint32(v)
}
fn b(v: bool) -> VariantValue {
    VariantValue::Bool(v)
}

// ---- services: message server 2 and command server ------------------------------------

struct Ms2;
impl Object for Ms2 {
    framework::interfaces! { Ms2 { dyn MessageServer2Interface } }
}
impl MessageServer2Interface for Ms2 {
    fn message_send(&self, _: &MessageRef) -> bool {
        unreachable!()
    }
    fn message_post(&self, _: &MessageRef, _: bool) -> bool {
        unreachable!()
    }
    fn add_notification(&self, _: &TargetRef, t: u32) -> bool {
        note(format!("add {t:#x}"));
        true
    }
    fn remove_notification(&self, _: &TargetRef, t: u32) -> bool {
        note(format!("remove {t:#x}"));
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

struct Cs;
impl Object for Cs {
    framework::interfaces! { Cs { dyn CommandServerReg } }
}
impl CommandServerReg for Cs {
    fn register_command(&self, id: u32, name: &str, d: Option<&str>) -> bool {
        assert!(d.is_none());
        note(format!("reg {id:#x} {name}"));
        true
    }
    fn unregister_command(&self, id: u32) -> bool {
        note(format!("unreg {id:#x}"));
        true
    }
    fn execute_command(
        &self,
        cmd: &str,
        len: u32,
        p: Option<&std::rc::Rc<dyn av_iface::CommandParameterSetInterface>>,
    ) -> i32 {
        note(format!("exec {cmd} {len:#x} {}", u8::from(p.is_some())));
        0
    }
    fn execute_command_formatted(
        &self,
        fmt: &str,
        p: Option<&std::rc::Rc<dyn av_iface::CommandParameterSetInterface>>,
        args: &[i32],
    ) -> i32 {
        note(format!("execf {fmt} {} {args:?}", u8::from(p.is_some())));
        0
    }
    fn convert_command_to_string(
        &self,
        _: u32,
        _: &(dyn av_iface::CommandParameterSetInterface + 'static),
        _: &mut framework::EngineString,
    ) -> bool {
        unreachable!()
    }
    fn create_command_parameter_set(&self) -> Rc<dyn av_iface::CommandParameterSetInterface> {
        unreachable!()
    }
    fn enumerate_commands(&self, _: &mut Vec<u32>) {
        unreachable!()
    }
    fn execute_command_params(
        &self,
        _: u32,
        _: Option<Rc<dyn av_iface::CommandParameterSetInterface>>,
        _: Option<Rc<dyn av_iface::CommandParameterSetInterface>>,
    ) -> i32 {
        unreachable!()
    }
    fn get_command_dispatcher(&self) -> Option<Rc<dyn av_iface::sl::CommandDispatcher>> {
        unreachable!()
    }
    fn get_command_id(&self, _: &framework::EngineString) -> u32 {
        unreachable!()
    }
    fn get_command_info(
        &self,
        _: u32,
        _: &mut framework::EngineString,
        _: Option<&mut framework::EngineString>,
    ) -> bool {
        unreachable!()
    }
    fn register_command_generator(&self, _: Option<Rc<dyn av_iface::sl::CommandGeneratorInterface>>) -> bool {
        unreachable!()
    }
    fn register_command_parameter_info(&self, _: u32, _: Option<&str>) -> bool {
        unreachable!()
    }
    fn register_commands(&self, _: &[(u32, &str, Option<&str>)], _: u32) -> bool {
        unreachable!()
    }
    fn set_command_dispatcher(&self, _: Option<Rc<dyn av_iface::sl::CommandDispatcher>>) -> bool {
        unreachable!()
    }
    fn unregister_command_generator(&self, _: Option<Rc<dyn av_iface::sl::CommandGeneratorInterface>>) -> bool {
        unreachable!()
    }
    fn unregister_commands(&self, _: &[(u32, &str)]) {
        unreachable!()
    }
}

/// GetFramework()->GetSystemService for this thread: the message server 2 and, when
/// `with_cs`, the command server; each lookup is logged by service ID.
fn install_services(with_ms2: bool, with_cs: bool) {
    let ms2 = Rc::new(Ms2);
    let cs = Rc::new(Cs);
    sl::set_system_service_lookup(Some(Rc::new(move |sid, iid| match (sid, iid) {
        (SERVICE_IGZ_MESSAGE_SERVER2, IID_IGZ_MESSAGE_SERVER2) => {
            note("svc ms2");
            with_ms2.then(|| ms2.clone() as framework::DynObj)
        }
        (SERVICE_IGZ_COMMAND_SERVER, IID_IGZ_COMMAND_SERVER) => {
            note("svc cs");
            with_cs.then(|| cs.clone() as framework::DynObj)
        }
        _ => panic!("unexpected service {sid:#x} {iid:#x}"),
    })));
}

// ---- camera control, view utilities and the PlaceLot control (avenue's, injected) ----

// ---- ctor, Init, Shutdown, dtor --------------------------------------------------------

/// The registration carries each command's name, and without a command server Init/Shutdown only do the notifications.
#[test]
fn init_names_and_no_command_server() {
    install_services(true, true);
    let sup = ToolCommandSystemSupport::new();
    sup.init();
    let regs: Vec<String> = take().into_iter().filter(|l| l.starts_with("reg")).collect();
    let want: Vec<String> = TOOL_COMMANDS.iter().map(|(id, n)| format!("reg {id:#x} {n}")).collect();
    assert_eq!(regs, want);
    sup.shutdown();
    take();

    install_services(true, false);
    let sup = ToolCommandSystemSupport::new();
    sup.init();
    let log = take();
    assert_eq!(log.len(), 1 + 7 + 1, "{log:?}");
    assert_eq!(log[0], "svc ms2");
    assert_eq!(log[8], "svc cs");
    assert!(log[1..8].iter().all(|l| l.starts_with("add ")));
    sup.shutdown();
    let log = take();
    assert_eq!(log[0], "svc cs");
    assert_eq!(log[1], "svc ms2");
    assert!(log[2..].iter().all(|l| l.starts_with("remove ")) && log.len() == 9);
}

/// Calling `AddAllNotifications` without a message server panics, because there is no null check before the server is dereferenced.
#[test]
#[should_panic(expected = "cIGZMessageServer2 null")]
fn init_without_message_server_crashes() {
    install_services(false, true);
    ToolCommandSystemSupport::new().init();
}

/// The destructors only free the `AutoMsg2`: the object goes with its last reference, and the message server's references (one per notification here, the `TargetRef`) are given back by Shutdown.
/// The interface lookup/AddRef/Release are inherited from the base class.
#[test]
fn dtor_and_com_base() {
    let sup = ToolCommandSystemSupport::new();
    assert!(CommandSystemSupport::query_interface(&*sup, IID_GZ_COMMAND_SYSTEM_SUPPORT).is_some());
    assert_eq!(sup.ref_count_cell().get(), 1);
    assert!(CommandSystemSupport::query_interface(&*sup, 0x1234).is_none());
    assert_eq!(CommandSystemSupport::add_ref(&*sup), 2);
    assert_eq!(CommandSystemSupport::release(&*sup), 1);
    assert_eq!(CommandSystemSupport::release(&*sup), 0);
    assert_eq!(sup.ref_count_cell().get(), 1, "FinalRelease leaves the count");
    let weak = Rc::downgrade(&sup);
    drop(sup);
    assert!(weak.upgrade().is_none());
}

// ---- DoMessage -------------------------------------------------------------------------

/// An unknown type returns `1` directly, without setting a status or reading the sets.
/// `PlaceNetworkIntersection` reads parameters 0..5 and always falls through to status 2.
#[test]
fn unknown_type_and_intersection() {
    let sup = ToolCommandSystemSupport::new();
    let base = StandardMessage::new();
    base.set_type(0x1234);
    let plain: MessageRef = base;
    assert!(sup.do_message_impl(&plain));
    assert_eq!(take(), [] as [std::string::String; 0]);
    assert_eq!(send(&sup, 0x2badf573, vec![u(1), i(2), i(3), i(4), i(5), b(true)]), ["status 2"]);
    assert_eq!(send(&sup, 0x2badf573, vec![u(0)]), ["status 2"]);
}

/// Without `SL::spCity`, every city command falls through to status 2.
#[test]
fn no_city_gives_status_2() {
    let sup = ToolCommandSystemSupport::new();
    for (t, _) in TOOL_COMMANDS {
        assert_eq!(send(&sup, t, vec![u(0), i(1), i(2), i(3), i(4)]), ["status 2"], "{t:#x}");
    }
}

/// The `PlaceZone` region: the first rectangle has every word set to 0xffffffff, and the following ones (via `SetRectInclusion`) are read while x2 > x1 and y2 > y1.
/// The loop runs up to the rectangle at index 61.
#[test]
fn command_region_follows_the_inline_ctor() {
    let vals: Vec<i32> = vec![9, 2, 3, 4, 40, 0, 0, 1, 1, 5, 5, 5, 9];
    let param = |k: u32| variant_com(VariantValue::Sint32(vals.get(k as usize).copied().unwrap_or(0)));
    let r = ToolCommandSystemSupport::command_region(&param, 1, 5, 61);
    assert_eq!(r.bounds, av_iface::GridRect { x1: 0, y1: 0, x2: 4, y2: 40 });
    assert_eq!((r.width, r.height, r.row_word_count), (5, 41, 2));
    assert!((2..=4).all(|x| (3..=40).all(|y| r.is_cell_set(x, y))));
    assert!(r.is_cell_set(0, 0) && r.is_cell_set(1, 1) && !r.is_cell_set(0, 2));
    // More than 15 valid rectangles: the 16th (index 65) does not go in.
    let mut many = vec![0, 0, 0, 1, 1];
    for k in 0..16 {
        let b = 10 + 2 * k;
        many.extend([b, b, b + 1, b + 1]);
    }
    let param = |k: u32| variant_com(VariantValue::Sint32(many.get(k as usize).copied().unwrap_or(0)));
    let r = ToolCommandSystemSupport::command_region(&param, 1, 5, 61);
    assert_eq!((r.bounds.x2, r.bounds.y2), (39, 39));
    // Demolish's loop (from 4, up to 60) on the same values shifted by one.
    let r = ToolCommandSystemSupport::command_region(&|k| param(k + 1), 0, 4, 60);
    assert_eq!((r.bounds.x2, r.bounds.y2), (39, 39));
}
