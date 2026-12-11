//! Module-level setup for the ambience layer: the shared header constants (percentage zero and one hundred, 3D zero and one, the colour table) live in `av_iface::types` and av_scene3d and are used by the whole port.
//! The three statics below start empty: the resource manager and sound system handles are `None`, and the filter map is empty with a max load factor of 1.0.
//! The statics are per-thread (`thread_local!`), like every `Rc` global in the port. Only the game thread touches them.

use av_api::msg::{self, MessageId};
use std::cell::RefCell;
use std::collections::LinkedList;
use std::rc::{Rc, Weak};

use av_iface::*;
use framework::Object;
use framework::libcxx::UnorderedMap;
use sound::freshness::player::FreshPlayerInterface;

/// A freshness player handed out as the bare object of a sound event; it is recorded so the
/// event handler finds the player again from it.
fn player_handle(p: Rc<dyn FreshPlayerInterface>) -> Rc<dyn Object> {
    framework::concrete_slot::publish_role(&p);
    p
}

use crate::audio_group_layer::GroupLayer;
use crate::audio_sound_manager::EaseSound;
use av_api::msg::{Subscriptions, match_msg, subscriptions};
use av_api::prelude::ctx;
use framework::message2::{MessageRef, MessageTarget2Interface, TargetRef};

thread_local! {
    /// Resource manager handle used by the ambience layer; starts as `None`.
    pub static P_RES_MANAGER: RefCell<Option<Rc<dyn av_iface::PersistResourceManagerInterface>>> = const { RefCell::new(None) };
    /// Sound system handle used by the ambience layer; starts as `None`.
    pub static P_SND_SYS: RefCell<Option<Rc<dyn AmbienceSndSys>>> = const { RefCell::new(None) };
    /// Map from filter id to ambience filter; starts empty with a max load factor of 1.0.
    pub static AMBIENCE_FILTER_MAP: RefCell<UnorderedMap<u32, Rc<dyn AmbienceFilter>>> =
        RefCell::new(UnorderedMap::new());
}

/// Puts all of these statics back to their initial state (`None`, `None`, empty map). They start in that state when the thread first touches them.
pub fn global_init() {
    P_RES_MANAGER.with(|p| *p.borrow_mut() = None);
    P_SND_SYS.with(|p| *p.borrow_mut() = None);
    AMBIENCE_FILTER_MAP.with(|m| *m.borrow_mut() = UnorderedMap::new());
}

/// Service ID of the SndSysInterface (`SysServPtr<SndSysInterface, 274757586, 600755104>`).
pub const SID_GZ_SND_SYS: u32 = 600755104;
/// `IID_SndSys`.
pub const IID_IGZ_SND_SYS: u32 = 274757586;
/// `IID_SndEventStd`, asked of every `EventCreate`.
pub const IID_IGZ_SND_EVENT_STD: u32 = 1532115876;
/// Class ID of the freshness player, used when adding freshness scores.
pub const CLSID_FRESH_PLAYER: u32 = 0x3c1cf59e;
pub const IID_IFRESH_PLAYER: u32 = 0xdc1cf595;
/// Sound events this class posts.
pub const EV_FRESHNESS_START: u32 = 0x2a2c0384;
pub const EV_FRESHNESS_STOP: u32 = 0x4a2c0389;
pub const EV_LOOP_STOP: u32 = 0x6a451908;
/// Interface ID of the ambience layer. Querying for it returns the layer itself, alongside the success result 1.
pub const IID_AUDIO_AMBIENCE_LAYER: u32 = 0x4a2835fe;
/// Exemplar resource type of the tuning data. The low half is the type and the high half is its group.
pub const TUNING_TYPE: u32 = 0x6534284a;
pub const TUNING_GROUP: u32 = 0xca25875d;
/// IID the tuning exemplar is asked with (`GetResource`).
pub const IID_TUNING_EXEMPLAR: u32 = 0xa52160f5;
/// Resource type of the freshness scores.
pub const FRESHNESS_SCORE_TYPE: u32 = 0x2026960b;

/// The sound event as this class uses it: `AsMessage2Standard()` then a setter.
pub trait AmbienceSndEvent {
    /// Attaches an unknown interface reference to the event message.
    fn set_igz_unknown(&self, u: Option<Rc<dyn Object>>);
    /// Sets data slot `n` (1 to 3) of the event message to the u32 value `v`.
    fn set_data(&self, n: usize, v: u32);
    /// The `sound` crate's event behind this face, which is what the sound system's post-event takes. `None` for a test double.
    fn snd_event(self: Rc<Self>) -> Option<Rc<sound::gzsound::event::SndEvent>> {
        None
    }
}

/// SndSysInterface as this class uses it.
pub trait AmbienceSndSys {
    /// Calls `event_create` with the id and four data values; `None` = false.
    fn event_create(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> Option<Rc<dyn AmbienceSndEvent>>;
    /// Posts the event (`post_event`). Removing all ambience loops posts even a null event.
    fn post_event(&self, evt: Option<&Rc<dyn AmbienceSndEvent>>) -> bool;
}

impl AmbienceSndEvent for sound::gzsound::event::SndEvent {
    fn set_igz_unknown(&self, u: Option<Rc<dyn Object>>) {
        sound::gzsound::event::SndEvent::set_igz_unknown(self, u);
    }
    fn set_data(&self, n: usize, v: u32) {
        sound::gzsound::event::SndEvent::set_data(self, n - 1, u64::from(v));
    }
    fn snd_event(self: Rc<Self>) -> Option<Rc<sound::gzsound::event::SndEvent>> {
        Some(self)
    }
}

impl AmbienceSndSys for sound::gzsound::sys::SndSys {
    fn event_create(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> Option<Rc<dyn AmbienceSndEvent>> {
        Some(sound::gzsound::sys::SndSys::event_create(self, id, d1, d2, d3, d4) as Rc<dyn AmbienceSndEvent>)
    }
    fn post_event(&self, evt: Option<&Rc<dyn AmbienceSndEvent>>) -> bool {
        let Some(e) = evt.and_then(|e| e.clone().snd_event()) else { return false };
        sound::gzsound::sys::SndSys::post_event(self, e)
    }
}

framework::interface_id!(dyn AmbienceSndSys = IID_IGZ_SND_SYS);

fn snd_sys() -> Rc<dyn AmbienceSndSys> {
    // A null m_pSndSys is a null dereference in the original.
    P_SND_SYS.with(|p| p.borrow().clone()).expect("cSC4AudioAmbienceLayer::m_pSndSys")
}

/// Evaluates the av_lib response curve `c` at input `x` and returns its output value.
pub(crate) fn curve_output(c: &ResponseCurve, x: f32) -> f32 {
    let pts: Vec<::av_lib::response_curve::CurveControlPoint> =
        c.data.iter().map(|d| ::av_lib::response_curve::CurveControlPoint { x: d.x, y: d.y }).collect();
    let mut lc = ::av_lib::response_curve::ResponseCurve::new();
    lc.set_data(&pts);
    lc.get_output_value(x)
}

fn occupant_id(o: &Rc<dyn OccupantInterface>) -> u32 {
    (Rc::as_ptr(o).cast::<()>() as usize).trunc::<u32>()
}

/// Freshness score entry stored as a list node payload.
#[derive(Clone)]
pub struct FreshnessScore {
    pub b0: u8,
    /// Set to 1 when added.
    pub b1: u8,
    pub score: u32,
    pub volume: u32,
    /// The score's key.
    pub key: PersistResourceKey,
    /// The fresh player (an automatically reference-counted object).
    pub player: Option<Rc<dyn FreshPlayerInterface>>,
}

/// Ambience loop entry stored as a list node payload.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AmbienceLoop {
    /// The loop's sound id.
    pub id: u32,
    /// Handle of the playing sound; 0 means not playing.
    pub handle: u32,
    /// Position, starting at zero.
    pub pos: Vector3,
    pub volume: u32,
}

/// One of the three filter groups: the CLSID list read from the tuning, the
/// filters and their count.
/// Group 0 = all must be true, 1 = none may be true, 2 = at least one true.
#[derive(Default)]
pub struct FilterGroup {
    pub ids: Vec<u32>,
    pub filters: Vec<Rc<dyn AmbienceFilter>>,
    pub count: i32,
}

/// The fields of AudioAmbienceLayer (sizeof 0x938), by offset.
pub struct State {
    pub initialized: u8,
    /// Reference count.
    pub ref_count: i32,
    /// Enable.
    pub enabled: u8,
    /// Pause.
    pub paused: u8,
    /// The rectangle passed to `BeginUpdate`.
    pub rect: GridRect<f32>,
    /// Group radii of layer 1 and 2.
    pub radius: f32,
    pub radius2: f32,
    /// Group layers (occupants, cells, intersection).
    pub layer1: Option<Rc<GroupLayer>>,
    pub layer2: Option<Rc<GroupLayer>>,
    pub layer3: Option<Rc<GroupLayer>>,
    pub layer_mode: i32,
    pub input_mode: u32,
    /// The nine division positions (the output of `GetDistributedGroupPositionsAvg`).
    pub division_positions: [Vector3; 9],
    /// Float input of the response curves.
    pub position_count: u32,
    pub curve_input: f32,
    pub update_vec_a: Vector3,
    pub update_vec_b: Vector3,
    pub average_position: Vector3,
    pub unused_e8: u32,
    /// Freshness volume, freshness parameter, loop volume.
    pub freshness_volume: i32,
    pub freshness_parameter: i32,
    pub loop_volume: i32,
    pub ease: EaseSound,
    /// Occupants, cells.
    pub occupant_count: i32,
    pub cell_count: i32,
    /// The answer to the handle check, and whether it has already been asked.
    pub can_handle_result: u8,
    pub can_handle_asked: u8,
    /// Rejected occupants / cells.
    pub rejected_occupants: i32,
    pub rejected_cells: i32,
    /// Cell, occupant and handle filters added.
    pub cell_filter_count: u32,
    pub occupant_filter_count: u32,
    pub handle_filter_count: u32,
    /// A list of booleans per group (whether the filter passed).
    pub bits: [Vec<bool>; 3],
    pub freshness: LinkedList<FreshnessScore>,
    pub loops: LinkedList<AmbienceLoop>,
    pub name: EngineString,
    pub unused_1f8: u32,
    pub curve1: ResponseCurve,
    pub curve2: ResponseCurve,
    pub curve3: ResponseCurve,
    pub loop_id: u32,
    /// Freshness score (group, instance) pairs.
    pub freshness_ids: Vec<u32>,
    pub byte_280: u8,
    pub byte_281: u8,
    pub unused_284: u32,
    pub freshness_scale: u32,
    pub value_28c: u32,
    pub score_master_volume: u32,
    pub tuning_id: i32,
    pub layer_id: u32,
    pub weight_limit: f32,
    pub render_property: i32,
    pub groups: [FilterGroup; 3],
}

impl State {
    fn zeroed() -> Self {
        State {
            initialized: 0,
            ref_count: 0,
            enabled: 0,
            paused: 0,
            rect: GridRect::default(),
            radius: 0.0,
            radius2: 0.0,
            layer1: None,
            layer2: None,
            layer3: None,
            layer_mode: 0,
            input_mode: 0,
            division_positions: [Vector3::default(); 9],
            position_count: 0,
            curve_input: 0.0,
            update_vec_a: Vector3::default(),
            update_vec_b: Vector3::default(),
            average_position: Vector3::default(),
            unused_e8: 0,
            freshness_volume: 0,
            freshness_parameter: 0,
            loop_volume: 0,
            ease: EaseSound::new(),
            occupant_count: 0,
            cell_count: 0,
            can_handle_result: 0,
            can_handle_asked: 0,
            rejected_occupants: 0,
            rejected_cells: 0,
            cell_filter_count: 0,
            occupant_filter_count: 0,
            handle_filter_count: 0,
            bits: [Vec::new(), Vec::new(), Vec::new()],
            freshness: LinkedList::new(),
            loops: LinkedList::new(),
            name: EngineString::new(),
            unused_1f8: 0,
            curve1: ResponseCurve::new(),
            curve2: ResponseCurve::new(),
            curve3: ResponseCurve::new(),
            loop_id: 0,
            freshness_ids: Vec::new(),
            byte_280: 0,
            byte_281: 0,
            unused_284: 0,
            freshness_scale: 0,
            value_28c: 0,
            score_master_volume: 0,
            tuning_id: 0,
            layer_id: 0,
            weight_limit: 0.0,
            render_property: 0,
            groups: [FilterGroup::default(), FilterGroup::default(), FilterGroup::default()],
        }
    }
}

/// AudioAmbienceLayer.
pub struct AudioAmbienceLayer {
    /// Self handle: `&self` methods hand the object out (service registration, message
    /// targets, callbacks), where no `Rc` reaches them.
    me: Weak<AudioAmbienceLayer>,
    pub s: RefCell<State>,
}

/// Which `IsTrue*` the filter walk asks.
enum Ask<'a> {
    Handle,
    Cell(i32, i32),
    Occupant(&'a Rc<dyn OccupantInterface>),
}

/// The interface lookup and `is_true` check of one filter: `None` when the lookup fails.
fn ask(f: &Rc<dyn AmbienceFilter>, a: &Ask<'_>) -> Option<bool> {
    match a {
        Ask::Handle => f.clone().as_handle_filter().map(|h| h.is_true()),
        Ask::Cell(x, z) => f.clone().as_cell_filter().map(|c| c.is_true_cell(*x, *z)),
        Ask::Occupant(o) => f.clone().as_occupant_filter().map(|c| c.is_true_occupant(Some(*o))),
    }
}

/// Result of the three-group filter walk shared by `CanHandle`, `HandleCell` and `HandleOccupant`.
enum Walk {
    /// A group 0 filter said false or a group 1 filter said true.
    Rejected,
    /// `(passed, all_group2_false)`: `passed` = filters that answered the QI; the second is
    /// `count2 != 0 && i == count2` (no group 2 filter said true).
    Done(i32, bool),
}

impl AudioAmbienceLayer {
    /// Creates a layer with the given `id`. It starts enabled and not paused, both radii are 50.0, the three layer slots are empty, two small counters start at 1 and 5, all vectors are zero, the lists, name and response curves are empty, and the three filter groups are empty.
    /// Fields that are not initialised at creation start at 0 here. The update start, the tuning read and the layer-id setter write them before anything reads them.
    pub fn new(id: u32) -> Rc<Self> {
        let me = Self::blank();
        {
            let mut s = me.s.borrow_mut();
            let z = Vector3::default().x;
            let kz = Vector3 { x: z, y: z, z };
            s.initialized = 0;
            s.ref_count = 0;
            s.enabled = 1;
            s.paused = 0;
            s.radius = 50.0;
            s.radius2 = 50.0;
            s.layer3 = None;
            s.layer2 = None;
            s.layer1 = None;
            s.layer_mode = 1;
            s.input_mode = 5;
            s.division_positions = [kz; 9];
            s.position_count = 0;
            s.curve_input = 0.0;
            s.update_vec_a = kz;
            s.update_vec_b = kz;
            s.average_position = kz;
            s.unused_e8 = 0;
            s.ease = EaseSound::new();
            s.occupant_count = 0;
            s.cell_count = 0;
            s.can_handle_result = 0;
            s.can_handle_asked = 0;
            s.cell_filter_count = 0;
            s.occupant_filter_count = 0;
            s.handle_filter_count = 0;
            s.bits = [Vec::new(), Vec::new(), Vec::new()];
            s.freshness = LinkedList::new();
            s.loops = LinkedList::new();
            s.name = EngineString::new();
            s.unused_1f8 = 0;
            s.curve1 = ResponseCurve::new();
            s.curve2 = ResponseCurve::new();
            s.curve3 = ResponseCurve::new();
            s.loop_id = 0;
            s.unused_284 = 0;
            s.freshness_scale = 0;
            s.value_28c = 0;
            s.freshness_ids = Vec::new();
            s.byte_280 = 0;
            s.byte_281 = 0;
            s.tuning_id = id.cast_signed();
            s.groups = [FilterGroup::default(), FilterGroup::default(), FilterGroup::default()];
        }
        me
    }

    /// Returns a borrow of the layer's name.
    pub fn get_name(&self) -> std::cell::Ref<'_, EngineString> {
        std::cell::Ref::map(self.s.borrow(), |s| &s.name)
    }

    /// Sets the layer's name to a copy of `name`, lowercased.
    pub fn set_name(&self, name: &EngineString) {
        let mut s = self.s.borrow_mut();
        s.name.copy_from(name);
        s.name.make_lower();
    }

    /// Stores the layer id.
    pub fn set_layer_id(&self, id: u32) {
        self.s.borrow_mut().layer_id = id;
    }

    /// Returns the layer id.
    pub fn get_layer_id(&self) -> u32 {
        self.s.borrow().layer_id
    }

    /// Copies the stored average position into `p`.
    pub fn get_average_position(&self, p: &mut Vector3) {
        *p = self.s.borrow().average_position;
    }

    /// This layer never claims occupants; always returns false.
    pub fn can_handle_occupant(&self, _occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        false
    }

    /// Every field zero/empty (not a function of the original: the base the ctor of R8-O0-13b
    /// fills, and what the tests start from).
    pub fn blank() -> Rc<Self> {
        Rc::new_cyclic(|me| AudioAmbienceLayer { me: me.clone(), s: RefCell::new(State::zeroed()) })
    }

    /// The owning `Rc` (the MessageTarget2Interface pointer `this` the original hands to `AddNotification`).
    pub fn rc(&self) -> Option<Rc<Self>> {
        self.me.upgrade()
    }

    /// Fetches the resource manager from the shared service locator; returns false if it is missing.
    /// Then fetches the sound system service. Returns false if the framework or the service is missing, leaving the sound system handle unchanged.
    pub fn static_init() -> bool {
        let rm = ctx().try_rm();
        P_RES_MANAGER.with(|p| {
            let same = match (&*p.borrow(), &rm) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            if !same {
                *p.borrow_mut() = rm.clone();
            }
        });
        if rm.is_none() {
            return false;
        }
        let Some(ss) = crate::services::snd_sys::<dyn AmbienceSndSys>() else { return false };
        P_SND_SYS.with(|p| *p.borrow_mut() = Some(ss));
        true
    }

    /// Fills in the default tuning values, then overrides them from the exemplar (tuning type, group and id) read through the resource manager. See [`tuning_holder`].
    pub fn read_tuning_values(&self, id: u32) -> bool {
        {
            let mut s = self.s.borrow_mut();
            s.ease.set_delta(100.0, 4000.0);
            s.name = EngineString::from_str(&format!("Noname_0x{id:08x}"));
            s.byte_280 = 0x1f;
            s.byte_281 = 0x1f;
            s.freshness_scale = 0x400;
            s.value_28c = 0x400;
            s.radius = 50.0;
            s.radius2 = 50.0;
            s.score_master_volume = 100;
            s.layer_mode = 1;
            s.input_mode = 5;
            s.weight_limit = 1.0;
            // Reads integer property 19 from the render properties.
            s.render_property = ctx().render_properties().int_value(19);
            let p = |x: f32, y: f32| GridPoint { x, y };
            s.curve1.set_response_curve_data(&[p(0.0, 100.0), p(20.0, 100.0)]);
            s.curve2.set_response_curve_data(&[p(0.0, 0.0), p(20.0, 1024.0)]);
            s.curve3.set_response_curve_data(&[p(0.0, 1024.0), p(20.0, 1024.0)]);
        }
        let key = PersistResourceKey { type_id: TUNING_TYPE, group_id: TUNING_GROUP, instance_id: id };
        let Some(holder) = tuning_holder(&key) else {
            // "Error ... Failed to get resource (%08x)": built and dropped.
            return false;
        };
        let h = holder.as_ref();
        let mut s = self.s.borrow_mut();
        let s = &mut *s;
        s.name = EngineString::new();
        prop_string(h, 0x20, &mut s.name);
        s.freshness_ids.clear();
        prop_vec_u32(h, 0xea3fbdd7, &mut s.freshness_ids);
        s.groups[0].ids.clear();
        prop_vec_u32(h, 0x2a3fbde1, &mut s.groups[0].ids);
        s.groups[1].ids.clear();
        prop_vec_u32(h, 0x2a3fbde5, &mut s.groups[1].ids);
        s.groups[2].ids.clear();
        prop_vec_u32(h, 0x0a410ba0, &mut s.groups[2].ids);
        s.loop_id = 0;
        prop_u32(h, 0x6a3fbdda, &mut s.loop_id);
        s.byte_280 = 0;
        prop_u8(h, 0x0a25896b, &mut s.byte_280);
        s.byte_281 = 0;
        prop_u8(h, 0xaa3fbdde, &mut s.byte_281);
        prop_u32(h, 0xea3fc42a, &mut s.value_28c);
        prop_u32(h, 0xaa3fc48e, &mut s.freshness_scale);
        prop_u32(h, 0x6a3fc4c7, &mut s.score_master_volume);
        let mut mode = s.layer_mode.cast_unsigned();
        prop_u32(h, 0x8a552758, &mut mode);
        s.layer_mode = mode.cast_signed();
        prop_u32(h, 0x8a70b1a2, &mut s.input_mode);
        prop_f32(h, 0x8a3fc5dd, &mut s.weight_limit);
        s.curve1.set_response_curve_data_from_key(&key, 0xca4132e9);
        s.curve2.set_response_curve_data_from_key(&key, 0x6a4132f3);
        s.curve3.set_response_curve_data_from_key(&key, 0x6a4132f6);
        prop_f32(h, 0x0a4168e1, &mut s.radius);
        s.radius2 = s.radius;
        prop_f32(h, 0x0a56212a, &mut s.radius2);
        let mut pos_delta: u32 = 100;
        let mut vol_delta: u32 = 4000;
        prop_u32(h, 0x8aa039b7, &mut pos_delta);
        prop_u32(h, 0x4aa03db1, &mut vol_delta);
        s.ease.set_delta(pos_delta.to_f32_lossy(), vol_delta.to_f32_lossy());
        true
    }

    /// Mode 1 makes layer 2 the same as layer 1 and returns layer 1's init result. If a different layer 2 was already present, it is released first and the low byte of its remaining count is returned instead.
    pub fn create_layers(&self) -> bool {
        let mut s = self.s.borrow_mut();
        let l1 = GroupLayer::new(s.radius);
        s.layer1 = Some(l1.clone());
        let init_result = l1.init();
        if s.layer_mode == 1 {
            let old = s.layer2.replace(l1.clone());
            return match old {
                Some(o) if !Rc::ptr_eq(&o, &l1) => {
                    // Release's return value: the count left after dropping this reference.
                    let left = Rc::strong_count(&o) - 1;
                    drop(o);
                    (left.trunc::<u8>()) != 0
                }
                _ => init_result,
            };
        }
        let l2 = GroupLayer::new(s.radius2);
        s.layer2 = Some(l2.clone());
        l2.init();
        let r = if s.layer_mode == 2 { s.radius2 } else { s.radius };
        let l3 = GroupLayer::new(r);
        s.layer3 = Some(l3.clone());
        l3.init()
    }

    /// Removes the layers. Layer 2 is left in place when it is the same object as layer 1, in which case only layer 1 is shut down.
    pub fn remove_layers(&self) {
        let mut s = self.s.borrow_mut();
        if let Some(l3) = s.layer3.clone() {
            l3.shutdown();
            s.layer3 = None;
        }
        if let Some(l2) = s.layer2.clone() {
            let same = s.layer1.as_ref().is_some_and(|l1| Rc::ptr_eq(l1, &l2));
            if !same {
                l2.shutdown();
                s.layer2 = None;
            }
        }
        if let Some(l1) = s.layer1.clone() {
            l1.shutdown();
            s.layer1 = None;
        }
    }

    /// Releases the filters in each vector from last to first, without shutting them down, then empties the vectors.
    pub fn remove_all_filters(&self) {
        let mut s = self.s.borrow_mut();
        for g in &mut s.groups {
            while let Some(f) = g.filters.pop() {
                drop(f);
            }
            g.count = 0;
        }
    }

    /// For each freshness score, sends the stop event (`0x4a2c0389`) carrying its player, then removes the entry.
    pub fn remove_all_freshness_scores(&self) -> bool {
        loop {
            let Some(node) = self.s.borrow_mut().freshness.pop_front() else { break };
            let ss = snd_sys();
            if let Some(e) = ss.event_create(EV_FRESHNESS_STOP, 0, 0, 0, 0) {
                e.set_igz_unknown(node.player.clone().map(player_handle));
                ss.post_event(Some(&e));
            }
            drop(node);
        }
        true
    }

    /// A loop with a handle gets the stop event (`0x6a451908`) for that handle. The result of creating the event is not checked; the post goes ahead even if it is null.
    pub fn remove_all_ambience_loops(&self) -> bool {
        loop {
            let Some(l) = self.s.borrow_mut().loops.pop_front() else { break };
            if l.handle != 0 {
                let ss = snd_sys();
                let e = ss.event_create(EV_LOOP_STOP, l.handle, 0, 0, 0);
                ss.post_event(e.as_ref());
            }
        }
        true
    }

    /// Walks the filter groups for a query. Group 0 sets its bit when the filter answers true and rejects on false. Group 1 sets its bit when the filter answers false and rejects on true. Group 2 counts every filter that answers the query and stops at the first true, setting its bit.
    /// Bit `i` is stored in word `i >> 6` of the bit vector.
    fn walk(&self, a: &Ask<'_>) -> Walk {
        let mut passed = 0i32;
        for gi in 0..2 {
            let mut i = 0i32;
            loop {
                let f = {
                    let s = self.s.borrow();
                    if i >= s.groups[gi].count {
                        break;
                    }
                    s.groups[gi].filters[i.wrap::<usize>()].clone()
                };
                if let Some(t) = ask(&f, a) {
                    if t != (gi == 0) {
                        return Walk::Rejected;
                    }
                    passed += 1;
                    self.s.borrow_mut().bits[gi][i.wrap::<usize>()] = true;
                }
                i += 1;
            }
        }
        let mut i = 0i32;
        let count2 = loop {
            let f = {
                let s = self.s.borrow();
                if i >= s.groups[2].count {
                    break s.groups[2].count;
                }
                s.groups[2].filters[i.wrap::<usize>()].clone()
            };
            if let Some(t) = ask(&f, a) {
                passed += 1;
                if t {
                    let mut s = self.s.borrow_mut();
                    s.bits[2][i.wrap::<usize>()] = true;
                    break s.groups[2].count;
                }
            }
            i += 1;
        };
        Walk::Done(passed, count2 != 0 && i == count2)
    }

    /// Returns false when the preference is off. Otherwise returns the value cached for this update, computed once from the handle filters.
    pub fn can_handle(&self) -> bool {
        let pref = ctx().preferences().bytes()[4];
        if pref == 0 {
            return false;
        }
        {
            let mut s = self.s.borrow_mut();
            if s.can_handle_asked != 0 {
                return s.can_handle_result != 0;
            }
            s.can_handle_asked = 1;
        }
        match self.walk(&Ask::Handle) {
            Walk::Rejected | Walk::Done(0, _) => false,
            Walk::Done(_, true) => self.s.borrow().can_handle_result != 0,
            Walk::Done(_, false) => {
                self.s.borrow_mut().can_handle_result = 1;
                true
            }
        }
    }

    /// Runs the cell filters. A rejected cell increments one counter. An accepted cell increments another and is added to layer 2 at the cell centre, with the altitude cached in the last-altitude static. Always returns false.
    pub fn handle_cell(&self, x: i32, z: i32) -> bool {
        if !self.can_handle() {
            return false;
        }
        match self.walk(&Ask::Cell(x, z)) {
            Walk::Rejected => self.s.borrow_mut().rejected_cells += 1,
            Walk::Done(n, all_false) if n != 0 && !all_false => {
                self.s.borrow_mut().cell_count += 1;
                let alt = if THREAD_STATE.with(|tls| tls.s_last_x_cell.get()) == x
                    && THREAD_STATE.with(|tls| tls.s_last_z_cell.get()) == z
                {
                    THREAD_STATE.with(|tls| tls.sf_last_altitude.get())
                } else {
                    let (mut fx, mut fz) =
                        (THREAD_STATE.with(|tls| tls.sf_last_x.get()), THREAD_STATE.with(|tls| tls.sf_last_z.get()));
                    ctx().city().cell_center_to_position(x, z, &mut fx, &mut fz);
                    THREAD_STATE.with(|tls| tls.sf_last_x.set(fx));
                    THREAD_STATE.with(|tls| tls.sf_last_z.set(fz));
                    let a = ctx().terrain().get_altitude(fx, fz);
                    THREAD_STATE.with(|tls| tls.sf_last_altitude.set(a));
                    THREAD_STATE.with(|tls| tls.s_last_x_cell.set(x));
                    THREAD_STATE.with(|tls| tls.s_last_z_cell.set(z));
                    a
                };
                let p = Vector3 {
                    x: THREAD_STATE.with(|tls| tls.sf_last_x.get()),
                    y: alt,
                    z: THREAD_STATE.with(|tls| tls.sf_last_z.get()),
                };
                let l2 = self.s.borrow().layer2.clone().expect("layer 2");
                l2.insert_position(&p, 0.0);
            }
            Walk::Done(..) => {}
        }
        false
    }

    /// Behaves like the cell handler with the occupant filters applied. Rejected occupants count toward the rejected tally, accepted ones toward the accepted tally, and accepted ones go into layer 1 at their position.
    pub fn handle_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let can = self.can_handle();
        let Some(o) = occ else { return false };
        if !can {
            return false;
        }
        match self.walk(&Ask::Occupant(o)) {
            Walk::Rejected => self.s.borrow_mut().rejected_occupants += 1,
            Walk::Done(n, all_false) if n != 0 && !all_false => {
                self.s.borrow_mut().occupant_count += 1;
                let mut p = [0f32; 3];
                o.get_position(&mut p);
                let l1 = self.s.borrow().layer1.clone().expect("layer 1");
                l1.insert_position(&Vector3 { x: p[0], y: p[1], z: p[2] }, 0.0);
            }
            Walk::Done(..) => {}
        }
        false
    }

    pub fn insert_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(o) = occ else { return false };
        let mut p = [0f32; 3];
        o.get_position(&mut p);
        let l1 = self.s.borrow().layer1.clone().expect("layer 1");
        if !l1.insert_instance(occupant_id(o), &Vector3 { x: p[0], y: p[1], z: p[2] }, 0.0) {
            return false;
        }
        self.s.borrow_mut().occupant_count += 1;
        true
    }

    /// Updates the occupant's instance using its radius. Returns true for any non-null occupant.
    pub fn move_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(o) = occ else { return false };
        let mut p = [0f32; 3];
        o.get_position(&mut p);
        let (l1, r) = {
            let s = self.s.borrow();
            (s.layer1.clone().expect("layer 1"), s.radius)
        };
        l1.update_instance(occupant_id(o), &Vector3 { x: p[0], y: p[1], z: p[2] }, r);
        true
    }

    pub fn remove_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let Some(o) = occ else { return false };
        let l1 = self.s.borrow().layer1.clone().expect("layer 1");
        if !l1.remove_instance(occupant_id(o)) {
            return false;
        }
        self.s.borrow_mut().occupant_count -= 1;
        true
    }

    pub fn begin_update(&self, rect: &GridRect<f32>) {
        let (l1, l2) = {
            let mut s = self.s.borrow_mut();
            s.rect = *rect;
            (s.layer1.clone(), s.layer2.clone())
        };
        if let Some(l1) = &l1 {
            l1.clear(true);
        }
        if let Some(l2) = &l2
            && !l1.as_ref().is_some_and(|l1| Rc::ptr_eq(l1, l2))
        {
            l2.clear(true);
        }
        let mut s = self.s.borrow_mut();
        let s = &mut *s;
        s.rejected_occupants = 0;
        s.rejected_cells = 0;
        s.occupant_count = 0;
        s.cell_count = 0;
        s.can_handle_result = 0;
        s.can_handle_asked = 0;
        for g in 0..3 {
            for i in 0..s.groups[g].count.max(0).wrap::<usize>() {
                s.bits[g][i] = false;
            }
        }
    }

    /// Returns up to nine positions, copying them all when there are nine or fewer. With more, it takes the first position of each cell of a 3x3 grid over the update rect.
    pub fn get_equally_distributed_positions(
        &self,
        list: &LinkedList<Vector3>,
        n: i32,
        out: &mut [Vector3],
        count: &mut i32,
    ) {
        if (n.cast_unsigned()) <= 9 {
            *count = 0;
            for p in list {
                out[(*count).wrap::<usize>()] = *p;
                *count += 1;
            }
            return;
        }
        let mut grid = [0i32; 9];
        let r = self.s.borrow().rect;
        *count = 0;
        let rows = cvttss2si((r.y2 - r.y1) / 3.0f32);
        let w = cvttss2si((r.x2 - r.x1) / 3.0f32).to_f32_lossy();
        let h = rows.to_f32_lossy();
        for p in list {
            let mut cx = cvttss2si((p.x - r.x1) / w);
            let mut cz = cvttss2si((p.z - r.y1) / h);
            if cx < 0 {
                cx = 0;
            }
            if cz < 0 {
                cz = 0;
            }
            if cx >= 3 {
                cx = 2;
            }
            if cz >= 3 {
                cz = 2;
            }
            let k = (cz * 3 + cx).wrap::<usize>();
            let was = grid[k];
            grid[k] += 1;
            if was == 0 {
                out[(*count).wrap::<usize>()] = *p;
                *count += 1;
            }
        }
    }

    pub fn end_update(&self) {
        let (l1, l2) = {
            let s = self.s.borrow();
            (s.layer1.clone(), s.layer2.clone())
        };
        if let Some(l1) = &l1 {
            l1.clear_empty_groups();
        }
        if let Some(l2) = &l2
            && !l1.as_ref().is_some_and(|l1| Rc::ptr_eq(l1, l2))
        {
            l2.clear_empty_groups();
        }
    }

    /// Reads the stored u32 list as (group, instance) pairs, where the pair count is the byte size divided by 8, and adds each with type 0x2026960b. A 'Failed to load freshness score' message is built and discarded.
    pub fn load_freshness_score(&self) {
        let mut k = 0usize;
        loop {
            let key = {
                let s = self.s.borrow();
                let n = ((s.freshness_ids.len() * 4) >> 3).trunc::<i32>();
                if k.trunc::<i32>() >= n {
                    return;
                }
                PersistResourceKey {
                    type_id: FRESHNESS_SCORE_TYPE,
                    group_id: s.freshness_ids[2 * k],
                    instance_id: s.freshness_ids[2 * k + 1],
                }
            };
            self.add_freshness_score(&key);
            k += 1;
        }
    }

    /// Creates a new freshness player and posts the start event (0x2a2c0384) with it and the key in Data1..3, then adds the score node.
    pub fn add_freshness_score(&self, key: &PersistResourceKey) -> bool {
        if self.s.borrow().freshness.iter().any(|f| f.key == *key) {
            return false;
        }
        let player = sound::com::get_class_object(CLSID_FRESH_PLAYER, IID_IFRESH_PLAYER)
            .and_then(sound::freshness::as_ifresh_player);
        let Some(player) = player else { return false };
        let ss = snd_sys();
        let Some(e) = ss.event_create(EV_FRESHNESS_START, 0, 0, 0, 0) else { return false };
        e.set_igz_unknown(Some(player_handle(player.clone())));
        e.set_data(1, key.type_id);
        e.set_data(2, key.group_id);
        e.set_data(3, key.instance_id);
        ss.post_event(Some(&e));
        self.s.borrow_mut().freshness.push_back(FreshnessScore {
            b0: 0,
            b1: 1,
            score: 0,
            volume: 0,
            key: *key,
            player: Some(player),
        });
        true
    }

    /// The first score with that instance gets the stop event and is removed. Its player is released by dropping its single reference.
    pub fn remove_freshness_score(&self, instance: u32) -> bool {
        let pos = self.s.borrow().freshness.iter().position(|f| f.key.instance_id == instance);
        let Some(pos) = pos else { return false };
        let player = self.s.borrow().freshness.iter().nth(pos).and_then(|f| f.player.clone());
        let ss = snd_sys();
        if let Some(e) = ss.event_create(EV_FRESHNESS_STOP, 0, 0, 0, 0) {
            e.set_igz_unknown(player.map(player_handle));
            ss.post_event(Some(&e));
        }
        let mut s = self.s.borrow_mut();
        let mut tail = s.freshness.split_off(pos);
        tail.pop_front();
        s.freshness.append(&mut tail);
        true
    }

    /// An id of 0 or one already present is refused. Otherwise the loop is appended (`push_back`) with handle 0 and position `k_zero`.
    pub fn add_ambience_loop(&self, id: u32) -> bool {
        if id == 0 {
            return false;
        }
        let mut s = self.s.borrow_mut();
        if s.loops.iter().any(|l| l.id == id) {
            return false;
        }
        s.loops.push_back(AmbienceLoop { id, handle: 0, pos: Vector3::default(), volume: 0 });
        true
    }

    /// Removes the first loop node with that id, without posting a stop event.
    pub fn remove_ambience_loop(&self, id: u32) -> bool {
        let mut s = self.s.borrow_mut();
        let Some(pos) = s.loops.iter().position(|l| l.id == id) else { return false };
        let mut tail = s.loops.split_off(pos);
        tail.pop_front();
        s.loops.append(&mut tail);
        true
    }

    pub fn update_freshness_parameters(&self) {
        let mut s = self.s.borrow_mut();
        if s.enabled == 0 {
            s.freshness_volume = 0;
            s.freshness_parameter = 0;
            return;
        }
        let v = cvttss2si(curve_output(&s.curve2, s.curve_input));
        // Fixed-point scale: multiply by the factor, then shift right by 10 bits.
        s.freshness_volume = ((v.cast_unsigned()).wrapping_mul(s.freshness_scale) >> 10).cast_signed();
        let w = cvttss2si(curve_output(&s.curve1, s.curve_input));
        s.freshness_parameter = w;
        match s.render_property {
            0 => s.freshness_parameter = w / 2,
            1 => s.freshness_parameter = w.wrapping_mul(75) / 100,
            _ => {}
        }
    }

    pub fn update_loop_parameters(&self) {
        let mut s = self.s.borrow_mut();
        s.loop_volume = 0;
        if s.enabled == 0 {
            return;
        }
        let v = s.curve_input;
        s.loop_volume = if v == 0.0 { 0 } else { cvttss2si(curve_output(&s.curve3, v)) };
    }

    /// Shuts down every filter in the filter map, in the map's iteration order, then clears the map. A release that reaches zero only builds a 'Failed to release filter' message and discards it.
    pub fn static_remove_all_filters() {
        let all: Vec<Rc<dyn AmbienceFilter>> =
            AMBIENCE_FILTER_MAP.with(|m| m.borrow().iter().map(|(_, f)| f.clone()).collect());
        for f in &all {
            f.shutdown();
        }
        drop(all);
        AMBIENCE_FILTER_MAP.with(|m| m.borrow_mut().clear());
    }

    /// Finds the filter for CLSID `clsid` in the filter map, or creates, initialises and stores it. It is counted under each interface it answers (cell, occupant, handle) and pushed into group `group` (1..3).
    pub fn add_filter(&self, clsid: u32, group: i32) {
        let found = AMBIENCE_FILTER_MAP.with(|m| m.borrow().get(&clsid).cloned());
        let f = if let Some(f) = found {
            f
        } else {
            let Some(f) = ctx().create::<dyn AmbienceFilter>(clsid) else {
                // "Failed to create class object filter (%08x)": built and dropped.
                return;
            };
            if !f.init() {
                // "Failed to init filter (%08x)".
                return;
            }
            AMBIENCE_FILTER_MAP.with(|m| m.borrow_mut().insert(clsid, f.clone()));
            f
        };
        let cell = f.clone().as_cell_filter().is_some();
        let occ = f.clone().as_occupant_filter().is_some();
        let handle = f.clone().as_handle_filter().is_some();
        let mut s = self.s.borrow_mut();
        if cell {
            s.cell_filter_count += 1;
        }
        if occ {
            s.occupant_filter_count += 1;
        }
        if handle {
            s.handle_filter_count += 1;
        }
        if (1..=3).contains(&group) {
            let g = &mut s.groups[(group - 1).wrap::<usize>()];
            g.filters.push(f);
            g.count += 1;
        }
    }

    /// Stores the flag in the enabled field.
    pub fn enable(&self, b: bool) {
        self.s.borrow_mut().enabled = u8::from(b);
    }
}

/// Sound event posted by the ambience score update, carrying the score's freshness player.
pub const EV_SCORE_START: u32 = 0xea2d827c;
pub const EV_SCORE_PLAY: u32 = 0xea2c0390;
pub const EV_SCORE_STOP: u32 = 0x2a2c0393;
pub const EV_SCORE_VOLUME: u32 = 0x4a3da208;
pub const EV_SCORE_PARAMETER: u32 = 0x0a414c5c;
/// The message Init registers for and `DoMessage` answers (the tuning changed).
pub const MSG_TUNING_CHANGED: u32 = <msg::ExemplarChanged as MessageId>::ID;
/// What Init adds and Shutdown removes (`AddNotification` / RemoveNotification(this, 0xc53d10aa)).
pub const SUBSCRIPTIONS: Subscriptions = subscriptions![msg::ExemplarChanged];

use framework::x86::cvttss2si as cvtt32;

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si64_low32 as cvtt64_low;

/// The loop events of _`UpdateAmbienceLoops`: start, volume, position (the stop is [`EV_LOOP_STOP`]).
pub const LOOP_EV_START: u32 = 0xea45_1903;
pub const LOOP_EV_VOLUME: u32 = 0x4a45_1915;
pub const LOOP_EV_POSITION: u32 = 0xca45_190f;

fn f32_to_u64_low(f: f32) -> u32 {
    const TWO63: f32 = 9.223372e18;
    let cvt = |x: f32| -> i64 { if x.is_nan() || x >= TWO63 || x < -TWO63 { i64::MIN } else { x.trunc_sat::<i64>() } };
    let v = if f >= TWO63 { (cvt(f - TWO63).cast_unsigned()) ^ 0x8000_0000_0000_0000 } else { cvt(f).cast_unsigned() };
    v.trunc::<u32>()
}

impl AudioAmbienceLayer {
    /// Resets the three filter counters and the three per-group bit vectors to zero. Then, for each group, it resizes that group's bits to the CLSID count (all false) and adds a filter for each CLSID via `add_filter`.
    pub fn create_filters(&self) {
        {
            let mut s = self.s.borrow_mut();
            s.cell_filter_count = 0;
            s.occupant_filter_count = 0;
            s.handle_filter_count = 0;
            for b in &mut s.bits {
                b.clear();
            }
        }
        for g in 0..3 {
            let ids = self.s.borrow().groups[g].ids.clone();
            let n = ids.len().trunc::<i32>();
            self.s.borrow_mut().bits[g].resize(n.max(0).wrap::<usize>(), false);
            for id in ids {
                self.add_filter(id, g.trunc::<i32>() + 1);
            }
        }
    }

    /// Returns true at once if already initialised. Otherwise it marks the layer initialised, runs static init (returning false if that fails), reads the tuning values, and registers for the tuning message (0xc53d10aa) on the message server, without a null check. It then creates filters and layers, loads freshness scores, adds the ambience loop with the stored id, and returns true.
    pub fn init(&self) -> bool {
        if self.s.borrow().initialized != 0 {
            return true;
        }
        self.s.borrow_mut().initialized = 1;
        let init_count = THREAD_STATE.with(|tls| {
            let c = &tls.n_static_init;
            let v = c.get();
            c.set(v.wrapping_add(1));
            v
        });
        if init_count == 0 && !Self::static_init() {
            return false;
        }
        let id = self.s.borrow().tuning_id.cast_unsigned();
        self.read_tuning_values(id);
        if let (Some(ms2), Some(me)) = (ctx().try_ms2(), self.rc()) {
            SUBSCRIPTIONS.add(&*ms2, &(me as TargetRef));
        }
        self.create_filters();
        self.create_layers();
        self.load_freshness_score();
        let l = self.s.borrow().loop_id;
        self.add_ambience_loop(l);
        true
    }

    /// Removes all static filters, then releases the resource manager and sound system and clears them. Returns true.
    pub fn static_shutdown() -> bool {
        Self::static_remove_all_filters();
        let rm = P_RES_MANAGER.with(|p| p.borrow_mut().take());
        drop(rm);
        let ss = P_SND_SYS.with(|p| p.borrow_mut().take());
        drop(ss);
        true
    }

    /// If initialised, unregisters the tuning message (0xc53d10aa), removes layers, filters, freshness scores and ambience loops. The last layer also runs static shutdown, and the layer is then marked uninitialised. Always returns true.
    pub fn shutdown(&self) -> bool {
        if self.s.borrow().initialized == 0 {
            return true;
        }
        if let (Some(ms2), Some(me)) = (ctx().try_ms2(), self.rc()) {
            SUBSCRIPTIONS.remove(&*ms2, &(me as TargetRef));
        }
        self.remove_layers();
        self.remove_all_filters();
        self.remove_all_freshness_scores();
        self.remove_all_ambience_loops();
        let init_count = THREAD_STATE.with(|tls| {
            let c = &tls.n_static_init;
            let v = c.get().wrapping_sub(1);
            c.set(v);
            v
        });
        if init_count == 0 {
            Self::static_shutdown();
        }
        self.s.borrow_mut().initialized = 0;
        true
    }

    /// Creates `id`, sets the score's player and runs `fill`, then posts it; false when `EventCreate`
    /// fails. (The original keeps the event in one AutoRefCount, released before each create.)
    fn score_event(
        id: u32,
        player: Option<&Rc<dyn FreshPlayerInterface>>,
        fill: impl FnOnce(&Rc<dyn AmbienceSndEvent>),
    ) -> bool {
        let ss = snd_sys();
        let Some(e) = ss.event_create(id, 0, 0, 0, 0) else { return false };
        e.set_igz_unknown(player.cloned().map(|p| p as Rc<dyn Object>));
        fill(&e);
        ss.post_event(Some(&e));
        true
    }

    /// Refreshes the freshness parameters, then handles each freshness score. An idle score that has been added, with non-zero volume and parameter, is started unless the layer is paused. It gets the start event (Data1 is the master volume divided by 100 times the zoom distance at index 4, Data2 is sixteen times that) and the play event (Data1 = layer mode 4), then plays.
    /// A playing score on an active layer gets the division positions and is enabled (except in mode 4). It also gets volume and parameter events when they changed. Otherwise it gets the stop event. If creating that event fails, processing falls into the active branch.
    pub fn update_ambience_scores(&self) {
        self.update_freshness_parameters();
        self.update_ambience_scores_after_parameters();
    }

    /// The score update that follows the freshness refresh. A position count above 9 would read past the nine division positions, so it panics here.
    pub fn update_ambience_scores_after_parameters(&self) {
        let n = self.s.borrow().freshness.len();
        for i in 0..n {
            let (ff0, ff4, paused, f290, mode, fbc, pos) = {
                let s = self.s.borrow();
                (
                    s.freshness_volume,
                    s.freshness_parameter,
                    s.paused,
                    s.score_master_volume,
                    s.layer_mode,
                    s.position_count,
                    s.division_positions,
                )
            };
            let (b0, b1, player) = {
                let s = self.s.borrow();
                let score_entry = s.freshness.iter().nth(i).expect("score");
                (score_entry.b0, score_entry.b1, score_entry.player.clone())
            };
            let with_score = |f: &mut dyn FnMut(&mut FreshnessScore)| {
                let mut s = self.s.borrow_mut();
                f(s.freshness.iter_mut().nth(i).expect("score"));
            };
            let get = || {
                let s = self.s.borrow();
                let score_entry = s.freshness.iter().nth(i).expect("score");
                (score_entry.b0, score_entry.score, score_entry.volume)
            };
            let mut active = ff0 != 0 && ff4 != 0;
            if active {
                if b0 == 0 && b1 != 0 && paused == 0 {
                    with_score(&mut |score_entry| {
                        score_entry.score = 0;
                        score_entry.volume = 0;
                    });
                    Self::score_event(EV_SCORE_START, player.as_ref(), |e| {
                        let z = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.af_zoom_distances))[4];
                        let volume = f290.to_f32_lossy() / 100.0f32 * z;
                        e.set_data(1, f32_to_u64_low(volume));
                        let scaled_level = volume * 16.0f32;
                        e.set_data(2, f32_to_u64_low(scaled_level));
                    });
                    if Self::score_event(EV_SCORE_PLAY, player.as_ref(), |e| e.set_data(1, u32::from(mode == 4))) {
                        with_score(&mut |score_entry| score_entry.b0 = 1);
                    }
                }
                active = paused == 0;
            }
            if !active {
                // L10040d6ef
                if get().0 != 0 {
                    if Self::score_event(EV_SCORE_STOP, player.as_ref(), |_| {}) {
                        with_score(&mut |score_entry| score_entry.b0 = 0);
                        continue;
                    }
                    // EventCreate failed: the original goes on at L10040d77b.
                } else {
                    continue;
                }
            }
            // L10040d77b
            if get().0 == 0 {
                continue;
            }
            if mode != 4 {
                let p = player.as_ref().expect("cFreshPlayer (null dereference in the original)");
                let mut sum: u32 = 0;
                if (fbc.cast_signed()) > 0 {
                    loop {
                        let (weight, avg) = (sum / 3, sum % 3);
                        let q = pos[sum as usize];
                        p.set_division_3d_position(avg, weight, cvtt32(q.x), cvtt32(q.y), cvtt32(q.z));
                        p.set_division_enabled(avg, weight, true);
                        sum += 1;
                        if (sum.cast_signed()) >= fbc.cast_signed() {
                            break;
                        }
                    }
                    if sum > 8 {
                        sum = 9;
                    }
                }
                while sum < 9 {
                    p.set_division_enabled(sum % 3, sum / 3, false);
                    sum += 1;
                }
            }
            if get().2 != ff0.cast_unsigned() {
                with_score(&mut |score_entry| score_entry.volume = ff0.cast_unsigned());
                if get().0 != 0 {
                    let v = get().2;
                    Self::score_event(EV_SCORE_VOLUME, player.as_ref(), |e| e.set_data(1, v));
                }
            }
            if get().1 != ff4.cast_unsigned() {
                if get().0 != 0 {
                    Self::score_event(EV_SCORE_PARAMETER, player.as_ref(), |e| e.set_data(1, ff4.cast_unsigned()));
                }
                with_score(&mut |score_entry| score_entry.score = ff4.cast_unsigned());
            }
        }
    }

    /// Sets the score master volume to `v`, then updates the ambience scores.
    pub fn set_score_master_volume(&self, v: u32) {
        self.s.borrow_mut().score_master_volume = v;
        self.update_ambience_scores();
    }

    /// Handles the tuning message (0xc53d10aa): re-reads the tuning values, rebuilds the filters and layers, and toggles the enabled state twice, each toggle reading the current flag afresh. Returns true.
    pub fn handle_tuning_changed(&self) -> bool {
        let id = self.s.borrow().tuning_id.cast_unsigned();
        self.read_tuning_values(id);
        self.remove_all_filters();
        self.create_filters();
        self.remove_layers();
        self.create_layers();
        let e = self.s.borrow().enabled == 0;
        self.enable(e);
        let e = self.s.borrow().enabled == 0;
        self.enable(e);
        true
    }

    /// Stores the paused flag, then updates the ambience scores and the ambience loops with the largest time value (0x7fffffff).
    pub fn pause(&self, b: bool) {
        self.s.borrow_mut().paused = u8::from(b);
        self.update_ambience_scores();
        self.update_ambience_loops(0x7fff_ffff);
    }

    /// Refreshes the loop parameters, then processes each ambience loop. With no loop volume, a playing loop gets the stop event and its handle is cleared. With volume, a silent loop restarts: its ease is snapped to its target, its volume, position and one other stored value are zeroed, it takes a new instance id, and it gets the start event with Data4 = the volume.
    /// Then the ease moves toward its target, and the volume moves as well, both read back into the target and loop volume. A changed volume, and a position that moved 0.0001 or more on any axis, are sent to a playing loop. Finally the ease is updated with ms. Each event is released before the next is created, and the last one at the end.
    pub fn update_ambience_loops(&self, ms: u32) {
        self.update_loop_parameters();
        let n = self.s.borrow().loops.len();
        for k in 0..n {
            let lp = |s: &State| *s.loops.iter().nth(k).expect("loop node");
            let set = |f: &dyn Fn(&mut AmbienceLoop)| {
                let mut s = self.s.borrow_mut();
                f(s.loops.iter_mut().nth(k).expect("loop node"));
            };
            let mut l56: Option<Rc<dyn AmbienceSndEvent>> = None;
            let stop = if self.s.borrow().loop_volume == 0 {
                true
            } else {
                if lp(&self.s.borrow()).handle == 0 {
                    let v = {
                        let mut s = self.s.borrow_mut();
                        let p = s.average_position;
                        s.ease.set_position(&p, true);
                        let v = s.loop_volume;
                        s.ease.set_volume(v, true);
                        v
                    };
                    set(&|l| {
                        l.pos = Vector3::default();
                        l.volume = 0;
                    });
                    // The instance id comes from the static generator; the sound manager is not consulted.
                    let instance_id = crate::audio_sound_manager::AudioSoundManager::generate_new_instance_id();
                    set(&|l| l.handle = instance_id);
                    let id = lp(&self.s.borrow()).id;
                    drop(l56.take()); // the previous event goes before the new one is created
                    let ss = snd_sys();
                    l56 = ss.event_create(LOOP_EV_START, id, instance_id, 1, v.cast_unsigned());
                    ss.post_event(l56.as_ref());
                }
                self.s.borrow().loop_volume == 0
            };
            if stop {
                let h = lp(&self.s.borrow()).handle;
                if h != 0 {
                    drop(l56.take()); // the previous event goes before the new one is created
                    let ss = snd_sys();
                    l56 = ss.event_create(EV_LOOP_STOP, h, 0, 0, 0);
                    ss.post_event(l56.as_ref());
                    set(&|l| l.handle = 0);
                }
            }
            let ease_volume = {
                let mut s = self.s.borrow_mut();
                let p = s.average_position;
                s.ease.set_position(&p, false);
                let mut q = Vector3::default();
                s.ease.get_position(&mut q);
                s.average_position = q;
                let v = s.loop_volume;
                s.ease.set_volume(v, false);
                let ease_volume = s.ease.get_volume();
                s.loop_volume = ease_volume;
                ease_volume
            };
            if lp(&self.s.borrow()).volume != ease_volume.cast_unsigned() {
                set(&|l| l.volume = ease_volume.cast_unsigned());
                let h = lp(&self.s.borrow()).handle;
                if h != 0 {
                    drop(l56.take()); // the previous event goes before the new one is created
                    let ss = snd_sys();
                    l56 = ss.event_create(LOOP_EV_VOLUME, h, ease_volume.cast_unsigned(), 0, 0);
                    ss.post_event(l56.as_ref());
                }
            }
            let (pos, fdc) = {
                let s = self.s.borrow();
                (lp(&s).pos, s.average_position)
            };
            let moved = !((pos.x - fdc.x).abs() < 0.0001f32)
                || !((pos.y - fdc.y).abs() < 0.0001f32)
                || !((pos.z - fdc.z).abs() < 0.0001f32);
            if moved {
                let h = lp(&self.s.borrow()).handle;
                if h != 0 {
                    drop(l56.take()); // the previous event goes before the new one is created
                    let ss = snd_sys();
                    l56 = ss.event_create(LOOP_EV_POSITION, h, cvtt64_low(fdc.x), cvtt64_low(fdc.y), cvtt64_low(fdc.z));
                    ss.post_event(l56.as_ref());
                    set(&|l| l.pos = fdc);
                }
            }
            drop(l56);
        }
        self.s.borrow_mut().ease.update(ms.to_f32_lossy());
    }

    /// Stores the two input vectors. Then, if the layer can handle the request, it gathers positions for its group: mode 1 uses occupants, and modes 2 and 3 use their intersection, with the count first set to 9. The curve input is then chosen by the input mode: 1 the count, 2 residential population, 3 the largest float, 4 zoom, 5 count divided by the count field, 6 industrial population.
    /// With positions, the nine division positions are computed, and their average is weighted by w = |cos| / (limit − |cos|). Here cos is the cosine between each position's direction from the second vector and the direction from the second vector to the first, and the limit is a stored value. With no positions the average is zero. Then the score and loop updates run with ms. A flag set early on is overwritten by the handle check, so it has no effect.
    pub fn update(&self, elapsed: u32, p3: &mut Vector3, p4: &mut Vector3) {
        {
            let mut s = self.s.borrow_mut();
            s.update_vec_a = *p3;
            s.update_vec_b = *p4;
            for g in 0..2 {
                for bit_idx in 0..s.groups[g].count.max(0).wrap::<usize>() {
                    if !s.bits[g][bit_idx] {
                        s.enabled = 0;
                    }
                }
            }
            for div_idx in 0..s.groups[2].count.max(0).wrap::<usize>() {
                if s.bits[2][div_idx] {
                    s.enabled = 1;
                }
            }
        }
        let can_run = self.can_handle();
        self.s.borrow_mut().enabled = u8::from(can_run);
        if can_run {
            let mut l56: Vec<Vector3> = Vec::new();
            let mut count = 0i32;
            let (mode, rect) = {
                let s = self.s.borrow();
                (s.layer_mode, s.rect)
            };
            let layer = |s: &Option<Rc<GroupLayer>>| s.clone().expect("cGroupLayer (null dereference in the original)");
            let mut fbc = 9i32;
            if (mode.cast_unsigned()).wrapping_sub(2) < 2 {
                let (l1, l2, l3) = {
                    let s = self.s.borrow();
                    (layer(&s.layer1), layer(&s.layer2), layer(&s.layer3))
                };
                l3.intersect(&l1, &l2, mode == 2);
                self.s.borrow_mut().position_count = 9;
                l3.get_positions(&rect, &mut l56, &mut fbc, &mut count, false);
                self.s.borrow_mut().position_count = fbc.cast_unsigned();
            } else if mode == 1 {
                let l1 = layer(&self.s.borrow().layer1);
                self.s.borrow_mut().position_count = 9;
                l1.get_positions(&rect, &mut l56, &mut fbc, &mut count, false);
                self.s.borrow_mut().position_count = fbc.cast_unsigned();
            }
            let f4c = self.s.borrow().input_mode;
            let curve_input = match f4c {
                1 => Some(count.to_f32_lossy()),
                2 => Some(match ctx().try_residential_sim() {
                    None => 0.0,
                    Some(r) => r.get_population().to_f32_lossy(),
                }),
                4 => {
                    let (mut zoom, mut rot) = (0, 0);
                    av_iface::services::ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rot);
                    Some(zoom.to_f32_lossy())
                }
                5 => {
                    let v = self.s.borrow().position_count.cast_signed();
                    Some(if v == 0 { 0.0 } else { count.to_f32_lossy() / v.to_f32_lossy() })
                }
                3 => Some(3.4028235e38f32),
                6 => {
                    let m = crate::audio_sound_manager::sfx::ambience_manager()
                        .expect("SFX::AmbienceManager() (null dereference in the original)");
                    Some(m.get_industrial_population().cast_unsigned().to_f32_lossy())
                }
                _ => None,
            };
            if let Some(curve_input) = curve_input {
                self.s.borrow_mut().curve_input = curve_input;
            }
            let n = self.s.borrow().position_count.cast_signed();
            if n != 0 {
                let list: LinkedList<Vector3> = l56.iter().copied().collect();
                let mut f50 = self.s.borrow().division_positions;
                let mut c = n;
                self.get_equally_distributed_positions(&list, n, &mut f50, &mut c);
                let mut s = self.s.borrow_mut();
                s.division_positions = f50;
                s.position_count = c.cast_unsigned();
                let dir_x = 1.0f32;
                let (mut ax, mut ay, mut az) = (0f32, 0f32, 0f32);
                let mut pos_x = 0f32;
                if c > 0 {
                    let (dir_y, dir_z, weight) = (s.update_vec_b.x, s.update_vec_b.y, s.update_vec_b.z);
                    let (sum_x, dist, len) = (s.update_vec_a.x, s.update_vec_a.y, s.update_vec_a.z);
                    let cos_val = dist - dir_z;
                    let sum_y = len - weight;
                    let sum_z = sum_x - dir_y;
                    let ax_val = sum_z * sum_z;
                    let ay_val = cos_val * cos_val + ax_val;
                    let az_val = sum_y * sum_y + ay_val;
                    let step = dir_x / az_val.sqrt();
                    let pos_idx = cos_val * step;
                    let angle = step * sum_z;
                    let cell_w = step * sum_y;
                    let cell_h = s.weight_limit;
                    let mut cell_x = 0f32;
                    for p in s.division_positions.iter().take(c.wrap::<usize>()) {
                        let cell_y = p.y;
                        let half_w = p.z - weight;
                        let half_h = p.x - dir_y;
                        let ring = cell_y - dir_z;
                        let sample = half_h * half_h;
                        let scale = ring * ring + sample;
                        let offset = half_w * half_w + scale;
                        let total = dir_x / offset.sqrt();
                        let avg_x = ring * total;
                        let avg_y = total * half_h;
                        let avg_z = total * half_w;
                        let limit = avg_x * pos_idx;
                        let mag = avg_z * cell_w;
                        let dot = avg_y * angle + limit;
                        let norm = (dot + mag).abs();
                        let ratio = cell_h - norm;
                        let final_w = 1.0f32 / ratio * norm;
                        ax += p.x * final_w;
                        ay += cell_y * final_w;
                        az += p.z * final_w;
                        cell_x += final_w;
                    }
                    pos_x = cell_x;
                }
                let pos_y = dir_x / pos_x;
                s.average_position = Vector3 { x: ax * pos_y, y: ay * pos_y, z: az * pos_y };
            }
        }
        self.update_ambience_scores();
        self.update_ambience_loops(elapsed);
    }
}

/// Loads the tuning exemplar's property holder: fetches the resource for `key` with type 0xa52160f5 from the resource manager, then views it as a property holder. Returns None when the fetch fails. A missing resource manager panics.
// The outer `None` (fetch failed) and the inner `None` (not a property holder) are different outcomes.
#[allow(clippy::option_option)]
fn tuning_holder(key: &PersistResourceKey) -> Option<Option<Rc<dyn PropertyHolderInterface>>> {
    let rm = P_RES_MANAGER.with(|p| p.borrow().clone()).expect("m_pResManager is null (the original crashes)");
    crate::audio_sound_manager::rm_exemplar_holder(&*rm, key)
}

/// Reads the string value of property `id` from the holder.
fn prop_string(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32, out: &mut EngineString) -> bool {
    ::av_lib::property::PropertyHelp::get_property_value_string(
        &**h.expect("cSCPropertyHelp::GetPropertyValue with a null holder (the original crashes)"),
        id,
        out,
    )
}
/// Reads the list of u32 values of property `id` from the holder.
fn prop_vec_u32(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32, out: &mut Vec<u32>) -> bool {
    ::av_lib::property::PropertyHelp::get_property_value_uint32_array(
        &**h.expect("cSCPropertyHelp::GetPropertyValue with a null holder (the original crashes)"),
        id,
        out,
    )
}
/// Reads the u32 value of property `id` from the holder.
fn prop_u32(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32, out: &mut u32) -> bool {
    ::av_lib::property::PropertyHelp::get_property_value_uint32(
        &**h.expect("cSCPropertyHelp::GetPropertyValue with a null holder (the original crashes)"),
        id,
        out,
    )
}
/// Reads the u8 value of property `id` from the holder.
fn prop_u8(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32, out: &mut u8) -> bool {
    ::av_lib::property::PropertyHelp::get_property_value_uint8(
        &**h.expect("cSCPropertyHelp::GetPropertyValue with a null holder (the original crashes)"),
        id,
        out,
    )
}
/// Reads the f32 value of property `id` from the holder.
fn prop_f32(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32, out: &mut f32) -> bool {
    ::av_lib::property::PropertyHelp::get_property_value_float32(
        &**h.expect("cSCPropertyHelp::GetPropertyValue with a null holder (the original crashes)"),
        id,
        out,
    )
}

impl MessageTarget2Interface for AudioAmbienceLayer {
    /// Routes the tuning message (0xc53d10aa) to the tuning handler. Returns false for any other message type.
    fn do_message(&self, message: &MessageRef) -> bool {
        match_msg!(message {
            msg::ExemplarChanged(_) => self.handle_tuning_changed(),
            _ => false,
        })
    }
}

impl Drop for AudioAmbienceLayer {
    /// Releases the layer's owned state: for groups 2, 1 and 0, the filter list then the CLSID list. It then releases the curves, name, loop list, freshness scores (each releasing its freshness player), per-group bit vectors and the ease. The three held interfaces are released last, each one if present, once per slot even when two slots hold the same object.
    /// Filters are dropped as handles, so any not removed at shutdown are released here rather than leaked.
    fn drop(&mut self) {
        let s = self.s.get_mut();
        for g in s.groups.iter_mut().rev() {
            drop(std::mem::take(&mut g.filters));
            drop(std::mem::take(&mut g.ids));
        }
        drop(std::mem::take(&mut s.freshness_ids));
        drop(std::mem::replace(&mut s.curve3, ResponseCurve::new()));
        drop(std::mem::replace(&mut s.curve2, ResponseCurve::new()));
        drop(std::mem::replace(&mut s.curve1, ResponseCurve::new()));
        drop(std::mem::replace(&mut s.name, EngineString::new()));
        s.loops.clear();
        s.freshness.clear();
        for b in s.bits.iter_mut().rev() {
            drop(std::mem::take(b));
        }
        s.ease = EaseSound::new();
        drop(s.layer3.take());
        drop(s.layer2.take());
        drop(s.layer1.take());
    }
}

impl Object for AudioAmbienceLayer {
    // Interface ids 0x4a2835fe and 1 return this, with an added reference. The layer's own id is not a real interface type. It asks for the concrete face of the class (see the architecture notes on type-safe seams). The reference count is the layer's own.
    framework::interfaces! { AudioAmbienceLayer {
        struct AudioAmbienceLayer,
        dyn Object,
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Increments the reference count.
            framework::refcount::Op::AddRef => {
                let mut s = self.s.borrow_mut();
                s.ref_count += 1;
                s.ref_count.cast_unsigned()
            }
            // Decrements the count while it is at least 2. At 1 or below, this code does not run teardown or free memory; it just returns 0, because the backing memory belongs to the `Rc` and the destructor runs when the last `Rc` is dropped.
            framework::refcount::Op::Release => {
                let mut s = self.s.borrow_mut();
                if s.ref_count >= 2 {
                    s.ref_count -= 1;
                    return s.ref_count.cast_unsigned();
                }
                0
            }
            framework::refcount::Op::Get => self.s.borrow().ref_count.cast_unsigned(),
        }
    }
}

/// The class's own interface ID, `0x4a2835fe`, identifies this concrete type.
impl framework::object::InterfaceId for AudioAmbienceLayer {
    const IID: u32 = IID_AUDIO_AMBIENCE_LAYER;
}
framework::role_slot!(AudioAmbienceLayer);
