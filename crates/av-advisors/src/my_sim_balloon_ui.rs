//! Window proc for the My Sim balloon. Implements reference counting, the duration setters, the balloon sound, `tick_self`, shutdown, painting, the enabled check, `set_new_balloon` and the destructor.
//! `do_message` and `do_win_proc_message` are still pending (T-Advisors-06). The constructor and `init` are not implemented here (`todo!`).

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;
use av_win::graphic_bind::GBuf;
use av_win::win::WinRef;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

/// IID that interface lookup maps to the `MessageTarget2Interface` facet.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x452294aa;
/// IID that interface lookup maps to the object itself (the `WinProcInterface` interface).
pub const IID_IGZ_WIN_PROC: u32 = 0x22e85d8e;
/// Window ID given to the balloon window in `init`.
pub const BALLOON_WIN_ID: u32 = 0x4c30_e4fa;
/// State `state` "hidden" (set by the constructor and `check_enabled`).
pub const STATE_HIDDEN: i32 = 5;
/// State `state` that `check_enabled` writes when re-enabling.
pub const STATE_WAITING: i32 = 4;
/// Message type of the tick message that `tick_self` sends.
pub const MSG_TICK: u32 = <msg::Tick as MessageId>::ID;
/// Event ID of the position event posted with the balloon sound.
pub const SND_EVENT_POSITION: u32 = 0xca45_190f;
/// Window messages accepted by `do_win_proc_message`. The paint message (`on_paint`) is 0xa2bf8ace.
pub const WIN_MSG_A2BF8ACF: u32 = 0xa2bf_8acf;
pub const WIN_MSG_PAINT: u32 = 0xa2bf_8ace;
pub const WIN_MSG_A2BF8ACD: u32 = 0xa2bf_8acd;
/// Lock/Unlock flags of the private buffer in `on_paint` (`32784`).
const LOCK_WRITE_BLT: u32 = 0x8010;

/// The sound system's `PostEvent(unsigned int, unsigned int x4)`, the only method the balloon calls.
pub trait BalloonSndSys {
    fn post_event(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> bool;
}

impl BalloonSndSys for sound::gzsound::sys::SndSys {
    fn post_event(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> bool {
        self.post_event_data(id, d1, d2, d3, d4)
    }
}

thread_local! {
    /// The shared sound system. `None` when no framework or service is available.
    static SND_SYS: RefCell<Option<Rc<dyn BalloonSndSys>>> = const { RefCell::new(None) };
}

/// Installs the SndSysInterface that the framework would provide (whoever boots the game).
pub fn set_snd_sys(v: Option<Rc<dyn BalloonSndSys>>) {
    SND_SYS.with(|s| *s.borrow_mut() = v);
}

fn snd_sys() -> Option<Rc<dyn BalloonSndSys>> {
    SND_SYS.with(|s| s.borrow().clone())
}

/// `SL::spMS2` as MessageServer2Interface (the same as in `my_sim.rs`).
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// `(unsigned int)pointer`: the low 32 bits of the object's address (the sound's key).
fn addr32<T: ?Sized>(p: &Rc<T>) -> u32 {
    (Rc::as_ptr(p).cast::<u8>() as usize).trunc::<u32>()
}

use framework::cast::*;
use framework::x86::cvttss2si64;

fn same<T: ?Sized>(a: Option<&Rc<T>>, b: Option<&Rc<T>>) -> bool {
    a.map(|r| Rc::as_ptr(r).cast::<u8>()) == b.map(|r| Rc::as_ptr(r).cast::<u8>())
}

/// MySimBalloonWinProc (sizeof 0xe8).
pub struct MySimBalloonWinProc {
    me: Weak<MySimBalloonWinProc>,
    /// Reference count. It is kept as a real count because tests read it.
    pub ref_count: Cell<u32>,
    /// Current state: 5 for hidden, 4 for waiting.
    pub state: Cell<i32>,
    /// The balloon currently shown, held as a shared reference.
    pub advice: RefCell<Option<Rc<dyn MySimBalloonAdviceInterface>>>,
    /// The sim, held as a shared reference.
    pub my_sim: RefCell<Option<Rc<dyn MySimInterface>>>,
    /// The window of the balloon.
    pub window: RefCell<Option<WinRef>>,
    /// A list with one icon buffer per icon, each held as a shared reference.
    pub icons: RefCell<Vec<Option<Rc<dyn BufferInterface>>>>,
    /// Set to repaint on the next `on_paint`.
    pub dirty: Cell<bool>,
    /// Timer that drives the balloon's state changes, created with unit 4.
    pub timer: RefCell<sound::clock::Timer>,
    /// The fade duration.
    pub fade_duration: Cell<i32>,
    /// The shown duration.
    pub shown_duration: Cell<i32>,
    /// The hidden duration.
    pub hidden_duration: Cell<i32>,
    /// Set once initialization is done.
    pub initialized: Cell<bool>,
    /// Whether the balloon sound is playing.
    pub sound_playing: Cell<bool>,
}

impl MySimBalloonWinProc {
    /// Creates the object behind an `Rc` with a weak self-reference and zeroed members. The remaining constructor setup is not implemented here.
    pub fn new_rc() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: Cell::new(0),
            state: Cell::new(0),
            advice: RefCell::new(None),
            my_sim: RefCell::new(None),
            window: RefCell::new(None),
            icons: RefCell::new(Vec::new()),
            dirty: Cell::new(false),
            timer: RefCell::new(sound::clock::Timer::new()),
            fade_duration: Cell::new(0),
            shown_duration: Cell::new(0),
            hidden_duration: Cell::new(0),
            initialized: Cell::new(false),
            sound_playing: Cell::new(false),
        })
    }
    /// Creates the balloon for `sim`, holding a reference to it. It starts in state 5 (disabled) with no current advice, a timer of unit 4, fade 300 ms, shown 2500 ms and hidden 300 ms. The sound flag is cleared, and stopping the sound is a no-op.
    pub fn new_with_sim(sim: Option<Rc<dyn MySimInterface>>) -> Rc<Self> {
        let me = Self::new_rc();
        me.state.set(5);
        *me.my_sim.borrow_mut() = sim;
        // Unit 4 (milliseconds): the port's Timer only counts in ms.
        me.fade_duration.set(300);
        me.shown_duration.set(2500);
        me.hidden_duration.set(300);
        me.stop_balloon_sound(true);
        me
    }

    /// Initialises the window on first call. It releases any existing generator and creates a new window generator. The window becomes a child of the 3D view window and gets a private buffer, the fade period, the area 0,0 to 100,100, and this object as its win proc. It is hidden, sent to back, given `BALLOON_WIN_ID`, and has several window flags set. The state is set to 1.
    /// It always restarts the timer, calls `tick_self(None)` and returns true.
    pub fn init(&self) -> bool {
        use av_win::controls::r#gen as wgen;
        if !self.initialized.get() {
            drop(self.window.borrow_mut().take());
            let made =
                av_win::com::get_class_object(wgen::CLSID_GZWINGEN, wgen::IID_IGZWINGEN).and_then(|o| o.as_win());
            *self.window.borrow_mut() = made.clone();
            if let Some(w) = made {
                let v3d = ctx().view3d_win();
                v3d.child_add(&w);
                w.private_buffer(true);
                w.set_flag(0x20, true);
                let fade = self.fade_duration.get();
                w.set_fade_effect_period(fade, fade);
                w.set_area(0, 0, 100, 100);
                let g = wgen::as_win_gen(&*w).expect("cIGZWinGen (QI 0x5386d516)");
                let me: Rc<dyn av_win::win::WinProcInterface> = self.me.upgrade().expect("this");
                g.set_win_proc(Some(me));
                g.set_win_gen_flag(0x1000, true);
                w.hide_window();
                w.set_flag(0x8000, false);
                w.set_flag(0x20_0000, true);
                w.set_flag(0x2_0000, true);
                w.set_flag(0x4_0000, true);
                w.set_flag(4, true);
                w.send_to_back();
                w.set_id(BALLOON_WIN_ID);
            }
            self.initialized.set(true);
        }
        self.timer.borrow_mut().restart();
        self.tick_self(None);
        true
    }

    /// Sets how long the balloon stays hidden between shows.
    pub fn set_hidden_duration(&self, ms: i32) {
        self.hidden_duration.set(ms);
    }
    /// Sets how long the balloon stays shown.
    pub fn set_shown_duration(&self, ms: i32) {
        self.shown_duration.set(ms);
    }
    /// Sets the fade duration.
    pub fn set_fade_duration(&self, ms: i32) {
        self.fade_duration.set(ms);
    }

    fn sim(&self) -> Rc<dyn MySimInterface> {
        self.my_sim.borrow().clone().expect("+0x28 cISC4MySim: the original does not test")
    }

    fn win(&self) -> WinRef {
        self.window.borrow().clone().expect("+0x30 cIGZWinGen: the original does not test")
    }

    /// Starts the balloon sound when a sound system and current advice exist. The sound ID comes from the sim's gender. A random draw from 0 to 100 is made, and the sound plays only when the sound's chance exceeds it and the ID is non-zero. If the sim accepts the play request, a play event is posted. If the sim has a location, a position event with its x, y and z is also posted, and the sound-playing flag is set.
    pub fn start_balloon_sound(&self) {
        let Some(snd) = snd_sys() else { return };
        let Some(advice) = self.advice.borrow().clone() else { return };
        let sound_id = advice.get_sound_id(self.sim().is_male());
        let city = ctx().city();
        let advisors = city.get_advisor_system().expect("GetAdvisorSystem: the original does not test");
        let roll = advisors.get_random().borrow_mut().random_double_range_uniform(0.0, 100.0);
        let chance = advice.get_sound_chance();
        if sound_id == 0 || !(f64::from(chance) > roll) {
            return;
        }
        if !self.sim().request_to_play_sound() {
            return;
        }
        let advice = self.advice.borrow().clone().expect("+0x20");
        let sim = self.sim();
        let id = advice.get_sound_id(sim.is_male());
        snd.post_event(1, id.cast_unsigned(), addr32(&sim), 0, 0);
        let mut loc = [0f32; 3];
        if sim.get_location(&mut loc) {
            let [x, y, z] = loc.map(|v| cvttss2si64(v).trunc::<u32>());
            snd.post_event(SND_EVENT_POSITION, addr32(&sim), x, y, z);
            self.sound_playing.set(true);
        }
    }

    /// Stops the balloon sound if one is playing. It posts a stop event for the sim with the given immediacy flag and clears the sound-playing flag.
    pub fn stop_balloon_sound(&self, immediate: bool) {
        let Some(snd) = snd_sys() else { return };
        if !self.sound_playing.get() {
            return;
        }
        let key = self.my_sim.borrow().as_ref().map_or(0, addr32);
        snd.post_event(2, key, u32::from(immediate), 0, 0);
        self.sound_playing.set(false);
    }

    /// Posts a tick message to the sim's message target. If no message is given, a new tick message is created. Returns the result of the post.
    pub fn tick_self(&self, msg: Option<MessageRef>) -> bool {
        let msg = msg.unwrap_or_else(|| framework::message2::make::<msg::Tick>(&msg::Tick {}));
        let ms2 = sl_ms2().expect("SL::spMS2: the original does not test");
        let me: TargetRef = self.me.upgrade().expect("this");
        ms2.general_message_post_to_target(&msg, &me)
    }

    /// Shuts down the balloon if it was initialised. It releases the advice and sim references and shuts down the window, then releases the window generator and clears the initialised flag. Returns true.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        drop(self.advice.borrow_mut().take());
        drop(self.my_sim.borrow_mut().take());
        let win = self.window.borrow().clone();
        if let Some(w) = win {
            w.shutdown();
            drop(w);
            drop(self.window.borrow_mut().take());
        }
        self.initialized.set(false);
        true
    }

    /// Paints the balloon into the window's private buffer. It locks the buffer, centres the balloon icon horizontally and aligns it to the bottom, then centres the other icons on the balloon. Each icon is blitted at its offset, and the buffer is unlocked and the needs-paint flag cleared.
    pub fn on_paint(&self) {
        if !self.dirty.get() {
            return;
        }
        let Some(buf) = self.win().get_private_buffer() else { return };
        let icons = self.icons.borrow().clone();
        let bg = icons.first().cloned().flatten().expect("cIconInfo[0]: the original does not test");
        buf.lock(LOCK_WRITE_BLT);
        let x0 = (buf.width().wrapping_sub(bg.width()) >> 1).cast_signed();
        let y0 = buf.height().wrapping_sub(bg.height()).cast_signed();
        let blt = |icon: &Rc<dyn BufferInterface>, x: i32, y: i32| {
            let src = icon.get_buffer_area();
            let mut dst = src;
            dst.left = x.wrapping_add(src.left);
            dst.top = y.wrapping_add(src.top);
            dst.right = x.wrapping_add(src.right);
            dst.bottom = y.wrapping_add(src.bottom);
            buf.blt(&GBuf(icon.clone()), &src, &dst, None);
        };
        blt(&bg, x0, y0);
        let n = icons.len().trunc::<i32>();
        if n >= 2 {
            for icon in icons.iter().skip(1) {
                let icon = icon.clone().expect("cIconInfo null: the original does not test");
                let x = ((bg.width().wrapping_sub(icon.width()) >> 1).cast_signed()).wrapping_add(x0);
                let y = ((bg.height().wrapping_sub(icon.height()) >> 1).cast_signed()).wrapping_add(y0);
                blt(&icon, x, y);
            }
        }
        buf.unlock(LOCK_WRITE_BLT);
        self.dirty.set(false);
    }

    /// Returns false before `init`. Otherwise, if the sim is inactive and the balloon is not disabled, it hides the window if visible, disables the balloon (state 5) and stops the timer. If the sim is active and the balloon is disabled, it moves to state 4 and restarts the timer. Returns whether the balloon is not disabled.
    pub fn check_enabled(&self) -> bool {
        if !self.initialized.get() {
            return false;
        }
        let sim = self.my_sim.borrow().clone();
        if let Some(sim) = sim {
            let active = sim.is_active();
            let state = self.state.get();
            if !active {
                if state != STATE_HIDDEN {
                    if self.win().is_visible() {
                        self.win().hide_window();
                    }
                    self.state.set(STATE_HIDDEN);
                    self.timer.borrow_mut().stop();
                }
            } else if state == STATE_HIDDEN {
                self.state.set(STATE_WAITING);
                self.timer.borrow_mut().restart();
            }
        }
        self.state.get() != STATE_HIDDEN
    }

    /// Swaps `advice` as the original does: same pointer, nothing; otherwise adds a reference to the new one and
    /// releases the old.
    fn set_advice(&self, a: &Rc<dyn MySimBalloonAdviceInterface>) {
        if same(self.advice.borrow().as_ref(), Some(a)) {
            return;
        }
        let old = self.advice.borrow_mut().replace(a.clone());
        drop(old);
    }

    /// The `set_new_balloon` loop: resizes the list to n and, for each index i, releases the icon
    /// at i and stores the balloon icon for i from the advice, if it is not null. Returns whether
    /// any came.
    fn fill_icons(&self, advice: &dyn MySimBalloonAdviceInterface, n: i32) -> bool {
        let len = usize::try_from(n).expect("vector::resize with negative count: the original throws");
        self.icons.borrow_mut().resize(len, None);
        let mut any = false;
        for i in 0..len {
            let old = self.icons.borrow_mut()[i].take();
            drop(old);
            if let Some(icon) = advice.get_icon_balloon(i.trunc::<i32>()) {
                let cur = self.icons.borrow()[i].clone();
                if !same(cur.as_ref(), Some(&icon)) {
                    let old = self.icons.borrow_mut()[i].replace(icon);
                    drop(old);
                }
                any = true;
            }
        }
        any
    }

    /// Retires the current advice if there is one. Its status flags are updated, and its icons are emptied, back to front.
    /// The event advice is then taken if it has icons. It becomes the current advice with flag 2 set. Otherwise flag 4 is set. Without a current advice, the next advice with icons is taken and flag 2 is set.
    /// The window is resized if it is narrower than the widest icon or shorter than the tallest. Returns whether there are icons.
    pub fn set_new_balloon(&self) -> bool {
        let cur = self.advice.borrow().clone();
        if let Some(a) = cur {
            a.set_status_flags(4, true);
            a.set_status_flags(2, false);
            drop(a);
            drop(self.advice.borrow_mut().take());
            loop {
                let last = self.icons.borrow_mut().pop();
                match last {
                    Some(icon) => drop(icon),
                    None => break,
                }
            }
        }
        if let Some(ev) = self.sim().get_next_balloon_event_advice() {
            let n = ev.get_icon_balloon_count();
            let flags = if self.fill_icons(&*ev, n) {
                self.set_advice(&ev);
                2
            } else {
                4
            };
            ev.set_status_flags(flags, true);
        }
        let next = self.sim().get_next_balloon_advice();
        if let Some(next) = next.filter(|_| self.advice.borrow().is_none()) {
            let n = next.get_icon_balloon_count();
            self.fill_icons(&*next, n);
            self.set_advice(&next);
            next.set_status_flags(2, true);
        }
        let (mut w, mut h) = (0i32, 0i32);
        let icons = self.icons.borrow().clone();
        for icon in &icons {
            let icon = icon.as_ref().expect("cIconInfo null: the original does not test");
            w = w.max(icon.width().cast_signed());
            h = h.max(icon.height().cast_signed());
        }
        let win = self.win();
        if !(win.get_w() >= w && win.get_h() >= h) {
            win.set_size(w, h);
        }
        !self.icons.borrow().is_empty()
    }

    /// Destructor. Tears down the timer and the icons, back to front, then releases the window generator, sim and advice references.
    pub fn drop_d2(&mut self) {
        let icons = self.icons.get_mut();
        while let Some(icon) = icons.pop() {
            drop(icon);
        }
        drop(self.window.get_mut().take());
        drop(self.my_sim.get_mut().take());
        drop(self.advice.get_mut().take());
    }
}

impl Drop for MySimBalloonWinProc {
    fn drop(&mut self) {
        self.drop_d2();
    }
}

impl Object for MySimBalloonWinProc {
    // Answers the `MessageTarget2Interface` IID with that facet and the `WinProcInterface` IID with the object. Other IIDs go to the base unknown interface, which only accepts `Object`.
    // Reference counting is handled by `Rc` cloning.
    framework::interfaces! { MySimBalloonWinProc {
        dyn MessageTarget2Interface,
        dyn av_win::win::WinProcInterface,
        dyn Object,
    } }
}

impl MessageTarget2Interface for MySimBalloonWinProc {
    /// Handles the tick message. Returns false for any other message type.
    /// For a tick, it runs `tick_self` with the message. When the balloon is enabled, the window moves to the sim's on-screen position. It is centred horizontally on the sim's location with its bottom 8 px above it. If the location lookup fails, the offsets default to the negative window size.
    /// The state machine then advances by the timer's elapsed time:
    /// - State 1, once past the fade: play the sound and go to state 3.
    /// - State 3, once past the shown time: hide the window and go to state 2.
    /// - State 4, once past the hidden time: set a new balloon, stop the sound non-immediately, show the window, go to state 1, invalidate it and mark it as needing paint.
    /// - State 2, once past the fade: stop the sound non-immediately and go to state 4.
    ///   Each state change restarts the timer. Returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        framework::match_msg!(msg {
            msg::Tick(_) => {}
            _ => return false,
        });
        self.tick_self(Some(msg.clone()));
        if !self.check_enabled() {
            return true;
        }
        let w = self.win();
        let mut x = w.get_w().wrapping_neg();
        let mut y = w.get_h().wrapping_neg();
        if self.sim().get_current_screen_location_xy(&mut x, &mut y) {
            x = x.wrapping_sub(w.get_w() / 2);
            y = y.wrapping_add(-8).wrapping_sub(w.get_h());
        }
        w.win_move_to(x, y);
        let elapsed = || self.timer.borrow().elapsed_ms();
        match self.state.get() {
            1 => {
                if elapsed() > self.fade_duration.get().cast_unsigned() {
                    self.start_balloon_sound();
                    self.state.set(3);
                    self.timer.borrow_mut().restart();
                }
            }
            3 => {
                if elapsed() > self.shown_duration.get().cast_unsigned() {
                    self.win().hide_window();
                    self.state.set(2);
                    self.timer.borrow_mut().restart();
                }
            }
            4 => {
                if elapsed() > self.hidden_duration.get().cast_unsigned() && self.set_new_balloon() {
                    self.stop_balloon_sound(false);
                    self.win().show_window();
                    self.state.set(1);
                    self.timer.borrow_mut().restart();
                    self.win().invalidate_self_and_parents();
                    self.dirty.set(true);
                }
            }
            2 if elapsed() > self.fade_duration.get().cast_unsigned() => {
                self.stop_balloon_sound(false);
                self.state.set(4);
                self.timer.borrow_mut().restart();
            }
            _ => {}
        }
        true
    }
}

impl av_win::win::WinProcInterface for MySimBalloonWinProc {
    /// Handles messages for the balloon window only. Two message IDs (0xa2bf8acf and 0xa2bf8acd) return true without action. The paint message calls `on_paint` and returns true. Any other message returns false.
    fn do_win_proc_message(&self, win: &dyn av_win::WinInterface, msg: &mut Message) -> bool {
        let w = self.win();
        if !std::ptr::addr_eq(Rc::as_ptr(&w), std::ptr::from_ref::<dyn av_win::WinInterface>(win)) {
            return false;
        }
        match msg.msg_type {
            WIN_MSG_A2BF8ACF | WIN_MSG_A2BF8ACD => true,
            WIN_MSG_PAINT => {
                self.on_paint();
                true
            }
            _ => false,
        }
    }
}
