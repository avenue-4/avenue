#![allow(clippy::too_many_arguments)]

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::{Rc, Weak};

use av_api::msg::{self, MessageId, MessageServer2Ext as _, Subscriptions, match_msg, subscriptions};
use av_api::prelude::ctx;
use av_iface::sl;
use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::Random;
use std::thread::LocalKey;

use crate::disaster_layer::{DisasterManager, LayerTimer};
use crate::singleton_t::{Singleton, SingletonT};

/// The fire disaster id.
pub const FIRE_DISASTER_ID: u32 = 0x621c_da33;
/// Occupant types that burn: buildings, flora and props. Used by the ignition switch and by the types filter set up in init.
pub const OCCUPANT_TYPE_PROP: u32 = 0xa823_821e;
pub const OCCUPANT_TYPE_FLORA: u32 = 0x7475_8926;
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x2781_28a0;
/// The notifications added in init, in order: 0x06cdb65b, then 0xa6b79602.
pub const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::ViewFilterChanged, msg::ViewChanged];
/// The notifications removed on shutdown, in the opposite order.
pub const UNSUBSCRIPTIONS: Subscriptions = subscriptions![msg::ViewChanged, msg::ViewFilterChanged];
/// spHistoryWarehouse->RecordHistoryData(0x49d15b74, 1) when a fire ends.
pub const HISTORY_FIRES: u32 = 0x49d1_5b74;
/// `SL::ATM()` tick priority.
pub const TICK_PRIORITY: u32 = 0xc0;
pub const PROP_FLAMMABILITY: u32 = 0x2924_4db5;
pub const PROP_ON_FIRE: u32 = 0x69db_ebe1;
pub const PROP_DEMOLITION_FLAGS: u32 = 0x6a43_150f;
pub const PROP_BURNS_DOWN: u32 = 0x2a89_b677;
pub const PROP_RADIATION_RADIUS: u32 = 0xaa5c_04c5;
pub const PROP_RADIATION_AMOUNT: u32 = 0xaa5c_04c8;
/// The fire tuning exemplar read by `read_tunable_values` and its properties.
pub const TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0x29b6_c670, instance_id: 0xc9b6_b73d };
pub const IID_TUNING_EXEMPLAR: u32 = 0xa521_60f5;
pub const PROP_SPREAD_CHANCE: u32 = 0xa9b6_ecd4;
pub const PROP_STAGE_THRESHOLDS: u32 = 0xa9b6_ecd3;
pub const PROP_SPREAD_RADIUS: u32 = 0xa9b6_ecd5;
pub const PROP_WIND_FACTOR: u32 = 0xa9b6_ecd6;
pub const PROP_GO_TO_ZOOM_LEVEL: u32 = 0xca82_1b8c;
pub const PROP_CURVES: [u32; 4] = [0xa9b6_ecd7, 0xa9b6_ecd8, 0xa9b6_ecd9, 0xa9b6_ecda];
/// Effect names for burning down buildings and flora, and for the scorch effect when an occupant is toasted.
pub const EFFECT_BURN_DOWN_BUILDING: &str = "burndown_building";
pub const EFFECT_BURN_DOWN_FLORA: &str = "burndown_flora";
pub const EFFECT_FLORA_SCORCH: &str = "fire_flora_scorch";

/// The concrete FireOccupant (`fire_occupant.rs`) as the fire instance uses it: the
/// FireOccupantInterface slots plus its own virtuals and non-virtuals (implemented there).
pub trait FireOccupantOps: FireOccupantInterface {
    /// Initialises the fire occupant.
    fn init_fire(&self) -> bool;
    /// Writes the occupant's bounding box into the `min` and `max` outputs.
    fn get_bounding_box(&self, min: &mut [f32; 3], max: &mut [f32; 3]);
    /// The int in `singleton` (written by `extinguish_at`); `UpdateFire` reads it directly.
    fn extinguishing(&self) -> i32;
    /// Extinguishes the fire at the given time.
    fn extinguish_at(&self, now: u32) -> i32;
    /// Updates the fire's view.
    fn view_update(&self);
    /// Sets whether the fire is visible.
    fn set_visible(&self, v: bool);
}

pub type FireRef = Rc<dyn FireOccupantOps>;

/// This exists only in Avenue: it is the interface ID of the concrete fire occupant face
/// ([`FireOccupantOps`]). In the original game the instance holds the concrete pointer directly,
/// and the interface lookup answers with the instance's first pointer.
pub const IID_PORT_FIRE_OCCUPANT_OPS: u32 = 0xffff_0db3;
framework::interface_id!(dyn FireOccupantOps = IID_PORT_FIRE_OCCUPANT_OPS);

/// Average fire-protection value over the cell rectangle at `x`, `z` with size `w` by `h`. Callers in `update_fire` and `ignite` do not null-check the simulator or grid.
fn fire_protection_average(x: i32, z: i32, w: i32, h: i32) -> u8 {
    ctx()
        .fire_protection_sim()
        .get_fire_protection_grid()
        .expect("GetFireProtectionGrid null (the original does not test it)")
        .get_average_value_in_cell_rect(x, z, w, h)
}

/// Flammability of one cell. The ignite cell routine reads it without null checks.
fn flammability_at(x: i32, z: i32) -> u8 {
    ctx()
        .flammability_sim()
        .get_flammability_grid()
        .expect("GetFlammabilityGrid null (the original does not test it)")
        .get_cell_value(x, z)
}

type CurveRef = Rc<RefCell<ResponseCurve>>;

thread_local! {
    /// Top and side fire curves shared by all fire occupants. Init points them at the instance's curves and Shutdown clears them.
    static FIRE_CURVES: RefCell<(Option<CurveRef>, Option<CurveRef>)> = const { RefCell::new((None, None)) };
}

/// The shared top fire curve.
pub fn top_fire_curve() -> Option<CurveRef> {
    FIRE_CURVES.with(|c| c.borrow().0.clone())
}

/// The shared side fire curve.
pub fn side_fire_curve() -> Option<CurveRef> {
    FIRE_CURVES.with(|c| c.borrow().1.clone())
}

fn sl_ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Evaluates the response curve at `x`.
fn curve_output(c: &ResponseCurve, x: f32) -> f32 {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut rc = ::av_lib::response_curve::ResponseCurve::new();
    rc.set_data(&pts);
    rc.get_output_value(x)
}

use av_iface::get_property_value as prop_u32;

use av_iface::get_property_value as prop_bool;

use av_iface::get_property_value as prop_f32;

use av_iface::get_property_value as prop_u8;
use framework::cast::*;

/// `cSCPropertyHelp::GetPropertyValue(holder`, id, `std::vector`<unsigned int>&): the vector takes
/// the property's `GetCount` values from `RefUint32`.
fn prop_u32_vec(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let v = p.get_property_value();
    *out = v.uint32_values();
    true
}

/// Rounds `x` to the nearest integer by adding 12582912.0 (1.5 * 2^23), converting to an integer and subtracting 0x4b400000.
fn magic_round(x: f32) -> i32 {
    ((x + 12_582_912.0f32).to_bits().cast_signed()).wrapping_sub(0x4b40_0000)
}

/// DisasterInstanceFire (sizeof 0x1b8).
pub struct DisasterInstanceFire {
    /// Self handle: `as_instance`, `as_target`, `as_unknown`, `shutdown_impl` hand out `this` from `&self` methods no `Rc` reaches.
    pub me: Weak<Self>,
    /// The reference count.
    pub ref_count: framework::refcount::RefCount,
    /// The demolition service (a reference is added during Init).
    pub demolition: RefCell<Option<Rc<dyn DemolitionInterface>>>,
    /// Plain-data state (counters, tuning vectors, timer, random source, families).
    pub(crate) st: RefCell<FireState>,
    /// The occupant types filter that Init builds (flora, prop, building).
    pub types_filter: RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
    /// Three fire protection curves, and the four response curves.
    pub curves: [CurveRef; 4],
    /// The fires, in list order, each holding a counted reference, along with their count.
    pub fires: RefCell<Vec<FireRef>>,
    /// The list of occupants to toast, each held with an added reference.
    pub toast_list: RefCell<Vec<Rc<dyn OccupantInterface>>>,
}

/// Plain-data state of [`DisasterInstanceFire`]; `Send + Sync`, so it never holds a handle.
pub struct FireState {
    /// A random number generator (constructed with -1).
    pub random: Random,
    /// A timer (units 4).
    pub timer: LayerTimer,
    /// The cell counts along X and Z.
    pub cells_x: i32,
    pub cells_z: i32,
    /// Whether the tutorial is running (`UpdateAllFires`).
    pub tutorial: bool,
    /// Stage thresholds (prefix sums), the spread chance and the spread radius per stage.
    pub stage_thresholds: Vec<u32>,
    pub spread_chance: Vec<u32>,
    pub spread_radius: Vec<u32>,
    /// The wind factor, then the update interval.
    pub wind_factor: f32,
    pub update_interval: u32,
    /// The go-to zoom level, then whether it has been initialised.
    pub zoom_level: u8,
    pub inited: bool,
    /// The time of the next update.
    pub next_update: u32,
    /// Current phase. Ignitions since the last `FireCounts` are counted separately for flora and for occupants that are neither flora nor prop.
    pub phase: i32,
    pub other_ignitions: i32,
    pub flora_ignitions: i32,
    pub severity: i32,
    pub cause: i32,
    /// The number of damaged occupants, and the cost.
    pub damaged_occupants_count: i32,
    pub cost: i32,
    /// A set of fire families that have a registered location.
    pub families: BTreeSet<u32>,
}

impl Default for FireState {
    /// Zeroed counters and flags, a random source seeded with -1, a timer in units of 4 (ms), and empty vectors and set.
    fn default() -> Self {
        Self {
            random: Random::new(u32::MAX),
            timer: LayerTimer::new(4),
            cells_x: 0,
            cells_z: 0,
            tutorial: false,
            stage_thresholds: Vec::new(),
            spread_chance: Vec::new(),
            spread_radius: Vec::new(),
            wind_factor: 0.0,
            update_interval: 0,
            zoom_level: 0,
            inited: false,
            next_update: 0,
            phase: 0,
            other_ignitions: 0,
            flora_ignitions: 0,
            severity: 0,
            cause: 0,
            damaged_occupants_count: 0,
            cost: 0,
            families: BTreeSet::new(),
        }
    }
}

impl DisasterInstanceFire {
    /// Creates a fire instance with zeroed counters and state fields, a random source seeded with -1, a timer in units of 4 (ms), four empty curves, and empty lists and set.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ref_count: framework::refcount::RefCount::new(0),
            demolition: RefCell::new(None),
            st: RefCell::new(FireState::default()),
            types_filter: RefCell::new(None),
            curves: std::array::from_fn(|_| Rc::new(RefCell::new(ResponseCurve::default()))),
            fires: RefCell::new(Vec::new()),
            toast_list: RefCell::new(Vec::new()),
        })
    }

    /// Clears the fire set, the toast list (its entries only, without releasing them) and the fire list, frees the curves and vectors, and releases the types filter.
    pub fn drop_d2(&self) {
        self.st.borrow_mut().families.clear();
        let t = std::mem::take(&mut *self.toast_list.borrow_mut());
        std::mem::forget(t);
        let f = std::mem::take(&mut *self.fires.borrow_mut());
        drop(f);
        let filter = self.types_filter.borrow_mut().take();
        drop(filter);
    }

    fn as_instance(&self) -> Option<Rc<dyn DisasterInstance>> {
        self.me.upgrade().map(|r| r as Rc<dyn DisasterInstance>)
    }

    fn as_target(&self) -> Option<TargetRef> {
        self.me.upgrade().map(|r| r as TargetRef)
    }

    /// `this` as the Object the fire messages carry (SetUnknown(this)).
    fn as_unknown(&self) -> Option<Rc<dyn Object>> {
        self.me.upgrade().map(|r| r as Rc<dyn Object>)
    }

    fn city() -> Rc<dyn CityInterface> {
        ctx().city()
    }

    /// Elapsed milliseconds of the instance timer.
    fn elapsed(&self) -> u32 {
        self.st.borrow().timer.elapsed_f32().trunc_sat::<u32>()
    }

    fn fire_index(&self, f: &FireRef) -> Option<usize> {
        self.fires.borrow().iter().position(|x| Rc::ptr_eq(x, f))
    }

    /// Posts the message to the message service, which the senders do not test.
    fn post<M: MessageId<Data = M>>(m: &M) {
        sl_ms2().expect("SL::spMS2 (the original does not test it)").post(m, false);
    }

    /// Sets the cause. Only the first cause sticks.
    pub fn set_cause_impl(&self, c: u32) -> i32 {
        if self.st.borrow().cause != 0 {
            return self.st.borrow().cause;
        }
        self.st.borrow_mut().cause = c.cast_signed();
        self.st.borrow().cause
    }

    /// Returns the cause.
    pub fn get_cause_impl(&self) -> i32 {
        self.st.borrow().cause
    }

    /// Reads the fire tuning values. Defaults are set first: two `[10; 5]` vectors, a `[0, 3, 5, 7, 9]` vector, a zero, a count of 4 and a constant 1000. The tuning exemplar is then read without a null check and, when present, overrides the three vectors, the float, the zoom byte and the four curves. The vector that defaults to `[10; 5]` is then turned into prefix sums over its 5 entries. There is no size check, so a shorter vector panics here.
    pub fn read_tunable_values(&self) {
        self.st.borrow_mut().update_interval = 1000;
        let ex = sl::rm_get::<dyn ResExemplarInterface>(&*ctx().rm(), &TUNING_KEY);
        match ex {
            None => {
                let mut st = self.st.borrow_mut();
                st.spread_chance = vec![10; 5];
                st.stage_thresholds = vec![10; 5];
                st.spread_radius = vec![0, 3, 5, 7, 9];
                st.wind_factor = 0.0;
                st.zoom_level = 4;
            }
            Some(ex) => {
                let h = ex.as_isc_property_holder().expect("ReadTunableValues: null property holder");
                let mut chance = std::mem::take(&mut self.st.borrow_mut().spread_chance);
                prop_u32_vec(&*h, PROP_SPREAD_CHANCE, &mut chance);
                self.st.borrow_mut().spread_chance = chance;
                let mut thresholds = std::mem::take(&mut self.st.borrow_mut().stage_thresholds);
                prop_u32_vec(&*h, PROP_STAGE_THRESHOLDS, &mut thresholds);
                self.st.borrow_mut().stage_thresholds = thresholds;
                let mut radius = std::mem::take(&mut self.st.borrow_mut().spread_radius);
                prop_u32_vec(&*h, PROP_SPREAD_RADIUS, &mut radius);
                self.st.borrow_mut().spread_radius = radius;
                let mut f = self.st.borrow().wind_factor;
                prop_f32(&*h, PROP_WIND_FACTOR, &mut f);
                self.st.borrow_mut().wind_factor = f;
                let mut z = self.st.borrow().zoom_level;
                prop_u8(&*h, PROP_GO_TO_ZOOM_LEVEL, &mut z);
                self.st.borrow_mut().zoom_level = z;
                for (c, id) in self.curves.iter().zip(PROP_CURVES) {
                    c.borrow_mut().set_response_curve_data_from_key(&TUNING_KEY, id);
                }
            }
        }
        let mut st = self.st.borrow_mut();
        let mut acc = 0u32;
        for v in &mut st.stage_thresholds[..5] {
            acc = acc.wrapping_add(*v);
            *v = acc;
        }
    }

    /// Runs once. Reads the tuning values, adds this instance to the fire manager's instance list, takes the fire curves from the fire occupant, and records the city size. It takes a reference to the demolition service, starts the timer (units 4, restarted), creates a types filter for flora, prop and building, subscribes to 0x06cdb65b and 0xa6b79602, then updates.
    pub fn init_impl(&self) -> bool {
        if self.st.borrow().inited {
            return true;
        }
        self.read_tunable_values();
        self.st.borrow_mut().inited = true;
        let city = Self::city();
        if let Some(layer) = city.get_disaster_layer()
            && let Some(m) = layer.get_disaster_manager(FIRE_DISASTER_ID)
        {
            m.add_instance_to_list(self.as_instance().as_ref());
        }
        FIRE_CURVES.with(|c| *c.borrow_mut() = (Some(self.curves[0].clone()), Some(self.curves[1].clone())));
        self.st.borrow_mut().cells_x = city.cell_count_x();
        self.st.borrow_mut().cells_z = city.cell_count_z();
        if self.demolition.borrow().is_none() {
            let d = ctx().demolition();
            *self.demolition.borrow_mut() = Some(d);
        }
        {
            // The timer is `Copy`: restart the one in the state, not a copy of it, or the fire
            // clock never runs and no fire after the first update is ever updated again.
            let mut st = self.st.borrow_mut();
            st.timer.set_units(4);
            st.timer.reset();
            st.timer.start();
        }
        let filter = Rc::new(::av_lib::occupant_filter::OccupantTypesFilter::default());
        *self.types_filter.borrow_mut() = Some(filter.clone() as Rc<dyn OccupantFilterInterface>);
        filter.types.borrow_mut().extend([OCCUPANT_TYPE_FLORA, OCCUPANT_TYPE_BUILDING, OCCUPANT_TYPE_PROP]);
        if let (Some(ms2), Some(t)) = (sl_ms2(), self.as_target()) {
            SUBSCRIPTIONS.add(&*ms2, &t);
        }
        self.update_impl();
        true
    }

    /// Posts ignition message 0x49e3db1d with this instance as the sender, the occupant as `data1` and the flag as `data2`. The post is made without a null check.
    pub fn send_ignition_message(&self, occ: Option<&Rc<dyn OccupantInterface>>, ignited: bool) {
        Self::post(&msg::FireIgnition {
            fire: self.as_unknown(),
            occupant: occ.map_or(0, |o| Rc::as_ptr(o).cast::<()>() as u64),
            ignited,
        });
    }

    /// Returns 0 when there is no city. Otherwise, from the front of the fire list, each fire sends an ignition message (false), is removed as an occupant, and is erased. Then this instance's disaster locations are unregistered and the families are cleared.
    pub fn kill_all_fires(&self) -> i32 {
        let Some(city) = ctx().try_city() else { return 0 };
        loop {
            let first = self.fires.borrow().first().cloned();
            let Some(fire) = first else { break };
            let occ = fire.as_occupant();
            self.send_ignition_message(occ.as_ref(), false);
            let om = city.get_occupant_manager().expect("KillAllFires: no occupant manager");
            om.remove_occupant(occ.as_ref(), true, 0);
            if let Some(i) = self.fire_index(&fire) {
                self.fires.borrow_mut().remove(i);
            }
        }
        let layer = city.get_disaster_layer().expect("KillAllFires: no disaster layer");
        layer.unregister_disaster_locations(self.as_instance().as_ref());
        self.st.borrow_mut().families.clear();
        0
    }

    pub fn shutdown_impl(&self) -> bool {
        let _keep = self.me.upgrade();
        if !self.st.borrow().inited {
            return true;
        }
        let city = Self::city();
        let me = self.as_instance();
        city.get_disaster_layer().expect("Shutdown: no disaster layer").unregister_disaster_locations(me.as_ref());
        let t = self.as_target();
        if let (Some(ms2), Some(t)) = (sl_ms2(), t.as_ref()) {
            UNSUBSCRIPTIONS.remove(&*ms2, t);
        }
        city.get_simulator().expect("Shutdown: no simulator").remove_agent_by_target(t.as_ref());
        let f = self.types_filter.borrow_mut().take();
        drop(f);
        self.kill_all_fires();
        self.fires.borrow_mut().clear();
        self.st.borrow_mut().families.clear();
        loop {
            let o = {
                let mut l = self.toast_list.borrow_mut();
                if l.is_empty() {
                    break;
                }
                l.remove(0)
            };
            drop(o);
        }
        FIRE_CURVES.with(|c| *c.borrow_mut() = (None, None));
        self.st.borrow_mut().inited = false;
        let d = self.demolition.borrow_mut().take();
        drop(d);
        let Some(layer) = city.get_disaster_layer() else { return true };
        let Some(m) = layer.get_disaster_manager(FIRE_DISASTER_ID) else { return true };
        m.remove_instance_from_list(me.as_ref());
        true
    }

    /// Handles messages: 0xa6b79602 calls view update on every fire; 0x66956813 and 0x86ad10ee run update; 0x06cdb65b sets each fire visible when the view level is 1. Always returns true.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        match_msg!(msg {
            msg::ViewChanged(_) => {
                let all = self.fires.borrow().clone();
                for f in all {
                    f.view_update();
                }
            }
            msg::UpdateA(_) | msg::AnimationTick(_) => self.update_impl(),
            msg::ViewFilterChanged(_) => {
                // Reads the current view level from the 3D view. The result is not tested.
                let level = ctx().view3d().get_current_view_level();
                let all = self.fires.borrow().clone();
                for f in all {
                    f.set_visible(level == 1);
                }
            }
            _ => {}
        });
        true
    }

    /// Burns down an occupant. Buildings and props play the `burndown_building` effect, and flora plays `burndown_flora`. The effect is started only if the model could be set from the occupant, and is then released. If the occupant is on fire (property 0x69dbebe1), it is extinguished. Flora also plays `fire_flora_scorch` at its position with an identity transform and is killed through the flora sim. A building, or a prop with flag 0x2a89b677 (default true), that has a lot is demolished over its lot rectangle with every cell set and flags 0x300 | 0x6a43150f. When 0xaa5c04c8 is greater than 0, radiation is added at its position with parameters 0xaa5c04c5 and 0xaa5c04c8. A prop without that flag, or a prop or building without a lot, is removed instead. Always increments the toast counter.
    pub fn toast_occupant(&self, occ: &Rc<dyn OccupantInterface>) {
        let ty = occ.get_type();
        let name = match ty {
            OCCUPANT_TYPE_PROP | OCCUPANT_TYPE_BUILDING => Some(EFFECT_BURN_DOWN_BUILDING),
            OCCUPANT_TYPE_FLORA => Some(EFFECT_BURN_DOWN_FLORA),
            _ => None,
        };
        if let Some(name) = name {
            let fx = ctx().effects_manager();
            let mut e = None;
            fx.create_visual_effect_by_name(name, &mut e);
            if let Some(e) = e
                && e.set_model_from_occupant(Some(occ)) & 0xff != 0
            {
                e.start(VisualEffectTransitionType(0));
            }
        }
        let h = occ.as_property_holder().expect("ToastOccupant: null property holder");
        let mut on_fire = false;
        prop_bool(&*h, PROP_ON_FIRE, &mut on_fire);
        if on_fire {
            self.extinguish_occ(Some(occ));
        }
        let ty = occ.get_type();
        if ty == OCCUPANT_TYPE_FLORA {
            let mut pos = [0.0f32; 3];
            occ.get_position(&mut pos);
            let fx = ctx().effects_manager();
            let mut e = None;
            if fx.create_visual_effect_by_name(EFFECT_FLORA_SCORCH, &mut e) {
                let e = e.clone().expect("CreateVisualEffect: true without an effect");
                let v = |x: f32, y: f32, z: f32| Vector3 { x, y, z };
                let t = Transform {
                    generation: 1,
                    flags: 1,
                    rot: Matrix3 { rows: [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)] },
                    trans_scale: [pos[0], pos[1], pos[2], 1.0],
                };
                e.set_source_transform(&t);
                e.start(VisualEffectTransitionType(0));
            }
            ctx().flora_sim().kill_flora_occupant(Some(occ));
            drop(e);
        } else if ty == OCCUPANT_TYPE_BUILDING || ty == OCCUPANT_TYPE_PROP {
            let h = occ.as_property_holder().expect("ToastOccupant: null property holder");
            let mut flags = 0u32;
            prop_u32(&*h, PROP_DEMOLITION_FLAGS, &mut flags);
            let mut burns_down = true;
            if ty == OCCUPANT_TYPE_PROP {
                prop_bool(&*h, PROP_BURNS_DOWN, &mut burns_down);
            }
            let lot = if burns_down {
                let lm = ctx().lot_manager();
                lm.get_occupant_lot(Some(occ))
            } else {
                None
            };
            match lot {
                None => {
                    let om = ctx().occupant_manager();
                    om.remove_occupant(Some(occ), true, 0);
                }
                Some(lot) => {
                    let mut r = GridRect::<i32>::default();
                    lot.get_bounding_rect(&mut r);
                    let w = (r.x2 + 1 - r.x1).cast_unsigned();
                    let hh = (r.y2 + 1 - r.y1).cast_unsigned();
                    let words = (hh >> 5) + u32::from(hh & 31 != 0);
                    let region = CellRegion::<i32> {
                        bounds: r,
                        unused_10: 0,
                        width: w,
                        height: hh,
                        row_word_count: words,
                        rows: vec![vec![0xffff_ffff; words as usize]; w as usize],
                    };
                    let demo = ctx().demolition();
                    let mut cost = 0i64;
                    demo.demolish_region(
                        true,
                        &region,
                        Demolition_PrivilegeType(0),
                        0x300 | flags,
                        false,
                        None,
                        Some(&mut cost),
                        None,
                        None,
                        0,
                        0,
                    );
                    let mut amount = 0.0f32;
                    let mut radius = 0.0f32;
                    prop_f32(&*h, PROP_RADIATION_AMOUNT, &mut amount);
                    prop_f32(&*h, PROP_RADIATION_RADIUS, &mut radius);
                    let mut pos = [0.0f32; 3];
                    occ.get_position(&mut pos);
                    if amount > 0.0 {
                        ctx().pollution_sim().add_radiation_to_city(&pos, radius, amount);
                    }
                }
            }
        }
        {
            let st = &mut *self.st.borrow_mut();
            st.damaged_occupants_count = st.damaged_occupants_count.wrapping_add(1);
        }
    }

    /// The first fire in `fires` whose target is `occ` (both null match too, as in the original's
    /// pointer compare), or none.
    fn fire_of_target(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> Option<FireRef> {
        let all = self.fires.borrow().clone();
        let want = occ.map(|o| Rc::as_ptr(o).cast::<u8>());
        all.into_iter().find(|f| f.get_target().as_ref().map(|t| Rc::as_ptr(t).cast::<u8>()) == want)
    }

    /// Extinguishes the fire burning on this occupant, or passes no target when none is burning.
    pub fn extinguish_occ(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let fire = self.fire_of_target(occ);
        self.extinguish_fire(fire.as_ref())
    }

    /// Burns down the fire on this occupant, or passes no target when none is burning.
    pub fn burn_down_occ(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let fire = self.fire_of_target(occ);
        self.burn_down_fire(fire.as_ref())
    }

    /// Toasts up to 5 occupants from the front of the toast list, releasing and removing each one.
    pub fn process_toast_list(&self) {
        let mut n = u32::MAX;
        loop {
            let front = {
                let l = self.toast_list.borrow();
                match l.first() {
                    Some(o) => o.clone(),
                    None => return,
                }
            };
            self.toast_occupant(&front);
            {
                let mut l = self.toast_list.borrow_mut();
                if let Some(i) = l.iter().position(|o| Rc::ptr_eq(o, &front)) {
                    l.remove(i);
                }
            }
            if n.wrapping_add(1) < 4 {
                n = n.wrapping_add(1);
                continue;
            }
            return;
        }
    }

    /// Sets severity. If it changes, posts message 0x49d15b72 with this instance and the new severity.
    pub fn set_severity(&self, s: u32) {
        if self.st.borrow().severity == s.cast_signed() {
            return;
        }
        self.st.borrow_mut().severity = s.cast_signed();
        let severity = self.st.borrow().severity.cast_unsigned();
        Self::post(&msg::FireSeverity { fire: self.as_unknown(), severity });
    }

    /// Sets the phase. If it changes, posts message 0xa9c7cab6 with this instance, the disaster id 0x621cda33 and the phase.
    pub fn set_phase(&self, p: i32) {
        if self.st.borrow().phase == p {
            return;
        }
        self.st.borrow_mut().phase = p;
        Self::post(&msg::DisasterPhase {
            instance: self.as_unknown(),
            disaster: FIRE_DISASTER_ID,
            phase: p.cast_unsigned(),
        });
    }

    /// Updates the phase from the fires present. With no fires in phase 1, it sets severity to 0 and phase to 3, unregisters disaster locations, notifies that the disaster has ended, increments history counter 0x49d15b74, removes the tickable object and clears the families. With fires outside phase 1, it sets cause to 0 and, if a simulator is present, notifies that the disaster has begun and adds the tickable object. It also records the elapsed time, sets phase 1 and severity 1.
    pub fn update_phase(&self) {
        if self.fires.borrow().is_empty() {
            if self.st.borrow().phase != 1 {
                return;
            }
            self.set_severity(0);
            self.set_phase(3);
            if let Some(layer) = Self::city().get_disaster_layer() {
                layer.unregister_disaster_locations(self.as_instance().as_ref());
                layer.disaster_has_ended();
            }
            ctx().history_warehouse().record_history_data(HISTORY_FIRES, 1);
            crate::disaster_layer::sl_atm()
                .expect("SL::ATM()")
                .remove_tickable_object(self.as_target().as_ref(), TICK_PRIORITY);
            self.st.borrow_mut().families.clear();
            return;
        }
        if self.st.borrow().phase == 1 {
            return;
        }
        self.st.borrow_mut().cause = 0;
        if ctx().try_simulator().is_none() {
            return;
        }
        if let Some(layer) = Self::city().get_disaster_layer() {
            layer.disaster_has_begun(self.as_instance().as_ref());
        }
        crate::disaster_layer::sl_atm()
            .expect("SL::ATM()")
            .add_tickable_object(self.as_target().as_ref(), TICK_PRIORITY);
        let now = self.elapsed();
        self.st.borrow_mut().next_update = now;
        self.set_phase(1);
        self.set_severity(1);
    }

    /// Removes one fire from the list and sends an ignition message (false). When the layer unregisters its target, the first other fire of the family takes the location, registered with its target and zoom, or the family leaves the set. The occupant is removed and the fire erased. Always returns 0.
    pub fn kill_fire(&self, fire: &FireRef) -> i32 {
        if self.fire_index(fire).is_none() {
            return 0;
        }
        let occ = fire.as_occupant();
        self.send_ignition_message(occ.as_ref(), false);
        let city = Self::city();
        let layer = city.get_disaster_layer().expect("KillFire: no disaster layer");
        let me = self.as_instance();
        if layer.unregister_disaster_location_by_occupant(me.as_ref(), fire.get_target().as_ref()) {
            let family = fire.get_family();
            let others = self.fires.borrow().clone();
            let heir = others.iter().find(|f| !Rc::ptr_eq(f, fire) && f.get_family() == family).cloned();
            match heir {
                Some(h) => {
                    let l2 = city.get_disaster_layer().expect("KillFire: no disaster layer");
                    let zoom = i32::from(self.st.borrow().zoom_level);
                    l2.register_disaster_location(me.as_ref(), 0, 0, h.get_target().as_ref(), zoom, false);
                }
                None => {
                    self.st.borrow_mut().families.remove(&(family.cast_unsigned()));
                }
            }
        }
        ctx().occupant_manager().remove_occupant(occ.as_ref(), true, 0);
        if let Some(i) = self.fire_index(fire) {
            self.fires.borrow_mut().remove(i);
        }
        0
    }

    /// Picks a spread cell: a gaussian point (x, then z) inside the fire's bounding box, grown by the stage's spread radius plus the ambient wind times a stored factor. The point is then converted to a cell position.
    pub fn choose_spread_cell(&self, fire: &FireRef) -> (i32, i32) {
        let mut mn = [0.0f32; 3];
        let mut mx = [0.0f32; 3];
        fire.get_bounding_box(&mut mn, &mut mx);
        let stage = fire.get_stage().cast_unsigned() as usize;
        let r = per_stage(&self.st.borrow().spread_radius, stage).to_f32_lossy();
        let mut wind = [0.0f32; 2];
        ctx().weather_sim().get_ambient_wind(Some(&mut wind));
        let s = self.st.borrow().wind_factor;
        wind[0] *= s;
        wind[1] *= s;
        let a = wind[0] + r;
        mn[0] -= a;
        let b = wind[1] + r;
        mn[2] -= b;
        mx[0] += a;
        mx[2] += b;
        let (fx, fz) = {
            let mut st = self.st.borrow_mut();
            let rng = &mut st.random;
            let fx = rng.random_double_range_gaussian_fast(f64::from(mn[0]), f64::from(mx[0])).to_f32_lossy();
            let fz = rng.random_double_range_gaussian_fast(f64::from(mn[2]), f64::from(mx[2])).to_f32_lossy();
            (fx, fz)
        };
        let (mut cx, mut cz) = (0, 0);
        Self::city().position_to_cell(fx, fz, &mut cx, &mut cz);
        (cx, cz)
    }

    pub fn update_fire(&self, fire: &FireRef) {
        let target = fire.get_target();
        let t = target.clone().expect("UpdateFire: null target (the original does not test it)");
        if !t.is_flag_set(1) {
            self.kill_fire(fire);
            return;
        }
        if fire.extinguishing() != 0 {
            if fire.extinguish_at(self.elapsed()) == 0 {
                self.kill_fire(fire);
            }
            return;
        }
        let mut r = GridRect::<i32>::default();
        t.get_bounding_city_cells(&mut r);
        let bounds =
            GridRect::<i32> { x1: 0, y1: 0, x2: self.st.borrow().cells_x - 1, y2: self.st.borrow().cells_z - 1 };
        let a = r;
        r.intersect_rect(&a, &bounds);
        let w = r.x2 + 1 - r.x1;
        let h = r.y2 + 1 - r.y1;
        let cov = fire_protection_average(r.x1, r.y1, w, h);
        let p = curve_output(&self.curves[2].borrow(), i32::from(cov).to_f32_lossy());
        let hosed = fire.get_hosed();
        let roll_range = magic_round(p).wrapping_add(hosed.wrapping_mul(4));
        let delta = if roll_range > 0 {
            (self
                .st
                .borrow_mut()
                .random
                .random_uint32_uniform(roll_range.wrapping_add(1).cast_unsigned())
                .cast_signed())
            .wrapping_neg()
        } else {
            1
        };
        let counter = fire.get_counter();
        let was_below = counter < 20;
        let sum = counter.wrapping_add(delta);
        let above = sum > 19;
        if sum < 0 {
            fire.set_counter(0);
            self.extinguish_fire(Some(fire));
            return;
        }
        fire.set_counter(sum.cast_unsigned());
        let mut flag = was_below & above;
        let stage = {
            let th = self.st.borrow().stage_thresholds.clone();
            (0..5).find(|&i| th[i] > sum.cast_unsigned()).unwrap_or(5).trunc::<u32>()
        };
        let max = fire.get_max_stage().cast_unsigned();
        let cur = fire.get_stage().cast_unsigned();
        if stage != cur {
            if stage >= max {
                if !self.st.borrow().tutorial {
                    self.burn_down_fire(Some(fire));
                }
                return;
            }
            fire.set_stage(stage);
            flag = above;
        }
        let ty = fire.get_target().expect("UpdateFire: null target").get_type();
        if ty == OCCUPANT_TYPE_BUILDING || (ty == OCCUPANT_TYPE_PROP && flag) {
            let lm = ctx().lot_manager();
            if let Some(lot) = lm.get_occupant_lot(fire.get_target().as_ref()) {
                if stage >= max.wrapping_sub(1) {
                    lot.set_condition(Lot_BuildingCondition(6));
                } else if stage >= max.wrapping_sub(2) {
                    lot.set_condition(Lot_BuildingCondition(5));
                }
            }
        }
        // A stage past the table (a mod's maximum stage of 6 or more) spreads as the last one.
        let chance = per_stage(&self.st.borrow().spread_chance, stage as usize);
        let roll = self.st.borrow_mut().random.random_double_range_uniform(0.0, 1.0);
        if f64::from(1.0f32 / (chance.to_f32_lossy())) <= roll {
            return;
        }
        let (x, z) = self.choose_spread_cell(fire);
        if x < 0 || x >= Self::city().cell_count_x() || z < 0 || z >= Self::city().cell_count_z() {
            return;
        }
        let family = fire.get_family();
        self.ignite_cell_impl(x.cast_unsigned(), z.cast_unsigned(), true, false, family.cast_unsigned());
    }

    /// spOccupantManager->GetOccupantsByStandardCityCells(list, min, max, filter, 0xffffffff)
    /// (slot 41, no null test). The list holds the occupants `AddRef`'d; the callers Release each
    /// one in the loop (here the `Rc`s go with the `Vec`).
    fn occupants_in(
        min: [i32; 2],
        max: [i32; 2],
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> Vec<Rc<dyn OccupantInterface>> {
        let om = ctx().occupant_manager();
        let mut list = Vec::new();
        om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&min), Some(&max), filter, u32::MAX);
        list
    }

    /// Ignites the cell at (x, z). The cell's flammability comes from its curve, converted to float.
    /// With `chance`, a random value in 0..100 is drawn; if it exceeds the flammability the cell does not ignite and false is returned. A NaN comparison does not block ignition.
    /// A family of 0 is replaced by a random u32.
    /// Each occupant of the cell that passes the fire-occupant filter is ignited with (force, family, !force); returns true if any caught fire.
    pub fn ignite_cell_impl(&self, x: u32, z: u32, chance: bool, force: bool, mut family: u32) -> bool {
        let v = flammability_at(x.cast_signed(), z.cast_signed());
        let p = curve_output(&self.curves[3].borrow(), i32::from(v).to_f32_lossy());
        if chance {
            let r = self.st.borrow_mut().random.random_double_range_uniform(0.0, 100.0).to_f32_lossy();
            if r > p {
                return false;
            }
        }
        if family == 0 {
            family = self.st.borrow_mut().random.random_uint32_uniform_raw();
        }
        let cell = [x.cast_signed(), z.cast_signed()];
        let filter = self.types_filter.borrow().clone();
        let list = Self::occupants_in(cell, cell, filter.as_ref());
        let mut lit = false;
        for occ in &list {
            if self.ignite_impl(occ, force, family, !force) {
                lit = true;
            }
        }
        lit
    }

    /// Ignites occupants within a radius of the cell at (x, z). A random family is drawn first.
    /// Scans the rectangle of cells within `outer` of (x, z), with minima clamped at 0 and maxima at the city's cell count minus one.
    /// For each occupant that passes the filter, its 2D distance to the cell center is measured, scaled by the cell width.
    /// Occupants within `inner` widths are added to the toast list when flammable, and count as a hit either way; those within `outer` widths are ignited with (false, family, false), counting as a hit when they light.
    /// Returns true if any occupant counted as a hit.
    pub fn ignite_cell_radius_impl(&self, x: u32, z: u32, inner: u32, outer: u32) -> bool {
        let family = self.st.borrow_mut().random.random_uint32_uniform_raw();
        let city = Self::city();
        let width = city.cell_width_x();
        let (mut cx, mut cz) = (0.0f32, 0.0f32);
        city.cell_center_to_position(x.cast_signed(), z.cast_signed(), &mut cx, &mut cz);
        let mut mn = [x.wrapping_sub(outer).cast_signed(), z.wrapping_sub(outer).cast_signed()];
        let mut mx = [x.wrapping_add(outer).cast_signed(), z.wrapping_add(outer).cast_signed()];
        if mn[0] < 0 {
            mn[0] = 0;
        }
        if mn[1] < 0 {
            mn[1] = 0;
        }
        if mx[0].cast_unsigned() >= self.st.borrow().cells_x.cast_unsigned() {
            mx[0] = self.st.borrow().cells_x.wrapping_sub(1);
        }
        if mx[1].cast_unsigned() >= self.st.borrow().cells_z.cast_unsigned() {
            mx[1] = self.st.borrow().cells_z.wrapping_sub(1);
        }
        let filter = self.types_filter.borrow().clone();
        let list = Self::occupants_in(mn, mx, filter.as_ref());
        if list.is_empty() {
            return false;
        }
        let outer_r = outer.to_f32_lossy() * width;
        let inner_r = inner.to_f32_lossy() * width;
        let center = [cx, cz];
        let mut result = false;
        for occ in &list {
            let mut pos = [0.0f32; 3];
            occ.get_position(&mut pos);
            let d = ::av_lib::geometry_utilities::GeometryUtilities::length_of_line_2d(&[pos[0], pos[2]], &center);
            if inner_r > d {
                let h = occ.as_property_holder().expect("IgniteCellRadius: null property holder");
                let mut flammability = 0u32;
                prop_u32(&*h, PROP_FLAMMABILITY, &mut flammability);
                if flammability != 0 {
                    self.add_to_toast_list(occ);
                }
                result = true;
            } else if outer_r > d && self.ignite_impl(occ, false, family, false) {
                result = true;
            }
        }
        result
    }

    /// The concrete fire behind a fire-occupant handle: the fire of the list at that address, else
    /// the fire this crate created under that handle.
    fn fire_ops(&self, f: &Rc<dyn FireOccupantInterface>) -> FireRef {
        let p = Rc::as_ptr(f).cast::<u8>();
        if let Some(x) = self.fires.borrow().iter().find(|x| Rc::as_ptr(x).cast::<u8>() == p) {
            return x.clone();
        }
        crate::fire_occupant::FireOccupant::concrete_of(f)
            .expect("ExtinguishCell: a fire occupant this crate did not create")
    }

    /// Reduces the fire counter of each active fire occupant in the cell at (x, z) by `amount`.
    /// If the counter is not above `amount`, it is set to 0 and the fire is extinguished.
    /// Always returns true.
    pub fn extinguish_cell_impl(&self, x: u32, z: u32, amount: i32) -> bool {
        let filter = ::av_lib::active_fire_occupant_filter::ActiveFireOccupantFilter::new();
        let filter: Rc<dyn OccupantFilterInterface> = filter;
        let cell = [x.cast_signed(), z.cast_signed()];
        let list = Self::occupants_in(cell, cell, Some(&filter));
        for occ in &list {
            let Some(f) = occ.as_fire_occupant() else { continue };
            let counter = f.get_counter().cast_unsigned();
            let amount = amount.cast_unsigned();
            if counter > amount {
                f.set_counter(counter - amount);
            } else {
                f.set_counter(0);
                let ops = self.fire_ops(&f);
                self.extinguish_fire(Some(&ops));
            }
        }
        true
    }

    /// Adds every fire occupant in the cell that passes the filter to the toast list.
    /// Returns false when there are none.
    pub fn quick_burn_cell_impl(&self, x: u32, z: u32) -> bool {
        let cell = [x.cast_signed(), z.cast_signed()];
        let filter = self.types_filter.borrow().clone();
        let list = Self::occupants_in(cell, cell, filter.as_ref());
        if list.is_empty() {
            return false;
        }
        for occ in &list {
            self.add_to_toast_list(occ);
        }
        true
    }

    /// Returns false if there is no fire, and true without doing anything if the fire is already going out.
    /// Otherwise extinguishes the fire using its elapsed time plus a random value up to 4000, then returns true.
    pub fn extinguish_fire(&self, fire: Option<&FireRef>) -> bool {
        let Some(fire) = fire else { return false };
        if fire.extinguishing() != 0 {
            return true;
        }
        let now = self.elapsed();
        let r = self.st.borrow_mut().random.random_uint32_uniform(4000);
        fire.extinguish_at(r.wrapping_add(now));
        true
    }

    /// Returns false if there is no fire.
    /// Otherwise kills the fire's target, toasts it, and returns true.
    /// A fire without a target panics here.
    pub fn burn_down_fire(&self, fire: Option<&FireRef>) -> bool {
        let Some(fire) = fire else { return false };
        let target = fire.get_target();
        self.kill_fire(fire);
        self.toast_occupant(target.as_ref().expect("BurnDownFire: fire without target (the original crashes)"));
        true
    }

    /// Counts the fires whose bounding city cells overlap the rect, with edges included.
    pub fn get_fire_count_in_cell_rect_impl(&self, rect: &GridRect<i32>) -> i32 {
        if self.fires.borrow().is_empty() {
            return 0;
        }
        let all = self.fires.borrow().clone();
        let mut n = 0i32;
        for f in &all {
            let mut r = GridRect::<i32>::default();
            f.as_occupant().expect("GetFireCountInCellRect: fire without occupant").get_bounding_city_cells(&mut r);
            if rect.x2 >= r.x1 && rect.x1 <= r.x2 && rect.y2 >= r.y1 {
                n += i32::from(rect.y1 <= r.y2);
            }
        }
        n
    }

    /// Returns the number of fires in the fire list.
    pub fn get_fire_count_impl(&self) -> i32 {
        self.fires.borrow().len().trunc::<i32>()
    }

    /// Always returns false and leaves the outputs untouched.
    pub fn get_location_impl(&self, _x: &mut i32, _z: &mut i32) -> bool {
        false
    }

    /// Returns the phase.
    pub fn get_phase_impl(&self) -> i32 {
        self.st.borrow().phase
    }

    /// Returns the damaged occupant count.
    pub fn get_damaged_occupants_count(&self) -> i32 {
        self.st.borrow().damaged_occupants_count
    }

    /// Returns the cost.
    pub fn get_cost(&self) -> i32 {
        self.st.borrow().cost
    }

    /// Returns the fixed ID `0x621cda33`.
    pub fn get_id_impl(&self) -> i32 {
        FIRE_DISASTER_ID.cast_signed()
    }

    /// Returns the disaster manager with ID `0x621cda33` from the city's disaster layer, without null checks.
    pub fn get_manager_impl(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        let layer =
            Self::city().get_disaster_layer().expect("GetManager: null disaster layer (the original does not test it)");
        layer.get_disaster_manager(FIRE_DISASTER_ID)
    }

    /// Consults the tutorial-running flag, then updates each fire in turn, taking the next fire before updating the current one.
    /// If a fire has no target, all fires are killed and the walk stops.
    pub fn update_all_fires(&self) {
        let tut = Self::city().get_tutorial_system();
        self.st.borrow_mut().tutorial = tut.is_some_and(|t| t.is_tutorial());
        let mut cur = self.fires.borrow().first().cloned();
        while let Some(f) = cur {
            let next = {
                let v = self.fires.borrow();
                v.iter().position(|x| Rc::ptr_eq(x, &f)).and_then(|i| v.get(i + 1).cloned())
            };
            if f.get_target().is_none() {
                self.kill_all_fires();
                return;
            }
            self.update_fire(&f);
            cur = next;
        }
    }

    pub fn update_impl(&self) {
        self.process_toast_list();
        self.update_phase();
        if !self.fires.borrow().is_empty() {
            let now = self.elapsed();
            if self.st.borrow().next_update == 0 {
                self.st.borrow_mut().next_update = now;
            }
            if now >= self.st.borrow().next_update {
                self.update_all_fires();
                let (next, interval) = {
                    let st = self.st.borrow();
                    (st.next_update, st.update_interval)
                };
                self.st.borrow_mut().next_update = next.wrapping_add(interval);
            }
        }
        let (other, flora) = {
            let st = self.st.borrow();
            (st.other_ignitions, st.flora_ignitions)
        };
        if flora == 0 && other == 0 {
            return;
        }
        Self::post(&msg::FireCounts {
            fire: self.as_unknown(),
            other: other.cast_unsigned(),
            flora: flora.cast_unsigned(),
        });
        let mut st = self.st.borrow_mut();
        st.other_ignitions = 0;
        st.flora_ignitions = 0;
    }

    pub fn ignite_impl(&self, occ: &Rc<dyn OccupantInterface>, force: bool, mut family: u32, focus: bool) -> bool {
        let ty = occ.get_type();
        if !force {
            let sim = ctx().simulator();
            if !sim.is_emergency_paused() && sim.is_paused() {
                return false;
            }
        }
        if !matches!(ty, OCCUPANT_TYPE_PROP | OCCUPANT_TYPE_FLORA | OCCUPANT_TYPE_BUILDING) {
            return false;
        }
        let h = occ.as_property_holder().expect("Ignite: null property holder");
        let mut flammability = 0u32;
        prop_u32(&*h, PROP_FLAMMABILITY, &mut flammability);
        if flammability == 0 {
            return false;
        }
        if !force {
            let mut r = GridRect::<i32>::default();
            occ.get_bounding_city_cells(&mut r);
            let bounds =
                GridRect::<i32> { x1: 0, y1: 0, x2: self.st.borrow().cells_x - 1, y2: self.st.borrow().cells_z - 1 };
            let a = r;
            r.intersect_rect(&a, &bounds);
            let w = r.x2 + 1 - r.x1;
            let hh = r.y2 + 1 - r.y1;
            let cov = fire_protection_average(r.x1, r.y1, w, hh);
            let p = curve_output(&self.curves[2].borrow(), i32::from(cov).to_f32_lossy());
            if ((p + 12_582_912.0f32).to_bits().cast_signed()) >= 0x4b40_0001 {
                return false;
            }
        }
        let h = occ.as_property_holder().expect("Ignite: null property holder");
        let mut burning = false;
        prop_bool(&*h, PROP_ON_FIRE, &mut burning);
        if burning {
            if !force {
                return false;
            }
            let all = self.fires.borrow().clone();
            for f in all {
                if f.get_target().is_some_and(|t| Rc::ptr_eq(&t, occ)) {
                    f.set_counter(f.get_counter().wrapping_add(1).cast_unsigned());
                    return true;
                }
            }
            return true;
        }
        if family == 0 {
            family = self.st.borrow_mut().random.random_uint32_uniform_raw();
        }
        let fire = crate::fire_occupant::new_fire_occupant();
        if !self.st.borrow().families.contains(&family) {
            let layer = Self::city().get_disaster_layer().expect("Ignite: no disaster layer");
            let first = focus && self.st.borrow().families.is_empty();
            let zoom = i32::from(self.st.borrow().zoom_level);
            layer.register_disaster_location(self.as_instance().as_ref(), 0, 0, Some(occ), zoom, first);
            self.st.borrow_mut().families.insert(family);
        }
        self.fires.borrow_mut().push(fire.clone());
        fire.init_fire();
        fire.set_target(Some(occ));
        fire.set_family(family);
        let fire_occ = fire.as_occupant();
        ctx().occupant_manager().insert_occupant(fire_occ.as_ref(), 0);
        if force {
            let t0 = self.st.borrow().stage_thresholds[0];
            if (fire.get_max_stage().cast_unsigned()) < 2 {
                fire.set_counter(t0 >> 1);
            } else {
                fire.set_counter(t0);
            }
        }
        let mut pos = [0.0f32; 3];
        occ.get_position(&mut pos);
        ctx().aura_sim().add_transient_effect_kind(pos[0], pos[2], AuraSimulator_TransientAuraEffect(0));
        self.send_ignition_message(fire_occ.as_ref(), true);
        if occ.get_type() == OCCUPANT_TYPE_FLORA {
            {
                let st = &mut *self.st.borrow_mut();
                st.flora_ignitions = st.flora_ignitions.wrapping_add(1);
            }
        } else if occ.get_type() != OCCUPANT_TYPE_PROP {
            {
                let st = &mut *self.st.borrow_mut();
                st.other_ignitions = st.other_ignitions.wrapping_add(1);
            }
        }
        self.update_phase();
        true
    }

    /// Takes a reference to the occupant and inserts it at a random position in the toast list; an empty list appends at the end.
    pub fn add_to_toast_list(&self, occ: &Rc<dyn OccupantInterface>) {
        let n = self.toast_list.borrow().len();
        let at = if n == 0 { 0 } else { self.st.borrow_mut().random.random_uint32_uniform(n.trunc::<u32>()) as usize };
        self.toast_list.borrow_mut().insert(at, occ.clone());
    }
}

impl Object for DisasterInstanceFire {
    // Answers three interface IDs itself (0x22223ba4, 0x452294aa, 0x49b43f58); all others go to the base class.
    // Releasing the last reference (count 1) shuts the instance down before the base release.
    // The shutdown check reads the count itself. Reference counting also calls it at a count of 0, where shutdown is skipped, as the destructor does not perform one.
    framework::interfaces! { DisasterInstanceFire [ref_count => |o| if o.ref_count.get() == 1 { o.shutdown_impl(); }] {
        dyn DisasterInstance,
        dyn framework::message2::MessageTarget2Interface,
        dyn DisasterInstanceFireInterface,
        dyn Object,
    } }
}

impl DisasterInstance for DisasterInstanceFire {
    fn as_fire_instance(&self) -> Option<Rc<dyn DisasterInstanceFireInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn DisasterInstanceFireInterface>)
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Forwards to [`Self::get_manager_impl`].
    fn get_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.get_manager_impl()
    }
    /// Forwards to [`Self::get_id_impl`].
    fn get_id(&self) -> i32 {
        self.get_id_impl()
    }
    /// Forwards to [`Self::get_location_impl`].
    fn get_location(&self, x: &mut i32, z: &mut i32) -> bool {
        self.get_location_impl(x, z)
    }
    /// Forwards to [`Self::get_phase_impl`].
    fn get_phase(&self) -> i32 {
        self.get_phase_impl()
    }
}

impl DisasterInstanceFireInterface for DisasterInstanceFire {
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn update(&self) {
        self.update_impl();
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    fn ignite(
        &self,
        maybe_occupant: Option<&Rc<dyn OccupantInterface>>,
        from_spread: bool,
        intensity: u32,
        show_message: bool,
    ) -> bool {
        self.ignite_impl(
            maybe_occupant.expect("Ignite: null occupant (the original does not test it)"),
            from_spread,
            intensity,
            show_message,
        )
    }
    fn ignite_cell(&self, x: u32, z: u32, chance: bool, force: bool, family: u32) -> bool {
        self.ignite_cell_impl(x, z, chance, force, family)
    }
    /// Forwards to [`Self::extinguish_cell_impl`].
    fn extinguish_cell(&self, x: u32, z: u32, amount: i32) -> bool {
        self.extinguish_cell_impl(x, z, amount)
    }
    /// Forwards to [`Self::quick_burn_cell_impl`].
    fn quick_burn_cell(&self, x: u32, z: u32) -> bool {
        self.quick_burn_cell_impl(x, z)
    }
    /// Forwards to [`Self::ignite_cell_radius_impl`].
    fn ignite_cell_radius(&self, x: u32, z: u32, inner: u32, outer: u32) -> bool {
        self.ignite_cell_radius_impl(x, z, inner, outer)
    }
    fn extinguish(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.extinguish_occ(occ)
    }
    /// Forwards to [`Self::burn_down_fire`].
    fn burn_down(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.burn_down_occ(occ)
    }
    fn set_cause(&self, c: u32) -> i32 {
        self.set_cause_impl(c)
    }
    fn get_cause(&self) -> i32 {
        self.get_cause_impl()
    }
    /// Forwards to [`Self::get_fire_count_in_cell_rect_impl`].
    fn get_fire_count_in_cell_rect(&self, rect: &GridRect<i32>) -> i32 {
        self.get_fire_count_in_cell_rect_impl(rect)
    }
    /// Forwards to [`Self::get_fire_count_impl`].
    fn get_fire_count(&self) -> i32 {
        self.get_fire_count_impl()
    }
}

impl MessageTarget2Interface for DisasterInstanceFire {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

pub const CLSID_DISASTER_MANAGER_FIRE: u32 = 0x69c1_718e;

thread_local! {
    static INSTANCE: RefCell<Option<Weak<DisasterManagerFire>>> = const { RefCell::new(None) };
}

/// The fire disaster manager, built on the base disaster manager and holding its singleton handle.
///
/// The instance pointers its methods get (from `FireInstance`'s `new` plus `AddRef`, and from
/// `GetFireInstance` and the interface lookup) are released by the callers in the original; here they
/// are `Rc`s dropped at the end of the call, and the instance's reference count is not touched (the
/// base's list does not count either, so the instance's release-at-1 shutdown cannot fire from here).
pub struct DisasterManagerFire {
    /// Self handle: `as_isc4_disaster_manager_impl` hand out `this` from `&self` methods no `Rc` reaches.
    pub me: Weak<Self>,
    /// The base disaster manager.
    pub base: DisasterManager,
    /// The singleton handle, which clears the stored instance when dropped.
    pub singleton: SingletonT<DisasterManagerFire>,
}

impl Singleton for DisasterManagerFire {
    fn instance_slot() -> &'static LocalKey<RefCell<Option<Weak<Self>>>> {
        &INSTANCE
    }
}

impl DisasterManagerFire {
    /// The constructor is inlined into the factory.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self { me: me.clone(), base: DisasterManager::new(), singleton: SingletonT::default() })
    }

    /// SingletonT<DisasterManagerFire>`::GetInstance()::spInstance`.
    pub fn get_instance() -> Option<Rc<Self>> {
        INSTANCE.with(|s| s.borrow().as_ref().and_then(std::rc::Weak::upgrade))
    }

    /// Resets the vtables to this class's own, clears the singleton reference, then runs the base class destructor.
    pub fn drop_d2(&self) {
        INSTANCE.with(|s| *s.borrow_mut() = None);
        self.base.drop_d2();
    }

    /// Returns the `DisasterManagerInterface` interface view of this object.
    pub fn as_disaster_manager_impl(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.me.upgrade().map(|r| r as Rc<dyn DisasterManagerInterface>)
    }

    /// Returns None when there are no instances; otherwise returns the first instance's `DisasterInstanceFireInterface` interface.
    pub fn get_fire_instance_impl(&self) -> Option<Rc<dyn DisasterInstanceFireInterface>> {
        let first = self.base.instances.borrow().first().cloned()?;
        first.as_fire_instance()
    }

    /// If instances exist, returns the first one via [`Self::get_fire_instance_impl`].
    /// Otherwise creates a new fire instance, initialises it (which adds it to the instance list), adds a reference, and returns its `DisasterInstanceFireInterface` interface.
    pub fn fire_instance(&self) -> Option<Rc<dyn DisasterInstanceFireInterface>> {
        if !self.base.instances.borrow().is_empty() {
            return self.get_fire_instance_impl();
        }
        let inst = DisasterInstanceFire::new();
        inst.init_impl();
        Some(inst as Rc<dyn DisasterInstanceFireInterface>)
    }

    /// Forwards the cause to the fire instance's set-cause method; returns 0 when there is no instance.
    pub fn set_cause_impl(&self, cause: u32) -> i32 {
        let Some(inst) = self.fire_instance() else { return 0 };
        inst.set_cause(cause)
    }

    /// Returns the cause code of the fire instance, or 0 when there is no fire instance.
    pub fn get_cause_impl(&self) -> i32 {
        let Some(inst) = self.fire_instance() else { return 0 };
        inst.get_cause()
    }

    /// Ignites the given occupant without forcing it. Returns false for a null occupant or when there is no fire instance; otherwise returns true, ignoring the instance's own result.
    pub fn ignite_occupant_impl(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(occ) = occ else { return false };
        let Some(inst) = self.fire_instance() else { return false };
        inst.ignite(Some(occ), false, 0, true);
        true
    }

    /// Ignites the cell through the fire instance and returns true. Returns false when there is no fire instance. The instance's result is ignored.
    pub fn ignite_cell_impl(&self, x: u32, z: u32, chance: bool, force: bool, family: u32) -> bool {
        let Some(inst) = self.fire_instance() else { return false };
        inst.ignite_cell(x, z, chance, force, family);
        true
    }

    /// Extinguishes the cell by the given amount using the existing fire instance, without creating one. Returns false when there is no fire instance.
    pub fn extinguish_cell_impl(&self, x: u32, z: u32, amount: i32) -> bool {
        let Some(inst) = self.get_fire_instance_impl() else { return false };
        inst.extinguish_cell(x, z, amount)
    }

    /// Quick-burns the cell and returns true. Returns false when there is no fire instance. The instance's result is ignored.
    pub fn quick_burn_cell_impl(&self, x: u32, z: u32) -> bool {
        let Some(inst) = self.fire_instance() else { return false };
        inst.quick_burn_cell(x, z);
        true
    }

    /// Ignites cells in the ring between the inner and outer radius around the cell, and returns true. Returns false when there is no fire instance. The instance's result is ignored.
    pub fn ignite_cell_radius_impl(&self, x: u32, z: u32, inner: u32, outer: u32) -> bool {
        let Some(inst) = self.fire_instance() else { return false };
        inst.ignite_cell_radius(x, z, inner, outer);
        true
    }

    /// Attempts to start a disaster. Always returns false.
    pub fn attempt_disaster_start_impl(&self) -> bool {
        false
    }

    /// Attempts to ignite the given cell without a chance roll or forcing, using family 0. Always returns false.
    pub fn attempt_disaster_start_at_impl(&self, x: i32, z: i32) -> bool {
        self.ignite_cell_impl(x.cast_unsigned(), z.cast_unsigned(), false, false, 0);
        false
    }

    /// Accepts standard messages and always reports them as handled.
    pub fn on_standard_message(&self, _msg: &MessageRef) -> bool {
        true
    }

    /// Initialises the base disaster manager, then the fire instance, and returns true.
    pub fn init_impl(&self) -> bool {
        self.base.init();
        let Some(inst) = self.fire_instance() else { return true };
        inst.init();
        true
    }

    /// Shuts down the base disaster manager.
    pub fn shutdown_impl(&self) -> bool {
        self.base.shutdown()
    }

    /// Returns the class identifier 0x69c1718e.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_DISASTER_MANAGER_FIRE
    }
}

impl Object for DisasterManagerFire {
    // Interface lookup and reference counting use the inherited Object defaults, with no extra side effects.
    // The interface faces for this class are generated code.
    framework::interfaces! { DisasterManagerFire {
        dyn DisasterManagerFireInterface,
        dyn framework::message2::MessageTarget2Interface,
        dyn DisasterManagerInterface,
        dyn Object,
    } }
}

impl DisasterManagerInterface for DisasterManagerFire {
    fn as_fire_manager(&self) -> Option<Rc<dyn DisasterManagerFireInterface>> {
        self.me.upgrade().map(|m| m as Rc<dyn DisasterManagerFireInterface>)
    }
    /// Forwards to the `Init` implementation above.
    fn init(&self) -> bool {
        self.init_impl()
    }
    /// Forwards to the `Shutdown` implementation above.
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    /// Returns the class identifier 0x621cda33.
    fn get_id(&self) -> i32 {
        FIRE_DISASTER_ID.cast_signed()
    }
    /// Forwards to the no-argument disaster start.
    fn attempt_disaster_start(&self) -> bool {
        self.attempt_disaster_start_impl()
    }
    /// Forwards to the coordinate-based disaster start.
    fn attempt_disaster_start_at(&self, x: i32, z: i32) -> bool {
        self.attempt_disaster_start_at_impl(x, z)
    }
    framework::delegate! { to self.base;
        /// Inherited from the base disaster manager: adds an instance to its list.
        fn add_instance_to_list(&self, disaster_instance: Option<&Rc<dyn DisasterInstance>>);
        /// Inherited from the base disaster manager: removes an instance from its list and returns the result.
        fn remove_instance_from_list(&self, instance: Option<&Rc<dyn DisasterInstance>>) -> bool;
        /// Inherited from the base disaster manager: returns the number of active instances.
        fn get_active_instance_count(&self) -> i32;
        /// Inherited from the base disaster manager: returns the instances.
        fn get_instances(&self) -> Vec<Rc<dyn DisasterInstance>>;
    }
}

impl DisasterManagerFireInterface for DisasterManagerFire {
    /// Returns this object as the disaster manager interface.
    fn as_disaster_manager(&self) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.as_disaster_manager_impl()
    }
    /// Forwards to the occupant ignition implementation.
    fn ignite_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.ignite_occupant_impl(occ)
    }
    /// Forwards to the cell ignition implementation.
    fn ignite_cell(&self, x: u32, z: u32, chance: bool, force: bool, family: u32) -> bool {
        self.ignite_cell_impl(x, z, chance, force, family)
    }
    /// Forwards to the cell extinguish implementation.
    fn extinguish_cell(&self, x: u32, z: u32, amount: i32) -> bool {
        self.extinguish_cell_impl(x, z, amount)
    }
    /// Forwards to the quick-burn implementation.
    fn quick_burn_cell(&self, x: u32, z: u32) -> bool {
        self.quick_burn_cell_impl(x, z)
    }
    /// Forwards to the radius ignition implementation.
    fn ignite_cell_radius(&self, x: u32, z: u32, inner: u32, outer: u32) -> bool {
        self.ignite_cell_radius_impl(x, z, inner, outer)
    }
    /// Forwards to the cause setter.
    fn set_cause(&self, c: u32) -> i32 {
        self.set_cause_impl(c)
    }
    /// Forwards to the cause getter.
    fn get_cause(&self) -> i32 {
        self.get_cause_impl()
    }
    /// Forwards to the fire-instance lookup.
    fn get_fire_instance(&self) -> Option<Rc<dyn DisasterInstanceFireInterface>> {
        self.get_fire_instance_impl()
    }
}

impl MessageTarget2Interface for DisasterManagerFire {
    /// Message dispatch goes through the base manager's handler, with this class's standard-message handler.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.base.do_message(msg, |m| self.on_standard_message(m))
    }
}

/// The tuning value of a fire stage; stages past the table take its last entry.
fn per_stage(table: &[u32], stage: usize) -> u32 {
    table.get(stage).or_else(|| table.last()).copied().unwrap_or(0)
}

#[cfg(test)]
mod stage_guard_tests {
    #[test]
    fn stages_past_the_table_take_the_last_value() {
        let radius = [0, 3, 5, 7, 9];
        assert_eq!(super::per_stage(&radius, 2), 5);
        assert_eq!(super::per_stage(&radius, 5), 9);
        assert_eq!(super::per_stage(&radius, usize::MAX), 9);
        assert_eq!(super::per_stage(&[], 0), 0);
    }
}

#[cfg(test)]
mod tests_state;
