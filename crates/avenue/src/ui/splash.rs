//! Clearing the paint surface to transparent black (color mask on, color buffer cleared) is not issued yet: the graphics driver has no typed handle in this port, so there is nothing to call. Close this gap once such a handle exists.

use av_iface::msg::{self, MessageId};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_win::controls::value_support::get_init_flag;
use av_win::rz::CallbackTimer;
use av_win::win::{WinInterface, Window, base};
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};

use crate::sl;
use crate::win_app::IID_IGZMESSAGETARGET2;

/// Interface ID that interface lookup matches to return this splash screen.
pub const IID_WINSPLASHSCREEN: u32 = 0xaa38326e;
/// `SetupScriptWindow`: layout {0, 0x96a006b0, 0x8aa9aa14}, child id 0xaaa9c9d9.
pub const SPLASH_LAYOUT_INSTANCE: u32 = 0x8aa9aa14;
pub const SPLASH_WINDOW_ID: u32 = 0xaaa9c9d9;
/// Paint handler: starts a one-shot timer of 3000 ms, kept alive by `self_ref`.
pub const SPLASH_TIMEOUT_MS: u32 = 3000;
/// The timer callback posts the transition message (165426063) to `self_ref`.
pub const MSG_SPLASH_TRANSITION: u32 = <msg::SplashDone as MessageId>::ID;

pub struct SplashScreen {
    pub win: Window,
    /// The Rc handle to this object, used as the target for messages.
    pub self_ref: RefCell<Weak<SplashScreen>>,
    /// Graphic-system handles: an unknown object, the graphic system (with a reference taken on
    /// it), and its second interface.
    pub gs_unknown: RefCell<Option<Rc<dyn av_iface::Object>>>,
    pub gs: RefCell<Option<Rc<dyn av_win::draw::GraphicSystemInterface>>>,
    pub gs2: RefCell<Option<Rc<dyn av_iface::GraphicSystem2Interface>>>,
    /// A callback timer, with its own running flag.
    pub timer: CallbackTimer,
    /// A first-paint flag, and a repaint countdown.
    pub painted: Cell<bool>,
    pub repaint_countdown: Cell<i32>,
}

impl SplashScreen {
    /// Creates a new splash screen instance.
    pub fn new() -> Rc<SplashScreen> {
        let me = av_win::win::finish_new(SplashScreen {
            win: Window::new(),
            self_ref: RefCell::new(Weak::new()),
            gs_unknown: RefCell::new(None),
            gs: RefCell::new(None),
            gs2: RefCell::new(None),
            timer: CallbackTimer::new(),
            painted: Cell::new(false),
            repaint_countdown: Cell::new(0),
        });
        *me.self_ref.borrow_mut() = Rc::downgrade(&me);
        me.set_flag(0x1_0000, false);
        me
    }
    fn this(&self) -> Option<Rc<SplashScreen>> {
        self.self_ref.borrow().upgrade()
    }
    /// `SetupScriptWindow` (:47).
    pub fn setup_script_window(&self) -> bool {
        let Some(me) = self.win.this() else { return false };
        let key = crate::iface::ResourceKey { type_id: 0, group_id: 0x96a0_06b0, instance_id: SPLASH_LAYOUT_INSTANCE };
        let Some(w) = sl::create_window_from_script_key(&key, &me, SPLASH_WINDOW_ID) else { return false };
        let dx = self.get_w() - w.get_w();
        let dy = self.get_h() - w.get_h();
        w.win_move_to(if dx < -1 { 0 } else { dx / 2 }, if dy < -1 { 0 } else { dy / 2 });
        w.pull_to_front();
        w.set_flag(0x800, false);
        true
    }
    /// Timer callback: posts a new splash-done message to this screen's message target.
    pub fn transition_timer_callback(this: &Rc<SplashScreen>) {
        let Some(ms2) = sl::ms2() else { return };
        let m: MessageRef = msg::make::<msg::SplashDone>(&msg::SplashDone::default());
        let t: TargetRef = this.clone();
        ms2.general_message_post_to_target(&m, &t);
    }
}

impl WinInterface for SplashScreen {
    av_win::impl_win_plumbing!(win);
    /// The interface lookup (:162).
    fn query_interface(&self, iid: u32) -> bool {
        matches!(iid, IID_WINSPLASHSCREEN | IID_IGZMESSAGETARGET2 | 1) || base::query_interface(iid)
    }
    /// Init (:70).
    fn init(&self) -> bool {
        if get_init_flag(self) {
            return true;
        }
        base::init(self);
        if let Some(main) = self.get_main_window() {
            self.set_area(0, 0, main.get_w(), main.get_h());
        }
        self.setup_script_window();
        *self.gs.borrow_mut() = sl::gs();
        *self.gs2.borrow_mut() = sl::with(|g| g.gs2.clone());
        let weak = self.self_ref.borrow().clone();
        self.timer.set_callback_function(Some(Box::new(move || {
            if let Some(s) = weak.upgrade() {
                SplashScreen::transition_timer_callback(&s);
            }
        })));
        true
    }
    /// Shutdown (:125).
    fn shutdown(&self) -> bool {
        if !get_init_flag(self) {
            return true;
        }
        self.set_flag(av_win::flags::INITIALIZED, false);
        if self.timer.is_running() {
            self.timer.stop();
        }
        self.child_delete_all();
        *self.gs_unknown.borrow_mut() = None;
        *self.gs.borrow_mut() = None;
        *self.gs2.borrow_mut() = None;
        base::shutdown(self)
    }
    /// Paint handler. The first paint arms the 3000 ms one-shot, kept alive by `self_ref`.
    fn on_paint(&self) -> bool {
        if !self.painted.get() {
            self.painted.set(true);
            let keep = self.this().map(|s| av_win::rz::KeepAlive::Win(s));
            self.timer.start_one_shot(SPLASH_TIMEOUT_MS, keep);
        }
        // GDriver clear: see the module docs.
        let c = self.repaint_countdown.get();
        let v = if c != 0 { c - 1 } else { 1 };
        self.repaint_countdown.set(v);
        if v != 0 {
            self.invalidate_self();
        }
        true
    }
    /// `OnKeyDown` (:196): SendMsg(parentWin, 5, key, flags, 0).
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        let Some(p) = self.get_parent_win() else { return false };
        self.send_msg5(&p, 5, u64::from(key), u64::from(flags), 0);
        true
    }
    /// `OnMouseDownL` (:190): Stop, then the callback right away; returns 0.
    fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        let _ = (x, y, flags);
        self.timer.stop();
        if let Some(s) = self.this() {
            SplashScreen::transition_timer_callback(&s);
        }
        false
    }
}

/// The splash-done message swaps to the region screen.
impl MessageTarget2Interface for SplashScreen {
    fn do_message(&self, msg: &MessageRef) -> bool {
        if msg.get_type() != MSG_SPLASH_TRANSITION {
            return false;
        }
        if let Some(app) = sl::win_app() {
            app.destroy_current_screen();
            app.create_region_screen();
        }
        true
    }
}
