//! Splash screen window shown at startup, before the region screen.
//! Fields: the timer callback, three COM pointers released in Shutdown, the callback timer, a flag recording that the timer is armed, and a repaint counter.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::sl;
use av_iface::{PersistResourceKey, WinAppInterface};
use av_win::rz::CallbackTimer;
use av_win::win::{WinInterface, Window};

/// Script key (group `0x96a006b0`, instance `0x8aa9aa14`) and window ID `0xaaa9c9d9` identify the splash layout.
pub const SPLASH_SCRIPT_GROUP: u32 = 0x96a0_06b0;
pub const SPLASH_SCRIPT_INSTANCE: u32 = 0x8aa9_aa14;
pub const SPLASH_SCRIPT_WIN_ID: u32 = 0xaaa9_c9d9;

/// Clears flag `0x1_0000` on construction.
pub const FLAG_CLEARED_IN_CTOR: u32 = 0x1_0000;

pub struct WinSplashScreen {
    pub base: Window,
    pub unknown_158: RefCell<Option<Rc<dyn framework::Object>>>,
    pub graphic_system: RefCell<Option<Rc<dyn sl::GraphicSystemInterface>>>,
    pub graphic_system2: RefCell<Option<Rc<dyn av_iface::GraphicSystem2Interface>>>,
    /// A callback timer.
    pub timer: CallbackTimer,
    /// Whether the paint handler has already armed the timer.
    pub timer_started: Cell<bool>,
    pub repaint_count: Cell<i32>,
    /// `this` as a message target for the transition timer callback.
    me: RefCell<std::rc::Weak<Self>>,
}

impl WinSplashScreen {
    /// Builds the base window and zeroes the COM pointer fields, the timer-armed flag and the repaint counter.
    /// Creates the callback timer and clears flag `0x1_0000`.
    pub fn new() -> Rc<Self> {
        let s = av_win::win::finish_new(Self {
            base: Window::new(),
            unknown_158: RefCell::new(None),
            graphic_system: RefCell::new(None),
            graphic_system2: RefCell::new(None),
            timer: CallbackTimer::new(),
            timer_started: Cell::new(false),
            repaint_count: Cell::new(0),
            me: RefCell::new(std::rc::Weak::new()),
        });
        *s.me.borrow_mut() = Rc::downgrade(&s);
        s.set_flag(FLAG_CLEARED_IN_CTOR, false);
        s
    }

    /// Does nothing unless the message service is available.
    /// Otherwise creates a splash-done message, posts it to the stored message target, and releases it.
    pub fn transition_timer_callback(&self) {
        let Some(ms2) = sl_ms2() else { return };
        let m: framework::message2::MessageRef = msg::make::<msg::SplashDone>(&msg::SplashDone::default());
        let me = self.me.borrow().upgrade().expect("this dangling (the original uses the raw pointer)");
        let t: framework::message2::TargetRef = me;
        ms2.general_message_post_to_target(&m, &t);
    }
}

impl WinSplashScreen {
    /// Creates the splash script window from its key and ID, with this window as parent.
    /// If the new window is narrower than this one by more than the threshold (difference less than -1), it is centered horizontally with y = 0.
    /// Brings it to the front, clears flag `0x800`, releases it, and returns true.
    pub fn setup_script_window(&self) -> bool {
        self.setup_script_window_with(self)
    }

    /// Does the work of [`setup_script_window`], taking the size from the `this` argument's width and height.
    /// That window is also the script window's parent.
    pub fn setup_script_window_with(&self, this: &dyn WinInterface) -> bool {
        let key = PersistResourceKey { type_id: 0, group_id: SPLASH_SCRIPT_GROUP, instance_id: SPLASH_SCRIPT_INSTANCE };
        let game = ::av_lib::utility::GameServices::get();
        let svc = game.util();
        let parent = this.win().this();
        let Some(w) =
            ::av_lib::utility::create_window_from_script_key(&key, parent.as_ref(), SPLASH_SCRIPT_WIN_ID, &svc)
        else {
            return false;
        };
        let dx = this.get_w().wrapping_sub(w.get_w());
        let x = dx / 2;
        let dy = this.get_h().wrapping_sub(w.get_h());
        let y = dy / 2;
        w.win_move_to(if dx < -1 { 0 } else { x }, if dy < -1 { 0 } else { y });
        w.pull_to_front();
        w.set_flag(0x800, false);
        true
    }

    /// Returns true if already started.
    /// Otherwise initializes the base window, sets the main window's area to its size, runs
    /// [`setup_script_window`], and stores the graphics system handle (releasing the previous one).
    /// Then obtains the graphics system 2 interface from that handle (releasing the previous one
    /// first) and sets the timer callback to the transition callback. Returns true.
    /// Unlike the original game, the graphics system 2 interface is obtained by a dynamic query on
    /// the handle, which is the same object as the shared graphics system 2 handle.
    /// Neither the main window nor the graphics system handle is checked for null before use.
    pub fn init_splash(self: &Rc<Self>) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        av_win::win::base::init(self.as_win());
        let main = self.get_main_window().expect("GetMainWindow null (the original does not test)");
        let (w, h) = (main.get_w(), main.get_h());
        drop(main);
        self.set_area(0, 0, w, h);
        self.setup_script_window();
        let gs = ctx().try_gs();
        let same = match (&gs, &*self.graphic_system.borrow()) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = self.graphic_system.replace(gs.clone());
            drop(old);
        }
        gs.as_ref().expect("SL::spGS null (the original does not test)");
        let old = self.graphic_system2.borrow_mut().take();
        drop(old);
        *self.graphic_system2.borrow_mut() = ctx().try_gs2();
        let me = Rc::downgrade(self);
        self.timer.set_callback_function(Some(Box::new(move || {
            if let Some(s) = me.upgrade() {
                s.transition_timer_callback();
            }
        })));
        true
    }
}

/// Message type this screen handles; `do_message` accepts only this one.
pub const MSG_SPLASH_DONE: u32 = <msg::SplashDone as MessageId>::ID;

/// The app window handle, used here without a null check.
fn win_app() -> Rc<dyn WinAppInterface> {
    ctx().win_app()
}

/// `SL::spMS2` as MessageServer2Interface (the slot is `dyn Any`).
fn sl_ms2() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

impl framework::message2::MessageTarget2Interface for WinSplashScreen {
    /// Handles only the splash-done message type: destroys the current screen through the app window, creates the region screen, and returns true.
    /// Any other message returns false.
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        if msg.get_type() != MSG_SPLASH_DONE {
            return false;
        }
        win_app().destroy_current_screen();
        win_app().create_region_screen();
        true
    }
}

impl WinSplashScreen {
    /// On the first paint, marks the timer as armed and starts a single 3000 ms one-shot timer.
    /// Then, through the graphics system 2 interface and its driver, sets the clear color to
    /// transparent black, enables color writes, and clears the color buffer.
    /// The repaint counter goes from 0 to 1, otherwise it decrements; when it is nonzero, the window
    /// is invalidated. Returns true.
    /// Unlike the original game, the graphics system is taken from the shared handle, the same object
    /// used in init.
    /// Unlike the original game, the interface object the one-shot timer retains only keeps the memory
    /// alive and is not passed on.
    pub fn paint_splash(&self) -> bool {
        if !self.timer_started.get() {
            self.timer_started.set(true);
            self.timer.start_one_shot(3000, None);
        }
        if let Some(gs2) = ctx().try_gs2()
            && let Some(drv) = gs2.get_gdriver()
        {
            drv.clear_color(0.0, 0.0, 0.0, 0.0);
            drv.color_mask(true);
            drv.clear(0x4000);
        }
        let repaint_left = if self.repaint_count.get() == 0 { 1 } else { self.repaint_count.get().wrapping_sub(1) };
        self.repaint_count.set(repaint_left);
        if repaint_left != 0 {
            self.invalidate_self();
        }
        true
    }
}

/// Shuts down, then drops the timer and releases the three COM pointers in reverse order, before the base window is dropped.
impl Drop for WinSplashScreen {
    fn drop(&mut self) {
        self.shutdown();
        drop(self.graphic_system2.get_mut().take());
        drop(self.graphic_system.get_mut().take());
        drop(self.unknown_158.get_mut().take());
    }
}

// Reference counting is delegated to the base window; in this port it is the `WinRef`'s `Rc`.

impl WinInterface for WinSplashScreen {
    av_win::impl_win_plumbing!(base);

    /// Returns true if not initialized.
    /// Otherwise clears the init flag, stops the timer if it is running, deletes all children, and releases the three COM pointers (zeroing each before release).
    /// Calls the base shutdown, which sees the flag already cleared and returns immediately, so the rest of the base shutdown does not run. This quirk is kept deliberately.
    fn shutdown(&self) -> bool {
        if !self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        self.set_flag(av_win::flags::INITIALIZED, false);
        if self.timer.is_running() {
            self.timer.stop();
        }
        self.child_delete_all();
        drop(self.unknown_158.borrow_mut().take());
        drop(self.graphic_system.borrow_mut().take());
        drop(self.graphic_system2.borrow_mut().take());
        av_win::win::base::shutdown(self.as_win());
        true
    }

    /// Delegates to [`paint_splash`].
    fn on_paint(&self) -> bool {
        self.paint_splash()
    }

    /// Stops the timer, runs the transition callback, and returns false.
    fn on_mouse_down_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        self.timer.stop();
        self.transition_timer_callback();
        false
    }

    /// Returns false if there is no parent.
    /// Otherwise sends message 5 to the parent with the key and flags as sign-extended values, and returns true.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        let Some(parent) = self.get_parent_win() else { return false };
        self.send_msg5(
            &parent,
            5,
            i64::from(key.cast_signed()).cast_unsigned(),
            i64::from(flags.cast_signed()).cast_unsigned(),
            0,
        );
        true
    }
}
