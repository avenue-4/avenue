//! The terrain brush: applies the brush while the button is pressed and shows two cursor echo effects.
//! The input-control interface slots are inherent methods. No timer type exists in the framework yet: the timers hold only their units, and elapsed time is passed as an argument to `push_delayed_action_at`.

use av_api::prelude::RoleLookup;
use av_iface::msg::{self, MessageId, Subscriptions};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};

use ::av_city::twenty_four_hour_clock::Timer;

use crate::thread_state::THREAD_STATE;
use ::av_lib::view_input_control::ViewInputControl;
use av_iface::*;
use framework::cast::*;

/// ID of the control and of the cursor.
pub const TERRAIN_SCRUBBER_ID: u32 = 0x68e2_9401;
pub const TERRAIN_SCRUBBER_CURSOR_ID: u32 = 0x071e_5703;
/// Interface ID under which the embedded message-target subobject is exposed.
pub const IID_TERRAIN_SCRUBBER_MESSAGE_TARGET: u32 = 0x4522_94aa;
/// Messages that shutdown stops listening to.
pub const MSG_TERRAIN_SCRUBBER_A: u32 = <msg::ViewChanged as MessageId>::ID;
pub const MSG_TERRAIN_SCRUBBER_B: u32 = <msg::ViewRotated as MessageId>::ID;
/// The messages the terrain scrubber listens to, in subscription order.
const SUBSCRIPTIONS: Subscriptions = msg::subscriptions![msg::ViewChanged, msg::ViewRotated];
/// Property IDs of the tuning exemplar.
pub const PROP_TEX_UPDATE_INTERVAL: u32 = 0x69db_8d00;
/// The render-property bool (17 * 0x40 + 0x38).
pub const RENDER_BOOL_CURSOR_ECHO: u32 = 17;

thread_local! {
    /// Texture update interval (default 100).
    pub static K_TEX_UPDATE_INTERVAL: Cell<u32> = const { Cell::new(100) };
    /// Modifier-key 1 strength multiplier (default 0.25).
    pub static K_MOD_KEY1_STRENGTH_MULTIPLIER: Cell<f32> = const { Cell::new(0.25) };
    /// Modifier-key 1 width multiplier (default 0.25).
    pub static K_MOD_KEY1_WIDTH_MULTIPLIER: Cell<f32> = const { Cell::new(0.25) };
    /// Modifier-key 2 strength multiplier (default 4.0).
    pub static K_MOD_KEY2_STRENGTH_MULTIPLIER: Cell<f32> = const { Cell::new(4.0) };
    /// Modifier-key 2 width multiplier (default 1.0).
    pub static K_MOD_KEY2_WIDTH_MULTIPLIER: Cell<f32> = const { Cell::new(1.0) };
    /// Static-initialisation flag.
    pub static INITED: Cell<bool> = const { Cell::new(false) };
}

/// Delayed action record: a time and two points.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DelayedAction {
    pub time: i32,
    pub p1: GridPoint<f32>,
    pub p2: GridPoint<f32>,
}

/// Plain-data members of [`ViewInputControlTerrainScrubber`]; `Send + Sync`.
#[derive(Debug, Clone)]
pub struct TerrainScrubberState {
    /// The brush.
    pub brush: u32,
    /// Echo effect IDs: entries 0-1 and 4-5 start on, entries 2-3 and 6-7 start off.
    /// Entries 8-9 go to a different field.
    pub echo_ids: [u32; 10],
    /// The automatic cell cursor update status before the drag.
    pub saved_auto_cursor_update: u8,
    /// Applying the brush.
    pub applying_brush: u8,
    /// The last point (x, z) of the drag.
    pub last_point: GridPoint<f32>,
    /// The start and end of the stroke (the brush parameters).
    pub stroke_points: [f32; 4],
    pub brush_size: i32,
    pub brush_amount: u8,
    /// Multipliers (1.0f).
    pub strength_multiplier: f32,
    pub width_multiplier: f32,
    pub brush_altitude: f32,
    /// Set when a drag move has already been applied since the last tick. Mouse-move handling returns at once while it is set and sets it after applying a drag segment; the tick handler, the view-changed/rotated handler and mouse-up clear it. One drag segment is applied per animation tick.
    pub moved_since_tick: u8,
    /// Applications since the last texture update.
    pub applications_since_update: u32,
    pub free_of_charge: bool,
    /// Accumulated cost of the stroke (64 bits).
    pub accumulated_cost: i64,
    pub first_touch: u8,
    pub saved_multipliers: [f32; 3],
    pub echo_position: Vector3,
    pub echo_on_cursor_id: u32,
    pub echo_off_cursor_id: u32,
    pub delay_offset: i32,
    /// Altitude of the anchor.
    pub anchor_altitude: f32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<TerrainScrubberState>();
};

/// cSC4ViewInputControlTerrainScrubber.
pub struct ViewInputControlTerrainScrubber {
    pub base: ViewInputControl,
    /// Zeroed by the constructor.
    pub tick_count: Cell<i32>,
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// The terrain view.
    pub view: RefCell<Option<Rc<dyn TerrainViewInterface>>>,
    /// Copied from `applying_brush` by `OnMouseMove`.
    pub mouse_inside: Cell<u8>,
    /// The window manager (reference added, not initialised).
    pub win_mgr: RefCell<Option<Rc<av_win::WindowManager>>>,
    pub redisplay_flags: Cell<i32>,
    /// Dirty rectangle of the brush parameters.
    pub dirty_rect: Cell<GridRect<i32>>,
    /// A timer.
    pub timer_f0: RefCell<Timer>,
    /// The two echo effects.
    pub echo1: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    pub echo2: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// A timer.
    pub timer_140: RefCell<Timer>,
    /// A list of delayed actions.
    pub delayed: RefCell<Vec<DelayedAction>>,
    /// The object itself as a message target: `new_rc` fills it in. Self handle (COM pass 3):
    /// Shutdown (an interface method the game calls through `&dyn`) hands it to `RemoveNotification`.
    pub me: RefCell<Weak<Self>>,
    st: RefCell<TerrainScrubberState>,
}

plain_state_accessors!(ViewInputControlTerrainScrubber, st, {
    /// The brush.
    brush / put_brush: u32,
    /// Echo effect IDs: entries 0-1 and 4-5 start on, entries 2-3 and 6-7 start off.
    /// Entries 8-9 go to a different field.
    echo_ids / put_echo_ids: [u32; 10],
    /// The automatic cell cursor update status before the drag.
    saved_auto_cursor_update / put_saved_auto_cursor_update: u8,
    /// Applying the brush.
    applying_brush / put_applying_brush: u8,
    /// The last point (x, z) of the drag.
    last_point / put_last_point: GridPoint<f32>,
    /// The start and end of the stroke (the brush parameters).
    stroke_points / put_stroke_points: [f32; 4],
    brush_size / put_brush_size: i32,
    brush_amount / put_brush_amount: u8,
    /// Multipliers (1.0f).
    strength_multiplier / put_strength_multiplier: f32,
    width_multiplier / put_width_multiplier: f32,
    brush_altitude / put_brush_altitude: f32,
    /// Set when a drag move has already been applied since the last tick. Mouse-move handling returns at once while it is set and sets it after applying a drag segment; the tick handler, the view-changed/rotated handler and mouse-up clear it. One drag segment is applied per animation tick.
    moved_since_tick / put_moved_since_tick: u8,
    /// Applications since the last texture update.
    applications_since_update / put_applications_since_update: u32,
    free_of_charge / put_free_of_charge: bool,
    /// Accumulated cost of the stroke (64 bits).
    accumulated_cost / put_accumulated_cost: i64,
    first_touch / put_first_touch: u8,
    saved_multipliers / put_saved_multipliers: [f32; 3],
    echo_position / put_echo_position: Vector3,
    echo_on_cursor_id / put_echo_on_cursor_id: u32,
    echo_off_cursor_id / put_echo_off_cursor_id: u32,
    delay_offset / put_delay_offset: i32,
    /// Altitude of the anchor.
    anchor_altitude / put_anchor_altitude: f32,
});

impl ViewInputControlTerrainScrubber {
    /// Constructor taking the brush identifier and a flag.
    pub fn new(brush: u32, fe0: bool) -> Self {
        let s = Self {
            st: RefCell::new(TerrainScrubberState {
                brush: brush,
                echo_ids: [0; 10],
                saved_auto_cursor_update: 0,
                applying_brush: 0,
                last_point: GridPoint::default(),
                stroke_points: [0.0; 4],
                brush_size: -1,
                brush_amount: 1,
                strength_multiplier: 1.0,
                width_multiplier: 1.0,
                brush_altitude: 100.0,
                moved_since_tick: 0,
                applications_since_update: 0,
                free_of_charge: fe0,
                accumulated_cost: 0,
                first_touch: 1,
                saved_multipliers: [1.0; 3],
                echo_position: Vector3::default(),
                echo_on_cursor_id: 0x071e_5705,
                echo_off_cursor_id: 1,
                delay_offset: 0,
                anchor_altitude: 0.0,
            }),
            base: ViewInputControl::new(),
            tick_count: Cell::new(0),
            terrain: RefCell::new(None),
            view: RefCell::new(None),
            mouse_inside: Cell::new(0),
            win_mgr: RefCell::new(None),
            redisplay_flags: Cell::new(3),
            dirty_rect: Cell::new(GridRect::default()),
            timer_f0: RefCell::new(Timer::new(3)),
            echo1: RefCell::new(None),
            echo2: RefCell::new(None),
            timer_140: RefCell::new(Timer::new(4)),
            delayed: RefCell::new(Vec::new()),
            me: RefCell::new(Weak::new()),
        };
        s.base.id.set(TERRAIN_SCRUBBER_ID);
        s.base.cursor_id.set(TERRAIN_SCRUBBER_CURSOR_ID);
        s
    }

    /// Checks whether the given interface ID is supported.
    pub fn accepts_iid(&self, iid: u32) -> bool {
        iid == IID_TERRAIN_SCRUBBER_MESSAGE_TARGET || self.base.accepts_iid(iid)
    }

    /// Adds a reference; delegates to the base.
    pub fn add_ref(&self) -> u32 {
        self.base.add_ref()
    }

    /// Releases a reference; delegates to the base.
    pub fn release(&self) -> u32 {
        self.base.release_with(|| {})
    }

    /// Queues a delayed action stamped with the current elapsed time.
    pub fn push_delayed_action(&self, p1: &GridPoint<f32>, p2: &GridPoint<f32>) {
        let elapsed = self.timer_140.borrow().get_elapsed_time().cast_signed();
        self.push_delayed_action_at(elapsed, p1, p2);
    }

    /// Queues `(elapsed + delay_offset, p1, p2)` at the back of the list.
    pub fn push_delayed_action_at(&self, elapsed: i32, p1: &GridPoint<f32>, p2: &GridPoint<f32>) {
        let time = elapsed.wrapping_add(self.delay_offset());
        self.delayed.borrow_mut().push(DelayedAction { time, p1: *p1, p2: *p2 });
    }

    /// Stops the effect (Stop with `how` if `IsStarted`) and releases the reference.
    fn stop_and_release(slot: &RefCell<Option<Rc<dyn VisualEffectInterface>>>, how: u32) {
        let fx = slot.borrow().clone();
        if let Some(fx) = fx {
            if fx.is_started() {
                fx.stop(VisualEffectTransitionType(how as _));
            }
            slot.borrow_mut().take();
        }
    }

    /// Stops both cursor echo effects, then, when render property 17 is on, creates the effects for the new state by their IDs.
    pub fn set_cursor_echo_state(&self, on: bool) {
        let ids = self.echo_ids();
        let (a, b, c, d, e) = if on { (0, 1, 4, 5, 8) } else { (2, 3, 6, 7, 9) };
        self.put_echo_on_cursor_id(ids[e]);
        Self::stop_and_release(&self.echo1, 0);
        Self::stop_and_release(&self.echo2, 1);
        let rp = ctx().render_properties();
        if !rp.bool_value(RENDER_BOOL_CURSOR_ECHO) {
            return;
        }
        let em = ctx().effects_manager();
        let mut out = self.echo1.borrow_mut().take();
        out.take();
        em.create_visual_effect_by_ids(ids[a], ids[b], &mut out);
        *self.echo1.borrow_mut() = out;
        let em = ctx().effects_manager();
        let mut out = self.echo2.borrow_mut().take();
        out.take();
        em.create_visual_effect_by_ids(ids[c], ids[d], &mut out);
        *self.echo2.borrow_mut() = out;
    }

    /// Picks the terrain under the given screen position and reads the altitude of the picked point.
    pub fn set_cursor_anchor(&self, x: i32, y: i32) -> bool {
        let v3d = self.base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin");
        let mut p = [0f32; 3];
        if !v3d.pick_terrain(x, y, &mut p, true) {
            return false;
        }
        let t = ctx().terrain();
        self.put_anchor_altitude(t.get_altitude(p[0], p[2]));
        true
    }

    /// Reads the tuning exemplar instance from the resource manager and applies it.
    /// Returns 0 or 1; 1 when the resource lookup fails.
    pub fn read_tuning_parameters() -> u64 {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original breaks)");
        let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x88cd_66e9, instance_id: 1 };
        let Some(res) = rm.get_resource(&key, IID_ISC_RES_EXEMPLAR) else { return 1 };
        let Some(ex) = res.role::<dyn ResExemplarInterface>() else { return 1 };
        if let Some(h) = ex.as_isc_property_holder() {
            Self::apply_tuning(&*h);
        }
        0
    }

    /// Applies the tuned properties: the texture update interval (integer) and four floats go into the statics. A positive fifth value gives a rate of 1 divided by it.
    pub fn apply_tuning(h: &dyn PropertyHolderInterface) {
        fn get<T: Copy>(
            h: &dyn PropertyHolderInterface,
            id: u32,
            k: &'static std::thread::LocalKey<Cell<T>>,
            f: impl Fn(&dyn VariantInterface, &mut T) -> u32,
        ) {
            if let Some(p) = h.get_property(id) {
                let mut v = k.with(std::cell::Cell::get);
                f(&*p.get_property_value(), &mut v);
                k.with(|c| c.set(v));
            }
        }
        get(h, PROP_TEX_UPDATE_INTERVAL, &K_TEX_UPDATE_INTERVAL, av_api::VariantInterface::get_val_uint32);
        get(
            h,
            PROP_TEX_UPDATE_INTERVAL + 1,
            &K_MOD_KEY1_STRENGTH_MULTIPLIER,
            av_api::VariantInterface::get_val_float32,
        );
        get(h, PROP_TEX_UPDATE_INTERVAL + 2, &K_MOD_KEY1_WIDTH_MULTIPLIER, av_api::VariantInterface::get_val_float32);
        get(
            h,
            PROP_TEX_UPDATE_INTERVAL + 3,
            &K_MOD_KEY2_STRENGTH_MULTIPLIER,
            av_api::VariantInterface::get_val_float32,
        );
        get(h, PROP_TEX_UPDATE_INTERVAL + 4, &K_MOD_KEY2_WIDTH_MULTIPLIER, av_api::VariantInterface::get_val_float32);
        let mut rate = 0f32;
        if let Some(p) = h.get_property(PROP_TEX_UPDATE_INTERVAL + 5) {
            p.get_property_value().get_val_float32(&mut rate);
        }
        if rate > 0.0 {
            THREAD_STATE.with(|tls| tls.k_brush_strength_increase_rate.set(1.0 / rate));
        }
    }

    /// Counts brush applications. Every texture-update-interval applications it stops and restarts accumulation of texture updates; restart only happens when the interval is non-zero.
    pub fn record_brush_application(&self) {
        self.tick_count.set(0);
        let n = self.applications_since_update().wrapping_add(1);
        self.put_applications_since_update(n);
        let k = K_TEX_UPDATE_INTERVAL.with(std::cell::Cell::get);
        if n <= k {
            return;
        }
        let t = self.terrain.borrow().clone().expect("+0x78");
        t.stop_accumulating_texture_updates();
        self.put_applications_since_update(0);
        if K_TEX_UPDATE_INTERVAL.with(std::cell::Cell::get) == 0 {
            return;
        }
        t.start_accumulating_texture_updates();
    }

    /// Shutdown. Quirk: when the second cursor echo effect is active, its release is applied to the first effect instead.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        if self.applying_brush() != 0 {
            let t = self.terrain.borrow().clone().expect("+0x78");
            t.end_brush_scrub(self.brush(), self.redisplay_flags.get().cast_unsigned());
            self.put_applying_brush(0);
            self.base.release_capture();
        }
        // `RemoveNotification` for both messages on the message target. Without the `Rc`
        // (Shutdown coming from Drop) there is no live target left to remove.
        if let Some(ms2) = ms2() {
            let me = self.me.borrow().upgrade();
            if let Some(me) = me {
                let me = me as TargetRef;
                SUBSCRIPTIONS.remove(&*ms2, &me);
            }
        }
        let e1 = self.echo1.borrow().clone();
        if let Some(e1) = e1
            && e1.is_started()
        {
            e1.stop(VisualEffectTransitionType(0));
            self.echo1.borrow_mut().take();
        }
        let e2 = self.echo2.borrow().clone();
        if let Some(e2) = e2
            && e2.is_started()
        {
            e2.stop(VisualEffectTransitionType(1));
            self.echo1.borrow_mut().take();
        }
        self.win_mgr.borrow_mut().take();
        let v = self.view.borrow_mut().take();
        if let Some(v) = v {
            v.clear_current_selections();
        }
        let t = self.terrain.borrow_mut().take();
        if let Some(t) = t {
            t.stop_accumulating_texture_updates();
        }
        self.base.shutdown();
        true
    }

    /// Static-level shutdown entry point.
    pub fn static_shutdown() -> bool {
        INITED.with(|c| c.set(false));
        true
    }
}

// ---- R-O0-22 ----

/// Message of the animation tick (`SL::ATM`, priority 192).
pub const MSG_TERRAIN_SCRUBBER_TICK: u32 = <msg::AnimationTick as MessageId>::ID;
/// Priority used when registering and removing the tickable object.
pub const TERRAIN_SCRUBBER_TICK_PRIORITY: u32 = 192;
/// kVK 0x10/0x11 (shift/control): OnKeyDown/OnKeyUp testam `(vkey | 1) == 0x11`.
const VK_CONTROL: u32 = 0x11;
/// Key 0x14 (caps lock) that `GetCursorPositionInWorld` queries during the drag.
const VK_CAPITAL: u32 = 0x14;

/// The view utilities service from the services slot. Not checked for null.
fn view_utilities() -> Rc<dyn av_iface::ViewUtilitiesInterface> {
    ctx().view_utilities()
}

/// `SL::spMS2` as MessageServer2Interface.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Gets the animation tick manager service.
fn atm() -> Option<Rc<dyn AnimationTickManagerInterface>> {
    let a = ::av_lib::sl_accessor::atm_typed()?;
    Some(&a).cloned()
}

/// Rounds the cost to an integer, with an adjustment so that an exact integer cost is not rounded up.
fn round_cost(v: f32) -> i32 {
    let t = (0.5f32 + v) + 12582912.0f32;
    let bits = t.to_bits();
    let up = bits.wrapping_sub(0x4b40_0000).cast_signed();
    let down = bits.wrapping_add(0xb4bf_ffff).cast_signed();
    if (down.to_f32_lossy()) == v { down } else { up }
}

/// The echo's transform: identity rotation, translation `p`, scale `scale`,
/// the first entry is 2 and the second is 1 with scale 1.0, otherwise 3.
fn echo_transform(p: &Vector3, scale: f32) -> Transform {
    let mut t = Transform::default();
    t.rot.rows =
        [Vector3 { x: 1.0, y: 0.0, z: 0.0 }, Vector3 { x: 0.0, y: 1.0, z: 0.0 }, Vector3 { x: 0.0, y: 0.0, z: 1.0 }];
    t.trans_scale = [p.x, p.y, p.z, scale];
    t.flags = if scale == 1.0 { 1 } else { 3 };
    t.generation = 2;
    t
}

impl ViewInputControlTerrainScrubber {
    /// Constructor returning the value in an Rc. The Rc handle is what the notification and tick registrations use as the message-target subobject.
    pub fn new_rc(brush: u32, fe0: bool) -> Rc<Self> {
        let rc = Rc::new(Self::new(brush, fe0));
        *rc.me.borrow_mut() = Rc::downgrade(&rc);
        rc
    }

    fn as_target(&self) -> TargetRef {
        self.me.borrow().upgrade().expect("o scrubber num Rc (new_rc)") as TargetRef
    }

    fn this_ptr(&self) -> *const u8 {
        std::ptr::from_ref::<Self>(self).cast::<u8>()
    }

    fn view3d(&self) -> Rc<dyn View3DWinInterface> {
        self.base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin (the original does not test)")
    }

    fn terrain(&self) -> Rc<dyn TerrainInterface> {
        self.terrain.borrow().clone().expect("+0x78 cISTETerrain (the original does not test)")
    }

    fn f110(&self) -> f32 {
        self.saved_multipliers()[1]
    }

    /// Applies the modifier-key multipliers: bit 2 selects modifier key 1; otherwise bit 1 selects modifier key 2. With neither bit set, nothing is applied.
    fn apply_mod_keys(&self, mods: u8) {
        let (s, w) = if mods & 2 != 0 {
            (
                K_MOD_KEY1_STRENGTH_MULTIPLIER.with(std::cell::Cell::get),
                K_MOD_KEY1_WIDTH_MULTIPLIER.with(std::cell::Cell::get),
            )
        } else if mods & 1 != 0 {
            (
                K_MOD_KEY2_STRENGTH_MULTIPLIER.with(std::cell::Cell::get),
                K_MOD_KEY2_WIDTH_MULTIPLIER.with(std::cell::Cell::get),
            )
        } else {
            return;
        };
        self.put_strength_multiplier(s);
        self.put_width_multiplier(w);
    }

    /// The brush parameters (`ApplyBrush` reads and writes the whole struct).
    fn brush_params(&self) -> TerrainBrushParameters {
        let a = self.stroke_points();
        TerrainBrushParameters {
            start_x: a[0],
            start_z: a[1],
            x: a[2],
            z: a[3],
            size: self.brush_size(),
            amount: i32::from(self.brush_amount()),
            scale_a: self.strength_multiplier(),
            scale_b: self.width_multiplier(),
            redisplay_flags: self.redisplay_flags.get().cast_unsigned(),
            dirty_rect: self.dirty_rect.get(),
            altitude: self.brush_altitude(),
        }
    }

    fn set_brush_params(&self, p: &TerrainBrushParameters) {
        self.put_stroke_points([p.start_x, p.start_z, p.x, p.z]);
        self.put_brush_size(p.size);
        self.put_brush_amount(p.amount.trunc::<u8>());
        self.put_strength_multiplier(p.scale_a);
        self.put_width_multiplier(p.scale_b);
        self.redisplay_flags.set(p.redisplay_flags.cast_signed());
        self.dirty_rect.set(p.dirty_rect);
        self.put_brush_altitude(p.altitude);
    }

    fn apply_brush(&self) {
        let mut p = self.brush_params();
        self.terrain().apply_brush(self.brush(), &mut p);
        self.set_brush_params(&p);
    }

    /// Processes queued delayed actions. Pops from the front the actions that are due (time <= the elapsed time of the brush timer, unsigned); with `flush`, all of them. Applies the brush once using the points of the last one. When not on the first touch, strength is scaled by min(2, milliseconds of the timer / 1e6 * `K_BRUSH_STRENGTH_INCREASE_RATE`) and restored afterwards. When the cost flag is clear, the cost is `round_cost(cost * strength)`; the accumulated cost plus this cost goes to the cost indicator, and the cost is withdrawn from funds. The brush is applied only if the withdrawal succeeds.
    pub fn process_delayed_actions(&self, flush: bool) {
        let elapsed = if flush { u32::MAX } else { self.timer_140.borrow().get_elapsed_time() };
        if self.delayed.borrow().is_empty() {
            return;
        }
        let mut popped = None;
        loop {
            let front = self.delayed.borrow()[0];
            if front.time.cast_unsigned() > elapsed {
                break;
            }
            self.delayed.borrow_mut().remove(0);
            popped = Some(front);
            if self.delayed.borrow().is_empty() {
                break;
            }
        }
        let Some(act) = popped else { return };
        let saved = self.strength_multiplier();
        if self.first_touch() == 0 {
            let ms = self.timer_f0.borrow().get_elapsed_time();
            let rate_scale = ms.to_f32_lossy() / 1000000.0f32
                * THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.k_brush_strength_increase_rate));
            let m = if 2.0f32 < rate_scale { 2.0f32 } else { rate_scale };
            self.put_strength_multiplier(m * self.strength_multiplier());
        }
        self.timer_f0.borrow_mut().restart();
        self.put_stroke_points([act.p1.x, act.p1.y, act.p2.x, act.p2.y]);
        self.put_brush_amount(1);
        if self.free_of_charge() {
            self.apply_brush();
        } else {
            let budget = ctx().try_budget_sim();
            let cost = self.terrain().get_cost_per_brush_application(self.brush());
            let scaled_cost = cost.to_f32_lossy() * self.strength_multiplier();
            let r = round_cost(scaled_cost);
            let total = (self.accumulated_cost().trunc::<u32>()).wrapping_add(r.cast_unsigned());
            self.view3d().set_cost_indicator_with_cost(total, r.cast_unsigned());
            let budget = budget.expect("SL::spBudgetSim (the original does not test)");
            if budget.withdraw_funds(i64::from(r)) {
                self.put_accumulated_cost(self.accumulated_cost().wrapping_add(i64::from(r)));
                self.apply_brush();
            }
        }
        self.put_first_touch(0);
        self.record_brush_application();
        self.put_strength_multiplier(saved);
    }

    /// Stores the position and moves the two echo effects there. The first gets a source transform scaled by the brush radius times the brush factor; the second gets an effect transform scaled by `3 / 1.7^zoom`, computed in double precision. Each effect starts or stops according to `on`. Finally the cursor is set to its on or off ID.
    pub fn set_cursor_echo_pos(&self, p: &Vector3, on: bool) {
        self.put_echo_position(*p);
        let e1 = self.echo1.borrow().clone();
        if let Some(e1) = e1 {
            let r = self.terrain().brush_radius(self.brush());
            let t = echo_transform(p, r * self.width_multiplier());
            e1.set_source_transform(&t);
            let started = e1.is_started();
            if on {
                if !started {
                    e1.start(VisualEffectTransitionType(0));
                }
            } else if started {
                e1.stop(VisualEffectTransitionType(0));
            }
        }
        let e2 = self.echo2.borrow().clone();
        if let Some(e2) = e2 {
            // Reads the zoom level from the view utilities.
            let zoom = ::av_render::view_utilities::with_view_utilities(&view_utilities(), |v| v.zoom);
            let scale = (3.0f64 / 1.7f64.powf(f64::from(zoom))).to_f32_lossy();
            let t = echo_transform(p, scale);
            e2.set_effect_transform(&t);
            let started = e2.is_started();
            if on {
                if !started {
                    e2.start(VisualEffectTransitionType(0));
                }
            } else if started {
                e2.stop(VisualEffectTransitionType(1));
            }
        }
        let id = if on { self.echo_on_cursor_id() } else { self.echo_off_cursor_id() };
        ViewInputControlInterface::set_cursor_by_id(&self.base, id);
    }

    /// Handles messages. On a tick while the brush is active, every third tick re-adds the stored point to the queue and processes it. On view-changed or view-rotated messages, if this control is the view's current control, re-runs the mouse move at the cursor position and refreshes the echo. Always returns true.
    pub fn do_message_impl(&self, msg_type: u32) -> bool {
        match msg_type {
            MSG_TERRAIN_SCRUBBER_TICK => {
                if self.applying_brush() == 0 {
                    return true;
                }
                self.put_moved_since_tick(0);
                let n = self.tick_count.get();
                self.tick_count.set(n.wrapping_add(1));
                if n >= 2 {
                    let p = self.last_point();
                    self.push_delayed_action(&p, &p);
                    self.tick_count.set(0);
                }
                self.process_delayed_actions(false);
                true
            }
            MSG_TERRAIN_SCRUBBER_A | MSG_TERRAIN_SCRUBBER_B => {
                let cur = self.view3d().get_current_view_input_control();
                if cur.is_none_or(|c| Rc::as_ptr(&c).cast::<u8>() != self.this_ptr()) {
                    return true;
                }
                self.put_moved_since_tick(0);
                let wm = self.win_mgr.borrow().clone().expect("+0x98 cIGZWinMgr (the original does not test)");
                let (x, y) = wm.get_cursor_screen_position();
                self.on_mouse_move(x, y, 0);
                let e1 = self.echo1.borrow().clone();
                if let Some(e1) = e1 {
                    let started = e1.is_started();
                    self.set_cursor_echo_pos(&self.echo_position(), started);
                }
                true
            }
            _ => true,
        }
    }

    /// Runs once only: reads the tuning parameters and registers the static shutdown with the application's shutdown callbacks.
    pub fn static_init() -> bool {
        if INITED.with(std::cell::Cell::get) {
            return true;
        }
        INITED.with(|c| c.set(true));
        Self::read_tuning_parameters();
        let app = ctx().sc4();
        app.register_shutdown_callback_function(Some(Self::static_shutdown_cb), std::ptr::null_mut());
        true
    }

    /// Shutdown callback with the registration signature.
    fn static_shutdown_cb(_data: *mut std::ffi::c_void) -> bool {
        Self::static_shutdown()
    }

    /// Initialises the control: runs static init and the base initialisation; looks up the terrain service and fetches the UI element IDs for the brush echoes and the view; registers for the window manager's view-changed and view-rotated notifications; turns the echo off and sets the off cursor.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        if !INITED.with(std::cell::Cell::get) {
            Self::static_init();
        }
        self.base.init();
        let t = ctx().try_terrain();
        *self.terrain.borrow_mut() = t.clone();
        if let Some(t) = t {
            let mut ui = TerrainUIElementsForBrush::default();
            t.get_ui_elements_for_brush(self.brush(), &mut ui);
            self.put_echo_ids([
                ui.effect0_id,
                ui.effect0_n,
                ui.effect1_id,
                ui.effect1_n,
                ui.effect2_id,
                ui.effect2_n,
                ui.effect3_id,
                ui.effect3_n,
                ui.value0,
                ui.value1,
            ]);
            *self.view.borrow_mut() = t.get_view();
        }
        *self.win_mgr.borrow_mut() = av_win::services::wm();
        if let Some(ms2) = ms2() {
            let me = self.as_target();
            SUBSCRIPTIONS.add(&*ms2, &me);
        }
        self.set_cursor_echo_state(false);
        ViewInputControlInterface::set_cursor_by_id(&self.base, self.echo_off_cursor_id());
        true
    }

    /// Handles a key press, but only when this input control is on top.
    /// With modifier bit 1 set, F1..F10 (0x70..0x79) set the strength (n/10), and 0..9 (0x30..0x39) set the width (n/10; 0 means 1.0). The return is the low byte 1 over the modifiers.
    /// Shift/control with echo: strength and multipliers are updated and false is returned. The echo is redone whenever it exists.
    pub fn on_key_down(&self, vkey: u32, modifiers: u32) -> u32 {
        self.on_key_down_with(vkey, modifiers, || self.base.is_on_top(self.this_ptr()))
    }

    /// Same as the key-down handler, but the on-top check is passed in as a closure, since there is no shared input-control handle to query here (used for testing).
    fn on_key_down_with(&self, vkey: u32, modifiers: u32, on_top: impl FnOnce() -> bool) -> u32 {
        let shift = modifiers & 1 != 0;
        let mods = modifiers.trunc::<u8>();
        if !on_top() {
            return 0;
        }
        if vkey.wrapping_sub(112) <= 9 && shift {
            let v = vkey.wrapping_sub(111).to_f32_lossy() / 10.0f32;
            let mut a = self.saved_multipliers();
            a[1] = v;
            self.put_saved_multipliers(a);
            self.put_strength_multiplier(v);
        } else {
            let d = vkey.wrapping_sub(48);
            if d <= 9 && shift {
                let v = if vkey == 48 { 1.0 } else { d.to_f32_lossy() / 10.0f32 };
                let mut a = self.saved_multipliers();
                a[2] = v;
                self.put_saved_multipliers(a);
                self.put_width_multiplier(v);
            } else {
                if (vkey | 1) != VK_CONTROL || self.echo1.borrow().is_none() {
                    return 0;
                }
                self.put_strength_multiplier(self.f110());
                self.apply_mod_keys(mods);
                self.set_cursor_echo_pos(&self.echo_position(), true);
                return 0;
            }
        }
        let r = (modifiers & 0xffff_ff00) | 1;
        if self.echo1.borrow().is_none() {
            return r;
        }
        self.set_cursor_echo_pos(&self.echo_position(), true);
        r
    }

    /// Key-up handler. With shift/control and echo, strength and multipliers are refreshed along with the echo; always returns false.
    pub fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        if (vkey | 1) != VK_CONTROL || self.echo1.borrow().is_none() {
            return false;
        }
        self.put_strength_multiplier(self.f110());
        self.apply_mod_keys(modifiers.trunc::<u8>());
        self.set_cursor_echo_pos(&self.echo_position(), true);
        false
    }

    /// Converts screen coordinates to a world position. During a drag with virtual key 0x14 held, returns true without picking terrain. Otherwise picks terrain at x, y and returns true if it hits.
    /// Without a pick hit, uses the viewport ray with its origin lowered by the anchor's altitude, cut at the ground and clamped to the city. The return is false when the pick failed.
    /// Keyboard state is read from the global window manager service.
    pub fn get_cursor_position_in_world(&self, x: i32, y: i32, out: &mut [f32; 3]) -> bool {
        let mut ret = false;
        let key = self.applying_brush() != 0 && {
            let wm = av_win::services::wm().expect("cIGZWinMgr of the window");
            wm.get_keyboard().is_key_down_with(VK_CAPITAL, 0)
        };
        if key {
            ret = true;
        } else if self.view3d().pick_terrain(x, y, out, false) {
            return true;
        }
        let vu = view_utilities();
        let mut o = [0.0f32; 3];
        let mut d = [0.0f32; 3];
        ::av_render::view_utilities::with_view_utilities(&vu, |v| v.viewport_position_to_ray(x, y, &mut o, &mut d));
        o[1] -= self.anchor_altitude();
        ::av_render::view_utilities::ViewUtilities::get_ray_intersection_with_ground_plane(&o, &d, out);
        ::av_render::view_utilities::with_view_utilities(&vu, |v| v.clip_world_position_to_city_position(out));
        ret
    }

    /// Starts a brush stroke on left mouse down. Without a view, returns false.
    /// With an anchor and position: if the free flag is not set, cost is above 0 and funds are 0 or less, the press is refused and returns true.
    /// Otherwise the stroke starts: the active flags are set, brush parameters are applied, the brush scrub begins, the mouse is captured, the view's automatic cursor is turned off, texture accumulation starts, echo is set up, the timer is started, the first action runs, and the ATM tick is applied.
    /// Without an anchor or position, echo is turned off at the read position. Apart from the first case, the return is true.
    pub fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        let mods = modifiers.trunc::<u8>();
        let mut l64 = [0.0f32; 3];
        if self.base.view3d.borrow().is_none() {
            return false;
        }
        if self.set_cursor_anchor(x, y) && self.get_cursor_position_in_world(x, y, &mut l64) {
            if !self.free_of_charge() {
                let budget = ctx().try_budget_sim();
                let cost = self.terrain().get_cost_per_brush_application(self.brush());
                if let Some(b) = budget
                    && cost > 0
                    && b.get_total_funds() <= 0
                {
                    return true;
                }
            }
            self.put_applying_brush(1);
            self.mouse_inside.set(1);
            self.put_first_touch(1);
            self.put_brush_amount(1);
            self.put_brush_size(-1);
            let fc0 = if self.free_of_charge() { 1 } else { 2 };
            self.redisplay_flags.set(fc0);
            self.put_brush_altitude(l64[1]);
            self.put_strength_multiplier(self.f110());
            self.apply_mod_keys(mods);
            self.terrain().begin_brush_scrub(self.brush(), fc0.cast_unsigned());
            self.put_last_point(GridPoint { x: l64[0], y: l64[2] });
            self.view3d().kill_keyboard_scrolling();
            self.base.set_capture();
            let v = self.view.borrow().clone().expect("+0x80 cISTETerrainView (the original does not test)");
            self.put_saved_auto_cursor_update(u8::from(v.set_automatic_cell_cursor_update_status(false)));
            self.put_applications_since_update(0);
            if K_TEX_UPDATE_INTERVAL.with(std::cell::Cell::get) != 0 {
                self.terrain().start_accumulating_texture_updates();
            }
            self.set_cursor_echo_state(true);
            self.set_cursor_echo_pos(&Vector3 { x: l64[0], y: l64[1], z: l64[2] }, true);
            self.put_accumulated_cost(0);
            self.timer_140.borrow_mut().restart();
            let p = self.last_point();
            self.push_delayed_action(&p, &p);
            self.process_delayed_actions(false);
            if let Some(atm) = atm() {
                atm.add_tickable_object(Some(&self.as_target()), TERRAIN_SCRUBBER_TICK_PRIORITY);
            }
            return true;
        }
        self.set_cursor_echo_pos(&Vector3 { x: l64[0], y: l64[1], z: l64[2] }, false);
        true
    }

    /// Handles mouse movement. The active flag is copied from the stored stroke flag. If a move was already applied this tick, returns true directly.
    /// While dragging (or when a position is given), queues the segment from the previous point to the new one, processes it, stores the point, flushes the window manager's input message queue, and sets the move-applied flag. This is not the free flag that delayed-action processing reads.
    /// The echo moves to the new point and is on when there was a position or a drag.
    pub fn on_mouse_move(&self, x: i32, y: i32, _modifiers: u32) -> bool {
        let mut l40 = [0.0f32; 3];
        self.mouse_inside.set(self.applying_brush());
        if self.moved_since_tick() != 0 {
            return true;
        }
        let got = self.get_cursor_position_in_world(x, y, &mut l40);
        let dragging = self.applying_brush() != 0;
        if !got && !dragging {
            self.set_cursor_echo_pos(&Vector3 { x: l40[0], y: l40[1], z: l40[2] }, false);
            return true;
        }
        if dragging {
            let p = GridPoint { x: l40[0], y: l40[2] };
            self.push_delayed_action(&self.last_point(), &p);
            self.process_delayed_actions(false);
            self.put_last_point(p);
            let wm = self.win_mgr.borrow().clone();
            if let Some(wm) = wm {
                wm.flush_input_message_queue();
            }
            self.put_moved_since_tick(1);
        }
        self.set_cursor_echo_pos(&Vector3 { x: l40[0], y: l40[1], z: l40[2] }, true);
        true
    }

    /// Handles left mouse up. Outside a drag, returns false.
    /// Otherwise processes everything, restores the view's automatic cursor, and turns echo off (redone if it is started). Clears the cost indicator, releases the capture and the tick, and ends the brush scrub with the brush and stored value.
    /// Finally clears the stroke and move flags and stops texture accumulation.
    pub fn on_mouse_up_l(&self, _x: i32, _y: i32, _modifiers: u32) -> bool {
        if self.applying_brush() == 0 {
            return false;
        }
        self.process_delayed_actions(true);
        let v = self.view.borrow().clone().expect("+0x80 cISTETerrainView (the original does not test)");
        v.set_automatic_cell_cursor_update_status(self.saved_auto_cursor_update() != 0);
        self.set_cursor_echo_state(false);
        let e1 = self.echo1.borrow().clone();
        if let Some(e1) = e1 {
            let started = e1.is_started();
            self.set_cursor_echo_pos(&self.echo_position(), started);
        }
        self.view3d().clear_cost_indicator(true);
        self.base.release_capture();
        if let Some(atm) = atm() {
            atm.remove_tickable_object(Some(&self.as_target()), TERRAIN_SCRUBBER_TICK_PRIORITY);
        }
        self.terrain().end_brush_scrub(self.brush(), self.redisplay_flags.get().cast_unsigned());
        self.put_applying_brush(0);
        self.put_moved_since_tick(0);
        self.terrain().stop_accumulating_texture_updates();
        true
    }

    /// Clears the active stroke flag on mouse exit. If echo exists, it is turned off.
    pub fn on_mouse_exit(&self) -> bool {
        self.mouse_inside.set(0);
        if self.echo1.borrow().is_none() {
            return true;
        }
        self.set_cursor_echo_pos(&self.echo_position(), false);
        true
    }
}

/// Message handling is delegated to an embedded sub-object.
impl MessageTarget2Interface for ViewInputControlTerrainScrubber {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg.get_type())
    }
}

/// Shuts down if initialized. The list, timers, echoes and base are released along with the fields.
impl Drop for ViewInputControlTerrainScrubber {
    fn drop(&mut self) {
        if self.base.initialized.get() {
            self.shutdown();
        }
        self.delayed.borrow_mut().clear();
    }
}

// ---- P-tools: the tool as a COM object (ViewInputControlInterface vtable) ----

impl ::av_iface::Object for ViewInputControlTerrainScrubber {
    crate::com_macros::view_input_control_faces!(ViewInputControlTerrainScrubber);
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref(),
            framework::refcount::Op::Release => self.base.release_with(|| {
                self.base.final_release_with(|| ::av_iface::ViewInputControlInterface::shutdown(self))
            }),
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}

/// ViewInputControlInterface of `ViewInputControlTerrainScrubber`: the class's own overrides, the rest from ViewInputControl.
impl ::av_iface::ViewInputControlInterface for ViewInputControlTerrainScrubber {
    fn init(&self) -> bool {
        ViewInputControlTerrainScrubber::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlTerrainScrubber::shutdown(self)
    }
    fn get_id(&self) -> u32 {
        ::av_iface::ViewInputControlInterface::get_id(&self.base)
    }
    fn set_id(&self, id: u32) {
        ::av_iface::ViewInputControlInterface::set_id(&self.base, id);
    }
    fn get_cursor(&self) -> Option<::std::rc::Rc<dyn ::av_iface::CursorInterface>> {
        ::av_iface::ViewInputControlInterface::get_cursor(&self.base)
    }
    fn set_cursor(&self, cursor: Option<&::std::rc::Rc<dyn ::av_iface::CursorInterface>>) {
        ::av_iface::ViewInputControlInterface::set_cursor(&self.base, cursor);
    }
    fn set_cursor_by_id(&self, cursor_id: u32) {
        ::av_iface::ViewInputControlInterface::set_cursor_by_id(&self.base, cursor_id);
    }
    fn set_window(&self, win: Option<&::std::rc::Rc<dyn ::av_iface::WinInterface>>) {
        ::av_iface::ViewInputControlInterface::set_window(&self.base, win);
    }
    fn is_self_scrolling_view(&self) -> bool {
        ::av_iface::ViewInputControlInterface::is_self_scrolling_view(&self.base)
    }
    fn should_stack(&self) -> bool {
        ::av_iface::ViewInputControlInterface::should_stack(&self.base)
    }
    fn on_character(&self, character: i8) -> bool {
        ::av_iface::ViewInputControlInterface::on_character(&self.base, character)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlTerrainScrubber::on_key_down(self, vkey, modifiers).trunc::<u8>() != 0
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlTerrainScrubber::on_key_up(self, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlTerrainScrubber::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlTerrainScrubber::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlTerrainScrubber::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ViewInputControlTerrainScrubber::on_mouse_exit(self)
    }
    fn activate(&self) {
        ::av_iface::ViewInputControlInterface::activate(&self.base);
    }
    fn deactivate(&self) {
        ::av_iface::ViewInputControlInterface::deactivate(&self.base);
    }
    fn am_capturing(&self) -> bool {
        ::av_iface::ViewInputControlInterface::am_capturing(&self.base)
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_charge;

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_and_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<TerrainScrubberState>();
    }

    #[test]
    fn constructor_defaults() {
        let s = ViewInputControlTerrainScrubber::new(7, true);
        assert_eq!(s.brush(), 7);
        assert!(s.free_of_charge());
        assert_eq!(s.brush_size(), -1);
        assert_eq!(s.brush_amount(), 1);
        assert_eq!(s.first_touch(), 1);
        assert_eq!(s.echo_off_cursor_id(), 1);
    }

    #[test]
    fn accessor_round_trips_do_not_double_borrow() {
        let s = ViewInputControlTerrainScrubber::new(0, false);
        s.put_brush_size(s.brush_size() + 5);
        assert_eq!(s.brush_size(), 4);
        s.put_accumulated_cost(s.accumulated_cost() + 9);
        assert_eq!(s.accumulated_cost(), 9);
        s.put_saved_multipliers([2.0; 3]);
        assert_eq!(s.saved_multipliers(), [2.0; 3]);
    }
}
