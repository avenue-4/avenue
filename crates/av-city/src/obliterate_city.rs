//! Filter for the obliterate sequence: keeps every occupant type except two.

use av_api::prelude::RoleLookup;
use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::rc::{Rc, Weak};

use ::av_lib::occupant_filter::OccupantFilter;
use av_iface::*;

/// The occupant types the obliterate filter leaves out.
pub const OBLITERATE_EXCLUDED_TYPES: [u32; 2] = [0x69d2_5c5f, 0x7475_8926];

/// ObliterateOccupantFilter (sizeof 0x18).
pub struct ObliterateOccupantFilter {
    pub base: OccupantFilter,
}

impl ObliterateOccupantFilter {
    /// Creates the filter, initialising the base occupant filter first.
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OccupantFilter::new() })
    }
}

// Teardown is left to the owning `Rc`; only the base filter's cleanup runs.

::av_lib::occupant_filter_com!(ObliterateOccupantFilter, base);

impl OccupantFilterInterface for ObliterateOccupantFilter {
    /// Includes an occupant when its type passes `is_occupant_type_included`, looked up through the occupant's type. No null check is performed.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.is_occupant_type_included(occupant.expect("null cISC4Occupant* (the original crashes)").get_type())
    }
    /// Returns false for the two excluded type IDs (0x69d25c5f and 0x74758926), true otherwise.
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        occupant_type != OBLITERATE_EXCLUDED_TYPES[0] && occupant_type != OBLITERATE_EXCLUDED_TYPES[1]
    }
    /// Property holders are always included.
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        true
    }
}

/// Constants come from their own crates as `const`s, and the response curve is owned by the city and starts empty, so there is nothing to initialise.
pub fn obliterate_city_static_init() {}

// ---------------------------------------------------------------------------------------------
// ObliterateCity (sheet R7-O0-08)
// ---------------------------------------------------------------------------------------------

use std::cell::{Cell, RefCell};

use ::av_lib::load_save_help::RandomIterator;
use ::av_lib::view_input_control::ViewInputControl;
use av_iface::types::ResponseCurve;
use framework::message2::{Message2, MessageRef, MessageServer2Interface, StandardMessage};
use framework::message2::{MessageTarget2Interface, TargetRef};

/// ID of the control and of the cursor set up by the constructor.
pub const OBLITERATE_ID: u32 = 0xca58_c969;
pub const OBLITERATE_CURSOR_ID: u32 = 15;
/// Interface ID for the message-target interface, which refers to the embedded message-target subobject.
pub const IID_OBLITERATE_MESSAGE_TARGET: u32 = 0x4522_94aa;
/// Property ID in the tuning exemplar.
pub const PROP_CLUSTER_WINDOW_WIDTH: u32 = 0x6a5a_6700;
pub const PROP_NUM_CLUSTERS_VS_TIME: u32 = 0x6a5a_6701;
pub const PROP_SMOKE_SCREEN_FORMATION_TIME: u32 = 0x6a5a_6702;

thread_local! {
    /// Initialisation flag for the statics.
    pub static INITED: Cell<bool> = const { Cell::new(false) };
    /// Response curve for cluster count against time.
    pub static K_NUM_CLUSTERS_VS_TIME: RefCell<ResponseCurve> = RefCell::new(ResponseCurve::new());
}

/// Returns the x of the curve's last point, or `None` if the curve is empty.
fn response_curve_max_input_value(c: &ResponseCurve) -> Option<f32> {
    c.data.last().map(|d| d.x)
}

/// Evaluates the curve at `x` from the same points. Lives in the `av_lib` module because the `av_iface` version lacks it.
fn response_curve_get_output_value(c: &ResponseCurve, x: f32) -> f32 {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut lc = ::av_lib::response_curve::ResponseCurve::new();
    lc.set_data(&pts);
    lc.get_output_value(x)
}

/// Fetches the animation tick manager from the framework's system services.
fn sl_atm() -> Option<Rc<dyn AnimationTickManagerInterface>> {
    av_iface::prelude::ctx().try_animation_tick_manager()
}

/// Message type of the animation tick message.
pub const MSG_ANIMATION_TICK: u32 = <msg::AnimationTick as MessageId>::ID;
/// Message posted when the "`obliterate_finale`" effect finishes, and the notification sent at init and shutdown.
pub const MSG_FINALE_DONE: u32 = <msg::FinaleDone as MessageId>::ID;
/// Posted when moving to the end state.
pub const MSG_OBLITERATE_END: u32 = <msg::ObliterateEnd as MessageId>::ID;
/// Posted at the end of init: 0xaa650861 (Data1 = 1) and 0x2a611b51.
pub const MSG_OBLITERATE_BEGIN_A: u32 = <msg::RadioOnDemand as MessageId>::ID;
pub const MSG_OBLITERATE_BEGIN_B: u32 = <msg::StopMusic as MessageId>::ID;
/// Priority of the tickable in `SL::ATM()` (`movl $0xc0`).
pub const OBLITERATE_TICK_PRIORITY: u32 = 0xc0;
/// The final effect is stopped once `20_000_001` µs (just over 20 s) have elapsed.
pub const FINAL_CLEANUP_LIMIT_US: u32 = 20_000_001;

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si64 as cvtt64;

/// `SL::spMS2` as MessageServer2Interface.
fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Plain-data scalars of the obliterate tool (`Copy`, so the `Cell` has no re-entrancy risk).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ObliterateState {
    max_cell_x: u32,
    max_cell_z: i32,
    /// Current state of the operation.
    state: i32,
    /// Microseconds since Init (added in `DoAnimationTick`).
    elapsed_us: u32,
    /// Microseconds of smoke (`DoSmokeScreenForming`).
    smoke_elapsed_us: u32,
    city_rect: GridRect<i32>,
    clusters_done: u32,
    final_cleanup_elapsed_us: u32,
    clusters_removed: u32,
    clusters_since_sparks: i32,
    /// Whether the CSI was visible before the tool hid it.
    csi_was_visible: bool,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<ObliterateState>();
};

macro_rules! state_accessors {
    ($($f:ident : $t:ty => $get:ident, $set:ident;)*) => {
        impl ObliterateCity {
            $(
                fn $get(&self) -> $t { self.st.get().$f }
                fn $set(&self, v: $t) {
                    let mut s = self.st.get();
                    s.$f = v;
                    self.st.set(s);
                }
            )*
        }
    };
}
state_accessors! {
    max_cell_x: u32 => s_max_cell_x, set_s_max_cell_x;
    max_cell_z: i32 => s_max_cell_z, set_s_max_cell_z;
    state: i32 => s_state, set_s_state;
    elapsed_us: u32 => s_elapsed_us, set_s_elapsed_us;
    smoke_elapsed_us: u32 => s_smoke_elapsed_us, set_s_smoke_elapsed_us;
    city_rect: GridRect<i32> => s_city_rect, set_s_city_rect;
    clusters_done: u32 => s_clusters_done, set_s_clusters_done;
    final_cleanup_elapsed_us: u32 => s_final_cleanup_elapsed_us, set_s_final_cleanup_elapsed_us;
    clusters_removed: u32 => s_clusters_removed, set_s_clusters_removed;
    clusters_since_sparks: i32 => s_clusters_since_sparks, set_s_clusters_since_sparks;
    csi_was_visible: bool => s_csi_was_visible, set_s_csi_was_visible;
}

/// ObliterateCity.
///
/// Unlike the original game, the view input control methods are kept as inherent methods.
pub struct ObliterateCity {
    pub base: ViewInputControl,
    /// The occupant filter.
    pub filter: RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
    /// Shared handle to the occupant manager service.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// Shared handle to the zone manager service.
    pub zone_manager: RefCell<Option<Rc<dyn ZoneManagerInterface>>>,
    /// Shared handle to the demolition service.
    pub demolition: RefCell<Option<Rc<dyn DemolitionInterface>>>,
    /// The `RandomIterator` setup: the constructor writes 0x101 as a u16 at the start, 1 two bytes
    /// later and 1 at the end. Then come the rectangle, a count N, a list of u16 values, an index
    /// and a position.
    pub ri: RefCell<RandomIterator>,
    pub finale_effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
    /// Plain-data scalars of the operation.
    st: Cell<ObliterateState>,
    /// The Rc itself (the original's `vtbl_40`, the MessageTarget2Interface registered on spMS2/ATM).
    me: RefCell<Weak<ObliterateCity>>,
}

impl Default for ObliterateCity {
    fn default() -> Self {
        Self::new()
    }
}

impl ObliterateCity {
    pub fn new() -> Self {
        let s = Self {
            base: ViewInputControl::new(),
            filter: RefCell::new(None),
            occupant_manager: RefCell::new(None),
            zone_manager: RefCell::new(None),
            demolition: RefCell::new(None),
            ri: RefCell::new(RandomIterator { valid: 1, flags: 1, state: 1, step: 1, ..Default::default() }),
            finale_effect: RefCell::new(None),
            st: Cell::new(ObliterateState::default()),
            me: RefCell::new(Weak::new()),
        };
        s.base.id.set(OBLITERATE_ID);
        s.base.cursor_id.set(OBLITERATE_CURSOR_ID);
        s
    }

    /// Answers the message-target interface ID with the embedded message-target subobject. Any other ID is handled by the base.
    pub fn accepts_iid(&self, iid: u32) -> bool {
        iid == IID_OBLITERATE_MESSAGE_TARGET || self.base.accepts_iid(iid)
    }

    /// Reference counting is delegated to the base.
    pub fn add_ref(&self) -> u32 {
        self.base.add_ref()
    }

    /// Reference counting is delegated to the base.
    pub fn release(&self) -> u32 {
        self.base.release_with(|| {})
    }

    /// Builds a standard message with the given type and data values 1 to 3, then posts it with the post flag set to false.
    pub fn post_message(&self, msg_type: u32, d1: u64, d2: u64, d3: u64) {
        let Some(ms2) = sl_ms2() else { return };
        let msg = StandardMessage::new();
        msg.set_type(msg_type);
        msg.set_data(1, d1);
        msg.set_data(2, d2);
        msg.set_data(3, d3);
        let msg: MessageRef = msg;
        ms2.message_post(&msg, false);
    }

    /// Escape ends the obliterate sequence.
    pub fn on_key_down(&self, vkey: u32, _m: u32) -> bool {
        if vkey == 27 {
            self.base.end_input();
        }
        true
    }

    pub fn on_mouse_down_l(&self, _x: i32, _y: i32, _k: u32) -> bool {
        true
    }

    pub fn on_mouse_move(&self, _x: i32, _y: i32, _k: u32) -> bool {
        true
    }

    pub fn on_mouse_up_l(&self, _x: i32, _y: i32, _k: u32) -> bool {
        true
    }

    /// Checks whether any occupants lie in the rectangle, using the obliterate filter with the final argument set to 1, then releases the occupant list. Returns true if there were any.
    pub fn is_cell_rect_occupied(&self, r: &GridRect<i32>) -> bool {
        let om = self.occupant_manager.borrow().clone().expect("+0x50 (the original does not test)");
        let mut list = Vec::new();
        let filter = self.filter.borrow().clone();
        om.get_occupants_by_standard_city_cells_filter(
            &mut list,
            Some(&[r.x1, r.y1]),
            Some(&[r.x2, r.y2]),
            filter.as_ref(),
            1,
        );
        let n = list.len();
        om.release_occupant_list(&mut list);
        list.clear();
        n != 0
    }

    /// Creates the named particle effect and places its source at (x, height + dy, z) with identity rotation, then starts it. Unless `keep` is set, the reference is released and `out` is cleared.
    /// Free function with no receiver. Returns `()`.
    pub fn create_particle_effect(
        name: &str,
        pos: &Vector2,
        dy: f32,
        keep: bool,
        out: &mut Option<Rc<dyn VisualEffectInterface>>,
    ) {
        let em = ctx().try_effects_manager();
        let terrain = ctx().try_terrain();
        *out = None;
        let (Some(em), Some(terrain)) = (em, terrain) else { return };
        if !em.create_visual_effect_by_name(name, out) {
            return;
        }
        let mut t = Transform::default();
        t.rot.rows[0].x = 1.0;
        t.rot.rows[1].y = 1.0;
        t.rot.rows[2].z = 1.0;
        let alt = terrain.get_altitude(pos.x, pos.y);
        t.trans_scale = [pos.x, alt + dy, pos.y, 1.0];
        t.flags |= 1;
        t.generation = t.generation.wrapping_add(1);
        let fx = out.clone().expect("effect created");
        // Sets the effect's source transform.
        fx.set_source_transform(&t);
        fx.start(VisualEffectTransitionType(0));
        if keep {
            return;
        }
        *out = None;
    }

    /// Marks every cell of the rectangle as a region and demolishes that region (privilege 0, flag 0x2000, using the obliterate filter). If `zone` is set, also places a zone on the region with arguments 0, true (four times), false.
    pub fn obliterate_cell_rect(&self, r: &GridRect<i32>, zone: bool) {
        let mut region = obliterate_region(r);
        let filter = self.filter.borrow().clone();
        let d = self.demolition.borrow().clone().expect("+0x60 (the original does not test)");
        d.demolish_region(
            true,
            &region,
            Demolition_PrivilegeType(0),
            0x2000,
            false,
            filter.as_ref(),
            None,
            None,
            None,
            0,
            0,
        );
        if zone {
            let z = self.zone_manager.borrow().clone().expect("+0x58 (the original does not test)");
            z.place_zone(&mut region, 0, true, true, true, true, false, None, None, None);
        }
    }

    /// Reads the tuning exemplar (type IDs 0x6534284a, 0x7a4a8458, 0xca5a576f, interface 0x25216283) from the resource manager and applies it. Returns 0 when the exemplar is found and 1 when the lookup fails.
    pub fn read_tuning_parameters() -> u64 {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original breaks)");
        let key = PersistResourceKey { type_id: 0x6534_284a, group_id: 0x7a4a_8458, instance_id: 0xca5a_576f };
        let Some(res) = rm.get_resource(&key, IID_ISC_PROPERTY_HOLDER) else { return 1 };
        let Some(h) = res.role::<dyn PropertyHolderInterface>() else { return 1 };
        Self::apply_tuning(&*h);
        0
    }

    /// Applies the tuning values after the exemplar is fetched. The local `l28` starts at 0, so it stays 0 when property 0x6a5a6702 is absent.
    pub fn apply_tuning(h: &dyn PropertyHolderInterface) {
        if let Some(p) = h.get_property(PROP_CLUSTER_WINDOW_WIDTH) {
            let mut v = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.k_cluster_window_width));
            p.get_property_value().get_val_sint32(&mut v);
            THREAD_STATE.with(|tls| tls.k_cluster_window_width.set(v));
        }
        if let Some(p) = h.get_property(PROP_NUM_CLUSTERS_VS_TIME) {
            K_NUM_CLUSTERS_VS_TIME.with(|c| {
                let mut c = c.borrow_mut();
                c.set_response_curve_data_from_property(Some(&*p));
                if let Some(m) = response_curve_max_input_value(&c) {
                    THREAD_STATE.with(|tls| tls.k_max_secs_before_total_blow_up.set(m));
                }
            });
        }
        let mut l28 = 0f32;
        if let Some(p) = h.get_property(PROP_SMOKE_SCREEN_FORMATION_TIME) {
            p.get_property_value().get_val_float32(&mut l28);
        }
        THREAD_STATE.with(|tls| tls.k_smoke_screen_formation_time.set(cvtt64(l28 * 1_000_000.0).trunc::<i32>()));
    }

    pub fn static_shutdown() -> bool {
        INITED.with(|c| c.set(false));
        true
    }

    /// The `StaticShutdown` as the callback of ApplicationInterface (the `void*` is not used).
    fn static_shutdown_cb(_p: *mut std::ffi::c_void) -> bool {
        Self::static_shutdown()
    }

    /// `new` inside an Rc, with `me` filled in: the original registers its own message target
    /// subobject with the message service and with the ATM; here it is the Rc.
    pub fn new_rc() -> Rc<Self> {
        let rc = Rc::new(Self::new());
        *rc.me.borrow_mut() = Rc::downgrade(&rc);
        rc
    }

    /// The original's message target interface.
    /// Unlike the original game, outside an Rc (`new` without `new_rc`) there is no target, and
    /// Init/Shutdown register nothing.
    fn target(&self) -> Option<TargetRef> {
        self.me.borrow().upgrade().map(|r| r as TargetRef)
    }

    /// Runs once: reads the tuning parameters and shuts down the static state via the global the game service pointer, which is used without a null check.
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

    /// Initializes the city: runs static init, base init and capture, disables saving for the city, installs the filter, and sets the limits to cell count minus one in X and Z (in the struct and in the rectangle).
    /// Pauses the simulator in hidden mode, takes references to the three services, registers as a tickable with the ATM, and creates a randomized iterator over the clusters (vector mode, shuffled).
    /// Sets the notification to 0xea623590, sets state to 1, hides the CSI (remembering its previous state), and sends the two messages.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        if !INITED.with(std::cell::Cell::get) {
            Self::static_init();
        }
        self.base.init();
        self.base.set_capture();
        let city = ctx().city();
        city.disable_save();
        let filter: Rc<dyn OccupantFilterInterface> = ObliterateOccupantFilter::new();
        *self.filter.borrow_mut() = Some(filter);
        let mx = city.cell_count_x().wrapping_sub(1);
        self.set_s_max_cell_x(mx.cast_unsigned());
        let mz = city.cell_count_z().wrapping_sub(1);
        self.set_s_max_cell_z(mz);
        self.set_s_city_rect(GridRect { x1: 0, y1: 0, x2: mx, y2: mz });
        if let Some(sim) = ctx().try_simulator() {
            sim.hidden_pause();
        }
        *self.demolition.borrow_mut() = ctx().try_demolition();
        *self.occupant_manager.borrow_mut() = ctx().try_occupant_manager();
        *self.zone_manager.borrow_mut() = ctx().try_zone_manager();
        if let Some(atm) = sl_atm() {
            atm.add_tickable_object(self.target().as_ref(), OBLITERATE_TICK_PRIORITY);
        }
        let w = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.k_cluster_window_width));
        let (cx, cz) = (mx.wrapping_div(w), mz.wrapping_div(w));
        {
            let mut it = self.ri.borrow_mut();
            if it.flags != 0 {
                // `movw $0x100` stores 0 in the first byte and 1 in the next, setting `flags` to 0
                // and `state` to 1.
                it.flags = 0;
                it.state = 1;
            }
            it.rect.left = 0;
            it.rect.top = 0;
            it.rect.right = cx.max(0);
            it.rect.bottom = cz.max(0);
            it.state = 1;
            it.reset(true);
        }
        if let (Some(ms2), Some(t)) = (sl_ms2(), self.target()) {
            ms2.subscribe::<msg::FinaleDone>(&t);
        }
        self.set_s_elapsed_us(0);
        self.set_s_state(1);
        self.set_s_clusters_removed(0);
        self.set_s_clusters_since_sparks(0);
        self.set_s_csi_was_visible(true);
        if let Some(csm) = city.get_city_situation_manager() {
            self.set_s_csi_was_visible(csm.get_csi_visible());
            csm.set_csi_visible(false);
        }
        self.post_message(MSG_OBLITERATE_BEGIN_A, 1, 0, 0);
        self.post_message(MSG_OBLITERATE_BEGIN_B, 0, 0, 0);
        true
    }

    /// Undoes Init in this order: removes the notification, the tickable, stops the effect (Stop(1)), then the zone, occupants and demolition; resumes the simulator from hidden pause, restores the filter, re-enables saving, and restores the CSI.
    /// Then releases capture and runs the base Shutdown.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        let t = self.target();
        if let (Some(ms2), Some(t)) = (sl_ms2(), t.as_ref()) {
            ms2.unsubscribe::<msg::FinaleDone>(t);
        }
        if let Some(atm) = sl_atm() {
            atm.remove_tickable_object(t.as_ref(), OBLITERATE_TICK_PRIORITY);
        }
        let fx = self.finale_effect.borrow_mut().take();
        if let Some(fx) = fx {
            fx.stop(VisualEffectTransitionType(1));
        }
        let old = self.zone_manager.borrow_mut().take();
        drop(old);
        let old = self.occupant_manager.borrow_mut().take();
        drop(old);
        let old = self.demolition.borrow_mut().take();
        drop(old);
        if let Some(sim) = ctx().try_simulator() {
            sim.hidden_resume();
        }
        let old = self.filter.borrow_mut().take();
        drop(old);
        if let Some(city) = ctx().try_city() {
            city.enable_save();
            if let Some(csm) = city.get_city_situation_manager() {
                csm.set_csi_visible(self.s_csi_was_visible());
            }
        }
        self.base.release_capture();
        self.base.shutdown();
        true
    }

    /// Outside state 4, adds `dt` to the animation timer and dispatches on the state (1, 2, 3).
    pub fn do_animation_tick(&self, dt: u32) {
        if self.s_state() == 4 {
            return;
        }
        self.set_s_elapsed_us(self.s_elapsed_us().wrapping_add(dt));
        match self.s_state() {
            1 => self.do_isolated_removal(),
            3 => self.do_final_clean_up(dt),
            2 => self.do_smoke_screen_forming(dt),
            _ => {}
        }
    }

    /// Moves to state 4, calls the base's `EndInput`, and sends message 0xea65224e.
    pub fn go_to_end_state(&self) {
        if self.s_state() == 4 {
            return;
        }
        self.set_s_state(4);
        self.base.end_input();
        self.post_message(MSG_OBLITERATE_END, 0, 0, 0);
    }

    /// Works out how many clusters the curve asks for at the current time (elapsed seconds) and removes those not yet removed by taking them from the randomized iterator.
    /// Sparks are shown for the first cluster, every 7 consecutive clusters, and any cluster that had an occupant.
    /// Once the maximum time has passed or the clusters run out, starts the smoke screen forming state.
    pub fn do_isolated_removal(&self) {
        // `cvtsi2ssq` of the zero-extended u32.
        let secs = self.s_elapsed_us().to_f32_lossy() / 1_000_000.0;
        let kmax = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.k_max_secs_before_total_blow_up));
        if !(secs >= kmax) {
            let want = K_NUM_CLUSTERS_VS_TIME.with(|c| response_curve_get_output_value(&c.borrow(), secs));
            // 32-bit `cvttss2si`: NaN and out-of-range values give 0x80000000.
            let want = if want.is_nan() || !(-2147483648.0..2147483648.0).contains(&want) {
                i32::MIN
            } else {
                want.trunc_sat::<i32>()
            };
            let done = self.s_clusters_done().cast_signed();
            if want <= done {
                return;
            }
            let n = want.wrapping_sub(done);
            self.set_s_clusters_done(want.cast_unsigned());
            let mut finished = false;
            let mut i = 1i32;
            loop {
                match next_cluster(&mut self.ri.borrow_mut()) {
                    None => finished = true,
                    Some((cx, cy)) => self.remove_cluster(cx, cy),
                }
                let more = i < n;
                i = i.wrapping_add(1);
                if !more || finished {
                    break;
                }
            }
            if !finished {
                return;
            }
        }
        self.start_smoke_screen_forming_state();
    }

    /// Removes one cluster: clips its rectangle to the city limits, emits sparks, and obliterates the cells without a zone.
    fn remove_cluster(&self, cx: i32, cy: i32) {
        let w = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.k_cluster_window_width));
        let x1 = cx.wrapping_mul(w);
        let y1 = cy.wrapping_mul(w);
        let mut x2 = w.wrapping_add(x1).wrapping_sub(1);
        let mut y2 = w.wrapping_add(y1).wrapping_sub(1);
        let mx = self.s_max_cell_x().cast_signed();
        if x2 > mx {
            x2 = mx;
        }
        let mz = self.s_max_cell_z();
        if y2 > mz {
            y2 = mz;
        }
        let r = GridRect { x1, y1, x2, y2 };
        if self.s_clusters_removed() == 0 || self.s_clusters_since_sparks() > 5 || self.is_cell_rect_occupied(&r) {
            self.set_s_clusters_since_sparks(0);
            let pos =
                Vector2 { x: (x2.wrapping_add(x1) << 3).to_f32_lossy(), y: (y2.wrapping_add(y1) << 3).to_f32_lossy() };
            let mut fx = None;
            Self::create_particle_effect("sparkles_on_demolish", &pos, 0.0, false, &mut fx);
        } else {
            self.set_s_clusters_since_sparks(self.s_clusters_since_sparks().wrapping_add(1));
        }
        self.obliterate_cell_rect(&r, false);
        self.set_s_clusters_removed(self.s_clusters_removed().wrapping_add(1));
    }

    /// Enters state 2 and resets the elapsed-time counter to 0.
    /// Starts the `obliterate_finale` effect at the centre of the rectangle, stores it, and sets its finish notification to 0xea623590 with this object.
    /// Note: the object pointer passed as the notification argument is truncated to 32 bits.
    pub fn start_smoke_screen_forming_state(&self) {
        self.set_s_state(2);
        self.set_s_smoke_elapsed_us(0);
        let r = self.s_city_rect();
        let pos = Vector2 {
            x: (r.x2.wrapping_add(r.x1) << 3).to_f32_lossy(),
            y: (r.y2.wrapping_add(r.y1) << 3).to_f32_lossy(),
        };
        let mut fx = self.finale_effect.borrow().clone();
        Self::create_particle_effect("obliterate_finale", &pos, 0.0, true, &mut fx);
        *self.finale_effect.borrow_mut() = fx.clone();
        if let Some(fx) = fx {
            fx.set_finish_notify_message(MSG_FINALE_DONE, (std::ptr::from_ref::<Self>(self) as usize).trunc::<u32>());
        }
    }

    /// Adds `dt` to the elapsed-time counter. Once it passes `kSmokeScreenFormationTime` (compared without sign), enters state 3, removes occupants (filter, true, 0), obliterates the rectangle with its zone, and resets the final-cleanup timer to 0.
    pub fn do_smoke_screen_forming(&self, dt: u32) {
        let v = dt.wrapping_add(self.s_smoke_elapsed_us());
        self.set_s_smoke_elapsed_us(v);
        if v < THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.k_smoke_screen_formation_time)).cast_unsigned() {
            return;
        }
        self.set_s_state(3);
        let om = self.occupant_manager.borrow().clone().expect("+0x50 (the original does not test)");
        let filter = self.filter.borrow().clone();
        om.remove_occupants_filter(filter.as_ref(), true, 0);
        self.obliterate_cell_rect(&self.s_city_rect(), true);
        self.set_s_final_cleanup_elapsed_us(0);
    }

    /// Adds `dt` to the final-cleanup timer. After 20 seconds, stops the effect (Stop(0)) and releases it.
    /// If there is no live effect, calls `GoToEndState`.
    pub fn do_final_clean_up(&self, dt: u32) {
        let v = dt.wrapping_add(self.s_final_cleanup_elapsed_us());
        self.set_s_final_cleanup_elapsed_us(v);
        if v >= FINAL_CLEANUP_LIMIT_US {
            let fx = self.finale_effect.borrow().clone();
            if let Some(fx) = fx {
                fx.stop(VisualEffectTransitionType(0));
                drop(fx);
                *self.finale_effect.borrow_mut() = None;
            }
        } else if self.finale_effect.borrow().is_some() {
            return;
        }
        if self.s_state() == 4 {
            return;
        }
        self.go_to_end_state();
    }
}

/// Shuts down if initialized. The iterator's vector and the base fields are freed by normal Rust drop.
impl Drop for ObliterateCity {
    fn drop(&mut self) {
        if self.base.initialized.get() {
            self.shutdown();
        }
    }
}

impl MessageTarget2Interface for ObliterateCity {
    /// Handles messages: the ATM tick goes to `DoAnimationTick` with its tick data. The finale-done message with a live effect releases the effect and calls `GoToEndState`.
    /// Always returns true.
    fn do_message(&self, msg: &MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::AnimationTick(_) => {
                self.do_animation_tick(msg.get_data(2).trunc::<u32>());
                true
            }
            msg::FinaleDone(_) if self.finale_effect.borrow().is_some() => {
                let old = self.finale_effect.borrow_mut().take();
                drop(old);
                self.go_to_end_state();
                true
            }
            _ => true,
        })
    }
}

/// The cluster `(x, y)` of a packed key from the removal order, for a cluster grid `grid` clusters wide. Keys up to a
/// 256-cluster grid are the original's `x << 8 | y`; a wider grid packs one more bit per axis.
fn cluster_of_key(key: u32, grid: u32) -> (i32, i32) {
    let (x, y) = ::av_lib::cell_key::CellKey::unpack(key, grid);
    (x.cast_signed(), y.cast_signed())
}

/// Advances the randomized iterator used by isolated removal.
/// In vector mode, returns the next packed cluster key (see [`cluster_of_key`]). In prime mode, steps `(step + pos) % N` and maps it to a column and row of the rectangle.
/// Returns `None` and marks the iterator exhausted once it runs out.
fn next_cluster(it: &mut RandomIterator) -> Option<(i32, i32)> {
    if it.valid == 2 {
        return None;
    }
    if it.flags == 0 {
        let len = (it.cells.len().wrap::<i64>()).trunc::<i32>();
        let idx = it.counter_30;
        if idx < len {
            it.counter_30 = idx + 1;
            let cell = it.cells[idx.wrap::<usize>()];
            if idx + 1 == len {
                it.valid = 2;
            }
            let grid = it.rect.right.max(0).cast_unsigned().wrapping_add(1);
            return Some(cluster_of_key(u32::from(cell), grid));
        }
    } else {
        let total = it.modulus;
        let idx = it.counter_30;
        it.counter_30 = idx.wrapping_add(1);
        if idx < total {
            let pos = it.step.wrapping_add(it.current).wrapping_rem(total);
            it.current = pos;
            let width = 1i32.wrapping_sub(it.rect.left).wrapping_add(it.rect.right);
            let x = pos.wrapping_rem(width).wrapping_add(it.rect.left);
            let y = pos.wrapping_div(width).wrapping_add(it.rect.top);
            if idx.wrapping_add(1) == total {
                it.valid = 2;
            }
            return Some((x, y));
        }
    }
    it.valid = 2;
    None
}

/// Builds the cell region for the rectangle: the limits are the rectangle, width is `x2 + 1 - x1`, height is `y2 + 1 - y1`, each row uses `ceil(height / 32)` 32-bit words, and all bits are set.
pub fn obliterate_region(r: &GridRect<i32>) -> CellRegion<i32> {
    let w = (r.x2.cast_unsigned()).wrapping_add(1).wrapping_sub(r.x1.cast_unsigned());
    let h = (r.y2.cast_unsigned()).wrapping_add(1).wrapping_sub(r.y1.cast_unsigned());
    let words = (h >> 5) + 1 - u32::from((h & 0x1f) < 1);
    CellRegion {
        bounds: *r,
        unused_10: 0,
        width: w,
        height: h,
        row_word_count: words,
        rows: (0..w).map(|_| vec![u32::MAX; words as usize]).collect(),
    }
}

// tests_r7_o0_08 drives cSC4ViewInputControlTerrainScrubber too (a view tool): avenue
// src/carved_tests/city_obliterate_city_r7_o0_08.rs since the split (step 3a).

// ---- P-tools: the tool as a COM object (ViewInputControlInterface vtable) ----

impl ::av_iface::Object for ObliterateCity {
    // Query interface: handles the message-target interface (id 0x452294aa) here, and delegates everything else to the base view input control interface.
    crate::sc4app_view_input_control_faces!(ObliterateCity {
        dyn framework::message2::MessageTarget2Interface => |o| o.target(),
    });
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

/// ViewInputControlInterface of `ObliterateCity`: the class's own overrides, the rest from ViewInputControl.
impl ::av_iface::ViewInputControlInterface for ObliterateCity {
    fn init(&self) -> bool {
        ObliterateCity::init(self)
    }
    fn shutdown(&self) -> bool {
        ObliterateCity::shutdown(self)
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
        ObliterateCity::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, key: u32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_key_up(&self.base, key, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ObliterateCity::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ObliterateCity::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ObliterateCity::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_exit(&self.base)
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
mod tests_cluster_key {
    use super::*;
    use ::av_lib::cell_key::CellKey;

    /// Behaviour: a key of the original's `x << 8 | y` layout unpacks to the same cluster on a grid up to 256 wide.
    /// Why: ordinary cities must remove clusters in the order they always did.
    #[test]
    fn vanilla_keys_unpack_as_before() {
        assert_eq!(cluster_of_key((17 << 8) | 200, 64), (17, 200));
        assert_eq!(cluster_of_key((255 << 8) | 255, 256), (255, 255));
    }

    /// Behaviour: cluster (300, 300) of a 512-wide grid survives the pack and unpack.
    /// Why: with shift 8 it would alias another cluster.
    #[test]
    fn cluster_300_300_round_trips_on_a_512_grid() {
        let key = CellKey::pack(300, 300, 512);
        assert_eq!(cluster_of_key(key, 512), (300, 300));
        assert_ne!(cluster_of_key(key, 256), (300, 300));
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn obliterate_state_is_send_sync_and_starts_idle() {
        fn ok<T: Send + Sync>() {}
        ok::<ObliterateState>();
        let z = ObliterateState::default();
        assert_eq!((z.state, z.elapsed_us, z.clusters_removed, z.csi_was_visible), (0, 0, 0, false));
    }

    #[test]
    fn setters_touch_one_field() {
        let c = ObliterateCity::new();
        c.set_s_state(4);
        c.set_s_clusters_since_sparks(c.s_clusters_since_sparks().wrapping_add(1));
        assert_eq!((c.s_state(), c.s_clusters_since_sparks(), c.s_elapsed_us()), (4, 1, 0));
    }
}

#[cfg(test)]
mod tests_behaviour;
