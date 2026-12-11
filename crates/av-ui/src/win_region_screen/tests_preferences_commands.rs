//! Each of the three preference commands builds a win proc, takes a reference (`AddRef`), calls `ShowDialog`, runs `DoModalWin`, and releases the reference (`Release`).
//! The fakes check that `ShowDialog` creates the window and passes it to `DoModalWin`. An earlier version called the region screen's Shutdown in place of `ShowDialog`, so `DoModalWin` received a null window and panicked.
use super::*;
use ::av_audio::audio_preferences as ap;
use ::av_lib::utility::UIScriptService;
use av_iface::prelude::ctx;
use av_win::controls::r#gen::{WinGen, as_win_gen};

/// `OnCommand`'s control-notification code (`cmpl $0x287259f6, %esi`).
const CONTROL_NOTIFY: u32 = 0x2872_59f6;

/// UIScriptService: logs the instance asked for and hands out a WinGen with the
/// given children.
struct Script {
    kids: Vec<u32>,
    asked: RefCell<Vec<u32>>,
    made: RefCell<Vec<WinRef>>,
}
impl UIScriptService for Script {
    fn create_window_from_script(
        &self,
        key: &PersistResourceKey,
        _: Option<&Rc<dyn WinInterface>>,
        _: u32,
    ) -> Option<Rc<dyn WinInterface>> {
        self.asked.borrow_mut().push(key.instance_id);
        let w: WinRef = WinGen::new();
        for &id in &self.kids {
            let c: WinRef = WinGen::new();
            c.set_id(id);
            assert!(w.child_add(&c));
        }
        self.made.borrow_mut().push(w.clone());
        Some(w)
    }
    fn create_window_from_script_iid(
        &self,
        _: &PersistResourceKey,
        _: Option<&Rc<dyn WinInterface>>,
        _: u32,
        _: u32,
        _: *mut *mut std::ffi::c_void,
    ) -> bool {
        unreachable!("create_window_from_script_iid")
    }
}

/// `SL::spWinLocationSaver`: logs the windows `DoModalWin` restores and saves.
#[derive(Default)]
struct Saver(RefCell<Vec<(&'static str, Option<WinRef>)>>);
impl Object for Saver {}
impl ISLWinLocationSaver for Saver {
    fn init(&self) -> bool {
        unreachable!("init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("shutdown")
    }
    fn save_window_location(&self, w: Option<&Rc<dyn WinInterface>>) -> bool {
        self.0.borrow_mut().push(("save", w.cloned()));
        true
    }
    fn save_window_location_by_id(&self, _: u32, _: i32, _: i32) -> bool {
        unreachable!("save_window_location_by_id")
    }
    fn get_window_restore_location(&self, _: Option<&Rc<dyn WinInterface>>, _: &mut i32, _: &mut i32, _: bool) -> bool {
        unreachable!("get_window_restore_location")
    }
    fn get_window_restore_location_by_id(&self, _: u32, _: &mut i32, _: &mut i32, _: bool) -> bool {
        unreachable!("get_window_restore_location_by_id")
    }
    fn restore_window_location(&self, w: Option<&Rc<dyn WinInterface>>, _: bool) -> bool {
        self.0.borrow_mut().push(("restore", w.cloned()));
        true
    }
    fn restore_window_location_by_id(&self, _: u32, _: bool) -> bool {
        unreachable!("restore_window_location_by_id")
    }
}

/// Sends the command and checks the script window went through `ShowDialog` (it got the win
/// proc) and `DoModalWin` (restored and saved by the location saver).
fn run_gzwin_dialog(command_param: u64, script: &Script, instance: u32) {
    let saver = Rc::new(Saver::default());
    ctx().set_win_location_saver(Some(saver.clone()));
    // A bare WinMgrInterface: the window is not registered, so its DoModalWin returns at once.
    let wm = av_win::mgr::WindowManager::new();
    av_win::services::set_wm(Some(wm.clone()));
    ctx().add_service_face::<dyn av_win::mgr::WinMgrInterface>(av_win::ids::SERVICE_GZWIN_MGR, wm);
    let screen = WinRegionScreen::new();
    assert!(WinInterface::on_command(&*screen, CONTROL_NOTIFY, command_param));
    assert_eq!(*script.asked.borrow(), [instance]);
    let w = script.made.borrow()[0].clone();
    assert!(as_win_gen(&*w).and_then(|g| g.get_win_proc()).is_some(), "ShowDialog did not run");
    let log = saver.0.borrow();
    assert_eq!(log.len(), 2, "DoModalWin did not run with the window");
    for (_, lw) in log.iter() {
        assert!(lw.as_ref().is_some_and(|lw| Rc::ptr_eq(lw, &w)));
    }
    drop(log);
    ctx().set_win_location_saver(None);
    ctx().clear_services();
    av_win::services::clear_all();
}

#[test]
fn game_preferences_command_shows_the_dialog() {
    use crate::game_preferences as gp;
    let script = Rc::new(Script {
        kids: vec![gp::id::PAGE_WIN_A, gp::id::PAGE_WIN_B],
        asked: RefCell::default(),
        made: RefCell::default(),
    });
    ctx().add_service_face::<dyn ::av_lib::utility::UIScriptService>(
        ::av_lib::utility::SID_UI_SCRIPT_SERVICE,
        script.clone(),
    );
    run_gzwin_dialog(173_346_985, &script, gp::GAME_WINDOW_INFO.1);
    // EndDialog (from DoModalWin) closed it.
    assert!(!gp::is_displayed());
}

#[test]
fn video_preferences_command_shows_the_dialog() {
    use crate::video_preferences as vp;
    let script = Rc::new(Script { kids: vp::id::NOTIFY.to_vec(), asked: RefCell::default(), made: RefCell::default() });
    ctx().add_service_face::<dyn ::av_lib::utility::UIScriptService>(
        ::av_lib::utility::SID_UI_SCRIPT_SERVICE,
        script.clone(),
    );
    run_gzwin_dialog(160_386_924, &script, vp::VIDEO_WINDOW_INFO.1);
    assert!(!vp::is_displayed());
}

/// Every object the audio dialog sees: logs the label (with ` me` / ` obj` arguments);
/// the window cast returns itself, the rest returns zero.
struct Obj {
    me: Weak<Obj>,
    label: &'static str,
    log: Rc<RefCell<Vec<String>>>,
}
impl ap::ComObj for Obj {
    fn vcall(&self, off: u16, args: &[ap::VArg]) -> ap::VRet {
        let mut l = format!("{}+0x{off:x}", self.label);
        for a in args {
            match a {
                ap::VArg::Me => l.push_str(" me"),
                ap::VArg::Obj(Some(_)) => l.push_str(" obj"),
                _ => {}
            }
        }
        self.log.borrow_mut().push(l);
        let mut r = ap::VRet::default();
        if off == 0x18 {
            r.obj = self.me.upgrade().map(|o| o as Rc<dyn ap::ComObj>);
        }
        r
    }
}
fn obj(label: &'static str, log: &Rc<RefCell<Vec<String>>>) -> Rc<Obj> {
    Rc::new_cyclic(|me| Obj { me: me.clone(), label, log: log.clone() })
}

struct Env {
    log: Rc<RefCell<Vec<String>>>,
    rm: Rc<Obj>,
    mgr: Rc<Obj>,
    saver: Rc<Obj>,
    asked: RefCell<Vec<(u32, u32, u32)>>,
}
impl ap::AudioPrefsEnv for Env {
    fn win_mgr(&self) -> Option<Rc<dyn ap::ComObj>> {
        Some(self.mgr.clone())
    }
    fn sound_system(&self) -> Option<Rc<dyn ap::ComObj>> {
        Some(self.mgr.clone())
    }
    fn radio_service(&self) -> Option<Rc<dyn ap::ComObj>> {
        Some(self.mgr.clone())
    }
    fn ms2(&self) -> Option<Rc<dyn ap::ComObj>> {
        None
    }
    fn rm(&self) -> Option<Rc<dyn ap::ComObj>> {
        Some(self.rm.clone())
    }
    fn win_location_saver(&self) -> Option<Rc<dyn ap::ComObj>> {
        Some(self.saver.clone())
    }
    fn data_dir(&self) -> String {
        String::new()
    }
    fn audio_prefs(&self) -> Rc<RefCell<ap::AudioPreferences>> {
        Rc::new(RefCell::new(ap::AudioPreferences::default()))
    }
    fn gs(&self) -> Rc<dyn ap::ComObj> {
        unreachable!("gs")
    }
    fn sl_string(&self, _: u32, _: u32) -> String {
        unreachable!("sl_string")
    }
    fn file_exists(&self, _: &str) -> bool {
        unreachable!("file_exists")
    }
    fn sl_buffer_image(&self, _: u32, _: u32, _: u32) -> u64 {
        unreachable!("sl_buffer_image")
    }
    fn new_win_btn(&self) -> Rc<dyn ap::ComObj> {
        unreachable!("new_win_btn")
    }
    fn get_property_u32(&self, _: &Rc<dyn ap::ComObj>, _: u32, _: &mut u32) -> bool {
        unreachable!("get_property_u32")
    }
    fn create_window_from_script(
        &self,
        ty: u32,
        group: u32,
        instance: u32,
        _: Option<&Rc<dyn ap::ComObj>>,
        _: u32,
        _: u32,
    ) -> Option<Rc<dyn ap::ComObj>> {
        self.asked.borrow_mut().push((ty, group, instance));
        Some(obj("win", &self.log))
    }
    fn game_pause(&self, _: bool, _: bool, _: bool, _: bool, _: bool) {}
}

#[test]
fn audio_preferences_command_shows_the_dialog() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let env = Rc::new(Env {
        log: log.clone(),
        rm: obj("rm", &log),
        mgr: obj("wm", &log),
        saver: obj("saver", &log),
        asked: RefCell::default(),
    });
    ap::set_env(Some(env.clone()));
    let screen = WinRegionScreen::new();
    assert!(WinInterface::on_command(&*screen, CONTROL_NOTIFY, 2_844_741_512));
    // ShowDialog: the script window {0, 0x96a006b0, 0xca53f06e} and its window procedure set on it.
    assert_eq!(*env.asked.borrow(), [(0, 0x96a0_06b0, 0xca53_f06e)]);
    let log = log.borrow();
    let at = |s: &str| log.iter().position(|l| l == s).unwrap_or_else(|| panic!("{s} not called"));
    // The modal window call comes after it, with the window: the window manager's modal call
    // and the saver's restore and save window location calls.
    let show = at("win+0x38 me");
    assert!(show < at("saver+0x48 obj"));
    assert!(show < at("wm+0x148 obj"));
    assert!(show < at("saver+0x28 obj"));
    assert!(!ap::displayed());
    drop(log);
    ap::set_env(None);
}
