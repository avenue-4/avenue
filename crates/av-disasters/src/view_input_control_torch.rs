//! Torch tool of the disasters menu. While the button is held down (torch lit), each animation tick sets fire to the cell under the cursor through the fire manager. The visual effect "`torch_inactive"/"torch_active`" follows the terrain point, and sounds are sent as events to the sound system.
//! The sound system is `ctx().try_ss()` (the SndSysInterface trait from av_win). The event made by `EventCreate` (slot 14) is passed as is to `PostEvent` (slot 9). It is opaque here because the trait has no SndEventStd type yet. Reference counts on the sound system and the event are handled by `Rc` clone and drop.
//! Dropping the object without calling Shutdown still releases the fire-manager and effect `Rc`s through the field drop (see the `Drop` impl), so nothing leaks.
//! Null pointers that are dereferenced without a test (the effects manager, a freshly created effect, the fire manager) panic with a message saying so.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::view_input_control::ViewInputControl;
use av_api::msg::{self, MessageId};
use av_api::prelude::ctx;
use av_iface::*;
use av_win::controls::value_support::{Timer, timer_units};
use framework::cast::*;
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};
use framework::random::Random;

/// Interface ID of the standard sound event that `EventCreate` produces.
pub const IID_IGZ_SND_EVENT_STD: u32 = sound::ids::IID_IGZSNDEVENTSTD;
/// Name the torch asks the effects manager for when it starts its inactive effect.
pub const TORCH_INACTIVE: &str = "torch_inactive";
/// Control ID and cursor ID, both set from the single 64-bit value 0x4a08c57ee9c24ac4 when the tool initialises.
pub const CONTROL_ID: u32 = 0xe9c2_4ac4;
pub const CONTROL_CURSOR_ID: u32 = 0x4a08_c57e;
/// The disaster manager that `init` asks the disaster layer for.
pub const DISASTER_MANAGER_ID: u32 = 0x621c_da33;
/// A prioridade (`$0xc0`) do Add/RemoveTickableObject no `SL::ATM()`.
pub const ATM_PRIORITY: u32 = 192;
/// "`torch_active`" (a string que o `ActivateTorch` pede ao gerente de efeitos).
pub const TORCH_ACTIVE: &str = "torch_active";
/// Os IDs de som (SendTorchToolAudioMessage): Init, ShutdownTorchEffect/ActivateTorch,
/// Shutdown, `OnMouseDownL`, OnMouseUpL/ActivateTorch(false), `OnMouseMove`.
const SND_INIT: u32 = 705_716_499;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const SND_EFFECT: u32 = (-1_432_945_009i32) as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const SND_SHUTDOWN: u32 = (-1_978_638_054i32) as u32;
// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_sign_loss)]
const SND_DOWN: u32 = (-1_978_638_051i32) as u32;
const SND_UP: u32 = 168_845_602;
const SND_MOVE: u32 = 1_242_587_430;
/// Cursor shown while the left mouse button is pressed.
pub const TORCH_CURSOR: u32 = 168_346_958;

/// Transition type 0, passed to `Start` in `init_torch_effect`.
const T0: VisualEffectTransitionType = VisualEffectTransitionType(0);
const T1: VisualEffectTransitionType = VisualEffectTransitionType(1);

/// `ViewInputControlTorch`. The message target sub-object is the `impl MessageTarget2Interface`.
pub struct ViewInputControlTorch {
    /// Self handle: `target` hand out `this` from `&self` methods no `Rc` reaches.
    me: Weak<ViewInputControlTorch>,
    /// The `ViewInputControl` that this type extends.
    pub base: ViewInputControl,
    /// The `DisasterManagerFireInterface` interface. Init acquires it through the interface lookup 0x49b43f57;
    /// Shutdown releases it.
    pub fire_manager: RefCell<Option<Rc<dyn DisasterManagerFireInterface>>>,
    /// The torch's `VisualEffectInterface` ("`torch_inactive`"/"`torch_active`"), with `AddRef`.
    pub effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// The terrain point under the cursor, as picked by `pick_terrain`.
    pub pick: Cell<[f32; 3]>,
    /// The cell that contains that point, looked up from the city.
    pub cell_x: Cell<i32>,
    pub cell_z: Cell<i32>,
    /// A `Random` created with -1, which only the constructor touches.
    pub random: RefCell<Random>,
    /// Whether the torch is lit.
    pub torch_active: Cell<bool>,
    /// An `Timer` created with 4; the value is in milliseconds.
    pub timer: Timer,
}

impl ViewInputControlTorch {
    /// Creates the tool with the fire manager, effect, terrain point and cell fields zeroed. Seeds the random generator from the clock, leaves the torch unlit, and creates a stopped timer with nothing accumulated.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            base: ViewInputControl::new(),
            fire_manager: RefCell::new(None),
            effect: RefCell::new(None),
            pick: Cell::new([0.0; 3]),
            cell_x: Cell::new(0),
            cell_z: Cell::new(0),
            random: RefCell::new(Random::new(u32::MAX)),
            torch_active: Cell::new(false),
            timer: Timer::new(timer_units::MILLISECONDS),
        })
    }

    /// Returns the animation tick manager, or `None` when the service is absent.
    fn atm() -> Option<Rc<dyn AnimationTickManagerInterface>> {
        ::av_api::services::ctx().try_animation_tick_manager()
    }

    /// The message target sub-object, the one the original passes to the ATM.
    fn target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|m| m as TargetRef)
    }

    /// Picks the terrain point under x, y on the 3D view, without a null test.
    /// The point is written even with false (the original passes the field's address).
    fn pick_terrain(&self, x: i32, y: i32) -> bool {
        let v = self.base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin null (the original does not test)");
        let mut p = self.pick.get();
        let ok = v.pick_terrain(x, y, &mut p, false);
        self.pick.set(p);
        ok
    }

    /// Returns true if already initialised. Otherwise stores the control and cursor IDs and unlights the torch. Then fetches the disaster manager from the city's disaster layer (no null check on the city or layer) and queries it for the fire manager interface. A failed query leaves the field unchanged, without releasing its previous value. Then runs the base init, starts the timer, and plays sound 705716499. Returns true.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.id.set(CONTROL_ID);
        self.base.cursor_id.set(CONTROL_CURSOR_ID);
        self.torch_active.set(false);
        let city = ctx().city();
        let layer = city.get_disaster_layer().expect("disaster layer null (the original does not test)");
        if let Some(m) = layer.get_disaster_manager(DISASTER_MANAGER_ID)
            && let Some(f) = m.as_fire_manager()
        {
            *self.fire_manager.borrow_mut() = Some(f);
        }
        self.base.init();
        self.timer.start();
        Self::send_torch_tool_audio_message(SND_INIT, 0, 0, 0);
        true
    }

    /// If an effect exists, stops it if it is started (stop mode 1), then releases it and clears the field. Then unlights the torch and plays sound -1432945009.
    pub fn shutdown_torch_effect(&self) {
        let fx = self.effect.borrow().clone();
        if let Some(fx) = fx {
            if fx.is_started() {
                fx.stop(T1);
            }
            *self.effect.borrow_mut() = None;
        }
        self.torch_active.set(false);
        Self::send_torch_tool_audio_message(SND_EFFECT, 0, 0, 0);
    }

    /// Returns true at once if not initialised. Otherwise stops the timer, shuts down the torch effect, and plays sound -1978638054. Releases and clears the fire manager, removes this object from the animation tick manager (if present, flag 192), runs the base shutdown, and returns true.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        self.timer.stop();
        self.shutdown_torch_effect();
        Self::send_torch_tool_audio_message(SND_SHUTDOWN, 0, 0, 0);
        let f = self.fire_manager.borrow_mut().take();
        drop(f);
        if let Some(atm) = Self::atm() {
            atm.remove_tickable_object(self.target().as_ref(), ATM_PRIORITY);
        }
        self.base.shutdown();
        true
    }

    /// Does nothing if there is no effect or the torch is already in the requested state. Otherwise sets the state, stops and releases the current effect, and creates a new visual effect named "`torch_active`" or "`torch_inactive`" from the global effects manager (no null check). When turning off, plays sound 168845602. If an effect now exists, starts it with transition 0. Finally plays sound -1432945009 with the flag as its data.
    /// If creation does not produce an effect, the field stays `None` rather than keeping the released pointer.
    pub fn activate_torch(&self, on: bool) {
        let fx = self.effect.borrow().clone();
        let Some(fx) = fx else { return };
        if self.torch_active.get() == on {
            return;
        }
        self.torch_active.set(on);
        fx.stop(T0);
        *self.effect.borrow_mut() = None;
        drop(fx);
        let em = ctx().effects_manager();
        let mut out = None;
        em.create_visual_effect_by_name(if on { TORCH_ACTIVE } else { TORCH_INACTIVE }, &mut out);
        *self.effect.borrow_mut() = out;
        if !on {
            Self::send_torch_tool_audio_message(SND_UP, 0, 0, 0);
        }
        let fx = self.effect.borrow().clone();
        if let Some(fx) = fx {
            fx.start(T0);
        }
        Self::send_torch_tool_audio_message(SND_EFFECT, u32::from(on), 0, 0);
    }

    /// Records the elapsed time and plays sound -1978638051 with x, y and time. Picks the terrain point under the cursor. With no hit, returns true. On a hit, activates the torch and updates the effect. Converts the point to a cell in a local variable, without storing it in the cell fields. Adds this object to the animation tick manager (flag 192). On the fire manager (no null check), ignites that cell with `IgniteCell(x, z, false, true, 0)` and sets cause 1. Sets the cursor to `TORCH_CURSOR` and returns true.
    pub fn on_mouse_down_l(&self, x: i32, y: i32, _modifiers: u32) -> bool {
        let t = self.timer.get_elapsed_time();
        Self::send_torch_tool_audio_message(SND_DOWN, x.cast_unsigned(), y.cast_unsigned(), t);
        if !self.pick_terrain(x, y) {
            return true;
        }
        self.activate_torch(true);
        self.update_torch_effect();
        let p = self.pick.get();
        let city = ctx().city();
        let (mut cx, mut cz) = (0, 0);
        city.position_to_cell(p[0], p[2], &mut cx, &mut cz);
        if let Some(atm) = Self::atm() {
            atm.add_tickable_object(self.target().as_ref(), ATM_PRIORITY);
        }
        let fire = || {
            self.fire_manager
                .borrow()
                .clone()
                .expect("+0x48 cISC4DisasterManagerFire null (the original does not test)")
        };
        fire().ignite_cell(cx.cast_unsigned(), cz.cast_unsigned(), false, true, 0);
        fire().set_cause(1);
        ViewInputControlInterface::set_cursor_by_id(&self.base, TORCH_CURSOR);
        true
    }

    /// Records the elapsed time and plays sound 168845602 with x, y and time. Removes this object from the animation tick manager (flag 192, if present), deactivates the torch, and sets the cursor to the control's cursor ID. Returns true.
    pub fn on_mouse_up_l(&self, x: i32, y: i32, _modifiers: u32) -> bool {
        let t = self.timer.get_elapsed_time();
        Self::send_torch_tool_audio_message(SND_UP, x.cast_unsigned(), y.cast_unsigned(), t);
        if let Some(atm) = Self::atm() {
            atm.remove_tickable_object(self.target().as_ref(), ATM_PRIORITY);
        }
        self.activate_torch(false);
        ViewInputControlInterface::set_cursor_by_id(&self.base, self.base.cursor_id.get());
        true
    }

    /// Records the elapsed time first. Picks the terrain point under the cursor. With no hit, shuts down the torch effect. On a hit: if there is no effect, initialises it. If the low byte of the modifiers has bit 0x10 set and the torch is unlit, activates the torch. Updates the effect. If the torch is lit, converts the point to the cell fields. Finally plays sound 1242587430 with x, y and time. Returns true.
    pub fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        let t = self.timer.get_elapsed_time();
        if self.pick_terrain(x, y) {
            if self.effect.borrow().is_none() {
                self.init_torch_effect();
            }
            if (modifiers.trunc::<u8>() & 0x10) != 0 && !self.torch_active.get() {
                self.activate_torch(true);
            }
            self.update_torch_effect();
            if self.torch_active.get() {
                let p = self.pick.get();
                let city = ctx().city();
                let (mut cx, mut cz) = (self.cell_x.get(), self.cell_z.get());
                city.position_to_cell(p[0], p[2], &mut cx, &mut cz);
                self.cell_x.set(cx);
                self.cell_z.set(cz);
            }
        } else {
            self.shutdown_torch_effect();
        }
        Self::send_torch_tool_audio_message(SND_MOVE, x.cast_unsigned(), y.cast_unsigned(), t);
        true
    }

    /// Shuts down the torch effect and returns true.
    pub fn on_mouse_exit(&self) -> bool {
        self.shutdown_torch_effect();
        true
    }

    /// Always returns false.
    pub fn should_stack(&self) -> bool {
        false
    }

    /// Returns the inverse of the base's key-pass check. The base check always passes, so this returns false.
    pub fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        !self.base.is_key_to_be_passed(vkey, modifiers)
    }

    /// An associated function that does not use `self`. Does nothing without the sound system. Otherwise holds a reference to the sound system, creates a standard sound event (`IID_IGZ_SND_EVENT_STD`) with the given ID and data values, and posts it. It posts even if creation returned null. Then releases the event if there is one, and finally releases the sound system.
    pub fn send_torch_tool_audio_message(id: u32, d1: u32, d2: u32, d3: u32) {
        let Some(ss) = ctx().try_ss() else { return };
        let evt = ss.event_create(id, IID_IGZ_SND_EVENT_STD, d1, d2, d3, 0);
        ss.post_event(evt.as_ref());
        drop(evt);
        drop(ss);
    }

    /// Does nothing without an effect. Otherwise sets the effect's source transform to a translation of the terrain point, with identity rotation and scale 1. The two leading flag bytes are set to 1. Padding bytes that the source leaves as stack garbage do not exist in this struct.
    pub fn update_torch_effect(&self) {
        let Some(fx) = self.effect.borrow().clone() else { return };
        let p = self.pick.get();
        let v = |x: f32, y: f32, z: f32| Vector3 { x, y, z };
        let t = Transform {
            generation: 1,
            flags: 1,
            rot: Matrix3 { rows: [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)] },
            trans_scale: [p[0], p[1], p[2], 1.0],
        };
        fx.set_source_transform(&t);
    }

    /// Does nothing if an effect already exists, and leaves the lit state alone. Otherwise creates the "`torch_inactive`" effect from the global effects manager (no null check). The field is written even if creation reports failure. If creation succeeded, starts the effect with transition 0 (no null check). Finally clears the torch lit flag. Returns nothing.
    pub fn init_torch_effect(&self) {
        if self.effect.borrow().is_some() {
            return;
        }
        let em = ctx().effects_manager();
        let mut out = None;
        let ok = em.create_visual_effect_by_name(TORCH_INACTIVE, &mut out);
        *self.effect.borrow_mut() = out;
        if ok {
            let fx = self
                .effect
                .borrow()
                .clone()
                .expect("+0x50 null after CreateVisualEffect returned true (the original does not test)");
            fx.start(T0);
        }
        self.torch_active.set(false);
    }

    /// If the message is an animation tick and the torch is lit, ignites the stored cell on the fire manager, which is fetched on each call, with flags `true, true, 0` and no null check, and sets cause 1. Always returns true.
    pub fn do_message(&self, msg: &MessageRef) -> bool {
        // Only the animation tick message is handled. Its type is compared directly rather than through `match_msg!`, since a match arm would read the message's fields, which this does not do.
        if msg.get_type() != <msg::AnimationTick as MessageId>::ID || !self.torch_active.get() {
            return true;
        }
        let fire = || {
            self.fire_manager
                .borrow()
                .clone()
                .expect("+0x48 cISC4DisasterManagerFire null (the original does not test)")
        };
        fire().ignite_cell(self.cell_x.get().cast_unsigned(), self.cell_z.get().cast_unsigned(), true, true, 0);
        fire().set_cause(1);
        true
    }
}

/// Dropping the object does not call Shutdown. It only releases any remaining fire-manager and effect references and the timer. Unlike Shutdown, no tick removal or sound happens here.
impl Drop for ViewInputControlTorch {
    fn drop(&mut self) {}
}

impl Object for ViewInputControlTorch {
    // Answers IUnknown and ViewInputControlInterface, both at offset zero. The message-target subobject is not answered.
    framework::interfaces! { ViewInputControlTorch {
        dyn Object,
        dyn ViewInputControlInterface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // AddRef delegates to the base class's reference count. The count is kept as written, per the macro design notes: the last Release runs FinalRelease, which calls Shutdown.
            framework::refcount::Op::AddRef => self.base.add_ref(),
            // Release delegates to the base class. When the count reaches zero, FinalRelease calls Shutdown.
            framework::refcount::Op::Release => {
                self.base.release_with(|| self.base.final_release_with(|| ViewInputControlInterface::shutdown(self)))
            }
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}

impl ViewInputControlInterface for ViewInputControlTorch {
    fn init(&self) -> bool {
        ViewInputControlTorch::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlTorch::shutdown(self)
    }
    fn should_stack(&self) -> bool {
        ViewInputControlTorch::should_stack(self)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlTorch::on_key_down(self, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlTorch::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlTorch::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlTorch::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_exit(&self) -> bool {
        ViewInputControlTorch::on_mouse_exit(self)
    }
    // the slots ViewInputControl implements (the vtable keeps the base's entries)
    framework::delegate! { via <dyn ViewInputControlInterface>(&self.base);
        fn get_id(&self) -> u32;
        fn set_id(&self, id: u32);
        fn get_cursor(&self) -> Option<Rc<dyn CursorInterface>>;
        fn set_cursor(&self, cursor: Option<&Rc<dyn CursorInterface>>);
        fn set_cursor_by_id(&self, id: u32);
        fn set_window(&self, window: Option<&Rc<dyn WinInterface>>);
        fn is_self_scrolling_view(&self) -> bool;
        fn on_character(&self, c: i8) -> bool;
        fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool;
        fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool;
        fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool;
        fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, delta: i32) -> bool;
        fn activate(&self);
        fn deactivate(&self);
        fn am_capturing(&self) -> bool;
    }
}

impl MessageTarget2Interface for ViewInputControlTorch {
    /// The message-target subobject forwards messages to `do_message` and returns 1.
    fn do_message(&self, msg: &MessageRef) -> bool {
        ViewInputControlTorch::do_message(self, msg);
        true
    }
}

#[cfg(test)]
mod tests;
