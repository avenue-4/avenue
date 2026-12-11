//! Covers the `ShowUI` path, the player-drive gauges in `Update`, message event 11 and the void1 lookup, and the junction view's `Update` drawing into the draw context with small test doubles.
use super::*;
use crate::automata::AutomataStatePlayerDrive;
use av_iface::prelude::ctx;
use av_iface::{
    FakeAEMSEvents, FakeAutomatonInterface, FakeCityInterface, FakeRenderPropertiesInterface, FakeResExemplarInterface,
    FakeView3DWinInterface, FakeWinMiniMapInterface,
};
use graphic::simgl::driver::{GDCombiner, GDIndices, GDMode};
use std::any::Any;
use std::fmt::Write as _;

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
}
/// Appends a line to the one ordered call log shared by all the doubles.
// The doubles in the sibling test modules hand over freshly formatted strings.
#[allow(clippy::needless_pass_by_value, reason = "31 sites use note as a fn(String) value; callers pass owned text")]
fn note(s: String) {
    LOG.with(|l| writeln!(l.borrow_mut(), "{s}").unwrap());
}
fn take() -> String {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
}

/// Automaton double serving a programmed state and speed; logs `FindState`.
struct Auto {
    label: &'static str,
    state: RefCell<Option<Rc<RefCell<tAutomataState>>>>,
    speed: Cell<f32>,
}
impl Auto {
    fn new(label: &'static str) -> Rc<Auto> {
        Rc::new(Auto { label, state: RefCell::new(None), speed: Cell::new(0.0) })
    }
}
impl Object for Auto {
    framework::interfaces! { Auto { dyn AutomatonInterface } }
}
impl FakeAutomatonInterface for Auto {
    fn check_automata_flag(&self, _value: u32) -> bool {
        false
    }
    fn find_state(&self, value: u32) -> Option<Rc<RefCell<tAutomataState>>> {
        note(format!("{}.FindState({value:#x})", self.label));
        self.state.borrow().clone()
    }
    fn get_current_speed(&self) -> f32 {
        self.speed.get()
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        *out_position = [0.0; 3];
    }
    fn get_destination(&self, out_destination: &mut [f32; 3]) {
        *out_destination = [0.0; 3];
    }
}

/// Audio events double logging the gauge parameters and ended sounds.
struct Aems;
impl Object for Aems {}
impl FakeAEMSEvents for Aems {
    fn set_param_velocity(&self, percentage: Percentage) -> bool {
        note(format!("aems.SetParamVelocity({})", percentage.0));
        true
    }
    fn set_param_throttle(&self, percentage: Percentage) -> bool {
        note(format!("aems.SetParamThrottle({})", percentage.0));
        true
    }
    fn end_sound(&self, aems_event_type: AEMSEvents_AEMSEventType) -> bool {
        note(format!("aems.EndSound({:#x})", aems_event_type.0));
        true
    }
}

/// Minimap double logging `SetFlags`.
struct MiniMap;
impl Object for MiniMap {}
impl FakeWinMiniMapInterface for MiniMap {
    fn set_flags(&self, flags_set: u32, flags_clear: u32) {
        note(format!("mm.SetFlags({flags_set:#x},{flags_clear:#x})"));
    }
}

/// Resource exemplar double that serves one property holder.
struct Ex {
    holder: Rc<::av_lib::property::PropertyHolder>,
}
impl Object for Ex {}
impl FakeResExemplarInterface for Ex {
    fn as_isc_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
}

/// 3D view double: serves its window and logs the mission status panel.
struct View3D {
    win: Rc<dyn WinInterface>,
}
impl Object for View3D {}
impl FakeView3DWinInterface for View3D {
    fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
        Some(self.win.clone())
    }
    fn show_mission_status_panel(&self, value: u32) {
        note(format!("view.ShowMissionStatusPanel({value:#x})"));
    }
}

/// Render properties double with every flag off.
struct Props;
impl Object for Props {}
impl FakeRenderPropertiesInterface for Props {
    fn bool_value(&self, _value: u32) -> bool {
        false
    }
}

/// City double without a traffic network.
struct City;
impl Object for City {}
impl FakeCityInterface for City {
    fn get_traffic_network(&self) -> Option<Rc<dyn TrafficNetworkMapInterface>> {
        None
    }
}

fn pd_state() -> AutomataStatePlayerDrive {
    let mut p = AutomataStatePlayerDrive::default();
    p.command_press_times[8] = 2.0;
    p.ints_120[8] = 0x1234;
    p.speed = 3.0;
    p.value_40 = -1.0;
    p.value_44 = 9.0;
    p.cmds.repeat_limit[7] = 15;
    p.cmds.repeat_count[7] = 4;
    p.cmds.active[7] = 1;
    for (i, v) in p.gauges.iter_mut().enumerate() {
        *v = i.to_f32_lossy() + 0.5;
    }
    p
}

#[test]
fn gauges_read_the_state_offsets() {
    let g = player_drive_gauges_of(&pd_state());
    assert_eq!(
        (g.drive_command, g.cursor_id, g.throttle, g.throttle_min, g.throttle_max),
        (2.0, 0x1234, 3.0, -1.0, 9.0)
    );
    assert_eq!((g.count_170, g.count_1a4, g.flag_22b), (15, 4, 1));
    let f = [
        g.roll,
        g.knob_268_min,
        g.knob_268_max,
        g.knob_268_value,
        g.knob_274_min,
        g.knob_274_max,
        g.knob_274_value,
        g.knob_280_min,
        g.knob_280_max,
        g.knob_280_value,
        g.knob_28c_min,
        g.knob_28c_max,
        g.knob_28c_value,
    ];
    for (i, v) in f.iter().enumerate() {
        assert_eq!(*v, i.to_f32_lossy() + 0.5);
    }
}

#[test]
fn gauges_through_find_state() {
    let a = Auto::new("a");
    let st: Rc<RefCell<tAutomataState>> = Rc::new(RefCell::new(pd_state()));
    *a.state.borrow_mut() = Some(st);
    let ar = a.clone() as Rc<dyn AutomatonInterface>;
    let g = player_drive_gauges(&*ar).expect("state 16");
    assert_eq!(g.cursor_id, 0x1234);
    assert!(take().contains("a.FindState(0x10)"));
    *a.state.borrow_mut() = None;
    assert!(player_drive_gauges(&*ar).is_none());
}

#[test]
#[should_panic(expected = "tAutomataStatePlayerDrive")]
fn gauges_of_another_state_class_panic() {
    let a = Auto::new("a");
    let st: Rc<RefCell<tAutomataState>> = Rc::new(RefCell::new(crate::automata::AutomataStateBumped::default()));
    *a.state.borrow_mut() = Some(st);
    let _ = player_drive_gauges(&*(a as Rc<dyn AutomatonInterface>));
}

fn aems_lookup(e: &Rc<Aems>) {
    ctx().add_service_face::<dyn AEMSEvents>(::av_lib::sl_accessor::SID_AEMS_EVENTS, e.clone());
}

/// `Update` without the drive UI: the cursor id is read from a field, unless the drive command in another field is `kDriveCommand_INACTIVE`. Velocity is |speed| divided by a scale field, and throttle is (|lever| - lo) / (hi - lo), only when lo < hi.
/// When the drive command is INACTIVE, the fallback cursor is used instead.
#[test]
fn update_reads_the_gauges() {
    let (_wm, _gs) = av_win::testing::setup(64, 64);
    let e = Rc::new(Aems);
    aems_lookup(&e);
    let v = ViewInputControlPlayerDrive::new();
    let a = Auto::new("a");
    a.speed.set(-0.021);
    let st = Rc::new(RefCell::new(pd_state()));
    *a.state.borrow_mut() = Some(st.clone() as Rc<RefCell<tAutomataState>>);
    *v.automaton.borrow_mut() = Some(a.clone() as Rc<dyn AutomatonInterface>);
    let _ = take();
    v.update();
    assert_eq!(v.base.cursor_id.get(), 0x1234);
    let log = take();
    let vel = 0.021f32 / f32::from_bits(0x3d2c_0831);
    let thr = (3.0f32 + 1.0) / (9.0f32 + 1.0);
    assert!(log.contains(&format!("aems.SetParamVelocity({vel})")), "{log}");
    assert!(log.contains(&format!("aems.SetParamThrottle({thr})")), "{log}");
    st.borrow_mut().command_press_times[8] = K_DRIVE_COMMAND_INACTIVE;
    v.update();
    assert_eq!(v.base.cursor_id.get(), PLAYER_DRIVE_CURSOR_ID);
    *v.automaton.borrow_mut() = None;
    ctx().remove_service(::av_lib::sl_accessor::SID_AEMS_EVENTS);
    let _ = take();
}

/// `DoMessage` event 13 from an automaton other than the one stored as the source: the hovered
/// automaton is the
/// sender; with its state 16 nothing else runs.
#[test]
fn callback_from_the_hovered_automaton() {
    let v = ViewInputControlPlayerDrive::new();
    let h = Auto::new("h");
    let st: Rc<RefCell<tAutomataState>> = Rc::new(RefCell::new(AutomataStatePlayerDrive::default()));
    *h.state.borrow_mut() = Some(st);
    framework::concrete_slot::publish_role(&(h.clone() as Rc<dyn AutomatonInterface>));
    *v.hovered_automaton.borrow_mut() = Some(h.clone() as Rc<dyn Object>);
    let addr = Rc::as_ptr(&h).cast::<()>() as u64;
    let _ = take();
    assert!(v.do_message_parts(0x09d9_2fc3, addr, 13, 16));
    assert!(take().contains("h.FindState(0x10)"));
}

/// A callback from a vehicle the control no longer holds (removed with its network) is ignored.
#[test]
fn callback_from_an_unknown_sender_is_ignored() {
    let v = ViewInputControlPlayerDrive::new();
    assert!(v.do_message_parts(0x09d9_2fc3, 0x1234_5678, 13, 16));
}

/// With no driven vehicle, the mouse and key paths answer without panicking.
#[test]
fn input_without_a_driven_vehicle_does_not_panic() {
    let v = ViewInputControlPlayerDrive::new();
    assert!(v.on_mouse_down_r(0, 0, 0));
    assert!(v.on_mouse_up_r(0, 0, 0));
    assert!(!v.handle_key_effects(Automaton_ePlayerDriveCommand(1), true));
}

struct Dv;
impl DispatchVehicleViewInterface for Dv {
    fn flash_indicator(&self, _h: u32, _f: bool, _d: f32) {
        unreachable!()
    }
    fn show_all_indicators(&self, _t: DispatchVehicleView_TrackerType, _s: bool) {
        unreachable!()
    }
    fn set_indicator_max(&self, _t: DispatchVehicleView_TrackerType, _m: u32) {
        unreachable!()
    }
    fn track_occupant(
        &self,
        _o: Option<&Rc<dyn OccupantInterface>>,
        _t: DispatchVehicleView_TrackerType,
        _id: u32,
        _n: Option<&EngineString>,
    ) -> u32 {
        unreachable!()
    }
    fn untrack_occupant(&self, _h: u32, _f: bool) -> bool {
        unreachable!()
    }
    fn get_last_screen_icon_rect(&self, _h: u32) -> Option<IntRect> {
        unreachable!()
    }
    fn mark_first_track_of_key(&self, k: u8) {
        note(format!("dv.mark({k:#x})"));
    }
}

/// Handling of message event 11: calls `EndSound(0)`, sets the dispatch view's track mark to the low byte of a field, and restarts the timer in units of 4.
#[test]
fn event_11_marks_the_track_and_restarts_the_timer() {
    let e = Rc::new(Aems);
    aems_lookup(&e);
    let v = ViewInputControlPlayerDrive::new();
    *v.dispatch_vehicle_view.borrow_mut() = Some(Rc::new(Dv) as Rc<dyn DispatchVehicleViewInterface>);
    v.put_tracked_occupant_id(0x1_0203);
    v.timer.set_units(1);
    let _ = take();
    assert!(v.do_message_parts(0x09d9_2fc3, 0, 11, 0));
    let log = take();
    assert!(log.contains("dv.mark(0x3)"), "{log}");
    assert!(log.contains("aems.EndSound(0x0)"), "{log}");
    assert_eq!(v.timer.get_units(), 4);
    ctx().remove_service(::av_lib::sl_accessor::SID_AEMS_EVENTS);
}

// ---- ShowUI ----------------------------------------------------------------------------

/// A window over a real Window that logs what `ShowUI` calls on it; children answer `GetChildAs`
/// by id when they answer the IID.
struct TWin {
    win: ::av_win::Window,
    name: &'static str,
    w: i32,
    h: i32,
    iid: u32,
    kids: RefCell<Vec<(u32, Rc<dyn WinInterface>)>>,
    mm: Option<Rc<MiniMap>>,
}
impl TWin {
    fn new(name: &'static str, w: i32, h: i32, iid: u32) -> Rc<TWin> {
        let rc =
            Rc::new(TWin { win: ::av_win::Window::new(), name, w, h, iid, kids: RefCell::new(Vec::new()), mm: None });
        Self::attach(&rc);
        rc
    }
    /// The second half of construction (Window's `this`), which `win().this()` needs.
    fn attach(rc: &Rc<TWin>) {
        let dynrc: Rc<dyn WinInterface> = rc.clone();
        ::av_win::Window::attach(&dynrc);
        if rc.iid == IID_IGZ_WIN_KNOB {
            framework::concrete_slot::publish_role::<dyn DriveKnob>(&(rc.clone() as Rc<dyn DriveKnob>));
        }
        if let Some(mm) = &rc.mm {
            framework::concrete_slot::publish_role_as::<dyn WinMiniMapInterface, _>(
                rc,
                &(mm.clone() as Rc<dyn WinMiniMapInterface>),
            );
        }
    }
}
impl WinInterface for TWin {
    fn win(&self) -> &::av_win::Window {
        &self.win
    }
    fn as_win(&self) -> &dyn WinInterface {
        self
    }
    fn query_interface(&self, iid: u32) -> bool {
        iid == self.iid || ::av_win::win::base::query_interface(iid)
    }
    fn get_child_as(&self, id: u32, iid: u32) -> Option<Rc<dyn WinInterface>> {
        note(format!("{}.GetChildAs({id:#x},{iid:#x})", self.name));
        self.kids.borrow().iter().find(|(i, w)| *i == id && w.query_interface(iid)).map(|(_, w)| w.clone())
    }
    fn get_w(&self) -> i32 {
        note(format!("{}.GetW", self.name));
        self.w
    }
    fn get_h(&self) -> i32 {
        note(format!("{}.GetH", self.name));
        self.h
    }
    fn win_move_to(&self, x: i32, y: i32) {
        note(format!("{}.GZWinMoveTo({x},{y})", self.name));
    }
    fn hide_window(&self) -> bool {
        note(format!("{}.HideWindow", self.name));
        true
    }
}
impl DriveKnob for TWin {
    fn set_knob_image(&self, image: Option<Rc<dyn BufferInterface>>) {
        note(format!("{}.SetKnobImage({})", self.name, if image.is_some() { "buf" } else { "null" }));
    }
    fn set_frame_count(&self, n: u32) {
        note(format!("{}.SetFrameCount({n})", self.name));
    }
    fn set_min_value(&self, _x: f32) {
        unreachable!()
    }
    fn set_max_value(&self, _x: f32) {
        unreachable!()
    }
    fn set_value(&self, _x: f32) {
        unreachable!()
    }
}

/// The UIScriptService: the windows by id, the calls logged.
struct Ui(RefCell<Vec<(u32, Rc<dyn WinInterface>)>>);
impl ::av_lib::utility::UIScriptService for Ui {
    fn create_window_from_script(
        &self,
        key: &PersistResourceKey,
        parent: Option<&Rc<dyn WinInterface>>,
        id: u32,
    ) -> Option<Rc<dyn WinInterface>> {
        let p = parent.and_then(|p| (&**p as &dyn Any).downcast_ref::<TWin>()).map_or("null", |w| w.name);
        note(format!("ui.Create({:x},{:x},{:x},{p},{id:#x})", key.type_id, key.group_id, key.instance_id));
        self.0.borrow().iter().find(|(i, _)| *i == id).map(|(_, w)| w.clone())
    }
    fn create_window_from_script_iid(
        &self,
        _: &PersistResourceKey,
        _: Option<&Rc<dyn WinInterface>>,
        _: u32,
        _: u32,
        _: *mut *mut std::ffi::c_void,
    ) -> bool {
        unreachable!()
    }
}

/// spRM: `GetResource` gives the exemplar; the calls logged.
struct Rm(Rc<Ex>);
impl ::av_res::exemplar_cache::PersistResourceManagerSlots for Rm {
    fn get_resource(&self, key: &PersistResourceKey, iid: u32) -> Option<framework::DynObj> {
        note(format!("rm.GetResource({:x},{:x},{:x},{iid:#x})", key.type_id, key.group_id, key.instance_id));
        Some(framework::answer!(dyn ResExemplarInterface, self.0.clone()))
    }
    fn db_segment_keys(&self, _: u32) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn find_db_segment_by_id(&self, _: u32) -> Option<Rc<dyn av_iface::PersistDBSegment>> {
        unreachable!()
    }
    fn find_db_segment_for_key(&self, _: &PersistResourceKey) -> Option<Rc<dyn av_iface::PersistDBSegment>> {
        unreachable!()
    }
    fn force_garbage_collection(&self) -> bool {
        unreachable!()
    }
    fn get_available_resource_list(
        &self,
        _: Option<&dyn Fn(&PersistResourceKey) -> bool>,
    ) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn get_available_resource_list_for_type(&self, _: u32) -> Option<Vec<PersistResourceKey>> {
        unreachable!()
    }
    fn get_new_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn get_private_resource(&self, _: &PersistResourceKey, _: u32) -> Option<framework::DynObj> {
        unreachable!()
    }
    fn register_db_segment_back(&self, _: &Rc<dyn av_iface::PersistDBSegment>) -> bool {
        unreachable!()
    }
    fn save_resource(
        &self,
        _: &Rc<dyn av_iface::PersistResourceInterface>,
        _: &PersistResourceKey,
        _: Option<&Rc<dyn av_iface::PersistDBSegment>>,
    ) -> bool {
        unreachable!()
    }
    fn test_for_key(&self, _: &PersistResourceKey) -> bool {
        unreachable!()
    }
    fn unregister_db_segment(&self, _: &Rc<dyn av_iface::PersistDBSegment>) -> bool {
        unreachable!()
    }
}

/// cSLBuffer's view of spRM: logs the key, no buffer.
struct BufRm;
impl ::av_lib::sl_buffer::SLBufferResourceManager for BufRm {
    fn test_for_key(&self, _: &mut PersistResourceKey) -> bool {
        unreachable!()
    }
    fn get_resource(
        &self,
        key: &PersistResourceKey,
        _iid: u32,
        _out: &mut Option<Rc<dyn ::av_lib::sl_buffer::BufferResource>>,
        ct: u32,
    ) -> bool {
        note(format!("buf.GetResource({:x},{:x},{:x},{ct})", key.type_id, key.group_id, key.instance_id));
        false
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

struct Env {
    v: Rc<ViewInputControlPlayerDrive>,
    holder: Rc<::av_lib::property::PropertyHolder>,
    ui: Rc<Ui>,
}

/// The control with its view (`view`, 800 x 600 as `AsWin`), spRM over an exemplar whose
/// holder is `holder`, the UI script service and the casts.
fn env() -> Env {
    let view = Rc::new(View3D { win: TWin::new("vw", 800, 600, 0) as Rc<dyn WinInterface> });
    let holder = ::av_lib::property::PropertyHolder::new().into_rc();
    let ex = Rc::new(Ex { holder: holder.clone() });
    ctx().set_rm(Some(Rc::new(::av_res::exemplar_cache::SpRm(Rc::new(Rm(ex))))));
    ctx().set_sp_rm_buffer(Some(Rc::new(BufRm)));
    ctx().set_render_properties(Some(Rc::new(Props) as Rc<dyn RenderPropertiesInterface>));
    let ui = Rc::new(Ui(RefCell::new(Vec::new())));
    ctx().add_service_face::<dyn ::av_lib::utility::UIScriptService>(
        ::av_lib::utility::SID_UI_SCRIPT_SERVICE,
        ui.clone(),
    );
    let v = ViewInputControlPlayerDrive::new();
    *v.base.view3d.borrow_mut() = Some(view as Rc<dyn View3DWinInterface>);
    let _ = take();
    Env { v, holder, ui }
}
fn teardown() {
    ctx().set_rm(None);
    ctx().set_sp_rm_buffer(None);
    ctx().set_render_properties(None);
    ctx().remove_service(::av_lib::utility::SID_UI_SCRIPT_SERVICE);
    let _ = take();
}
fn set_u32(h: &::av_lib::property::PropertyHolder, id: u32, v: u32) {
    h.add_property_value(id, |x| {
        x.set_val_uint32(v);
    });
}
fn set_u32s(h: &::av_lib::property::PropertyHolder, id: u32, v: &[u32]) {
    h.add_property_value(id, |x| x.set_uint32_values(v));
}

/// The whole path: both windows, the two knobs' icons and frame counts (the child 0x77 is not
/// a knob: no cSLBuffer), the minimap flags, the centering, the status UI hidden and the
/// mission panel.
#[test]
fn show_ui_creates_and_fills_both_windows() {
    let e = env();
    set_u32(&e.holder, PROP_DRIVE_UI_INSTANCE, 0xabc);
    set_u32(&e.holder, PROP_MISSION_PANEL_ID, 0x55);
    set_u32s(&e.holder, PROP_DRIVE_UI_KNOB_IDS, &[0x11, 0x77, 0x22]);
    set_u32s(&e.holder, PROP_DRIVE_UI_KNOB_ICONS, &[0x101, 0x707, 0x202]);
    set_u32s(&e.holder, PROP_DRIVE_UI_KNOB_FRAMES, &[3, 7, 5]);
    let drive = Rc::new(TWin {
        win: ::av_win::Window::new(),
        name: "drive",
        w: 300,
        h: 101,
        iid: 0,
        kids: RefCell::new(Vec::new()),
        mm: None,
    });
    TWin::attach(&drive);
    let mm = Rc::new(TWin {
        mm: Some(Rc::new(MiniMap)),
        ..Rc::try_unwrap(TWin::new("mmw", 0, 0, IID_WIN_MINI_MAP)).ok().unwrap()
    });
    TWin::attach(&mm);
    drive.kids.borrow_mut().extend([
        (0x11, TWin::new("k1", 0, 0, IID_IGZ_WIN_KNOB) as Rc<dyn WinInterface>),
        (0x77, TWin::new("t", 0, 0, 0) as Rc<dyn WinInterface>),
        (0x22, TWin::new("k2", 0, 0, IID_IGZ_WIN_KNOB) as Rc<dyn WinInterface>),
        (DRIVE_UI_MINI_MAP_ID, mm as Rc<dyn WinInterface>),
    ]);
    let status = TWin::new("status", 201, 50, 0);
    e.ui.0.borrow_mut().extend([
        (DRIVE_UI_WINDOW_ID, drive.clone() as Rc<dyn WinInterface>),
        (STATUS_UI_WINDOW_ID, status.clone() as Rc<dyn WinInterface>),
    ]);
    e.v.show_ui(0x6be8_846c);
    let log = take();
    let expected = "\
rm.GetResource(6534284a,690f693f,6be8846c,0xa52160f5)
ui.Create(0,96a006b0,abc,vw,0x4bcb938a)
drive.GetChildAs(0x11,0xbcbf1df)
buf.GetResource(856ddbac,46a006b0,101,1)
k1.SetKnobImage(null)
k1.SetFrameCount(3)
drive.GetChildAs(0x77,0xbcbf1df)
drive.GetChildAs(0x22,0xbcbf1df)
buf.GetResource(856ddbac,46a006b0,202,1)
k2.SetKnobImage(null)
k2.SetFrameCount(5)
drive.GetChildAs(0xbc3b559,0xca318385)
mm.SetFlags(0x11,0x10)
vw.GetW
drive.GetW
vw.GetH
drive.GetH
drive.GZWinMoveTo(250,499)
ui.Create(0,96a006b0,8c1a5c9f,vw,0xec1a5cbf)
status.HideWindow
vw.GetW
status.GetW
vw.GetH
status.GetH
status.GZWinMoveTo(299,550)
view.ShowMissionStatusPanel(0x55)
";
    assert_eq!(log, expected);
    assert!(e.v.drive_ui.borrow().as_ref().is_some_and(|w| std::ptr::addr_eq(Rc::as_ptr(w), Rc::as_ptr(&drive))));
    assert!(e.v.status_ui.borrow().as_ref().is_some_and(|w| std::ptr::addr_eq(Rc::as_ptr(w), Rc::as_ptr(&status))));
    teardown();
}

/// No drive window: no knobs, no status window; the mission panel still. Without the three
/// knob properties: no knob pass either. The mission id 0: no panel.
#[test]
fn show_ui_without_the_window_or_the_knob_lists() {
    let e = env();
    set_u32(&e.holder, PROP_MISSION_PANEL_ID, 7);
    e.v.show_ui(1);
    let got: String = take().lines().filter(|l| l.starts_with("ui.") || l.starts_with("view.Show")).fold(
        String::new(),
        |mut acc, l| {
            acc.push_str(l);
            acc.push('\n');
            acc
        },
    );
    assert_eq!(got, "ui.Create(0,96a006b0,0,vw,0x4bcb938a)\nview.ShowMissionStatusPanel(0x7)\n");
    assert!(e.v.drive_ui.borrow().is_none() && e.v.status_ui.borrow().is_none());
    teardown();

    let e = env();
    let drive = TWin::new("drive", 10, 10, 0);
    e.ui.0.borrow_mut().push((DRIVE_UI_WINDOW_ID, drive as Rc<dyn WinInterface>));
    set_u32s(&e.holder, PROP_DRIVE_UI_KNOB_IDS, &[0x11]);
    e.v.show_ui(1);
    let log = take();
    assert!(!log.contains("GetChildAs(0x11"), "{log}");
    assert!(log.contains("drive.GetChildAs(0xbc3b559,0xca318385)"), "{log}");
    assert!(log.contains("ui.Create(0,96a006b0,8c1a5c9f,vw,0xec1a5cbf)"), "{log}");
    assert!(!log.contains("ShowMissionStatusPanel"), "{log}");
    assert!(e.v.drive_ui.borrow().is_some() && e.v.status_ui.borrow().is_none());
    teardown();
}

/// A shorter icon list than the knob list: the original reads past it; the port panics.
#[test]
#[should_panic(expected = "past the variant")]
fn show_ui_short_icon_list_panics() {
    let e = env();
    let drive = TWin::new("drive", 10, 10, 0);
    e.ui.0.borrow_mut().push((DRIVE_UI_WINDOW_ID, drive as Rc<dyn WinInterface>));
    set_u32s(&e.holder, PROP_DRIVE_UI_KNOB_IDS, &[0x11, 0x22]);
    set_u32s(&e.holder, PROP_DRIVE_UI_KNOB_ICONS, &[0x101]);
    set_u32s(&e.holder, PROP_DRIVE_UI_KNOB_FRAMES, &[3, 5]);
    e.v.show_ui(1);
}

/// A WinGen window gets this control as its win proc (QI 0x5386d516, `SetWinProc`), and the
/// win proc runs `DoWinProcMessage`: a click on a button that is not one of the four is false.
#[test]
fn show_ui_sets_the_win_proc_of_a_win_gen() {
    let e = env();
    let g = ::av_win::controls::r#gen::WinGen::new();
    e.ui.0.borrow_mut().push((DRIVE_UI_WINDOW_ID, g.clone() as Rc<dyn WinInterface>));
    e.v.show_ui(1);
    let wg = ::av_win::controls::r#gen::as_win_gen(&*g).expect("cIGZWinGen");
    let p = wg.get_win_proc().expect("SetWinProc(this+0x48)");
    let mut m = ::av_win::message::Message {
        msg_type: WIN_MSG_COMMAND,
        p1: u64::from(WIN_MSG_BUTTON_CLICKED),
        p2: 0x1234,
        p3: 0,
        obj: None,
    };
    assert!(!p.do_win_proc_message(&*g, &mut m));
    teardown();
}

/// A driver double that logs the calls the draw context makes.
struct Driver;
impl Object for Driver {}
impl GDriverInterface for Driver {
    fn draw_arrays(&self, mode: u32, first: i32, count: i32) {
        note(format!("drv.DrawArrays({mode:#x},{first:#x},{count:#x})"));
    }
    unsafe fn interleaved_arrays(&self, format: u32, stride: i32, _data: *const u8) {
        note(format!("drv.InterleavedArrays({format},{stride})"));
    }
    fn load_matrix(&self, m: &[f32; 16]) {
        note(format!("drv.LoadMatrix({m:?})"));
    }
    fn color_multiplier(&self, r: f32, g: f32, b: f32) {
        note(format!("drv.ColorMultiplier({r},{g},{b})"));
    }
    fn draw_elements(&self, _prim: u32, _count: i32, _indices: GDIndices<'_>) {
        note("drv.draw_elements".to_string());
    }
    fn make_vertex_format(&self, _element_types: &[u32]) -> u32 {
        unreachable!("test driver: make_vertex_format")
    }
    fn make_vertex_format_standard(&self, _format: u32) -> u32 {
        unreachable!("test driver: make_vertex_format_standard")
    }
    fn vertex_format_stride(&self, _format: u32) -> i32 {
        unreachable!("test driver: vertex_format_stride")
    }
    fn vertex_format_element_offset(&self, _format: u32, _element: u32, _index: u32) -> i32 {
        unreachable!("test driver: vertex_format_element_offset")
    }
    fn vertex_format_num_elements(&self, _format: u32, _element: u32) -> i32 {
        unreachable!("test driver: vertex_format_num_elements")
    }
    fn clear(&self, _mask: u32) {
        note("drv.clear".to_string());
    }
    fn clear_color(&self, _r: f32, _g: f32, _b: f32, _a: f32) {
        note("drv.clear_color".to_string());
    }
    fn clear_depth(&self, _depth: f64) {
        note("drv.clear_depth".to_string());
    }
    fn clear_stencil(&self, _stencil: i32) {
        note("drv.clear_stencil".to_string());
    }
    fn color_mask(&self, _enable: bool) {
        note("drv.color_mask".to_string());
    }
    fn depth_func(&self, _func: u32) {
        note("drv.depth_func".to_string());
    }
    fn depth_mask(&self, _enable: bool) {
        note("drv.depth_mask".to_string());
    }
    fn stencil_func(&self, _func: u32, _reference: i32, _mask: u32) {
        note("drv.stencil_func".to_string());
    }
    fn stencil_mask(&self, _mask: u32) {
        note("drv.stencil_mask".to_string());
    }
    fn stencil_op(&self, _fail: u32, _zfail: u32, _zpass: u32) {
        note("drv.stencil_op".to_string());
    }
    fn blend_func(&self, _src: u32, _dst: u32) {
        note("drv.blend_func".to_string());
    }
    fn alpha_func(&self, _func: u32, _reference: f32) {
        note("drv.alpha_func".to_string());
    }
    fn shade_model(&self, _model: u32) {
        note("drv.shade_model".to_string());
    }
    fn bind_texture(&self, _target: u32, _texture: u32) {
        note("drv.bind_texture".to_string());
    }
    fn tex_image_2d(
        &self,
        _target: u32,
        _level: i32,
        _internal_format: u32,
        _width: i32,
        _height: i32,
        _border: i32,
        _format: u32,
        _data_type: u32,
        _pixels: Option<&[u8]>,
    ) {
        note("drv.tex_image_2d".to_string());
    }
    fn pixel_store(&self, _pname: u32, _alignment: i32) {
        note("drv.pixel_store".to_string());
    }
    fn tex_env_mode(&self, _target: u32, _pname: u32, _mode: u32) {
        note("drv.tex_env_mode".to_string());
    }
    fn tex_env_values(&self, _target: u32, _pname: u32, _values: &[f32]) {
        note("drv.tex_env_values".to_string());
    }
    fn tex_parameter(&self, _target: u32, _pname: u32, _setting: u32) {
        note("drv.tex_parameter".to_string());
    }
    fn set_texture(&self, texture: u32, stage: u32) {
        note(format!("drv.SetTexture({texture},{stage})"));
    }
    fn get_texture(&self, _stage: u32) -> u32 {
        unreachable!("test driver: get_texture")
    }
    fn create_texture(&self, _internal_format: u32, _width: u32, _height: u32, _levels: u32, _hints: u32) -> u32 {
        unreachable!("test driver: create_texture")
    }
    fn load_texture_level(
        &self,
        _texture: u32,
        _level: u32,
        _x: u32,
        _y: u32,
        _width: u32,
        _height: u32,
        _format: u32,
        _data_type: u32,
        _stride: u32,
        _pixels: &[u8],
    ) -> bool {
        unreachable!("test driver: load_texture_level")
    }
    fn set_combiner(&self, _combiner: &GDCombiner, _stage: u32) {
        note("drv.set_combiner".to_string());
    }
    fn fog_mode(&self, _pname: u32, _setting: u32) {
        note("drv.fog_mode".to_string());
    }
    fn fog_values(&self, _pname: u32, _values: &[f32]) {
        note("drv.fog_values".to_string());
    }
    fn alpha_multiplier(&self, a: f32) {
        note(format!("drv.AlphaMultiplier({a})"));
    }
    fn enable_vertex_colors(&self, _color: bool, _alpha: bool) {
        note("drv.enable_vertex_colors".to_string());
    }
    fn gen_textures(&self, _out: &mut [u32]) {
        note("drv.gen_textures".to_string());
    }
    fn delete_textures(&self, _textures: &[u32]) {
        note("drv.delete_textures".to_string());
    }
    fn is_texture(&self, _texture: u32) -> bool {
        unreachable!("test driver: is_texture")
    }
    fn prioritize_textures(&self, _textures: &[u32], _priorities: &[f32]) {
        note("drv.prioritize_textures".to_string());
    }
    fn are_textures_resident(&self, _textures: &[u32], _resident: &mut [bool]) -> bool {
        unreachable!("test driver: are_textures_resident")
    }
    fn matrix_mode(&self, _target: u32) {
        note("drv.matrix_mode".to_string());
    }
    fn load_identity(&self) {
        note("drv.load_identity".to_string());
    }
    fn flush(&self) {
        note("drv.flush".to_string());
    }
    fn enable(&self, _state: u32) {
        note("drv.enable".to_string());
    }
    fn disable(&self, _state: u32) {
        note("drv.disable".to_string());
    }
    fn is_enabled(&self, _state: u32) -> bool {
        unreachable!("test driver: is_enabled")
    }
    fn get_boolean(&self, _pname: u32) -> Option<bool> {
        unreachable!("test driver: get_boolean")
    }
    fn get_integer(&self, _pname: u32) -> Option<i32> {
        unreachable!("test driver: get_integer")
    }
    fn get_float(&self, _pname: u32) -> Option<f32> {
        unreachable!("test driver: get_float")
    }
    fn get_error(&self) -> u32 {
        unreachable!("test driver: get_error")
    }
    fn tex_stage(&self, _stage: u32) {
        note("drv.tex_stage".to_string());
    }
    fn tex_stage_coord(&self, _source: u32) {
        note("drv.tex_stage_coord".to_string());
    }
    fn tex_stage_matrix(&self, _m: Option<&[f32; 16]>, _a: u32, _b: u32, _flags: u32) {
        note("drv.tex_stage_matrix".to_string());
    }
    fn tex_stage_combine_mode(&self, _pname: u32, _mode: u32) {
        note("drv.tex_stage_combine_mode".to_string());
    }
    fn tex_stage_combine_source(&self, _pname: u32, _source: u32) {
        note("drv.tex_stage_combine_source".to_string());
    }
    fn tex_stage_combine_operand(&self, _pname: u32, _operand: u32) {
        note("drv.tex_stage_combine_operand".to_string());
    }
    fn tex_stage_combine_scale(&self, _pname: u32, _scale: u32) {
        note("drv.tex_stage_combine_scale".to_string());
    }
    fn count_video_modes(&self) -> u32 {
        unreachable!("test driver: count_video_modes")
    }
    fn get_video_mode_info(&self, _index: u32) -> Option<GDMode> {
        unreachable!("test driver: get_video_mode_info")
    }
    fn get_current_video_mode_info(&self) -> Option<GDMode> {
        unreachable!("test driver: get_current_video_mode_info")
    }
    fn set_video_mode(&self, _mode: i32, _window: *mut std::ffi::c_void, _windowed: bool, _flip: bool) -> bool {
        unreachable!("test driver: set_video_mode")
    }
    fn polygon_offset(&self, _offset: u32) {
        note("drv.polygon_offset".to_string());
    }
    fn set_viewport_full(&self) {
        note("drv.set_viewport_full".to_string());
    }
    fn set_viewport(&self, _x: u32, _y: u32, _width: u32, _height: u32) {
        note("drv.set_viewport".to_string());
    }
    fn get_viewport(&self) -> framework::math::Rect {
        unreachable!("test driver: get_viewport")
    }
    fn get_gz_clsid(&self) -> u32 {
        unreachable!("test driver: get_gz_clsid")
    }
    fn init(&self) -> bool {
        unreachable!("test driver: init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("test driver: shutdown")
    }
    fn is_device_ready(&self) -> bool {
        unreachable!("test driver: is_device_ready")
    }
}

// ---- TrainJunctionView::Update over the av_scene3d DrawContext -------------------------

#[test]
fn junction_draw_context_forwards_to_the_driver() {
    let dc = ::av_scene3d::draw_context::DrawContext::new();
    let drv = Rc::new(Driver);
    *dc.driver.borrow_mut() = Some(drv.clone() as Rc<dyn ::graphic::simgl::driver::GDriverInterface>);
    dc.stages.borrow_mut().push(::av_scene3d::draw_context::StageInfo::new());
    let mut j = JunctionDrawContextImpl { dc: &dc };
    let _ = take();
    j.reset_transparency();
    j.set_transparency(0.5);
    j.set_texture(9, 0);
    let q = [VFV3FT2F::default(); 4];
    j.draw_prims(6, 2, 4, &q);
    let log = take();
    let calls: Vec<&str> = log.lines().map(|l| l.split('(').next().unwrap()).collect();
    assert_eq!(
        calls,
        ["drv.AlphaMultiplier", "drv.AlphaMultiplier", "drv.SetTexture", "drv.InterleavedArrays", "drv.DrawArrays"],
        "{log}"
    );
    assert!(log.contains("drv.AlphaMultiplier(1)") && log.contains("drv.AlphaMultiplier(0.5)"), "{log}");
    assert!(log.contains("drv.DrawArrays(0x6,0x0,0x4)"), "{log}");
    assert!(std::ptr::eq(j.as_draw_context(), &raw const dc));
}

/// The view object's Without the city's traffic network, true (the draw context is
/// not touched).
#[test]
fn junction_view_update_without_traffic_network() {
    ctx().set_city(Some(Rc::new(City) as Rc<dyn CityInterface>));
    let jv = TrainJunctionView::new();
    let dc = ::av_scene3d::draw_context::DrawContext::new();
    assert!(<TrainJunctionView as ViewObject3DInterface>::update(&*jv, &dc));
    ctx().set_city(None);
    let _ = take();
}
