//! F18: tests for `SetupDialog` and its content, reward and page helpers, the GDR node of `CallTargetScriptFunction`, `HandleJoyride`'s `AsVoidPtr`, and the `EnterPlayerDriveView` calls made by `InitiatePlayerDriveMode` and `StartJoyride`.
use super::*;
use crate::situation_ui_image_win_proc::SituationUIImageWinProc;
use av_iface::advisors_api::{AdvisorUIImageWinProcInterface, AdvisorUIImageWinProcStaticsInterface};
use av_iface::prelude::ctx;
use av_win::win::WinProcInterface;
use std::collections::BTreeMap;
thread_local! {
    static CALL_LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn flog(s: String) {
    CALL_LOG.with(|l| l.borrow_mut().push(s));
}

/// Takes the recorded calls (one per line) and clears the log.
fn log_take() -> String {
    CALL_LOG.with(|l| std::mem::take(&mut *l.borrow_mut())).join("\n")
}

/// Advice base double: the texts come back empty and the log tells which one was read.
struct Adv {
    label: String,
}
impl Object for Adv {}
impl FakeAdviceInterface for Adv {
    fn get_mood(&self) -> i32 {
        flog(format!("{}.GetMood()", self.label));
        4
    }
    fn get_trigger(&self) -> bool {
        flog(format!("{}.GetTrigger()", self.label));
        false
    }
    fn get_text_title(&self) -> EngineString {
        flog(format!("{}.GetTextTitle()", self.label));
        EngineString::from_str("")
    }
    fn get_text_message(&self) -> EngineString {
        flog(format!("{}.GetTextMessage()", self.label));
        EngineString::from_str("")
    }
}

/// City-situation advice double over an [`Adv`] base; `wake_on_flag_0x20` makes flag 0x20 read as set.
struct Sit {
    label: String,
    base: Rc<Adv>,
    reward_guid: Cell<i32>,
    wake_on_flag_0x20: Cell<bool>,
}
impl Object for Sit {}
impl FakeCitySituationAdviceInterface for Sit {
    fn as_advice(&self) -> Option<Rc<dyn AdviceInterface>> {
        Some(self.base.clone())
    }
    fn check_situation_flag(&self, value: u32) -> bool {
        flog(format!("{}.CheckSituationFlag({value:#x})", self.label));
        self.wake_on_flag_0x20.get() && value & 0x20 != 0
    }
    fn get_success_text(&self) -> EngineString {
        flog(format!("{}.GetSuccessText()", self.label));
        EngineString::from_str("")
    }
    fn get_failure_text(&self) -> EngineString {
        flog(format!("{}.GetFailureText()", self.label));
        EngineString::from_str("")
    }
    fn get_situation_image_id(&self) -> i32 {
        flog(format!("{}.GetSituationImageId()", self.label));
        41
    }
    fn get_success_image_id(&self) -> i32 {
        51
    }
    fn get_success_mood(&self) -> i32 {
        5
    }
    fn get_failure_image_id(&self) -> i32 {
        61
    }
    fn get_failure_mood(&self) -> i32 {
        2
    }
    fn get_reward_guid(&self) -> i32 {
        flog(format!("{}.GetRewardGuid()", self.label));
        self.reward_guid.get()
    }
    fn get_reward_progress_text(&self) -> EngineString {
        flog(format!("{}.GetRewardProgressText()", self.label));
        EngineString::from_str("")
    }
    fn get_reward_unlocked_text(&self) -> EngineString {
        flog(format!("{}.GetRewardUnlockedText()", self.label));
        EngineString::from_str("")
    }
    fn get_reward_unlocked_image_id(&self) -> i32 {
        71
    }
}

/// Sim double that logs the Lua context activation.
struct Sim;
impl Object for Sim {}
impl FakeMySimInterface for Sim {
    fn activate_lua_context(&self) -> bool {
        flog("sim.ActivateLuaContext()".into());
        true
    }
}

/// Advisor double: serves one advice (when set) and logs each lookup.
struct Advisor {
    label: &'static str,
    advice: RefCell<Option<Rc<dyn AdviceInterface>>>,
}
impl Advisor {
    fn new(label: &'static str) -> Rc<Advisor> {
        Rc::new(Advisor { label, advice: RefCell::new(None) })
    }
}
impl Object for Advisor {}
impl FakeAdvisorInterface for Advisor {
    fn get_advice_by_guid(&self, guid: i32) -> Option<Rc<dyn AdviceInterface>> {
        flog(format!("{}.GetAdviceByGUID({guid:#x})", self.label));
        self.advice.borrow().clone()
    }
}

/// Advisor system double serving a fixed advisor map.
struct AdvisorSys {
    map: BTreeMap<i32, Rc<dyn AdvisorInterface>>,
}
impl Object for AdvisorSys {}
impl FakeAdvisorSystemInterface for AdvisorSys {
    fn get_advisors(&self) -> BTreeMap<i32, Rc<dyn AdvisorInterface>> {
        self.map.clone()
    }
}

/// Joyride automaton double that answers its own interface.
struct Auto;
impl Object for Auto {
    framework::interfaces! { Auto { dyn AutomatonInterface } }
}
impl FakeAutomatonInterface for Auto {}

/// Occupant double that answers its own interface.
struct Occ;
impl Object for Occ {
    framework::interfaces! { Occ { dyn OccupantInterface } }
}
impl FakeOccupantInterface for Occ {}

/// 3D view double that logs input-control changes.
struct View;
impl Object for View {}
impl FakeView3DWinInterface for View {
    fn set_current_view_input_control(
        &self,
        _view_input_control: Option<&Rc<dyn ViewInputControlInterface>>,
        _op: View3DWin_ViewInputControlStackOperation,
    ) -> bool {
        flog("view.SetCurrentViewInputControl(".into());
        true
    }
}

/// Message server double counting `message_send`.
#[derive(Default)]
struct Ms2 {
    sends: Cell<u32>,
}
impl MessageServer2Interface for Ms2 {
    fn message_send(&self, _msg: &MessageRef) -> bool {
        self.sends.set(self.sends.get() + 1);
        true
    }
    fn message_post(&self, _msg: &MessageRef, _flag: bool) -> bool {
        unreachable!()
    }
    fn add_notification(&self, _t: &TargetRef, _ty: u32) -> bool {
        unreachable!()
    }
    fn remove_notification(&self, _t: &TargetRef, _ty: u32) -> bool {
        unreachable!()
    }
    fn general_message_post_to_target(&self, _m: &MessageRef, _t: &TargetRef) -> bool {
        unreachable!()
    }
    fn cancel_general_message_posts_to_target(&self, _t: &TargetRef) -> bool {
        unreachable!()
    }
    fn on_tick(&self, _n: u32) -> bool {
        unreachable!()
    }
    fn get_message_queue_size(&self) -> u32 {
        unreachable!()
    }
    fn set_always_clear_queue_on_tick(&self, _b: bool) {
        unreachable!()
    }
}

thread_local! {
    static BASE_LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static BASE_HAS_MODEL: Cell<bool> = const { Cell::new(false) };
}

fn blog(s: String) {
    BASE_LOG.with(|l| l.borrow_mut().push(s));
}

/// The AdvisorUIImageWinProc base a test SituationUIImageWinProc gets: the calls, in order.
struct Base {
    enabled: Cell<bool>,
}
impl WinProcInterface for Base {
    fn do_win_proc_message(&self, win: &dyn av_win::win::WinInterface, msg: &mut av_win::message::Message) -> bool {
        self.do_win_proc_message_with(win, msg, &|| {}, &|_| {})
    }
}
impl AdvisorUIImageWinProcInterface for Base {
    fn init(&self, win: Option<&Rc<dyn av_win::win::WinInterface>>) -> bool {
        blog(format!("init({})", win.map_or(0, |w| w.get_id())));
        true
    }
    fn do_paint(&self) {
        blog("base.paint".into());
    }
    fn enabled(&self) -> bool {
        self.enabled.get()
    }
    fn set_enabled(&self, on: bool) {
        self.enabled.set(on);
    }
    fn load_models(&self, on: bool) {
        blog(format!("load_models({on})"));
    }
    fn do_animation_tick(&self, _dt: f32) {
        blog("tick".into());
    }
    fn force_mood(&self, mood: i32) {
        blog(format!("force_mood({mood})"));
    }
    fn has_current_instance(&self) -> bool {
        BASE_HAS_MODEL.with(std::cell::Cell::get)
    }
    fn do_win_proc_message_with(
        &self,
        _win: &dyn av_win::win::WinInterface,
        msg: &av_win::message::Message,
        do_paint: &dyn Fn(),
        enable: &dyn Fn(bool),
    ) -> bool {
        blog(format!("msg {:08x}", msg.msg_type));
        match msg.msg_type {
            0xa2bf_8ace => do_paint(),
            0xa2bf_8ad6 => enable(false),
            _ => {}
        }
        true
    }
}
/// The AdvisorUIImageWinProc statics slot of the services table, building the test base.
struct BaseStatics;
impl AdvisorUIImageWinProcStaticsInterface for BaseStatics {
    fn new(&self, advisor: i32) -> Rc<dyn AdvisorUIImageWinProcInterface> {
        blog(format!("new({advisor})"));
        Rc::new(Base { enabled: Cell::new(false) })
    }
}

/// CivicBuildingSimulatorInterface with one programmable status (the generated fake cannot return
/// the struct: no Clone).
struct Civic {
    status: Cell<Option<(u8, u16)>>,
    asked: RefCell<Vec<u32>>,
}
impl Object for Civic {}
impl CivicBuildingSimulatorInterface for Civic {
    fn init(&self) -> bool {
        unreachable!()
    }
    fn shutdown(&self) -> bool {
        unreachable!()
    }
    fn is_building_excluded(&self, _a0: u32) -> bool {
        unreachable!()
    }
    fn get_conditional_building_status(
        &self,
        building_id: u32,
    ) -> Option<CivicBuildingSimulator_ConditionalBuildingStatus> {
        self.asked.borrow_mut().push(building_id);
        let (f0, f2) = self.status.get()?;
        Some(CivicBuildingSimulator_ConditionalBuildingStatus {
            category: f0,
            _pad1: 0,
            value_u16_2: f2,
            _pad2: 0,
            name: EngineString::new(),
        })
    }
    fn update_conditional_building_status(&self, _a0: u32, _a1: &CivicBuildingSimulator_ConditionalBuildingStatus) {
        unreachable!()
    }
    fn get_landmark_count(&self) -> i32 {
        unreachable!()
    }
}

struct Res(Rc<dyn av_iface::BufferInterface>);
impl ::av_lib::sl_buffer::BufferResource for Res {
    fn get_buffer(&self) -> Option<Rc<dyn av_iface::BufferInterface>> {
        Some(self.0.clone())
    }
}
struct Rm {
    keys: RefCell<Vec<(PersistResourceKey, u32)>>,
    found: Cell<bool>,
}
impl ::av_lib::sl_buffer::SLBufferResourceManager for Rm {
    fn test_for_key(&self, _key: &mut PersistResourceKey) -> bool {
        unreachable!()
    }
    fn get_resource(
        &self,
        key: &PersistResourceKey,
        iid: u32,
        out: &mut Option<Rc<dyn ::av_lib::sl_buffer::BufferResource>>,
        _a3: u32,
    ) -> bool {
        self.keys.borrow_mut().push((*key, iid));
        if !self.found.get() {
            return false;
        }
        *out = Some(Rc::new(Res(graphic::buffer::PixelBuffer::new() as Rc<dyn av_iface::BufferInterface>)));
        true
    }
    fn get_private_resource(
        &self,
        _: &PersistResourceKey,
        _: u32,
        _: &mut Option<Rc<dyn ::av_lib::sl_buffer::BufferResource>>,
        _: u32,
    ) -> bool {
        unreachable!()
    }
}

/// The LTEXT of an instance: `[instance]`, so every `SLString` of `SetupDialog` shows in the text.
struct Env;
impl ::av_lib::sl_string::SLStringEnv for Env {
    fn current_language(&self) -> u32 {
        0
    }
    fn get_ltext(
        &self,
        _rm: &Rc<dyn av_iface::PersistResourceManagerInterface>,
        key: &PersistResourceKey,
    ) -> Option<String> {
        assert_eq!((key.type_id, key.group_id), (::av_lib::sl_string::LTEXT_TYPE, DIALOG_TEXT_GROUP));
        Some(format!("[{:x}]", key.instance_id))
    }
}
fn with_texts() {
    ctx().set_rm(Some(Rc::new(sl::FnResourceManager::default())));
    ctx().set_sl_string_env(Some(Rc::new(Env)));
}
fn no_texts() {
    ctx().set_rm(None);
    ctx().set_sl_string_env(None);
}

fn advice(label: &str) -> (Rc<Sit>, Rc<Adv>) {
    let base = Rc::new(Adv { label: format!("{label}.adv") });
    let a = Rc::new(Sit {
        label: label.into(),
        base: base.clone(),
        reward_guid: Cell::new(0),
        wake_on_flag_0x20: Cell::new(false),
    });
    (a, base)
}

#[test]
fn page_is_the_sprintf_of_the_original() {
    let t = DialogFont { face_name: "Arta".into(), bold: true, size: 4 };
    let b = DialogFont { face_name: "Body".into(), bold: false, size: 3 };
    assert_eq!(
        situation_dialog_html((0x0a, 0xb0, 0xff), &t, &b, "T", "B"),
        "<HTML><HEAD></HEAD><BODY TEXT=\"#394472\" BGCOLOR=\"#0ab0ff\" LINK=\"#0000ff\"><P><FONT FACE=\"Arta\" SIZE=4><B>T</B></FONT></P><P><FONT FACE=\"Body\" SIZE=3>B</FONT></P></BODY></HTML>"
    );
    let b2 = DialogFont { face_name: "Body".into(), bold: true, size: 7 };
    let t2 = DialogFont { face_name: "X".into(), bold: false, size: 2 };
    assert!(situation_dialog_html((0, 0, 0), &t2, &b2, "", "").ends_with(
        "<P><FONT FACE=\"X\" SIZE=2></FONT></P><P><FONT FACE=\"Body\" SIZE=7><B></B></FONT></P></BODY></HTML>"
    ));
}

#[test]
fn content_without_advice_is_status_5() {
    with_texts();
    let t = CitySituationManager::new();
    t.put_current_status(2);
    let c = t.situation_dialog_content(None, 3.0, 9);
    assert_eq!(c, SituationDialogContent { title: "[4c16bd84]".into(), body: "[2c16bcfe]".into(), mood: 3, image: 23 });
    assert_eq!(t.rd(|s| s.current_status), 5);
    no_texts();
}

#[test]
fn content_by_status_and_lines() {
    with_texts();
    let t = CitySituationManager::new();
    let (a, _base) = advice("a");
    let ad = a.clone() as Rc<dyn CitySituationAdviceInterface>;
    *t.active_my_sim.borrow_mut() = Some(Rc::new(Sim) as Rc<dyn MySimInterface>);
    let _ = log_take();
    // Running (status 4): the advice's message, mood and the situation image; the lines with
    // the header, aura and money.
    t.put_current_status(4);
    let c = t.situation_dialog_content(Some(&ad), -1.0, 3);
    assert_eq!(c.body, "&nbsp;<BR>&nbsp;<BR>[ec34d5ef]<BR>[2c34e0ac]<BR>[c34e0b1]<BR>");
    assert_eq!((c.mood, c.image), (4, 41));
    let log = log_take();
    let at = |w: &str| log.find(w).unwrap_or_else(|| panic!("{w} not in {log}"));
    assert!(at("a.CheckSituationFlag(0x20)") < at("a.adv.GetTextTitle()"));
    assert!(at("a.adv.GetTextTitle()") < at("a.adv.GetTextMessage()"));
    assert!(at("a.adv.GetTextMessage()") < at("a.adv.GetMood()"));
    assert!(at("a.adv.GetMood()") < at("a.GetSituationImageId()"));
    assert!(!log.contains("sim.ActivateLuaContext"), "flag 0x20 clear: {log}");
    // |aura| under 1 and no money: no lines; NaN neither.
    assert_eq!(t.situation_dialog_content(Some(&ad), 0.999, 0).body, "");
    assert_eq!(t.situation_dialog_content(Some(&ad), f32::NAN, 0).body, "");
    assert_eq!(t.situation_dialog_content(Some(&ad), 0.0, -2).body, "&nbsp;<BR>&nbsp;<BR>[ec34d5ef]<BR>[c34e0b1]<BR>");
    // Failure: no header.
    t.put_current_status(2);
    let _ = log_take();
    let c = t.situation_dialog_content(Some(&ad), 2.5, 0);
    assert_eq!((c.body.as_str(), c.mood, c.image), ("&nbsp;<BR>&nbsp;<BR>[2c34e0ac]<BR>", 2, 61));
    let log = log_take();
    assert!(log.contains("a.GetFailureText()") && !log.contains("a.adv.GetTextMessage()"), "{log}");
    // Status 5 with advice: the advice's title, the fixed text.
    t.put_current_status(5);
    let c = t.situation_dialog_content(Some(&ad), 2.5, 7);
    assert_eq!(c, SituationDialogContent { title: String::new(), body: "[2c16bcfe]".into(), mood: 3, image: 23 });
    // Success without a reward GUID: the lines without the header.
    t.put_current_status(1);
    let _ = log_take();
    let c = t.situation_dialog_content(Some(&ad), 0.0, 1);
    assert_eq!((c.body.as_str(), c.mood, c.image), ("&nbsp;<BR>&nbsp;<BR>[c34e0b1]<BR>", 5, 51));
    let log = log_take();
    assert!(log.contains("a.GetSuccessText()") && log.contains("a.GetRewardGuid()"), "{log}");
    // A reward without the civic building simulator: nothing more.
    a.reward_guid.set(0x77);
    ctx().set_civic_building_sim(None);
    assert_eq!(t.situation_dialog_content(Some(&ad), 5.0, 1).body, "");
    // Flag 0x20 wakes the sim.
    a.wake_on_flag_0x20.set(true);
    let _ = log_take();
    t.situation_dialog_content(Some(&ad), 0.0, 0);
    assert!(log_take().contains("sim.ActivateLuaContext()"));
    no_texts();
}

#[test]
fn reward_text_by_status_and_advice() {
    let (a, _base) = advice("r");
    let ad = a.clone() as Rc<dyn CitySituationAdviceInterface>;
    let civic = Rc::new(Civic { status: Cell::new(None), asked: RefCell::new(Vec::new()) });
    let (first_advisor, second_advisor) = (Advisor::new("v1"), Advisor::new("v2"));
    let mut map: BTreeMap<i32, Rc<dyn AdvisorInterface>> = BTreeMap::new();
    map.insert(1, first_advisor.clone() as Rc<dyn AdvisorInterface>);
    map.insert(2, second_advisor.clone() as Rc<dyn AdvisorInterface>);
    ctx().set_advisor_system(Some(Rc::new(AdvisorSys { map }) as Rc<dyn AdvisorSystemInterface>));
    // No advisor has the advice: the progress text.
    civic.status.set(Some((2, 0)));
    let _ = log_take();
    assert_eq!(CitySituationManager::situation_dialog_reward(&*ad, &*civic, 0x55), (String::new(), None));
    assert_eq!(civic.asked.borrow().as_slice(), &[0x55]);
    let log = log_take();
    assert!(
        log.contains("v1.GetAdviceByGUID(0x55)")
            && log.contains("v2.GetAdviceByGUID(0x55)")
            && log.contains("r.GetRewardProgressText()"),
        "{log}"
    );
    // The second advisor has it, and bit 1 with the 0x2 bit zero gives the unlocked text and image.
    let found = Rc::new(Adv { label: "found".into() });
    *second_advisor.advice.borrow_mut() = Some(found.clone() as Rc<dyn AdviceInterface>);
    assert_eq!(CitySituationManager::situation_dialog_reward(&*ad, &*civic, 0x55), (String::new(), Some(71)));
    let log = log_take();
    assert!(
        log.contains("found.GetTrigger()")
            && log.contains("r.GetRewardUnlockedText()")
            && !log.contains("r.GetRewardProgressText()"),
        "{log}"
    );
    // The first one has it: the second is not asked.
    *first_advisor.advice.borrow_mut() = Some(found.clone() as Rc<dyn AdviceInterface>);
    CitySituationManager::situation_dialog_reward(&*ad, &*civic, 0x55);
    assert!(!log_take().contains("v2.GetAdviceByGUID"));
    // Bit 1 with the 0x2 bit set: an empty text, the image kept.
    civic.status.set(Some((3, 9)));
    let _ = log_take();
    assert_eq!(CitySituationManager::situation_dialog_reward(&*ad, &*civic, 0x55), (String::new(), None));
    let log = log_take();
    assert!(!log.contains("r.GetRewardUnlockedText()") && !log.contains("r.GetRewardProgressText()"), "{log}");
    // Bit 1 clear, or no status: the progress text.
    for st in [Some((1, 0)), None] {
        civic.status.set(st);
        assert_eq!(CitySituationManager::situation_dialog_reward(&*ad, &*civic, 0x55).1, None);
        assert!(log_take().contains("r.GetRewardProgressText()"));
    }
    // Through the content: the spacer and the reward text, the unlocked image.
    civic.status.set(Some((2, 0)));
    ctx().set_civic_building_sim(Some(civic.clone() as Rc<dyn CivicBuildingSimulatorInterface>));
    a.reward_guid.set(0x55);
    let t = CitySituationManager::new();
    t.put_current_status(1);
    let c = t.situation_dialog_content(Some(&ad), 9.0, 9);
    assert_eq!((c.body.as_str(), c.image), ("&nbsp;<BR>&nbsp;<BR>", 71), "no aura/money lines with a reward");
    ctx().set_civic_building_sim(None);
    ctx().set_advisor_system(None);
}

/// The dialog tree `SetupDialog` works on: the HTML child 2 (height `html_h`), the BMP child 3, the
/// WinGenInterface child 4 and child 5, in a 300x440 dialog under the 800x600 main window.
fn dialog(
    main: &av_win::WinRef,
    html_h: i32,
) -> (av_win::WinRef, Rc<av_win::html::WinHTML>, av_win::WinRef, av_win::WinRef, av_win::WinRef) {
    let d: av_win::WinRef = av_win::controls::r#gen::WinGen::new();
    d.init();
    d.set_area(0, 0, 300, 440);
    main.child_add(&d);
    let h = av_win::html::WinHTML::new();
    let hw: av_win::WinRef = h.clone();
    hw.init();
    hw.set_id(2);
    hw.set_area(10, 20, 290, 20 + html_h);
    hw.set_fill_color_rgb3(1, 2, 3);
    d.child_add(&hw);
    let bmp: av_win::WinRef = av_win::controls::bmp::WinBMP::new();
    bmp.init();
    bmp.set_id(3);
    d.child_add(&bmp);
    let g: av_win::WinRef = av_win::controls::r#gen::WinGen::new();
    g.init();
    g.set_id(4);
    d.child_add(&g);
    let c5: av_win::WinRef = av_win::controls::r#gen::WinGen::new();
    c5.init();
    c5.set_id(5);
    c5.set_area(40, 400, 100, 430);
    d.child_add(&c5);
    (d, h, bmp, g, c5)
}

#[test]
fn setup_dialog_builds_the_window() {
    ctx().set_advisor_ui_image_win_proc_statics(Some(Rc::new(BaseStatics)));
    let (wm, _gs) = av_win::testing::setup(800, 600);
    let main = wm.get_main_window().expect("main window");
    let rm = Rc::new(Rm { keys: RefCell::new(Vec::new()), found: Cell::new(true) });
    ctx().set_sp_rm_buffer(Some(rm.clone()));
    let t = CitySituationManager::new();
    let (a, _base) = advice("a");
    let ad = a.clone() as Rc<dyn CitySituationAdviceInterface>;
    let au = Rc::new(Auto);
    let aud = au.clone() as Rc<dyn AutomatonInterface>;

    // Null window: nothing.
    t.setup_dialog(None, Some(&ad), Some(&aud));
    assert!(t.image_win_proc.borrow().is_none());

    // An HTML window of height 0: the document grows the dialog up to 450.
    let (d, h, bmp, g, c5) = dialog(&main, 0);
    t.put_current_status(2);
    BASE_LOG.with(|l| l.borrow_mut().clear());
    let before = Rc::strong_count(&a);
    t.setup_dialog(Some(&d), Some(&ad), Some(&aud));
    assert_eq!(h.get_load_status(), 2, "SetDocument");
    assert!(!h.is_html_flag_set(64), "ClearFlag(64)");
    assert_eq!((d.get_w(), d.get_h()), (300, 450), "the height is capped at 450");
    let (hw, c5w): (av_win::WinRef, av_win::WinRef) = (h.clone(), c5.clone());
    assert_eq!((hw.get_w(), hw.get_h()), (280, 10));
    assert_eq!((c5w.get_l(), c5w.get_t()), (40, 410));
    assert_eq!((d.get_l(), d.get_t()), (250, 75), "centered in the parent");
    // The params hold the advice and the automaton (one more reference each).
    assert_eq!(Rc::strong_count(&a), before + 1);
    let p = d.get_param(PARAM_CSM_ADVICE).expect("advice param");
    assert_eq!(framework::variant::VariantValue::type_id(&p.borrow()), 16);
    assert!(std::ptr::addr_eq(Rc::as_ptr(&p.borrow().as_unknown().unwrap()), Rc::as_ptr(&a)));
    let j = d.get_param(PARAM_CSM_JOYRIDE_AUTOMATON).expect("automaton param");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&joyride_automaton(&j).unwrap()), Rc::as_ptr(&au)));
    // The image proc: the failure image, Init on child 4, Enable, ForceMood, SetWinProc.
    let proc_rc: Rc<SituationUIImageWinProc> = t.image_win_proc.borrow().clone().expect("+0xa80");
    let proc = proc_rc.clone();
    let log = BASE_LOG.with(|l| l.borrow().clone());
    assert_eq!(log[..4], ["new(61)".to_string(), "init(4)".into(), "load_models(true)".into(), "force_mood(2)".into()]);
    assert!(proc_rc.base.enabled());
    let set = av_win::controls::r#gen::as_win_gen(&*g).unwrap().get_win_proc().expect("SetWinProc");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&set), Rc::as_ptr(&proc_rc)));
    // No head model: the PNG of the image goes to the BMP child.
    assert_eq!(
        rm.keys.borrow().as_slice(),
        &[(PersistResourceKey { type_id: 0x856d_dbac, group_id: 0x46a0_06b0, instance_id: 61 }, 0x06f1_568e)]
    );
    assert!(av_win::controls::bmp::as_bmp(&*bmp).unwrap().get_bmp(0).is_some());
    // Dropping the params (EndDialog) gives the reference back.
    drop(p);
    d.set_param(PARAM_CSM_ADVICE, None);
    assert_eq!(Rc::strong_count(&a), before);

    // A tall HTML window: no growth. With the head model the BMP is not asked; the old proc
    // is replaced. Without an automaton the joyride param is not set.
    BASE_HAS_MODEL.with(|c| c.set(true));
    let (d2, _h2, bmp2, _g2, c52) = dialog(&main, 1000);
    t.setup_dialog(Some(&d2), Some(&ad), None);
    assert_eq!((d2.get_w(), d2.get_h()), (300, 440));
    assert_eq!(c52.get_t(), 400);
    assert!(d2.get_param(PARAM_CSM_JOYRIDE_AUTOMATON).is_none());
    assert_eq!(rm.keys.borrow().len(), 1);
    assert!(av_win::controls::bmp::as_bmp(&*bmp2).unwrap().get_bmp(0).is_none());
    assert!(!Rc::ptr_eq(&t.image_win_proc.borrow().clone().unwrap(), &proc));
    BASE_HAS_MODEL.with(|c| c.set(false));

    // Without the HTML child: mood 3 and image 0, still centered, params and proc set.
    let bare: av_win::WinRef = av_win::controls::r#gen::WinGen::new();
    bare.init();
    bare.set_area(0, 0, 100, 100);
    main.child_add(&bare);
    let g3: av_win::WinRef = av_win::controls::r#gen::WinGen::new();
    g3.init();
    g3.set_id(4);
    bare.child_add(&g3);
    BASE_LOG.with(|l| l.borrow_mut().clear());
    rm.found.set(false);
    t.setup_dialog(Some(&bare), None, None);
    let log = BASE_LOG.with(|l| l.borrow().clone());
    assert_eq!(log[0], "new(0)");
    assert!(log.contains(&"force_mood(3)".to_string()));
    assert_eq!((bare.get_l(), bare.get_t()), ((800 - bare.get_w()) / 2, (600 - bare.get_h()) / 2));
    let p = bare.get_param(PARAM_CSM_ADVICE).expect("the null advice is a type-16 variant");
    assert_eq!(framework::variant::VariantValue::type_id(&p.borrow()), 16);
    assert!(p.borrow().as_unknown().is_none());
    ctx().set_sp_rm_buffer(None);
    let _ = log_take();
}

#[test]
fn registry_node_is_the_occupant_it_answers() {
    let occ = Rc::new(Occ);
    let n: Rc<dyn Object> = av_iface::occupant_handle(occ.clone());
    let got = registry_node_occupant(&n).expect("cISC4Occupant");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&got), Rc::as_ptr(&occ)));
    let s: Rc<dyn Object> = Rc::new(EngineString::from_str("not an occupant"));
    assert!(registry_node_occupant(&s).is_none());
}

#[test]
fn joyride_automaton_reads_the_unknown_param() {
    let au = Rc::new(Auto);
    framework::concrete_slot::publish_role(&(au.clone() as Rc<dyn AutomatonInterface>));
    let v = av_win::rz::variant(framework::variant::VariantValue::from_unknown(Some(au.clone() as Rc<dyn Object>)));
    assert!(std::ptr::addr_eq(Rc::as_ptr(&joyride_automaton(&v).unwrap()), Rc::as_ptr(&au)));
    let other = av_win::rz::variant(framework::variant::VariantValue::from_unknown(Some(
        framework::string::SharedString::new("x") as Rc<dyn Object>,
    )));
    assert!(joyride_automaton(&other).is_none());
    assert!(joyride_automaton(&av_win::rz::variant(framework::variant::VariantValue::Uint32(5))).is_none());
    assert!(joyride_automaton(&av_win::rz::variant(framework::variant::VariantValue::from_unknown(None))).is_none());
}

#[test]
fn player_drive_mode_and_joyride_enter_the_drive_view() {
    ctx().set_view3d(Some(Rc::new(View) as Rc<dyn View3DWinInterface>));
    let ms2 = Rc::new(Ms2::default());
    ctx().set_ms2(Some(ms2.clone() as Rc<dyn MessageServer2Interface>));
    crate::automata::set_sp_player_drive_view(None);
    let t = CitySituationManager::new();
    let _ = log_take();
    t.initiate_player_drive_mode(true);
    assert_eq!(t.rd(|s| s.countdown_pending), 1);
    assert!(crate::automata::player_drive_view().is_some());
    assert_eq!(log_take().matches("view.SetCurrentViewInputControl(").count(), 1);
    crate::automata::set_sp_player_drive_view(None);
    // `start_joyride`: the flag, the activated message, then the drive view.
    CitySituationManagerInterface::start_joyride(&*t, None, false, Some(&t.target()));
    assert_eq!(t.rd(|s| s.countdown_pending), 0);
    assert_eq!(ms2.sends.get(), 1);
    assert!(crate::automata::player_drive_view().is_some());
    assert_eq!(log_take().matches("view.SetCurrentViewInputControl(").count(), 1);
    crate::automata::set_sp_player_drive_view(None);
    ctx().set_ms2(None);
    ctx().set_view3d(None);
}
