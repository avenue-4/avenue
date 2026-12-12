use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::{GridPoint, GridRect, IStream, OStream, OccupantInterface};
use av_win::controls::value_support::{Timer, timer_units};
use framework::string::EngineString;

use crate::automata::{read_bool, write_bool, write_gz_serializable};
use crate::operator::write_rect_i32;

/// The name of the traffic accident controller group, `traffic_accident_2`. The same initialisation also sets this file's copies of the shared header constants (kPercentage*, `k_zero/k_one`, kColorToLuminance, kColor*, kColorARGB8*).
pub const K_TRAFFIC_ACCIDENT_CONTROLLER_GROUP_NAME: &str = "traffic_accident_2";

/// Static initialisation only sets up constants, so there is nothing to do at runtime.
pub fn global_init() {}

/// A traffic effect (the value held by a list node). Names from the uses:
/// a center cell, a radius, the two rects around it, the occupant that carries it, whether the
/// accident controllers were added for that occupant, and the time left (ms; -1 = no limit).
#[derive(Clone, Default)]
pub struct TrafficEffect {
    pub x: i32,
    pub z: i32,
    /// Serialized as an unsigned 32-bit value; the arithmetic is signed.
    pub radius: i32,
    /// The cells within `max(radius - 1, 0)`.
    pub inner: GridRect<i32>,
    /// The cells within `radius`.
    pub outer: GridRect<i32>,
    /// Reference-counted (`Rc`): gains a reference when the effect is copied and releases it when
    /// the effect is dropped.
    pub occupant: Option<Rc<dyn OccupantInterface>>,
    /// The result of adding the controllers for the occupant's group.
    pub controllers_added: bool,
    pub time: u32,
}

impl TrafficEffect {
    /// The center and the two rects, as `CreateAccident`, `CreateEffect` and Update compute them
    /// (`v15 = max(r - 1, 0)`; inner = center -/+ v15, outer = center -/+ r).
    fn set_center(&mut self, x: i32, z: i32) {
        self.x = x;
        self.z = z;
        let r = self.radius;
        let d = r.wrapping_sub(1).max(0);
        self.inner =
            GridRect { x1: x.wrapping_sub(d), y1: z.wrapping_sub(d), x2: d.wrapping_add(x), y2: d.wrapping_add(z) };
        self.outer =
            GridRect { x1: x.wrapping_sub(r), y1: z.wrapping_sub(r), x2: r.wrapping_add(x), y2: r.wrapping_add(z) };
    }

    /// The occupant assignment of the `occupant` pointer: nothing when it is the same object;
    /// else take a reference to the new one (when not null), store it, and release the old one.
    fn set_occupant(&mut self, occupant: Option<&Rc<dyn OccupantInterface>>) {
        let same = match (&self.occupant, occupant) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.occupant = occupant.cloned();
        }
    }
}

/// TrafficEffectManager (sizeof 0x38, no vtable).
pub struct TrafficEffectManager {
    /// A list of traffic effects; its length is the count of effects. The list hands out stable
    /// pointers to its elements (the create calls return them, and stopping an effect looks it up
    /// by address): `Rc` identity here, in list order.
    pub effects: Vec<Rc<RefCell<TrafficEffect>>>,
    /// A timer (milliseconds; never started by this class).
    pub timer: Timer,
    /// The elapsed time of the next Update.
    pub next_update: u32,
    /// The elapsed time of the last Update.
    pub last_update: u32,
}

impl Default for TrafficEffectManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TrafficEffectManager {
    /// Starts with an empty effect list and a timer in milliseconds (unit 4, initialised to 0, 0). Two adjacent fields are zeroed together.
    pub fn new() -> Self {
        Self { effects: Vec::new(), timer: Timer::new(timer_units::MILLISECONDS), next_update: 0, last_update: 0 }
    }

    /// Does not use `self`, so it is an associated function. If the effect's controllers flag is set and it has an occupant, that occupant's controllers are removed from the city's automata controller manager and the flag is cleared. The occupant is then released and cleared. If the flag is set without an occupant, nothing happens. Time left is set to 0. Always returns true. The city and manager are used without checking for null.
    pub fn shutdown_effect(effect: &mut TrafficEffect) -> bool {
        if effect.controllers_added {
            if let Some(occ) = effect.occupant.clone() {
                let mgr =
                    ctx().city().get_automata_controller_manager().expect("cISC4City::GetAutomataControllerManager");
                mgr.remove_controllers(Some(&occ));
                effect.controllers_added = false;
                effect.occupant = None;
            }
        } else {
            effect.occupant = None;
        }
        effect.time = 0;
        true
    }

    /// Shuts down every effect from front to back, then clears the list.
    pub fn shutdown(&mut self) {
        for e in &self.effects {
            Self::shutdown_effect(&mut e.borrow_mut());
        }
        self.effects.clear();
    }

    /// Runs at most once every 500 ms of the timer. The time since the last update is subtracted from every effect (unsigned). An effect with less time left than that is shut down and removed. An effect with an occupant follows it: its position is converted to a city cell, and if the centre cell changes, the two rects are moved to match.
    pub fn update(&mut self) {
        let now = self.timer.get_elapsed_time();
        if now < self.next_update {
            return;
        }
        self.next_update = now.wrapping_add(500);
        if !self.effects.is_empty() {
            let dt = now.wrapping_sub(self.last_update);
            let mut i = 0;
            while i < self.effects.len() {
                let node = self.effects[i].clone();
                let mut e = node.borrow_mut();
                if e.time < dt {
                    Self::shutdown_effect(&mut e);
                    drop(e);
                    self.effects.remove(i);
                    continue;
                }
                e.time -= dt;
                if let Some(occ) = e.occupant.clone() {
                    let mut pos = [0.0f32; 3];
                    occ.get_position(&mut pos);
                    let (mut cx, mut cz) = (0i32, 0i32);
                    ctx().city().position_to_cell(pos[0], pos[2], &mut cx, &mut cz);
                    if e.x != cx || e.z != cz {
                        e.set_center(cx, cz);
                    }
                }
                i += 1;
            }
        }
        self.last_update = now;
    }

    /// Returns bit 0 if the cell lies inside any effect's inner rect, and bit 1 if it lies inside any outer rect (inclusive, signed comparisons).
    pub fn get_populate_flags(&self, x: i32, z: i32) -> i32 {
        let mut flags = 0;
        for e in &self.effects {
            let e = e.borrow();
            if e.inner.x1 <= x && e.inner.y1 <= z && e.inner.x2 >= x {
                flags |= i32::from(e.inner.y2 >= z);
            }
            if e.outer.x1 > x || e.outer.y1 > z || e.outer.x2 < x {
                continue;
            }
            if e.outer.y2 >= z {
                flags |= 2;
            }
        }
        flags
    }

    /// Adds a new zeroed effect with time left set to `time`. The centre is the middle of the occupant's bounding cells (signed division by 2) and the rects come from `radius`. The `traffic_accident_2` controller group is added for the occupant at its position, and the result is stored in the controllers flag. The occupant is kept. Returns the new effect.
    pub fn create_accident(
        &mut self,
        occupant: &Rc<dyn OccupantInterface>,
        radius: i32,
        time: u32,
    ) -> Rc<RefCell<TrafficEffect>> {
        let node = Rc::new(RefCell::new(TrafficEffect::default()));
        self.effects.push(node.clone());
        {
            let mut e = node.borrow_mut();
            e.time = time;
            // The zeroed temporary of the push_back is the rect GetBoundingCityCells fills.
            let mut cells = GridRect::<i32>::default();
            occupant.get_bounding_city_cells(&mut cells);
            let x = cells.x1.wrapping_add(cells.x2) / 2;
            let z = cells.y1.wrapping_add(cells.y2) / 2;
            e.radius = radius;
            e.set_center(x, z);
            let mgr = ctx().city().get_automata_controller_manager().expect("cISC4City::GetAutomataControllerManager");
            let mut pos = [0.0f32; 3];
            occupant.get_position(&mut pos);
            let name = EngineString::from(K_TRAFFIC_ACCIDENT_CONTROLLER_GROUP_NAME);
            e.controllers_added = mgr.add_controllers_from_occupant_group_by_name(&name, Some(occupant), Some(&pos));
            e.set_occupant(Some(occupant));
        }
        node
    }

    /// Adds a new zeroed effect with no time limit (-1), centred at (x, z), with rects from `radius`, the occupant (which may be null), and the controllers flag set to false.
    pub fn create_effect(
        &mut self,
        x: i32,
        z: i32,
        radius: i32,
        occupant: Option<&Rc<dyn OccupantInterface>>,
    ) -> Rc<RefCell<TrafficEffect>> {
        let node = Rc::new(RefCell::new(TrafficEffect::default()));
        self.effects.push(node.clone());
        {
            let mut e = node.borrow_mut();
            e.time = u32::MAX;
            e.radius = radius;
            e.set_center(x, z);
            e.set_occupant(occupant);
            e.controllers_added = false;
        }
        node
    }

    /// Shuts down and removes the effect matching the given reference (by address). Always returns true.
    pub fn stop_effect(&mut self, effect: &Rc<RefCell<TrafficEffect>>) -> bool {
        if let Some(i) = self.effects.iter().position(|e| Rc::ptr_eq(e, effect)) {
            Self::shutdown_effect(&mut self.effects[i].borrow_mut());
            self.effects.remove(i);
        }
        true
    }

    /// Writes version 1 as a u16, then the effect count as a u32. For each effect it writes x and z (i32), radius (u32), the two rects, the occupant (serialised), the controllers flag, and time left (u32). Returns whether the stream has no error.
    pub fn write(&self, os: &dyn OStream) -> bool {
        os.set_uint16(1);
        os.set_uint32(self.effects.len().trunc::<u32>());
        for e in &self.effects {
            let e = e.borrow();
            os.set_sint32(e.x);
            os.set_sint32(e.z);
            os.set_uint32(e.radius.cast_unsigned());
            write_rect_i32(os, &e.inner);
            write_rect_i32(os, &e.outer);
            write_gz_serializable(os, e.occupant.as_ref());
            write_bool(os, e.controllers_added);
            os.set_uint32(e.time);
        }
        !os.get_error()
    }

    /// Reads the version as a u16; any version other than 1 fails. Reads a u32 count, then reads each effect into a zeroed one in the same order as Write, appending it (the list is not cleared first). Returns whether the stream has no error. A failed version read is treated as version 0, which is rejected.
    pub fn read(&mut self, is: &dyn IStream) -> bool {
        let mut version = 0u16;
        is.get_uint16(&mut version);
        if version != 1 {
            return false;
        }
        let mut count = 0u32;
        is.get_uint32(&mut count);
        for _ in 0..count {
            let mut e = TrafficEffect::default();
            is.get_sint32(&mut e.x);
            is.get_sint32(&mut e.z);
            let mut r = 0u32;
            is.get_uint32(&mut r);
            e.radius = r.cast_signed();
            for rect in [&mut e.inner, &mut e.outer] {
                is.get_sint32(&mut rect.x1);
                is.get_sint32(&mut rect.y1);
                is.get_sint32(&mut rect.x2);
                is.get_sint32(&mut rect.y2);
            }
            e.occupant = None;
            e.occupant = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
            read_bool(is, &mut e.controllers_added);
            is.get_uint32(&mut e.time);
            self.effects.push(Rc::new(RefCell::new(e)));
        }
        !is.get_error()
    }

    /// Returns the centre of the last effect in the list (of any kind), or `None` if the list is empty.
    pub fn most_recent_accident_location(&self) -> Option<GridPoint<i32>> {
        let e = self.effects.last()?.borrow();
        Some(GridPoint { x: e.x, y: e.z })
    }
}

// ---------------------------------------------------------------------------------------------
// TrafficAutomataManager (sheet R7-O0-09)
// ---------------------------------------------------------------------------------------------

use std::cell::{Cell, Ref};
use std::rc::Weak;

use av_iface::{
    AutomataControllerManagerInterface, AutomataManager_PopulateLayer, AutomataManagerInterface, AutomatonInterface,
    NetworkOccupantInterface, PathInfoPathType, PersistResourceKey, TrafficNetworkMapInterface,
    TrafficSimulator_NetworkType, TrafficSimulator_TravelType, TrafficSimulatorInterface, Vector3, View3DWinInterface,
    tDispatchLocation,
};

use crate::automata::AutomataTuningParams;

use std::cell::RefMut;
use std::collections::VecDeque;

use av_iface::{
    BuildingOccupantInterface, PathFinder_RouteData, PathFinder_TripDestinationFilter, PathFinder_TripSettings,
    PathFinderInterface, PathInfoInterface, PathInfoPath, TrafficSimulator_TravelTypeFlag,
};
use framework::random::RandomSuper;

/// The eight (dx, dz) neighbour offsets used when populating the crime layer.
pub const K_NEIGHBOR_DELTAS: [(i32, i32); 8] = [(-1, 0), (-1, -1), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1)];

/// Traffic simulator network type for each path type.
pub const K_TRAFFIC_SIM_NETWORK_TYPE: [i32; 4] = [-1, 1, 0, 2];

/// `SL::spView3D`; `IsLayerVisible` and `PopulateVisibleArea` dereference it with no null test.
fn view3d() -> Rc<dyn View3DWinInterface> {
    ctx().view3d()
}

/// Whether a layer is shown at a view level: layers 1–5 and 7–10 at level 1, and layer 6 at level 2. Callers take the level from the current view level.
pub fn layer_visible_for_level(layer: u32, level: i32) -> bool {
    if layer > 10 {
        return false;
    }
    if (0x7beu32 >> layer) & 1 == 0 {
        return layer == 6 && level == 2;
    }
    level == 1
}

/// Spawn-recall parameters as read by the five-argument network-occupant populate: four floats precede the curve. The struct has no fields yet.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpawnRecallValues {
    /// Spawn chance (compared against a uniform random double).
    pub spawn_chance: f32,
    /// Spawn when aps / threshold is under it.
    pub spawn_ratio_limit: f32,
    /// Recall chance.
    pub recall_chance: f32,
    /// Recall when aps / threshold is over it + 1
    pub recall_ratio_margin: f32,
}

/// One layer of the five-argument population pass (the entries of its frame): the layer number, the
/// edge density as a 4 by 4 array of floats, and their sum.
struct LayerDensity {
    layer: u32,
    density: [[f32; 4]; 4],
    sum: f32,
}

/// A layer-update list node: its layer, and the time accumulated for it by the visible-area populate.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayerUpdate {
    pub layer: u32,
    pub elapsed: f32,
}

/// Response automata info records (40 bytes each), held in the manager's vector.
#[derive(Clone)]
pub struct ResponseAutomataInfo {
    /// The automata group.
    pub group: u32,
    /// The target occupant (a reference taken when the response is dispatched, released when the
    /// entry is erased).
    pub occupant: Rc<dyn OccupantInterface>,
    /// Automata still to send.
    pub count: u32,
    /// Spawn on the road (spawning an occupant automaton) instead of dispatching to the occupant.
    pub spawn: bool,
    /// Search radius / spawn argument.
    pub search_radius: u8,
    /// Automaton flags (| 0x2000000).
    pub flags: u32,
    /// Time to the next try (ms, float).
    pub timer: f32,
    /// Failed tries.
    pub retries: u32,
}

// The tile-info and automaton-face traits are defined in av_iface as `TrafficTileInfo` and `TrafficAutomatonOps`. The face is built by [`traffic_ops`].
pub use av_iface::{TrafficAutomatonOps, TrafficNetworkMap_TileInfo, TrafficTileInfo};

/// The AutomataManager part of `this` that this file reads (the base class is ported in
/// automata.rs, R7-O0-10a/b/c): its state and the base slots that are not in AutomataManagerInterface.
pub trait AutomataManagerBase {
    /// The visible area (floats x1, z1, x2, z2).
    fn view_bounds(&self) -> [f32; 4];
    /// The automata, seen as traffic automata (`RecalculateLeaders`).
    fn traffic_automata(&self) -> Vec<Rc<dyn TrafficAutomatonOps>>;
    /// The automata in the list led by `a` (matched by address), in list order: these are the ones leader recalculation re-leads. Only these are wrapped, rather than cloning the list and wrapping every automaton on each removal (see [`TrafficAutomataManager::recalculate_leaders`]).
    fn traffic_automata_led_by(&self, a: &Rc<dyn AutomatonInterface>) -> Vec<Rc<dyn TrafficAutomatonOps>> {
        self.traffic_automata().into_iter().filter(|t| leads(t.leader().as_ref(), a)).collect()
    }
    fn f74(&self) -> bool;
    fn random_uint32_uniform(&self, n: u32) -> u32;
    fn fa85(&self) -> bool;
    /// The default automata group.
    fn default_automata_group(&self) -> u32;
    /// The city's traffic network.
    fn traffic_network(&self) -> Option<Rc<dyn TrafficNetworkMapInterface>>;
    /// The city's automata controller manager.
    fn controller_manager(&self) -> Option<Rc<dyn AutomataControllerManagerInterface>>;
    fn tuning_params(&self) -> Ref<'_, AutomataTuningParams>;
    /// tDispatchLocation for an occupant (`{0, occupant}`), in the type `TranslateDispatchLocation` reads.
    fn occupant_location(&self, occupant: Option<Rc<dyn OccupantInterface>>) -> Box<tDispatchLocation>;
    /// `&*tile` as the `TileInfo` struct.
    fn tile_info<'a>(&self, tile: &'a TrafficNetworkMap_TileInfo) -> &'a dyn TrafficTileInfo {
        tile
    }
    /// (R8-O0-16 from here on)
    fn f20(&self) -> bool;
    /// The random number generator itself (used for random path wildcards and uniform random
    /// integers).
    fn random(&self) -> RefMut<'_, RandomSuper>;
    /// Shared (static) camera-follow pointer.
    fn cam_follow(&self) -> Option<Rc<dyn AutomatonInterface>>;
    /// An automaton as TrafficAutomaton (the original casts the pointer).
    fn as_traffic(&self, a: &Rc<dyn AutomatonInterface>) -> Rc<dyn TrafficAutomatonOps>;
    /// A dispatch location: the occupant when the kind is 0, else none.
    fn location_occupant(&self, loc: &tDispatchLocation) -> Option<Rc<dyn OccupantInterface>>;
    fn base_handle_remove_network_occupant(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool;
    fn base_handle_new_building(&self, b: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool;
    fn base_handle_remove_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool;
    #[allow(clippy::too_many_arguments)]
    fn base_get_random_creation_point(
        &self,
        group: u32,
        center: &Vector3,
        min_r: f32,
        max_r: f32,
        out: &mut Vector3,
        flags: u32,
        out_alt: Option<&mut Vector3>,
    ) -> bool;
    fn base_handle_post_city_init(&self);
    fn base_write(&self, s: &dyn OStream) -> bool;
    /// Looks up the tuning parameters for a network type, inserting a default entry if none exists. Returns its floats and the output of its curve for `curve_input`, as used by the five-argument network-occupant populate.
    fn spawn_recall_params(&self, network: u32, curve_input: f32) -> (SpawnRecallValues, f32);
    /// The automata count (R-O0-02 from here on; `DoAnimationTick` compares it signed).
    fn automata_count(&self) -> i32;
    fn f75(&self) -> bool;
    fn base_do_animation_tick(&self, ticks: u32, dt: f32) -> bool;
    fn base_scan_exemplars(&self) -> bool;
    /// The initialized flag (R-O0-02 redo from here on).
    fn initialized(&self) -> bool;
    fn base_init(&self, this: &dyn AutomataManagerInterface) -> bool;
    fn base_shutdown(&self, this: &dyn AutomataManagerInterface) -> bool;
    fn base_read(&self, this: &dyn AutomataManagerInterface, s: &dyn IStream) -> bool;
    fn base_remove_automaton(
        &self,
        this: &dyn AutomataManagerInterface,
        a: Option<&Rc<dyn AutomatonInterface>>,
        immediate: bool,
    ) -> bool;
}

/// Virtual hooks for the edge density curve, max autos per second, and commotion multiplier. Calls are dispatched dynamically, so a derived manager (such as the pedestrian manager) can override them. Methods making these calls take the most derived object as `self`, since there is no stored back-pointer; a plain manager is its own implementation.
pub trait TrafficManagerVirtuals {
    /// GetEdgeDensityCurve(PopulateLayer): the curve's offset in sTuningParams.
    fn get_edge_density_curve(&self, layer: u32) -> u32;
    /// GetMaxAutosPerSecond(PopulateLayer)
    fn get_max_autos_per_second(&self, layer: u32) -> f32;
    /// GetCommotionMultiplier(NetworkOccupantInterface*, `PopulateLayer`)
    fn get_commotion_multiplier(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, layer: u32) -> f32;
}

/// TrafficAutomataManager (sizeof 0xb90): the members past AutomataManager this file uses.
pub struct TrafficAutomataManager {
    pub(crate) st: RefCell<TrafficAutomataManagerState>,
    /// `this` as AutomataManagerInterface: the `(*this)->slot` calls of the interface slots.
    pub me: Option<Weak<dyn AutomataManagerInterface>>,
    /// The base class part.
    pub base: Rc<dyn AutomataManagerBase>,
    /// The city's traffic simulator (set at init).
    pub traffic_sim: RefCell<Option<Rc<dyn TrafficSimulatorInterface>>>,
    /// A list of layer updates.
    pub layers: RefCell<Vec<LayerUpdate>>,
    /// A list of response automata info records.
    pub responses: RefCell<Vec<ResponseAutomataInfo>>,
    /// The traffic effect manager.
    pub effects: RefCell<TrafficEffectManager>,
}

/// Plain-data state of [`TrafficAutomataManager`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy)]
pub(crate) struct TrafficAutomataManagerState {
    /// The default path type.
    pub default_path_type: u32,
    /// The travel type of layer 1.
    pub default_travel_type: u32,
    /// The current node of `layers` (index).
    pub current_layer: usize,
    /// The next cell of the visible-area population pass (-1 = start over).
    pub cursor: (i32, i32),
    /// A float only the constructor writes (0.0); `PopulateNetworkOccupantForCrimeLayer`
    /// multiplies the crime density by it.
    pub crime_density_scale: f32,
}

impl TrafficAutomataManager {
    /// Reads a value out of the state; the borrow ends before this returns.
    #[inline]
    pub(crate) fn rd<R>(&self, f: impl FnOnce(&TrafficAutomataManagerState) -> R) -> R {
        f(&self.st.borrow())
    }
    /// Stores `default_path_type` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_default_path_type(&self, v: u32) {
        self.st.borrow_mut().default_path_type = v;
    }
    /// Stores `default_travel_type` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_default_travel_type(&self, v: u32) {
        self.st.borrow_mut().default_travel_type = v;
    }
    /// Stores `current_layer` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_current_layer(&self, v: usize) {
        self.st.borrow_mut().current_layer = v;
    }
    /// Stores `cursor` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_cursor(&self, v: (i32, i32)) {
        self.st.borrow_mut().cursor = v;
    }
    /// Stores `crime_density_scale` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_crime_density_scale(&self, v: f32) {
        self.st.borrow_mut().crime_density_scale = v;
    }
}

/// Picks the traffic part of the manager behind an interface pointer. The traffic part is a member of each derived manager (vehicle and pedestrian managers), so this selects the member for the concrete type. Any other manager is a broken invariant, not a pending port; the caller reads it unchecked.
pub fn traffic_part(m: &Rc<dyn av_iface::AutomataManagerInterface>) -> TrafficPart {
    if let Some(v) = crate::vehicle::vehicle_manager_behind(m) {
        return TrafficPart::Vehicle(v);
    }
    if let Some(p) = crate::pedestrian::pedestrian_manager_behind(m) {
        return TrafficPart::Pedestrian(p);
    }
    panic!("static_cast<cSC4TrafficAutomataManager*>: the manager is not a cSC4TrafficAutomataManager");
}

/// The manager [`traffic_part`] found, through its class face (its CLSID), as the
/// TrafficAutomataManager part it derefs to.
pub enum TrafficPart {
    Vehicle(Rc<crate::vehicle::VehicleManager>),
    Pedestrian(Rc<crate::pedestrian::PedestrianManager>),
}

impl std::ops::Deref for TrafficPart {
    type Target = TrafficAutomataManager;
    fn deref(&self) -> &TrafficAutomataManager {
        match self {
            TrafficPart::Vehicle(v) => &v.traffic,
            TrafficPart::Pedestrian(p) => &p.traffic,
        }
    }
}

/// Callback of the visible-cell sweep: occupant, tile info, cell x and cell z.
type TileVisitor<'a> =
    dyn FnMut(&Rc<dyn NetworkOccupantInterface>, &av_iface::TrafficNetworkMap_TileInfo, i32, i32) + 'a;

impl TrafficAutomataManager {
    /// Initialises the traffic manager. Does nothing if it is already initialised. Otherwise it runs the base manager's init (result ignored), sets the two cursor fields to -1 with one 8-byte write, takes the traffic simulator from the city and keeps a reference to it when a city exists, and starts the effect manager's timer. Always returns true.
    pub fn init(&self, this: &dyn AutomataManagerInterface) -> bool {
        if self.base.initialized() {
            return true;
        }
        self.base.base_init(this);
        self.put_cursor((-1, -1));
        if let Some(city) = ctx().try_city() {
            *self.traffic_sim.borrow_mut() = city.get_traffic_simulator();
        }
        self.effects.borrow().timer.start();
        true
    }

    /// Shuts the traffic manager down. If it was initialised, it releases the traffic simulator reference, releases each entry's occupant and empties the list, and shuts down the effect manager. It then always shuts down the base manager.
    pub fn shutdown(&self, this: &dyn AutomataManagerInterface) -> bool {
        if self.base.initialized() {
            *self.traffic_sim.borrow_mut() = None;
            self.responses.borrow_mut().clear();
            self.effects.borrow_mut().shutdown();
        }
        self.base.base_shutdown(this)
    }

    /// Reads traffic state from a stream. Accepts format version 2 or 3, otherwise returns false. Reads the base manager state, then reads a uint32 and discards it (the writer stores a value there that is never restored). The current layer becomes the first layer entry whose id matches the next uint32; if that value is 0 or nothing matches, the first entry (or the end) is kept. Version 3 returns the effect manager's read result; version 2 returns true.
    pub fn read(&self, this: &dyn AutomataManagerInterface, s: &dyn IStream) -> bool {
        let mut version = 0u16;
        s.get_uint16(&mut version);
        if version & 0xfffe != 2 {
            return false;
        }
        if !self.base.base_read(this, s) {
            return false;
        }
        let mut dropped = 0u32;
        s.get_uint32(&mut dropped);
        self.put_current_layer(0);
        let mut layer = 0u32;
        s.get_uint32(&mut layer);
        if layer != 0 {
            let layers = self.layers.borrow();
            let mut i = 0;
            while i != layers.len() && layers[i].layer != layer {
                i += 1;
            }
            self.put_current_layer(i);
        }
        if version >= 3 {
            return self.effects.borrow_mut().read(s);
        }
        true
    }

    fn me(&self) -> Rc<dyn AutomataManagerInterface> {
        self.me.as_ref().and_then(Weak::upgrade).expect("cSC4TrafficAutomataManager this")
    }

    fn network(&self) -> Rc<dyn TrafficNetworkMapInterface> {
        self.base.traffic_network().expect("cSC4TrafficAutomataManager +0xaf0")
    }

    /// Creates an accident by delegating to the effect manager.
    pub fn create_accident(
        &self,
        occupant: &Rc<dyn OccupantInterface>,
        radius: i32,
        time: u32,
    ) -> Rc<RefCell<TrafficEffect>> {
        self.effects.borrow_mut().create_accident(occupant, radius, time)
    }

    /// Queues a response dispatch for an occupant. Returns false without an occupant. Otherwise appends an entry holding the group, the occupant (kept by reference), the count, the spawn flag, the search radius, the flags with bit 0x2000000 set, a zero timer and a zero failed-tries counter.
    pub fn dispatch_response_automata(
        &self,
        group: u32,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        count: u32,
        spawn: bool,
        realistic_group_allowed: u8,
        flags: u32,
    ) -> bool {
        let Some(occupant) = occupant else { return false };
        self.responses.borrow_mut().push(ResponseAutomataInfo {
            group,
            occupant: occupant.clone(),
            count,
            spawn,
            search_radius: realistic_group_allowed,
            flags: flags | 0x2000000,
            timer: 0.0,
            retries: 0,
        });
        true
    }

    /// Advances queued response dispatches by dt seconds. Each entry's timer drops by dt. Once due, it finds surrounding roads for its occupant (for spawns the search is (1, 0); otherwise (radius + 2, radius)) with filter flags 0xc49. For each remaining automaton it picks a random road, dispatches from it to the occupant (or spawns on it), and drops that road on success. An entry is removed when it is done (count 0) or after more than 5 failed tries; otherwise its timer resets to 1000. Always returns true.
    pub fn update_response_list(&self, dt: f32) -> bool {
        let mut i = 0;
        loop {
            let mut info = {
                let list = self.responses.borrow();
                if i >= list.len() {
                    break;
                }
                list[i].clone()
            };
            let t = info.timer - dt;
            info.timer = t;
            if !(t <= 0.0) {
                self.responses.borrow_mut()[i].timer = t;
                i += 1;
                continue;
            }
            let (a, b) =
                if info.spawn { (1, 0) } else { (i32::from(info.search_radius) + 2, i32::from(info.search_radius)) };
            let mut roads: Vec<Rc<dyn NetworkOccupantInterface>> = Vec::new();
            let found = self.network().get_surrounding_roads(&mut roads, Some(&info.occupant), a, b, 0xc49);
            let mut remove;
            if found.trunc::<u8>() == 0 {
                info.retries = info.retries.wrapping_add(1);
                remove = info.retries > 5;
            } else {
                let n = info.count;
                let remaining = if n == 0 {
                    0
                } else {
                    let mut k = 0u32;
                    loop {
                        if roads.is_empty() {
                            break;
                        }
                        let r = self.base.random_uint32_uniform(roads.len().trunc::<u32>()) as usize;
                        let road = roads[r].clone();
                        let ok = if info.spawn {
                            self.spawn_occupant_automaton(
                                &road,
                                i32::from(info.search_radius),
                                info.group,
                                info.flags,
                                false,
                                PathInfoPathType(0),
                            )
                            .is_some()
                        } else {
                            let from = self.base.occupant_location(road.as_occupant());
                            let to = self.base.occupant_location(Some(info.occupant.clone()));
                            let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
                            self.me().dispatch_new(info.group, &from, &to, info.flags, 3, &key, 0).is_some()
                        };
                        if ok {
                            info.count = info.count.wrapping_sub(1);
                            if let Some(p) = roads.iter().position(|x| Rc::ptr_eq(x, &road)) {
                                roads.remove(p);
                            }
                        }
                        k += 1;
                        if k >= n {
                            break;
                        }
                    }
                    info.count
                };
                remove = remaining == 0;
                roads.clear();
                if remaining != 0 {
                    info.retries = info.retries.wrapping_add(1);
                    if info.retries > 5 {
                        remove = true;
                    }
                }
            }
            if remove {
                self.responses.borrow_mut().remove(i);
            } else {
                info.timer = 1000.0;
                self.responses.borrow_mut()[i] = info;
                i += 1;
            }
        }
        true
    }

    /// Returns true for train groups: 0x4005, and 0x4201 plus any offset up to 50 whose bit is set in the mask 1398578797871237.
    pub fn is_train_group(&self, group: u32) -> bool {
        let v = group.wrapping_sub(16897);
        if v <= 50 && (1398578797871237u64 >> (v & 63)) & 1 != 0 {
            return true;
        }
        group == 16389
    }

    /// Dispatches a new automaton. If the resource key has no instance id, a random exemplar for the group and layer is chosen at the cell of the from location to give the model. The automaton is created, added and dispatched; if dispatch fails it is removed. Unless the hidden-result flag is set or bit 0x80 is set, the result is hidden.
    #[allow(clippy::too_many_arguments)]
    pub fn dispatch(
        &self,
        group: u32,
        from: &tDispatchLocation,
        to: &tDispatchLocation,
        flags: u32,
        priority: u8,
        key: &PersistResourceKey,
        extra_flags: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let me = self.me();
        let mut k = PersistResourceKey { type_id: key.type_id, group_id: key.group_id, instance_id: key.instance_id };
        let mut exemplar = None;
        if k.instance_id == 0 {
            let mut rect = GridRect::<i32>::default();
            if me.translate_dispatch_location_rect(from, &mut rect) {
                exemplar = me.choose_random_exemplar(group, AutomataManager_PopulateLayer(0), rect.x1, rect.y1);
                if let Some(e) = &exemplar {
                    k = PersistResourceKey {
                        type_id: e.model_key.type_id,
                        group_id: e.model_key.group_id,
                        instance_id: e.model_key.instance_id,
                    };
                }
            }
        }
        let a = me.create_automaton_internal(group, flags, &k, exemplar.as_deref(), extra_flags)?;
        me.add_automaton(Some(&a));
        let d = me.dispatch_existing(Some(&a), from, to, flags, priority);
        let Some(d) = d else {
            me.remove_automaton(Some(&a), true);
            return None;
        };
        if self.base.f74() || a.check_automata_flag(128) {
            return Some(d);
        }
        d.set_visible(false);
        Some(d)
    }

    /// True if the automaton's occupant type is `0xc7cc75f1` or `0x496e5783`.
    pub fn is_traffic_automaton(&self, a: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        let Some(a) = a else { return false };
        if a.as_occupant().expect("AsOccupant").get_type() == 0xc7cc75f1 {
            return true;
        }
        a.as_occupant().expect("AsOccupant").get_type() == 0x496e5783
    }

    /// The layer of the current node. The list's sentinel (index == len) reads the list's
    /// own size field, as the original does.
    fn current_layer_id(&self) -> u32 {
        let l = self.layers.borrow();
        l.get(self.rd(|s| s.current_layer)).map_or(l.len().trunc::<u32>(), |u| u.layer)
    }

    /// Populates the traffic layers over the visible cell rectangle, within a 5 ms budget per call. Returns early if there are no layers or the tuning setting is zero. Every layer's elapsed time grows by dt. If a sweep cursor is in progress, the current layer continues from the cursor (never before the rectangle's top-left); otherwise the cursor restarts at the top-left and the next layer is chosen, cycling through the list and skipping layers the tuning parameters disable, except when none is enabled. A layer runs when the view level fits (layers 1-5 and 7-10 at level 1; layer 6 at level 2) and the absolute clock multiplier is at least 0.001. Layers 1-3 and 7 sweep cells with the network populate using the first layer's elapsed time; layer 8 populates crime; the others sweep with the variant that also takes the clock multiplier and edge density multiplier. If time runs out, the cursor is kept; otherwise it resets to -1 and the current layer's elapsed time resets to 0.
    pub fn populate_visible_area(&self, this: &dyn TrafficManagerVirtuals, dt: f32) {
        let net = self.network();
        let rect = net.get_visible_cell_rect();
        let mask = self.base.tuning_params().mask_22c.cast_unsigned();
        if self.layers.borrow().is_empty() || mask == 0 {
            return;
        }
        for l in self.layers.borrow_mut().iter_mut() {
            l.elapsed += dt;
        }
        let (x, z) = self.rd(|s| s.cursor);
        let mut layer;
        if x >= 0 && z >= 0 {
            layer = self.current_layer_id();
            self.put_cursor((if x < rect.x1 { rect.x1 } else { x }, if z < rect.y1 { rect.y1 } else { z }));
        } else {
            self.put_cursor((rect.x1, rect.y1));
            let len = self.layers.borrow().len();
            loop {
                // b30 = b30->next; the sentinel wraps to begin().
                let next = self.rd(|s| s.current_layer) + 1;
                self.put_current_layer(if next < len { next } else { 0 });
                layer = self.current_layer_id();
                if len == 1 || (mask >> (layer & 31)) & 1 != 0 {
                    break;
                }
            }
        }
        let level = view3d().get_current_view_level();
        if layer_visible_for_level(layer, level) {
            let mult = self.me().get_clock_multiplier(AutomataManager_PopulateLayer(layer));
            let abs = if mult < 0.0 { -mult } else { mult };
            if !(0.001f32 > abs) {
                let out_of_time = if layer.wrapping_sub(1) < 3 || layer == 7 {
                    let timer = Timer::new(timer_units::MILLISECONDS);
                    timer.start();
                    self.sweep_visible_cells(&*net, &rect, &timer, &mut |occ, tile, x, z| {
                        let first = self.layers.borrow()[0].elapsed;
                        self.populate_network_occupant(this, occ, tile, x, z, first);
                    })
                } else if layer == 8 {
                    !self.populate_crime_layer(mult)
                } else {
                    let timer = Timer::new(timer_units::MILLISECONDS);
                    timer.start();
                    let rate = self.get_edge_density_multiplier(this, layer);
                    let r = self.sweep_visible_cells(&*net, &rect, &timer, &mut |occ, tile, x, z| {
                        self.populate_network_occupant_layer(this, occ, tile, layer, x, z, mult, rate);
                    });
                    timer.stop();
                    r
                };
                if out_of_time {
                    return;
                }
            }
        }
        self.put_cursor((-1, -1));
        let cur = self.rd(|s| s.current_layer);
        if let Some(u) = self.layers.borrow_mut().get_mut(cur) {
            u.elapsed = 0.0;
        }
    }

    /// Sweeps the cells of the visible rectangle from the saved cursor to the bottom-right, calling the callback for every tile of each cell with the cursor position. After each cell the time budget is checked and the column advances. At the end of a row the column returns to the left and the row advances; if the budget runs out mid-row the row also advances. Returns true when out of time, in which case the cursor is kept.
    fn sweep_visible_cells(
        &self,
        net: &dyn TrafficNetworkMapInterface,
        rect: &GridRect<i32>,
        timer: &Timer,
        f: &mut TileVisitor<'_>,
    ) -> bool {
        if self.rd(|s| s.cursor).1 > rect.y2 {
            return false;
        }
        let mut out = false;
        loop {
            if !out && self.rd(|s| s.cursor).0 <= rect.x2 {
                loop {
                    let (x, z) = self.rd(|s| s.cursor);
                    let mut t = net.get_tile_info_at_cell(x, z);
                    while let Some(tile) = t {
                        let info = self.base.tile_info(&*tile);
                        let occ = info.network_occupant().expect("TileInfo +0x0: the network occupant");
                        let (cx, cz) = self.rd(|s| s.cursor);
                        f(&occ, &*tile, cx, cz);
                        t = self.base.tile_info(&*tile).next();
                    }
                    let elapsed = timer.get_elapsed_time().to_f32_lossy();
                    if elapsed >= 5.0f32 {
                        out = true;
                    }
                    let (x, z) = self.rd(|s| s.cursor);
                    self.put_cursor((x.wrapping_add(1), z));
                    if out || x >= rect.x2 {
                        break;
                    }
                }
            }
            let (x, z) = self.rd(|s| s.cursor);
            let x = if x > rect.x2 { rect.x1 } else { x };
            self.put_cursor((x, z.wrapping_add(1)));
            if out {
                return true;
            }
            if z >= rect.y2 {
                return false;
            }
        }
    }

    /// Whether a populate layer is visible at the current view level. Always reads the current view level, then checks it against the layer.
    pub fn is_layer_visible(layer: u32) -> bool {
        let level = view3d().get_current_view_level();
        layer_visible_for_level(layer, level)
    }

    /// Populates one network occupant cell. Does nothing when the cell's populate flags equal 3. For path types 1 and 2 with a network type: the autos-per-second estimate becomes (count * (dt * 0.001) + aps) / (1 + dt * 0.001) in f32. Every layer of that path type except layer 8 adds its edge density (layer 2 scaled by its multiplier) to a sum taken in row order; with no such layer, this only happens in driving mode. If the network's capacity at the cell is nonzero, the total divided by capacity is run through the network's curve to give a threshold (a separate threshold applies in driving mode). Autos per second above the threshold recalls an automaton from the network, unless flag 2 is set. Otherwise, unless flag 1 is set, the total is above 0.01, the ratio is below the lower bound, the cell is not an intersection and the chance check passes, one automaton spawns on an edge and lane chosen by density: a random value between 0.01 and the total, then between 0 and the layer's sum.
    pub fn populate_network_occupant(
        &self,
        this: &dyn TrafficManagerVirtuals,
        occ: &Rc<dyn NetworkOccupantInterface>,
        tile: &av_iface::TrafficNetworkMap_TileInfo,
        x: i32,
        z: i32,
        dt: f32,
    ) {
        let flags = self.effects.borrow().get_populate_flags(x, z);
        if flags == 3 {
            return;
        }
        let secs = dt * 0.001f32;
        let denom = 1.0f32 + secs;
        let net = self.network();
        let me = self.me();
        for pt in 1..3u32 {
            let net_type = self.choose_network_type_for_path_type(occ, pt);
            if net_type == -1 {
                continue;
            }
            let aps = net.get_autos_per_second_for_path_type(Some(occ), PathInfoPathType(pt));
            let cnt = net.get_automata_count_for_path_type(Some(occ), PathInfoPathType(pt));
            // SAFETY: the network map returns pointers into its own per-path-type tables. The count is read as a u16.
            let c = unsafe { *(cnt as *const u16) };
            // SAFETY: as above, `aps` is the path type's float.
            let aps0 = unsafe { *aps };
            // SAFETY: as above.
            unsafe { *aps = (f32::from(c) * secs + aps0) / denom };
            let mut entries: Vec<LayerDensity> = Vec::new();
            let mut total = 0.0f32;
            let layers: Vec<u32> = self.layers.borrow().iter().map(|u| u.layer).collect();
            for layer in layers {
                if layer == 8 || self.get_path_type_for_layer(layer) != pt {
                    continue;
                }
                let mut d = me.get_clock_multiplier(AutomataManager_PopulateLayer(layer));
                if layer == 2 {
                    d *= self.base.tuning_params().inverse_tick_count;
                }
                let mut e = LayerDensity { layer, density: [[0.0; 4]; 4], sum: 0.0 };
                self.get_edge_density(this, occ, tile, layer, d, &mut e.density);
                let mut s = 0.0f32;
                for row in &e.density {
                    for v in row {
                        s += *v;
                    }
                }
                e.sum = s;
                entries.push(e);
                total += s;
            }
            let had_layers = !entries.is_empty();
            if !had_layers && !me.is_driving_mode() {
                continue;
            }
            let sim = ctx().traffic_sim();
            let cap = sim.get_capacity(TrafficSimulator_NetworkType(K_TRAFFIC_SIM_NETWORK_TYPE[pt as usize]), x, z);
            if cap == 0.0 {
                continue;
            }
            let (p, curve_out) = self.base.spawn_recall_params(net_type.cast_unsigned(), total / cap);
            let threshold = if me.is_driving_mode() { self.base.tuning_params().float_1f4 } else { curve_out };
            // SAFETY: as above; the autos-per-second value is read through the pointer.
            let a = unsafe { *aps };
            if flags & 2 == 0 && a > threshold {
                if threshold != 0.0 && !(a / threshold > p.recall_ratio_margin + 1.0f32) {
                    continue;
                }
                let rnd = self.base.random().random_double_uniform();
                if f64::from(p.recall_chance) > rnd {
                    self.recall_automaton_from_network(tile, pt);
                }
                continue;
            }
            if flags & 1 != 0 || !(total > 0.01f32) || !(threshold > 0.0) {
                continue;
            }
            if !(p.spawn_ratio_limit > a / threshold) || net.is_intersection(Some(occ)) {
                continue;
            }
            let rnd = self.base.random().random_double_uniform();
            if !(f64::from(p.spawn_chance) > rnd) {
                continue;
            }
            if !had_layers {
                // Not reached in practice: no layer leaves the total at zero.
                if !me.is_driving_mode() {
                    continue;
                }
                'scan: for edge in 0..4u8 {
                    for lane in 0..4u8 {
                        if occ.path_connection_exists(PathInfoPathType(pt), edge, lane).trunc::<u8>() != 0 {
                            self.spawn_automaton(occ, tile, 1, edge, lane, 0.0);
                            break 'scan;
                        }
                    }
                }
                continue;
            }
            let mut rem =
                self.base.random().random_double_range_uniform(f64::from(0.01f32), f64::from(total)).to_f32_lossy();
            let mut i = 0usize;
            // Unlike the original game, which reads stale entries of its stack array past the last
            // layer (rounding left `rem` > 0), this stops there.
            while let Some(e) = entries.get(i) {
                rem -= e.sum;
                if !(0.0 >= rem) {
                    i += 1;
                    if rem > 0.0 {
                        continue;
                    }
                    break;
                }
                let mut r2 = self.base.random().random_double_range_uniform(0.0, f64::from(e.sum)).to_f32_lossy();
                'pick: for edge in 0..4usize {
                    for lane in 0..4usize {
                        let d = e.density[edge][lane];
                        r2 -= d;
                        if 0.0 >= r2 {
                            self.spawn_automaton(occ, tile, e.layer, edge.trunc::<u8>(), lane.trunc::<u8>(), d);
                            break 'pick;
                        }
                    }
                }
                break;
            }
        }
    }

    /// Populates network occupants for a single layer. Skipped when the cell is inside an effect's inner rectangle. For each edge and lane: autos per second = (count * (elapsed * 0.001) + aps) / (1 + elapsed * 0.001) in f32, using the current layer's elapsed time. A positive density on a lane without a path connection, or on an offscreen entry edge, spawns an automaton with min(max autos per second, density * rate).
    #[allow(clippy::too_many_arguments)]
    pub fn populate_network_occupant_layer(
        &self,
        this: &dyn TrafficManagerVirtuals,
        occ: &Rc<dyn NetworkOccupantInterface>,
        tile: &av_iface::TrafficNetworkMap_TileInfo,
        layer: u32,
        x: i32,
        z: i32,
        density: f32,
        rate: f64,
    ) {
        if self.effects.borrow().get_populate_flags(x, z) & 1 != 0 {
            return;
        }
        let max_aps = this.get_max_autos_per_second(layer);
        let path_type = self.get_path_type_for_layer(layer);
        let elapsed = self.layers.borrow()[self.rd(|s| s.current_layer)].elapsed;
        let elapsed_secs = elapsed * 0.001f32;
        let mut l120 = [[0f32; 4]; 4];
        self.get_edge_density(this, occ, tile, layer, density, &mut l120);
        let divisor = 1.0f32 + elapsed_secs;
        let max_aps_f = f64::from(max_aps);
        let net = self.network();
        for edge in 0..4u8 {
            let offscreen = self.is_offscreen_entry_edge(tile, x, z, edge);
            for lane in 0..4u8 {
                let aps = net.get_autos_per_second(
                    Some(occ),
                    AutomataManager_PopulateLayer(layer),
                    PathInfoPathType(path_type),
                    edge,
                    lane,
                );
                let cnt = net.get_automata_count(
                    Some(occ),
                    AutomataManager_PopulateLayer(layer),
                    PathInfoPathType(path_type),
                    edge,
                    lane,
                );
                // SAFETY: the network map hands out pointers into its own per-lane tables
                // (float autos per second, u16 automata count), as in the original.
                let c = unsafe { *(cnt as *const u16) };
                // SAFETY: as above, `aps` is the lane's automata-per-second float.
                let aps0 = unsafe { *aps };
                // SAFETY: as above.
                unsafe { *aps = (f32::from(c) * elapsed_secs + aps0) / divisor };
                let d = l120[edge as usize][lane as usize];
                if d > 0.0 {
                    let conn = occ.path_connection_exists(PathInfoPathType(path_type), edge, lane);
                    if (conn.trunc::<u8>() == 0) | offscreen {
                        let spawn_rate = f64::from(d) * rate;
                        let capped_rate = if max_aps_f < spawn_rate { max_aps_f } else { spawn_rate };
                        let cur = self.layers.borrow()[self.rd(|s| s.current_layer)].elapsed;
                        self.maybe_spawn_automaton(occ, tile, layer, cur, edge, lane, capped_rate, d);
                    }
                }
            }
        }
    }

    /// True if the neighbour across the given edge (0: x-1, 1: z-1, 2: x+1, 3: z+1) is outside the visible cell rectangle, has no network occupant, or its occupant has network flag 0x200000.
    pub fn is_offscreen_entry_edge(
        &self,
        _tile: &av_iface::TrafficNetworkMap_TileInfo,
        mut x: i32,
        mut z: i32,
        edge: u8,
    ) -> bool {
        let net = self.network();
        let r = net.get_visible_cell_rect();
        match edge {
            0 => x = x.wrapping_sub(1),
            1 => z = z.wrapping_sub(1),
            2 => x = x.wrapping_add(1),
            3 => z = z.wrapping_add(1),
            _ => {}
        }
        if x < r.x1 || z < r.y1 || x > r.x2 || z > r.y2 {
            return true;
        }
        match net.find_network_occupant(x, z) {
            None => true,
            Some(o) => o.has_network_flag(0x200000),
        }
    }

    /// Picks a random exemplar model for the group and layer at the occupant's top-left bounding cell. If one is found, its resource key is written to `key`. No meaningful result is returned.
    pub fn choose_random_model(
        &self,
        group: u32,
        occ: &dyn NetworkOccupantInterface,
        layer: u32,
        key: &mut PersistResourceKey,
    ) {
        let o = occ.as_occupant().expect("AsOccupant");
        let mut rect = GridRect::<i32>::default();
        o.get_bounding_city_cells(&mut rect);
        if let Some(e) = self.me().choose_random_exemplar(group, AutomataManager_PopulateLayer(layer), rect.x1, rect.y1)
        {
            key.type_id = e.model_key.type_id;
            key.group_id = e.model_key.group_id;
            key.instance_id = e.model_key.instance_id;
        }
    }

    /// Recalls one random automaton from a tile. Among the tile's automata of the given path type (stored in key bits 24-27) that have flag 2 and none of flags 0x200000, 0x80 or 0x2000000, and whose opacity is above 0.95, one is picked at random and removed with `false`.
    pub fn recall_automaton_from_network(&self, tile: &av_iface::TrafficNetworkMap_TileInfo, path_type: u32) {
        let mut cands: Vec<Rc<dyn TrafficAutomatonOps>> = Vec::new();
        for t in self.base.tile_info(tile).automata() {
            if (t.get_path_key() >> 24 & 0xf) == path_type {
                let a = t.as_automaton();
                if a.check_automata_flag(2)
                    && !a.check_automata_flag(2097152)
                    && !a.check_automata_flag(128)
                    && !a.check_automata_flag(33554432)
                    && a.get_opacity() > 0.95f32
                    && !crate::mod_hooks::kept_alive(|| crate::mod_hooks::recall(&a, t.populate_layer(), path_type))
                    // port-only mod site (no mod: not called): VehicleKeepAlive, Recall
                    && !crate::no_fade::spared_from_recall(&*a, t.leader().as_ref())
                // port-only (live play, crate::no_fade): free-flowing cars on screen are not recalled
                {
                    cands.push(t.clone());
                }
            }
        }
        if !cands.is_empty() {
            let i = self.base.random_uint32_uniform(cands.len().trunc::<u32>()) as usize;
            cands[i].as_automaton().remove(false);
        }
    }

    /// Chooses a network type for a path type. Path types 1 and 2 try networks 2, 6, 0 and then 3, checking the occupant's network flag for each. Path type 3 tries network 1 and path type 4 tries network 7. Otherwise returns -1.
    pub fn choose_network_type_for_path_type(&self, occ: &Rc<dyn NetworkOccupantInterface>, path_type: u32) -> i32 {
        let t: u32 = if path_type.wrapping_sub(1) >= 2 {
            match path_type {
                4 => 7,
                3 => 1,
                _ => return -1,
            }
        } else {
            if occ.has_network_flag(2) {
                return 2;
            }
            if occ.has_network_flag(6) {
                return 6;
            }
            if occ.has_network_flag(0) {
                return 0;
            }
            3
        };
        if occ.has_network_flag(t) { t.cast_signed() } else { -1 }
    }

    /// Path type used by a populate layer.
    pub fn get_path_type_for_layer(&self, layer: u32) -> u32 {
        match layer {
            4 | 5 => 3,
            6 => 4,
            9 => 6,
            10 => 7,
            _ => self.rd(|s| s.default_path_type),
        }
    }

    /// Automata group used by a populate layer.
    pub fn get_automata_group_for_layer(&self, layer: u32) -> u32 {
        match layer {
            2 => 16896,
            3 => 16900,
            4 => 16917,
            5 => 16918,
            6 => 16919,
            8 => 16642,
            9 => 16940,
            10 => 16942,
            _ => self.base.default_automata_group(),
        }
    }

    /// Edge density for an occupant on a tile for a layer. Layers 7 and 8 use the trip-based density. Other layers map to a travel type: layer 1 uses the stored travel type, 2, 5 and 6 use their own layer, 3 maps to 4, 4 to 3, 9 to 7 and 10 to 8; layers with no mapping give all zeros. The output u16 table comes from the traffic edge density of the tile's top-left cell bytes, the travel type and a negative-density flag, multiplied by |density| and the commotion multiplier.
    pub fn get_edge_density(
        &self,
        this: &dyn TrafficManagerVirtuals,
        occ: &Rc<dyn NetworkOccupantInterface>,
        tile: &TrafficNetworkMap_TileInfo,
        layer: u32,
        density: f32,
        out: &mut [[f32; 4]; 4],
    ) {
        let travel = match layer {
            7 | 8 => {
                self.get_occupant_trip_edge_density(this, occ, tile, density, out);
                return;
            }
            1 => self.rd(|s| s.default_travel_type),
            2 | 5 | 6 => layer,
            3 => 4,
            4 => 3,
            10 => 8,
            9 => 7,
            _ => {
                *out = [[0.0; 4]; 4];
                return;
            }
        };
        let commotion = this.get_commotion_multiplier(Some(occ), layer);
        let o = occ.as_occupant().expect("AsOccupant");
        let mut rect = GridRect::<i32>::default();
        o.get_bounding_city_cells(&mut rect);
        let neg = density < 0.0;
        let x1 = if neg { -density } else { density };
        let sim = self.traffic_sim.borrow().clone().expect("cSC4TrafficAutomataManager +0xb08");
        let (cell_x, cell_z) = route_cell_of_rect(&rect);
        let t = sim.get_traffic_edge_density_at(cell_x, cell_z, TrafficSimulator_TravelType(travel), neg);
        let t = &t.grid;
        for i in 0..4 {
            for j in 0..4 {
                out[i][j] = f32::from(t[i][j]) * x1 * commotion;
            }
        }
    }

    /// Trip-based edge density: the tile's 4x4 u16 trip table, times density, times the commotion multiplier for occupant type 7. A negative density (or NaN) uses the transposed table and negates the result.
    pub fn get_occupant_trip_edge_density(
        &self,
        this: &dyn TrafficManagerVirtuals,
        occ: &Rc<dyn NetworkOccupantInterface>,
        tile: &av_iface::TrafficNetworkMap_TileInfo,
        density: f32,
        out: &mut [[f32; 4]; 4],
    ) {
        let commotion = this.get_commotion_multiplier(Some(occ), 7);
        let t = self.base.tile_info(tile).trip_edge_density();
        if !(density >= 0.0) {
            for i in 0..4 {
                for j in 0..4 {
                    out[i][j] = -(f32::from(t[j][i]) * density * commotion);
                }
            }
            return;
        }
        for i in 0..4 {
            for j in 0..4 {
                out[i][j] = f32::from(t[i][j]) * density * commotion;
            }
        }
    }

    /// Clock-based density multiplier for a layer: the time magnification times 1/3600 (computed in f32), widened to f64 and multiplied by the population curve value.
    pub fn get_edge_density_multiplier(&self, this: &dyn TrafficManagerVirtuals, layer: u32) -> f64 {
        let city = ctx().city();
        let pop = city.get_residential_simulator().expect("GetResidentialSimulator").get_population();
        let mut mag = 0f32;
        city.get24_hour_clock().expect("Get24HourClock").get_time_magnification(&mut mag);
        let off = this.get_edge_density_curve(layer);
        let r = tuning_curve(&self.base.tuning_params(), off).get_output_value(pop.to_f32_lossy());
        f64::from(mag * 0.00027777778f32) * f64::from(r)
    }

    /// Offset in the tuning parameters of the edge density curve for a layer.
    pub fn get_edge_density_curve(&self, layer: u32) -> u32 {
        match layer {
            2 => 0x58,
            3 => 0xd0,
            4 | 6 | 9 | 10 => 0xa8,
            5 => 0x80,
            _ => 0x30,
        }
    }

    /// Max autos per second for a layer: the float stored after the layer's curve in the tuning parameters.
    pub fn get_max_autos_per_second(&self, layer: u32) -> f32 {
        let p = self.base.tuning_params();
        match self.get_max_autos_per_second_offset(layer) {
            0x78 => p.float_78,
            0xf0 => p.float_f0,
            0xc8 => p.float_c8,
            0xa0 => p.float_a0,
            _ => p.float_50,
        }
    }

    /// Offset in the tuning parameters holding the max autos per second for a layer.
    pub fn get_max_autos_per_second_offset(&self, layer: u32) -> u32 {
        match layer {
            2 => 0x78,
            3 => 0xf0,
            4 | 6 | 9 | 10 => 0xc8,
            5 => 0xa0,
            _ => 0x50,
        }
    }

    /// Populates the crime layer. For each crime incident without visuals inside the visible cell rectangle, finds the tile at its cell (or at the first of its 8 neighbours that has one) and populates crime there with the incident count. On success the incident's visuals are marked as created. Uses a 5 ms budget; returns false if out of time.
    pub fn populate_crime_layer(&self, dt: f32) -> bool {
        let timer = Timer::new(timer_units::MILLISECONDS);
        let Some(crime) = ctx().try_crime_sim() else { return true };
        let net = self.network();
        let r = net.get_visible_cell_rect();
        let mut incidents = Vec::new();
        if !crime.get_crime_incident_array(&mut incidents) {
            return true;
        }
        timer.start();
        let n = incidents.len().trunc::<u32>();
        for i in 0..n {
            let inc = &incidents[i as usize];
            let (x, z) = (inc.cell_x, inc.cell_z);
            if inc.byte_c == 0 && x >= r.x1 && z >= r.y1 && x <= r.x2 && z <= r.y2 {
                let mut tile = net.safe_get_tile_info_at_cell(x, z);
                if tile.is_none() {
                    for (dx, dz) in K_NEIGHBOR_DELTAS {
                        tile = net.safe_get_tile_info_at_cell(dx.wrapping_add(x), dz.wrapping_add(z));
                        if tile.is_some() {
                            break;
                        }
                    }
                }
                if let Some(tile) = tile {
                    let count = incidents.iter().filter(|o| o.cell_x == x && o.cell_z == z).count().trunc::<i32>();
                    let occ = self.base.tile_info(&*tile).network_occupant();
                    if self.populate_network_occupant_for_crime_layer(occ, &*tile, dt, count, inc.record_value_8) {
                        crime.set_visuals_created(i, true);
                    }
                }
            }
            let elapsed = timer.get_elapsed_time().to_f32_lossy();
            if elapsed >= 5.0 {
                return false;
            }
        }
        true
    }

    /// Commotion multiplier for an occupant: 1.0 unless the commotion flag is set. Otherwise it is the composite attraction commotion / -100 + 1, clamped to [0, 0.5] (NaN passes through).
    pub fn get_commotion_multiplier(&self, occ: &Rc<dyn NetworkOccupantInterface>, _layer: u32) -> f32 {
        if !self.base.fa85() {
            return 1.0;
        }
        let c = self.base.controller_manager().expect("+0xb00").get_composite_attraction_commotion(Some(occ));
        let v = c / -100.0f32 + 1.0f32;
        if 0.0 > v {
            return 0.0;
        }
        if v > 0.5 { 0.5 } else { v }
    }

    /// True if the automaton's position is within the view bounds expanded by 48.
    pub fn is_automaton_onscreen(&self, a: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        let Some(a) = a else { return false };
        let b = self.base.view_bounds();
        let left = b[0] + -48.0f32;
        let bottom = -48.0f32 + b[1];
        let right = b[2] + 48.0f32;
        let top = 48.0f32 + b[3];
        let mut p = [0f32; 3];
        a.get_position(&mut p);
        (p[2] >= bottom) && (p[0] >= left) && (right >= p[0]) && (top >= p[2])
    }

    /// Removes an automaton, then recalculates the leaders of the automata it led and returns the base removal result. A null automaton re-leads the automata whose leader is null (compared by address).
    pub fn remove_automaton(
        &self,
        this: &dyn AutomataManagerInterface,
        a: Option<&Rc<dyn AutomatonInterface>>,
        immediate: bool,
    ) -> bool {
        if let Some(a) = a {
            av_mods::site::vehicle_despawn(|| crate::mod_hooks::despawn(a, immediate));
            crate::mod_hooks::vehicle_object(avenue_mod_api::ChangeKind::Removed, a);
        } // port-only mod sites (no mod: not called): VehicleDespawn, the vehicle's ObjectChanged removal
        // port-only (live play, crate::no_fade): a soft removal of an automaton already fading out
        // re-leads nobody. Its followers were re-led when it was first marked; a car that took it
        // as leader since is re-led by the immediate removal at the end of the fade. The original
        // re-scans the whole list on each such call (once per tick per fading car off screen).
        let refade = !immediate && crate::no_fade::port_no_fade_enabled() && a.is_some_and(already_fading);
        let r = self.base.base_remove_automaton(this, a, immediate);
        match a {
            Some(_) if refade => {}
            Some(a) => self.recalculate_leaders(a),
            None => {
                for t in self.base.traffic_automata() {
                    if t.leader().is_none() {
                        let n = t.find_leader();
                        if n.is_some() {
                            t.set_leader_field(n);
                        }
                    }
                }
            }
        }
        r
    }

    /// Gives every automaton led by `a` a new leader from `FindLeader()`. The led automata are collected first ([`AutomataManagerBase::traffic_automata_led_by`]) and then re-led in list order. Finding a leader only reads, and setting one only changes that automaton, so the set led by `a` does not change during the walk and the result is the same.
    pub fn recalculate_leaders(&self, a: &Rc<dyn AutomatonInterface>) {
        for t in self.base.traffic_automata_led_by(a) {
            let n = t.find_leader();
            let old = t.leader();
            let same = match (&n, &old) {
                (Some(x), Some(y)) => std::ptr::addr_eq(Rc::as_ptr(x), Rc::as_ptr(y)),
                (None, None) => true,
                _ => false,
            };
            if !same {
                t.set_leader_field(n);
            }
        }
    }

    /// Dispatch destination point for an automaton: uses the path info of the network occupant at the last path cell to get the destination for the path type of the automaton's layer.
    pub fn get_dispatch_destination_point(&self, a: &dyn TrafficAutomatonOps, out: &mut Vector3) -> bool {
        let Some((x, z)) = a.last_path_cell() else { return false };
        let Some(occ) = self.network().find_network_occupant(i32::from(x), i32::from(z)) else { return false };
        let Some(pi) = occ.get_path_info() else { return false };
        let pt = self.get_path_type_for_layer(a.populate_layer());
        let dest = a.get_dispatch_destination();
        pi.get_dispatch_destination(PathInfoPathType(pt), &dest, out, None)
    }

    /// Default path type for an automaton. Non-train automata use the manager's stored default. Trains by group: 0x422f and 0x422e give 7, 0x422d and 0x422c give 6, 0x4208 and 0x4217 give 4, anything else gives 3.
    pub fn get_default_path_type(&self, a: &dyn TrafficAutomatonOps) -> u32 {
        if !a.is_train() {
            return self.rd(|s| s.default_path_type);
        }
        if a.is_in_group(16943) || a.is_in_group(16942) {
            return 7;
        }
        if a.is_in_group(16941) || a.is_in_group(16940) {
            return 6;
        }
        if a.is_in_group(16904) {
            return 4;
        }
        u32::from(a.is_in_group(16919)) + 3
    }
}

/// The `ResponseCurve` at an offset of sTuningParams (`GetEdgeDensityCurve`'s result).
pub fn tuning_curve(p: &AutomataTuningParams, off: u32) -> &::av_lib::response_curve::ResponseCurve {
    match off {
        0x58 => &p.curve_58,
        0x80 => &p.curve_80,
        0xa8 => &p.curve_a8,
        0xd0 => &p.curve_d0,
        0x100 => &p.curve_100,
        _ => &p.curve_30,
    }
}

// ---------------------------------------------------------------------------------------------
// TrafficAutomataManager (sheet R8-O0-16)
// ---------------------------------------------------------------------------------------------

/// Floors `v` to an integer cell index without a float-to-int conversion. It adds -0.5 and 12582912.0, reads the bits as an integer and subtracts 0x4b400000; if the float equals that integer exactly, one more is added. NaN takes the first branch.
pub fn fast_floor(v: f32) -> i32 {
    let bits = ((v + -0.5f32) + 12582912.0f32).to_bits().cast_signed();
    let lo = bits.wrapping_sub(1262485504);
    let hi = bits.wrapping_sub(1262485503);
    if v == hi.to_f32_lossy() { hi } else { lo }
}

use framework::cast::*;
use framework::x86::cvttss2si;

/// Pointer identity of two optional COM pointers (the `old != new` of the smart pointers).
fn same_rc<T: ?Sized, U: ?Sized>(a: Option<&Rc<T>>, b: Option<&Rc<U>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        (None, None) => true,
        _ => false,
    }
}

/// `**GetPath(key, 0)`: the first point of a found path (the vector's begin). On an empty path
/// the original reads through a null begin; the port keeps the zero point.
fn path_start(p: &PathInfoPath) -> Vector3 {
    p.points.first().copied().unwrap_or_default()
}

const ZERO_KEY: PersistResourceKey = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };

impl TrafficAutomataManager {
    /// Creates the traffic manager around its base manager part, `base`. Starts with an empty layer list, a current-layer index of 0 (the end of the empty list), cursor fields at -1, elapsed time 0.0, an empty automaton list and a new effect manager. The traffic simulator, default path type and travel type stay zero until init.
    pub fn new(base: Rc<dyn AutomataManagerBase>) -> Self {
        Self {
            me: None,
            base,
            traffic_sim: RefCell::new(None),
            st: RefCell::new(TrafficAutomataManagerState {
                default_path_type: 0,
                default_travel_type: 0,
                current_layer: 0,
                cursor: (-1, -1),
                crime_density_scale: 0.0,
            }),
            layers: RefCell::new(Vec::new()),
            responses: RefCell::new(Vec::new()),
            effects: RefCell::new(TrafficEffectManager::new()),
        }
    }

    /// Handles a new building by delegating to the base manager.
    pub fn handle_new_building(&self, b: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        self.base.base_handle_new_building(b)
    }

    /// Runs after the base handler. Automata on that occupant have their path cleared (`SetPath(0, 0, 0, false)`) and are told the occupant was removed. Other automata with flag 0x2000 and without 0x20000 whose cell (`fast_floor(pos / 16)`) lies inside the occupant's bounding cells are also notified. With a null occupant the bounding rect starts zeroed.
    pub fn handle_remove_network_occupant(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        let r = self.base.base_handle_remove_network_occupant(occ);
        let mut rect = GridRect::<i32>::default();
        if let Some(o) = occ {
            o.as_occupant().expect("AsOccupant").get_bounding_city_cells(&mut rect);
        }
        let occ = occ.cloned();
        for t in self.base.traffic_automata() {
            if same_rc(t.network_occupant().as_ref(), occ.as_ref()) {
                t.set_path(None, 0, None, false);
                t.handle_network_occupant_removed();
                continue;
            }
            let a = t.as_automaton();
            if a.check_automata_flag(0x2000) && !a.check_automata_flag(0x20000) {
                let mut p = [0f32; 3];
                a.get_position(&mut p);
                let x = fast_floor(p[0] * 0.0625f32);
                let z = fast_floor(p[2] * 0.0625f32);
                if rect.x1 <= x && rect.y1 <= z && rect.x2 >= x && rect.y2 >= z {
                    t.handle_network_occupant_removed();
                }
            }
        }
        r
    }

    /// Erases every entry for that occupant from the manager's storage, releasing each one and shifting the tail down, then runs the base handler.
    pub fn handle_remove_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(o) = occ {
            let all = std::mem::take(&mut *self.responses.borrow_mut());
            let (gone, kept): (Vec<_>, Vec<_>) =
                all.into_iter().partition(|r| std::ptr::addr_eq(Rc::as_ptr(&r.occupant), Rc::as_ptr(o)));
            *self.responses.borrow_mut() = kept;
            drop(gone);
        }
        self.base.base_handle_remove_occupant(occ)
    }

    /// Flags 0x22000 defer to the base handler with a null last argument.
    /// Otherwise: checks `CanCreateGroup`, uses the network flags of the group, and takes the lot rect (or the cell) of `center`. The max radius is `min(width * count, max)` (`min` when `max < min`). It calls `GetSurroundingRoads(rect, max / 16, min / 16, flags)` and picks a random road uniformly, returning its cell center at its altitude.
    /// If `GetSurroundingRoads` fails, entries already collected are dropped with the vector.
    #[allow(clippy::too_many_arguments)]
    pub fn get_random_creation_point(
        &self,
        group: u32,
        center: &Vector3,
        min_r: f32,
        max_r: f32,
        out: &mut Vector3,
        flags: u32,
        _a7: Option<&mut Vector3>,
    ) -> bool {
        if flags & 0x22000 != 0 {
            return self.base.base_get_random_creation_point(group, center, min_r, max_r, out, flags, None);
        }
        if !self.me().can_create_group(group) {
            return false;
        }
        let net_flags: u32 = if group == 16904 || group == 16919 {
            128
        } else if group | 1 == 16943 {
            512
        } else if group | 1 == 16941 {
            256
        } else if self.is_train_group(group) {
            2
        } else {
            3145
        };
        let city = ctx().city();
        let (mut cx, mut cz) = (0i32, 0i32);
        city.position_to_cell(center.x, center.z, &mut cx, &mut cz);
        let mut rect = GridRect { x1: cx, y1: cz, x2: cx, y2: cz };
        if let Some(lot) = ctx().try_lot_manager().and_then(|lm| lm.get_lot(cx, cz, false)) {
            lot.get_bounding_rect(&mut rect);
        }
        let count = city.cell_count_x().to_f32_lossy();
        let world = city.cell_width_x() * count;
        let world_limit = if world < max_r { world } else { max_r };
        let effective_max = if max_r < min_r { min_r } else { world_limit };
        let min_cells = cvttss2si(min_r * 0.0625f32);
        let max_cells = cvttss2si(effective_max * 0.0625f32);
        let mut roads: Vec<Rc<dyn NetworkOccupantInterface>> = Vec::new();
        if self
            .network()
            .get_surrounding_roads_in_rect(&mut roads, &rect, max_cells, min_cells, net_flags)
            .trunc::<u8>()
            == 0
        {
            return false;
        }
        let i = self.base.random_uint32_uniform(roads.len().trunc::<u32>()) as usize;
        let road = roads[i].clone();
        let (mut ox, mut oz) = (0u32, 0u32);
        road.get_occupied_cell(&mut ox, &mut oz);
        city.cell_center_to_position(ox.cast_signed(), oz.cast_signed(), &mut out.x, &mut out.z);
        out.y = road.get_altitude(out.x, out.z);
        true
    }

    /// The start rect is the `from` location, or else the automaton's cell (`fast_floor(pos / 16)`), kept inside the city.
    /// A path finder using the automaton's travel flag, density 0, flags 1, 2, 16, destination filter 3, the automaton's route deque and an end rect of `to` must find a path (1) of at least `min_route` nodes, then begins the route with `BeginRoute(false)`.
    /// It then sets the dispatched flags, returns to default speed and calls `HandleDispatched` with the point of `to` and `from`'s occupant.
    /// A path finder that is not used is released when its `Rc` drops, including when the automaton is not a traffic automaton.
    pub fn dispatch_existing(
        &self,
        a: Option<&Rc<dyn AutomatonInterface>>,
        from: &tDispatchLocation,
        to: &tDispatchLocation,
        flags: u32,
        min_route: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let a = a?.clone();
        let me = self.me();
        let mut start = GridRect::<i32>::default();
        if !me.translate_dispatch_location_rect(from, &mut start) {
            let mut p = [0f32; 3];
            a.get_position(&mut p);
            let city = ctx().try_city()?;
            let x = fast_floor(p[0] * 0.0625f32);
            start.x1 = x;
            start.x2 = x;
            let z = fast_floor(0.0625f32 * p[2]);
            start.y1 = z;
            start.y2 = z;
            if x < 0 {
                return None;
            }
            if x >= city.cell_count_x() || start.y1 < 0 {
                return None;
            }
            if start.y2 >= city.cell_count_z() {
                return None;
            }
        }
        let mut end = GridRect::<i32>::default();
        if !me.translate_dispatch_location_rect(to, &mut end) {
            return None;
        }
        let mut pf: Option<Rc<dyn PathFinderInterface>> = None;
        let sim = self.traffic_sim.borrow().clone().expect("cSC4TrafficAutomataManager +0xb08");
        sim.create_path_finder(&mut pf);
        let pf = pf?;
        if !self.is_traffic_automaton(Some(&a)) {
            return None;
        }
        a.set_automata_flag(flags, true);
        let travel = u32::from(self.rd(|s| s.default_travel_type).trunc::<u8>());
        pf.set_start_rect(start);
        pf.set_travel_type_flag(TrafficSimulator_TravelTypeFlag(1u32.wrapping_shl(travel)), true);
        pf.set_traffic_density(0);
        pf.set_flag(PathFinder_TripSettings(1));
        pf.set_flag(PathFinder_TripSettings(2));
        pf.set_flag(PathFinder_TripSettings(16));
        pf.set_trip_destination_filter(PathFinder_TripDestinationFilter(3));
        let t = self.base.as_traffic(&a);
        pf.set_route_info(Some(t.route_info()));
        pf.set_end_rect(end);
        a.set_automata_flag(4, false);
        let found = pf.find_path();
        let ok = found == 1 && t.route_info().borrow().len() as u64 >= u64::from(min_route) && t.begin_route(false);
        let result = if ok {
            a.set_automata_flag(64, true);
            a.set_automata_flag(8192, false);
            a.set_automata_flag(256, false);
            a.set_automata_flag(512, false);
            a.set_automata_flag(32, false);
            t.return_to_default_speed();
            let mut p = Vector3::default();
            if me.translate_dispatch_location_point(to, &mut p) {
                t.handle_dispatched(&p, self.base.location_occupant(from));
            }
            Some(a)
        } else {
            None
        };
        drop(pf);
        result
    }

    /// The edge `MaybeSpawnAutomaton` and `SpawnAutomaton` start from: `edge`, the one opposite `lane`,
    /// then 0..4 (not `lane`), by `PathConnectionExists`; none: 255 when the wildcard path
    /// `path type << 24 + lane + 0xff00` exists, else no spawn.
    fn choose_spawn_edge(
        &self,
        occ: &dyn NetworkOccupantInterface,
        pi: &dyn PathInfoInterface,
        path_type: u32,
        edge: u8,
        lane: u8,
    ) -> Option<u8> {
        let pt = PathInfoPathType(path_type);
        if occ.path_connection_exists(pt, edge, lane).trunc::<u8>() != 0 {
            return Some(edge);
        }
        let e = lane.wrapping_add(2) & 3;
        if occ.path_connection_exists(pt, e, lane).trunc::<u8>() != 0 {
            return Some(e);
        }
        for e in 0..4u8 {
            if lane != e && occ.path_connection_exists(pt, e, lane).trunc::<u8>() != 0 {
                return Some(e);
            }
        }
        let key = (path_type << 24).wrapping_add(u32::from(lane)).wrapping_add(65280);
        pi.get_path_by_key(key, None)?;
        Some(255)
    }

    /// The path key of a spawn: `GetLaneCount` (u8) 0 = none; 2+ draws RandomUint32Uniform(count)
    /// for bits 16..23; `path type << 24 | lane | edge << 8`.
    fn spawn_path_key(&self, pi: &dyn PathInfoInterface, path_type: u32, edge: u8, lane: u8) -> Option<u32> {
        let n = pi.get_lane_count(PathInfoPathType(path_type), edge, lane).trunc::<u8>();
        let sub = if n >= 2 {
            self.base.random_uint32_uniform(u32::from(n)) << 16 & 0xff0000
        } else {
            if n == 0 {
                return None;
            }
            0
        };
        Some(path_type << 24 | u32::from(lane) | u32::from(edge) << 8 | sub)
    }

    /// The train layers (4, 5, 6, 9, 10: bits of 0x670): a train on any tile (the whole `TileInfo`
    /// chain) within 2 cells of the occupant's bounding cells blocks the spawn.
    fn train_nearby(&self, occ: &dyn NetworkOccupantInterface) -> bool {
        let mut r = GridRect::<i32>::default();
        occ.as_occupant().expect("AsOccupant").get_bounding_city_cells(&mut r);
        let net = self.network();
        let mut x = r.x1.wrapping_sub(2);
        while x <= r.x2.wrapping_add(2) {
            let mut z = r.y1.wrapping_sub(2);
            if z <= r.y2.wrapping_add(2) {
                loop {
                    let mut tile = net.safe_get_tile_info_at_cell(x, z);
                    while let Some(t) = tile {
                        let info = self.base.tile_info(&*t);
                        if info.automata().iter().any(|a| a.is_train()) {
                            return true;
                        }
                        tile = info.next();
                    }
                    let more = z < r.y2.wrapping_add(2);
                    z = z.wrapping_add(1);
                    if !more {
                        break;
                    }
                }
            }
            x = x.wrapping_add(1);
        }
        false
    }

    /// The tail of both spawns: `set_opacity(0.0, 0.0)`, then `set_opacity(1, ...)` with the tuning
    /// parameter `floats_120[5]`, and for layers 7 and 8 a random cell lifespan (as u8).
    fn fade_in_spawned(&self, a: &dyn AutomatonInterface, t: &dyn TrafficAutomatonOps, layer: u32) {
        a.set_opacity(0.0, 0.0);
        let fade = self.base.tuning_params().floats_120[5];
        a.set_opacity(1.0, fade);
        if layer.wrapping_sub(7) <= 1 {
            let (lo, hi) = {
                let p = self.base.tuning_params();
                (p.int_params[3].cast_signed(), p.int_params[4].cast_signed())
            };
            let v = self.base.random().random_sint32_range_uniform(lo, hi);
            t.set_cell_lifespan(v.trunc::<u8>());
        }
    }

    /// Takes the lane tick `elapsed` (f32). Spawns when no automaton is on the key, the tick has reached 1000 / rate (as f64), and no train is nearby on the train layers.
    /// Creates a model, then `CreateAutomaton` at the path start, then `StartTrip`. If the trip fails, it calls `RemoveAutomaton` and returns false. Otherwise it starts the fade in.
    /// For trains, `SetDesiredNumCars` gets `floor(density / tuning value)`, clamped by one pair of tuning limits for groups 0x4216, 0x4230 and 0x4233, otherwise by another pair.
    /// Returns true even when `CreateAutomaton` fails.
    #[allow(clippy::too_many_arguments)]
    pub fn maybe_spawn_automaton(
        &self,
        occ: &Rc<dyn NetworkOccupantInterface>,
        _tile: &av_iface::TrafficNetworkMap_TileInfo,
        layer: u32,
        elapsed: f32,
        edge: u8,
        lane: u8,
        rate: f64,
        density: f32,
    ) -> bool {
        let Some(pi) = occ.get_path_info() else { return false };
        let path_type = self.get_path_type_for_layer(layer);
        let group = self.get_automata_group_for_layer(layer);
        let Some(e) = self.choose_spawn_edge(&**occ, &*pi, path_type, edge, lane) else { return false };
        let Some(key) = self.spawn_path_key(&*pi, path_type, e, lane) else { return false };
        let net = self.network();
        let pl = AutomataManager_PopulateLayer(layer);
        let tick = net.get_lane_tick(Some(occ), pl, PathInfoPathType(path_type), e, lane).cast::<f32>();
        // SAFETY: the network map hands out pointers into its own per-lane tables (a float lane
        // tick, a u16 automata count), as in the original.
        // SAFETY: as above, `tick` is the lane's float tick.
        let t = elapsed + unsafe { *tick };
        // SAFETY: as above.
        unsafe { *tick = t };
        let cnt = net.get_automata_count_by_key(Some(occ), pl, key);
        // SAFETY: `cnt` is the address of the u16 automata count the network keeps for this key (read as u16 like the original).
        if unsafe { *(cnt as *const u16) } != 0 {
            return false;
        }
        let mut ok = f64::from(t) >= 1000.0f64 / rate;
        if !ok {
            return false;
        }
        if layer <= 10 && (1648u32 >> layer) & 1 != 0 && self.train_nearby(&**occ) {
            return false;
        }
        let mut start = Vector3::default();
        if let Some(p) = occ.get_path_info().and_then(|pi| pi.get_path_by_key(key, None)) {
            start = path_start(&p);
        }
        if crate::mod_hooks::spawn_cancelled(|| avenue_mod_api::VehicleSpawnEvent {
            cell: crate::mod_hooks::cell_at(&start),
            layer,
            path_type,
            edge: avenue_mod_api::Edge::from_index(usize::from(e)).unwrap_or(avenue_mod_api::Edge::West),
            lane,
            density,
        }) {
            return false;
        } // port-only mod site (no mod: not called): VehicleSpawn, Cancel stops the spawn
        let mut model = ZERO_KEY;
        self.choose_random_model(group, &**occ, layer, &mut model);
        if model.instance_id == 0 {
            return false;
        }
        let me = self.me();
        if let Some(a) = me.create_automaton(group, &start, 2, &model, None, 0, None) {
            crate::mod_hooks::vehicle_object(avenue_mod_api::ChangeKind::Created, &a); // port-only mod site
            let t = self.base.as_traffic(&a);
            t.set_populate_layer(layer);
            if t.start_trip(Some(occ), key, false) {
                self.fade_in_spawned(&*a, &*t, layer);
                if self.is_train_group(group) {
                    let p = self.base.tuning_params();
                    let car_count = fast_floor(density / p.ints_1c8[2].to_f32_lossy()).cast_unsigned();
                    let group_offset = group.wrapping_sub(16918);
                    let (lo, hi) = if group_offset <= 29 && (603979777u32 >> group_offset) & 1 != 0 {
                        (p.bytes_1c0[2], p.bytes_1c0[3])
                    } else {
                        (p.bytes_1c0[4], p.bytes_1c0[5])
                    };
                    drop(p);
                    let mut n = lo;
                    if car_count >= u32::from(lo) {
                        n = if car_count > u32::from(hi) { hi } else { car_count.trunc::<u8>() };
                    }
                    t.set_desired_num_cars(n);
                }
            } else {
                me.remove_automaton(Some(&a), true);
                ok = false;
            }
        }
        ok
    }

    /// Spawns like the maybe-spawn logic without the lane tick and count.
    /// No spawn happens within twice the radius of the followed automaton, measured as 3D Euclidean distance.
    pub fn spawn_automaton(
        &self,
        occ: &Rc<dyn NetworkOccupantInterface>,
        _tile: &av_iface::TrafficNetworkMap_TileInfo,
        layer: u32,
        edge: u8,
        lane: u8,
        density: f32,
    ) {
        let Some(pi) = occ.get_path_info() else { return };
        let path_type = self.get_path_type_for_layer(layer);
        let group = self.get_automata_group_for_layer(layer);
        let Some(e) = self.choose_spawn_edge(&**occ, &*pi, path_type, edge, lane) else { return };
        let Some(key) = self.spawn_path_key(&*pi, path_type, e, lane) else { return };
        if layer <= 10 && (1648u32 >> layer) & 1 != 0 && self.train_nearby(&**occ) {
            return;
        }
        let mut start = Vector3::default();
        if let Some(p) = pi.get_path_by_key(key, None) {
            start = path_start(&p);
        }
        if let Some(cam) = self.base.cam_follow() {
            let mut c = [0f32; 3];
            cam.get_position(&mut c);
            let dx = c[0] - start.x;
            let dy = c[1] - start.y;
            let dz = c[2] - start.z;
            let d = (dx * dx + dy * dy + dz * dz).sqrt();
            let r = cam.get_radius();
            if r + r > d {
                return;
            }
        }
        // port-only mod site (no mod: not called): VehicleSpawn, as in `maybe_spawn_automaton`; the
        // visible-area fill spawns most of the ambient cars, so a traffic mod must be able to stop it too.
        if crate::mod_hooks::spawn_cancelled(|| avenue_mod_api::VehicleSpawnEvent {
            cell: crate::mod_hooks::cell_at(&start),
            layer,
            path_type,
            edge: avenue_mod_api::Edge::from_index(usize::from(e)).unwrap_or(avenue_mod_api::Edge::West),
            lane,
            density,
        }) {
            return;
        }
        let mut model = ZERO_KEY;
        self.choose_random_model(group, &**occ, layer, &mut model);
        if model.instance_id == 0 {
            return;
        }
        let me = self.me();
        let Some(a) = me.create_automaton(group, &start, 2, &model, None, 0, None) else { return };
        crate::mod_hooks::vehicle_object(avenue_mod_api::ChangeKind::Created, &a); // port-only mod site
        let t = self.base.as_traffic(&a);
        t.set_populate_layer(layer);
        if t.start_trip(Some(occ), key, false) {
            self.fade_in_spawned(&*a, &*t, layer);
        } else {
            me.remove_automaton(Some(&a), true);
        }
    }

    /// Runs after the base handler when the manager flag is set. Each automaton on a network occupant refreshes its path info and path (`GetPath(..., 0)`).
    /// Automata that detect collisions get `FindLeader()` as their leader.
    pub fn handle_post_city_init(&self) {
        self.base.base_handle_post_city_init();
        if !self.base.f20() {
            return;
        }
        for a in self.base.traffic_automata() {
            if let Some(occ) = a.network_occupant() {
                let mut pi = occ.get_path_info();
                if !same_rc(a.path_info_field().as_ref(), pi.as_ref()) {
                    a.set_path_info_field(pi);
                    pi = a.path_info_field();
                }
                if let Some(pi) = pi {
                    a.set_path_field(pi.get_path_by_key(a.path_key_field(), None));
                }
            }
            if a.get_detect_collisions() {
                let n = a.find_leader();
                if !same_rc(a.leader().as_ref(), n.as_ref()) {
                    a.set_leader_field(n);
                }
            }
        }
        // port-only mod site (no mod: not called): TrafficNetwork, the network at city load.
        av_mods::site::traffic_network(|| self.mod_road_network());
    }

    /// This exists only in Avenue: the road network event for the mods (the traffic network map and
    /// the city's size).
    fn mod_road_network(&self) -> avenue_mod_api::TrafficNetworkEvent {
        let city = ctx().city();
        crate::mod_hooks::road_network(&*self.network(), city.cell_count_x(), city.cell_count_z())
    }

    /// A wildcard path type (0) is drawn from the manager's random source.
    /// Creates a model on layer 7 when `on_layer7` is set, else layer 0. Groups other than 0x4001 and 0x4002 then drop the key.
    /// Calls `CreateAutomaton` at the path start. A traffic automaton that starts its trip gets layer 7 and the lifespan (u8) and is returned. Otherwise it calls `RemoveAutomaton(a, true)`.
    pub fn spawn_occupant_automaton(
        &self,
        occ: &Rc<dyn NetworkOccupantInterface>,
        lifespan: i32,
        group: u32,
        flags: u32,
        on_layer7: bool,
        path: PathInfoPathType,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let mut key = 0u32;
        let pi = occ.get_path_info()?;
        let pt = if path.0 == 0 { PathInfoPathType(self.rd(|s| s.default_path_type)) } else { path };
        {
            let mut rng = self.base.random();
            pi.get_random_path_wildcard(pt, 255, 255, &mut rng, Some(&mut key), None);
        }
        let mut start = Vector3::default();
        if let Some(p) = pi.get_path_by_key(key, None) {
            start = path_start(&p);
        }
        let mut model = ZERO_KEY;
        self.choose_random_model(group, &**occ, if on_layer7 { 7 } else { 0 }, &mut model);
        if model.instance_id == 0 {
            return None;
        }
        if group.wrapping_sub(16385) >= 2 {
            model = ZERO_KEY;
        }
        let me = self.me();
        let a = me.create_automaton(group, &start, flags, &model, None, 0, None)?;
        crate::mod_hooks::vehicle_object(avenue_mod_api::ChangeKind::Created, &a); // port-only mod site
        if self.is_traffic_automaton(Some(&a)) {
            let t = self.base.as_traffic(&a);
            t.set_populate_layer(7);
            if t.start_trip(Some(occ), key, false) {
                t.set_cell_lifespan(lifespan.trunc::<u8>());
                return Some(a);
            }
        }
        me.remove_automaton(Some(&a), true);
        None
    }

    /// Wanted = ((count * tuning value) * dt) * the stored density (f32).
    /// Layer-8 automata on the tile beyond 1 + wanted are removed with `Remove(false)`.
    /// Below the wanted count, a crime automaton (group 0x4102, exemplar chosen by crime type, or type 1) starts on a random point of a wildcard path, with `SetPath(occ, key, path, true)`.
    /// The occupant is not checked for null.
    pub fn populate_network_occupant_for_crime_layer(
        &self,
        occ: Option<Rc<dyn NetworkOccupantInterface>>,
        tile: &av_iface::TrafficNetworkMap_TileInfo,
        dt: f32,
        count: i32,
        crime: u32,
    ) -> bool {
        let occ = occ.expect("cISC4NetworkOccupant (not null-checked by the original)");
        let mut rect = GridRect::<i32>::default();
        occ.as_occupant().expect("AsOccupant").get_bounding_city_cells(&mut rect);
        let wanted = (count.cast_unsigned().to_f32_lossy())
            * self.base.tuning_params().floats_1a4[6]
            * dt
            * self.rd(|s| s.crime_density_scale);
        let list = self.base.tile_info(tile).automata();
        let mut existing = 0.0f32;
        if !list.is_empty() {
            let limit = 1.0f32 + wanted;
            for t in list {
                if t.populate_layer() == 8 {
                    let next_count = existing + 1.0f32;
                    if next_count > limit {
                        t.as_automaton().remove(false);
                    }
                    existing = next_count;
                }
            }
        }
        if !(wanted > existing) {
            return false;
        }
        let Some(pi) = occ.get_path_info() else { return false };
        let mut key = 0u32;
        let path = {
            let mut rng = self.base.random();
            pi.get_random_path_wildcard(
                PathInfoPathType(self.rd(|s| s.default_path_type)),
                255,
                255,
                &mut rng,
                Some(&mut key),
                None,
            )
        };
        let Some(path) = path else { return false };
        let mut p = Vector3::default();
        pi.get_random_path_point(key, &mut p);
        let me = self.me();
        let group = self.base.default_automata_group();
        let pl = AutomataManager_PopulateLayer(8);
        let Some(ex) = me
            .choose_exemplar_by_crime_type(group, crime, pl)
            .or_else(|| me.choose_exemplar_by_crime_type(group, 1, pl))
        else {
            return false;
        };
        let model = PersistResourceKey {
            type_id: ex.model_key.type_id,
            group_id: ex.model_key.group_id,
            instance_id: ex.model_key.instance_id,
        };
        let Some(a) = me.create_automaton(16642, &p, 2, &model, None, 0, None) else { return false };
        crate::mod_hooks::vehicle_object(avenue_mod_api::ChangeKind::Created, &a); // port-only mod site
        if !self.is_traffic_automaton(Some(&a)) {
            return false;
        }
        let t = self.base.as_traffic(&a);
        t.set_populate_layer(8);
        t.set_path(Some(&occ), key, Some(&path), true);
        true
    }

    /// Writes a version tag of 3, then the base data, the stored wildcard path field, and the current layer (0 marks the end of the list), then the effect manager.
    pub fn write(&self, s: &dyn OStream) -> bool {
        s.set_uint16(3);
        if !self.base.base_write(s) {
            return false;
        }
        s.set_uint32(self.rd(|s| s.default_path_type));
        let cur = self.layers.borrow().get(self.rd(|s| s.current_layer)).map_or(0, |u| u.layer);
        s.set_uint32(cur);
        self.effects.borrow().write(s)
    }
}

/// Clears the effect list, releasing its occupants. Frees the per-automaton storage, clears the layer list, then runs the base teardown.
/// Dropping the `Rc` handles releases the occupants held by the storage.
impl Drop for TrafficAutomataManager {
    fn drop(&mut self) {
        self.effects.get_mut().effects.clear();
        self.responses.get_mut().clear();
        self.layers.get_mut().clear();
    }
}

// Only the members the ported functions use are modelled here. The class lives in this module rather than in the `av_iface` placeholder (`pub type TrafficAutomaton = dyn Any`), which cannot see the automaton base. The constructor is not ported yet.

/// The 3D vector constant `k_one`, value 1.0.
const K_ONE: f32 = 1.0;

/// A lookahead node, 16 bytes; the deque holds 256 per block.
/// Fields: the network occupant (reference-counted, taken on copy), the path key (bits 24..27 the path type, bits 8..15 the entry edge, bits 0..7 the exit edge), and a flag set when the route ends on that tile.
#[derive(Clone, Default)]
pub struct LookaheadNode {
    pub occupant: Option<Rc<dyn NetworkOccupantInterface>>,
    pub key: u32,
    pub end: bool,
}

/// The traffic automaton: the automaton base plus the fields that follow it.
pub struct TrafficAutomaton {
    pub populate_layer: Cell<u32>,
    pub path_index: Cell<i32>,
    pub(crate) st: RefCell<TrafficAutomatonState>,
    /// The shared automaton base, `Automaton`.
    pub base: crate::automata::Automaton,
    /// The network occupant the automaton is on (a held reference).
    pub network_occupant: RefCell<Option<Rc<dyn NetworkOccupantInterface>>>,
    /// That occupant's path info.
    pub path_info: RefCell<Option<Rc<dyn PathInfoInterface>>>,
    /// The path (`PathInfoPath`). Its points are a list of 3D vectors held at its start.
    pub path: RefCell<Option<PathInfoPath>>,
    /// A double-ended queue of lookahead nodes (`LookaheadNode`).
    pub lookahead: RefCell<VecDeque<LookaheadNode>>,
    /// The deque of path-finder route data.
    pub route_info: Rc<RefCell<VecDeque<PathFinder_RouteData>>>,
}

/// Plain-data state of [`TrafficAutomaton`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy)]
pub(crate) struct TrafficAutomatonState {
    /// The populate layer (`PopulateLayer`).
    /// Time a cell lasts, stored as a byte.
    pub cell_lifespan: u8,
    /// The key identifying the path.
    pub path_key: u32,
    /// The lateral offset from the path.
    pub path_offset: f32,
}

impl TrafficAutomaton {
    /// Reads a value out of the state; the borrow ends before this returns.
    #[inline]
    pub(crate) fn rd<R>(&self, f: impl FnOnce(&TrafficAutomatonState) -> R) -> R {
        f(&self.st.borrow())
    }
    /// Stores `cell_lifespan` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_cell_lifespan(&self, v: u8) {
        self.st.borrow_mut().cell_lifespan = v;
    }
    /// Stores `path_key` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_path_key(&self, v: u32) {
        self.st.borrow_mut().path_key = v;
    }
    /// Stores `path_offset` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_path_offset(&self, v: f32) {
        self.st.borrow_mut().path_offset = v;
    }
}

/// Virtual methods that the traffic automaton functions call on `self` and that the automaton base trait lacks. Defaults match the traffic automaton and automaton base bodies; `todo!` marks methods another module ports.
pub trait TrafficAutomatonClass: crate::automata::AutomatonClass {
    /// The embedded class.
    fn traffic(&self) -> &TrafficAutomaton;
    /// Sends a callback message for the given event with its data.
    fn send_callback_message(&self, event: u32, event_data: u32) {
        crate::automata::Automaton::send_callback_message(self.as_class(), event, event_data);
    }
    /// Computes the vector from this automaton to its chase target. Returns false unless the behaviour is 52 and a chase state has a target. Otherwise the vector is the target's position minus this automaton's position.
    fn get_chase_vector(&self) -> Option<Vector3> {
        if self.get_behavior() != 52 {
            return None;
        }
        let s = self.get_state()?;
        let target = {
            let st = s.borrow();
            {
                let c = st.as_state::<crate::automata::AutomataStateChase>()?;
                c.target.clone()
            }
        };
        let target = target?;
        let mut p = [0f32; 3];
        target.get_position(&mut p);
        let pos = self.automaton().position.get();
        Some(Vector3 { x: p[0] - pos.x, y: p[1] - pos.y, z: p[2] - pos.z })
    }
    /// Sets the path: takes the network occupant, a key, a list of 3D vectors and a flag.
    fn set_path(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        path: Option<&PathInfoPath>,
        b: bool,
    ) -> bool {
        TrafficAutomaton::set_path(self.as_traffic_class(), occ, key, path, b)
    }
    /// Offsets a path point in place, using the traffic automaton's implementation.
    fn offset_path_point(&self, p: &mut Vector3) {
        TrafficAutomaton::offset_path_point(self.as_traffic_class(), p);
    }
    /// Gets the edge for a 3D vector and a network occupant. Writes the edge into the byte output
    /// and takes a flag.
    fn get_edge_from_vector(
        &self,
        occ: &Rc<dyn NetworkOccupantInterface>,
        v: &Vector3,
        edge: &mut u8,
        b: bool,
    ) -> bool {
        TrafficAutomaton::get_edge_from_vector(self.as_traffic_class(), &**occ, v, edge, b)
    }
    /// Snaps the automaton onto its path, discarding the result. See `snap_to_path_bool` for the variant that returns whether it succeeded, which the strike tick tests.
    fn snap_to_path(&self) {
        self.snap_to_path_bool();
    }
    /// Snaps the automaton onto its path and reports whether it succeeded.
    fn snap_to_path_bool(&self) -> bool {
        TrafficAutomaton::snap_to_path(self.as_traffic_class())
    }
    /// Resets the automaton to its default speed.
    fn return_to_default_speed(&self) {
        TrafficAutomaton::return_to_default_speed(self.as_traffic_class());
    }
    /// Begins the route with the given flag and returns the result.
    fn begin_route(&self, b: bool) -> bool {
        TrafficAutomaton::begin_route(self.as_traffic_class(), b)
    }
    /// Sets the route information from the given route data, with two flags, and returns the result.
    fn set_route_info(&self, route: &VecDeque<PathFinder_RouteData>, begin: bool, b: bool) -> bool {
        TrafficAutomaton::set_route_info(self.as_traffic_class(), route, begin, b)
    }
    /// Returns the traffic automata manager. Pure virtual on the traffic automaton; subclasses return the city's vehicle manager.
    fn get_traffic_automata_manager(&self) -> Option<Rc<dyn TrafficAutomataManagerOps>>;
    /// The object as this trait (for the default bodies below).
    fn as_traffic_class(&self) -> &dyn TrafficAutomatonClass;
    framework::delegate! { to self.automaton();
        /// Returns the automaton colliding within the given radius. The default finds none.
        fn get_colliding_automaton(&self, r: f32) -> Option<Rc<dyn AutomatonInterface>>;
        /// Recalculates the leader assignments. The default does nothing.
        fn recalculate_leaders(&self);
    }
    /// Advances the automaton along its path by the given time step and returns the result.
    fn do_path_tick(&self, dt: f32) -> bool {
        TrafficAutomaton::do_path_tick(self.as_traffic_class(), dt)
    }
    /// Advances the automaton along a straight line by the given time step and returns the result.
    fn do_straight_line_tick(&self, dt: f32) -> bool {
        TrafficAutomaton::do_straight_line_tick(self.as_traffic_class(), dt)
    }
    /// Starts a trip for the network occupant, given a key and a flag.
    fn start_trip(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, b: bool) -> bool {
        TrafficAutomaton::start_trip(self.as_traffic_class(), occ, key, b)
    }
    /// Interpolates a point the given distance along the path from `start` into `out`. The three optional outputs are left unset.
    fn interpolate_along_path_slot(&self, dist: f32, start: &Vector3, out: &mut Vector3) -> bool {
        self.traffic().interpolate_along_path(self.as_traffic_class(), dist, start, out, None, None, None)
    }
    framework::delegate! { to self.traffic();
        /// Returns the path key.
        fn get_path_key(&self) -> u32;
        /// Returns the network occupant.
        fn get_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>>;
        /// Returns the current position on the path.
        fn get_path_pos(&self) -> Vector3;
        /// Whether this automaton is a train.
        fn is_train(&self) -> bool;
    }
    /// Returns the dispatch destination. Has no default on purpose: most classes return the traffic automaton's dispatch destination, but emergency vehicles read it from their own emergency state, so a default would silently pick the wrong one for them. Each class states its own.
    fn get_dispatch_destination(&self) -> Vector3;
    /// Removes the surrounding automata of the occupant up to the given depth.
    fn remove_surrounding_automata(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, depth: i32) {
        TrafficAutomaton::remove_surrounding_automata(self.as_traffic_class(), occ, depth);
    }
    /// Finds this automaton's leader, if any.
    fn find_leader(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.traffic().find_leader(self.as_traffic_class())
    }
    /// Whether collision detection is enabled.
    fn get_detect_collisions(&self) -> bool {
        self.traffic().get_detect_collisions()
    }
    /// Returns the safe following distance.
    fn get_safe_distance(&self) -> f32 {
        TrafficAutomaton::get_safe_distance(self.as_traffic_class())
    }
    /// Updates the orientation from the given position vector, writing the result into `out`.
    fn update_orientation(&self, p: &Vector3, out: &mut Vector3) {
        self.traffic().update_orientation(p, out);
    }
    /// Slows the vehicle down for a stop light.
    fn slow_down_for_stop_light(&self) {
        TrafficAutomaton::slow_down_for_stop_light(self.as_traffic_class());
    }
    /// Updates the collision state.
    fn update_collision(&self) {
        TrafficAutomaton::update_collision(self.as_traffic_class());
    }
    /// Checks the traffic density at the intersection and returns whether it is too high.
    fn check_intersection_density(&self) -> bool {
        TrafficAutomaton::check_intersection_density(self.as_traffic_class())
    }
    /// Advances the stop-sign behaviour by `dt` seconds.
    fn do_stop_sign_tick(&self, dt: f32) -> bool {
        TrafficAutomaton::do_stop_sign_tick(self.as_traffic_class(), dt)
    }
    /// Advances the stop-at-station behaviour by `dt` seconds.
    fn do_stop_at_station_tick(&self, dt: f32) -> bool {
        TrafficAutomaton::do_stop_at_station_tick(self.as_traffic_class(), dt)
    }
    /// Chooses a new destination and returns whether one was chosen.
    fn choose_new_destination(&self) -> bool {
        TrafficAutomaton::choose_new_destination(self.as_traffic_class())
    }
    /// Chooses the lookahead tiles and returns whether that succeeded.
    fn choose_lookahead_tiles(&self) -> bool {
        TrafficAutomaton::choose_lookahead_tiles(self.as_traffic_class())
    }
    /// Chooses the next lookahead tile from `from` by traffic density, writing it to `to`.
    fn choose_lookahead_tile_by_density(&self, from: &LookaheadNode, to: &mut LookaheadNode) -> bool {
        TrafficAutomaton::choose_lookahead_tile_by_density(self.as_traffic_class(), from, to)
    }
    /// Chooses the next lookahead tile from `from` by following the route, writing it to `to`.
    fn choose_lookahead_tile_by_route(&self, from: &LookaheadNode, to: &mut LookaheadNode) -> bool {
        TrafficAutomaton::choose_lookahead_tile_by_route(self.as_traffic_class(), from, to)
    }
    /// Chooses the best path from the lookahead deque, starting at index `idx`.
    /// The index is the position in the lookahead deque.
    fn choose_best_path(&self, idx: usize, p: &Vector3, key: &mut u32, dist: &mut f32) -> bool {
        TrafficAutomaton::choose_best_path(self.as_traffic_class(), idx, p, key, dist)
    }
    /// Applies the attraction weight of the given occupant to the 4-column weight table.
    fn apply_attraction_weight(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, w: &mut [[f32; 4]]) -> bool {
        self.traffic().apply_attraction_weight(self.as_traffic_class(), occ, w)
    }
    /// Returns the desired number of lookahead tiles.
    fn get_desired_lookahead_count(&self) -> u32 {
        self.traffic().get_desired_lookahead_count().cast_unsigned()
    }
    /// Returns whether the vehicle is close enough to its dispatch destination.
    /// Emergency vehicles override this. Fire trucks call it when choosing a new destination.
    fn close_enough_to_dispatch_destination(&self) -> bool {
        TrafficAutomaton::close_enough_to_dispatch_destination(self.as_traffic_class())
    }
    /// Returns the cell lifespan. Used when building the debug text.
    fn get_cell_lifespan(&self) -> u8 {
        self.traffic().get_cell_lifespan()
    }
    /// Handles a dispatch by sending callback message 6 with argument 0.
    /// Emergency vehicles override this.
    fn handle_dispatched_slot(&self, _p: &Vector3, _occ: Option<Rc<dyn OccupantInterface>>) {
        self.send_callback_message(6, 0);
    }
    /// Handles removal of the network occupant.
    /// Vehicles, emergency vehicles, pedestrians and train cars override this.
    fn handle_network_occupant_removed_slot(&self) {
        self.traffic().handle_network_occupant_removed(self.as_traffic_class());
    }
    /// Handles exit from the network.
    /// Bus, train and mass-transit train types override this and reach this version directly.
    fn handle_exit_network(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        lot: Option<&Rc<dyn av_iface::LotInterface>>,
        rect: &GridRect<i32>,
    ) -> bool {
        self.traffic().handle_exit_network(self.as_traffic_class(), occ, key, lot, rect)
    }
    /// Sets the desired number of cars on a train.
    /// Only trains use this; callers check for a train first, and trains override it.
    fn set_desired_num_cars_slot(&self, _n: u8) {
        unreachable!("slot 202 SetDesiredNumCars on a non-train")
    }
}

/// The traffic automaton interface handed out for its interface ID: a shared handle to the class.
/// [`traffic_ops`] wraps it.
pub struct TrafficFace(pub Rc<dyn TrafficAutomatonClass>);

/// True when `leader` is the same object as `a`, compared by address.
pub fn leads(leader: Option<&Rc<dyn AutomatonInterface>>, a: &Rc<dyn AutomatonInterface>) -> bool {
    leader.is_some_and(|l| std::ptr::addr_eq(Rc::as_ptr(l), Rc::as_ptr(a)))
}

/// True when `a` is already marked for removal (`GetMarkedForRemove`, the fade-out of a soft
/// `RemoveAutomaton`).
fn already_fading(a: &Rc<dyn AutomatonInterface>) -> bool {
    crate::automata::automaton_class_of(a).is_some_and(|c| c.get_marked_for_remove())
}

/// The automata of `list` whose leader is `a`, in list order, as TrafficAutomaton faces: the
/// list read in place, a face built only for a match. Every automaton must be a
/// TrafficAutomaton (the original casts unchecked).
pub fn traffic_ops_led_by(
    list: &[Rc<dyn AutomatonInterface>],
    a: &Rc<dyn AutomatonInterface>,
) -> Vec<Rc<dyn TrafficAutomatonOps>> {
    let mut out = Vec::new();
    for x in list {
        let c = traffic_class_of(x).expect("every automaton of a traffic manager is a traffic automaton");
        let led = leads(c.traffic().base.leader.borrow().as_ref(), a);
        if led {
            out.push(Rc::new(TrafficFace(c)) as Rc<dyn TrafficAutomatonOps>);
        }
    }
    out
}

/// The traffic-automaton class of the automaton behind `handle` (whichever of its interfaces the
/// handle is), or None when the object is not a traffic automaton.
pub fn traffic_class_of<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<dyn TrafficAutomatonClass>> {
    crate::automata::automaton_class_of(handle).and_then(|c| c.as_traffic_automaton())
}

/// The automaton seen through the traffic-automaton operations, None when it is not a traffic automaton.
pub fn traffic_ops(a: &Rc<dyn AutomatonInterface>) -> Option<Rc<dyn TrafficAutomatonOps>> {
    traffic_class_of(a).map(|c| Rc::new(TrafficFace(c)) as Rc<dyn TrafficAutomatonOps>)
}

impl TrafficAutomatonOps for TrafficFace {
    fn as_automaton(&self) -> Rc<dyn AutomatonInterface> {
        self.0.me_automaton().expect("cSC4TrafficAutomaton alive")
    }
    fn get_path_key(&self) -> u32 {
        TrafficAutomatonClass::get_path_key(&*self.0)
    }
    fn is_train(&self) -> bool {
        TrafficAutomatonClass::is_train(&*self.0)
    }
    fn get_dispatch_destination(&self) -> Vector3 {
        TrafficAutomatonClass::get_dispatch_destination(&*self.0)
    }
    fn find_leader(&self) -> Option<Rc<dyn AutomatonInterface>> {
        TrafficAutomatonClass::find_leader(&*self.0)
    }
    fn leader(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.0.traffic().base.leader.borrow().clone()
    }
    fn set_leader_field(&self, leader: Option<Rc<dyn AutomatonInterface>>) {
        *self.0.traffic().base.leader.borrow_mut() = leader;
    }
    fn populate_layer(&self) -> u32 {
        self.0.traffic().populate_layer.get()
    }
    /// The last entry of the route deque. Its first two bytes are the cell.
    fn last_path_cell(&self) -> Option<(u16, u16)> {
        self.0.traffic().route_info.borrow().back().map(|r| route_cell_of_data(r))
    }
    /// Tests whether the network occupant belongs to the given group.
    fn is_in_group(&self, group: u32) -> bool {
        self.as_automaton().as_occupant().expect("cSC4Automaton is an occupant").is_occupant_group(group)
    }
    fn network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.0.traffic().network_occupant.borrow().clone()
    }
    fn path_info_field(&self) -> Option<Rc<dyn PathInfoInterface>> {
        self.0.traffic().path_info.borrow().clone()
    }
    fn set_path_info_field(&self, pi: Option<Rc<dyn PathInfoInterface>>) {
        *self.0.traffic().path_info.borrow_mut() = pi;
    }
    fn path_key_field(&self) -> u32 {
        self.0.traffic().rd(|s| s.path_key)
    }
    fn set_path_field(&self, path: Option<PathInfoPath>) {
        *self.0.traffic().path.borrow_mut() = path;
    }
    fn set_cell_lifespan(&self, v: u8) {
        self.0.traffic().set_cell_lifespan(v);
    }
    fn route_info(&self) -> Rc<RefCell<VecDeque<PathFinder_RouteData>>> {
        self.0.traffic().route_info.clone()
    }
    fn set_populate_layer(&self, layer: u32) {
        self.0.traffic().set_populate_layer(self.0.as_traffic_class(), layer);
    }
    fn handle_dispatched(&self, p: &Vector3, occ: Option<Rc<dyn OccupantInterface>>) {
        self.0.handle_dispatched_slot(p, occ);
    }
    fn start_trip(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, b: bool) -> bool {
        TrafficAutomatonClass::start_trip(&*self.0, occ, key, b)
    }
    fn set_path(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, path: Option<&PathInfoPath>, b: bool) {
        TrafficAutomatonClass::set_path(&*self.0, occ, key, path, b);
    }
    fn handle_network_occupant_removed(&self) {
        self.0.handle_network_occupant_removed_slot();
    }
    fn begin_route(&self, b: bool) -> bool {
        TrafficAutomatonClass::begin_route(&*self.0, b)
    }
    fn get_detect_collisions(&self) -> bool {
        TrafficAutomatonClass::get_detect_collisions(&*self.0)
    }
    fn return_to_default_speed(&self) {
        TrafficAutomatonClass::return_to_default_speed(&*self.0);
    }
    fn set_desired_num_cars(&self, n: u8) {
        self.0.set_desired_num_cars_slot(n);
    }
}

impl TrafficAutomaton {
    /// Builds the debug text. It shows "route: %d, %d" from the first two bytes of the front route entry, only when the route is non-empty.
    /// It shows "edge: %d-%d" from the high and low bytes of the path key.
    /// Then it formats "layer: %d  lifespan: %d  %s %s %s" from the populate layer, the cell lifespan, the edge text, the route text and the base automaton's debug text.
    /// Returns the text.
    pub fn get_debug_extra_text(this: &dyn TrafficAutomatonClass) -> EngineString {
        let t = this.traffic();
        let route = match t.route_info.borrow().front() {
            Some(r) => format!("route: {}, {}", r.x, r.z),
            None => String::new(),
        };
        let key = t.rd(|s| s.path_key);
        let edge = format!("edge: {}-{}", (key >> 8).trunc::<u8>(), key.trunc::<u8>());
        let layer = t.populate_layer.get().cast_signed();
        let lifespan = this.get_cell_lifespan();
        let base = crate::automata::Automaton::get_debug_extra_text(this.as_class());
        EngineString::from_str(&format!(
            "layer: {}  lifespan: {}  {} {} {}",
            layer,
            lifespan,
            edge,
            route,
            base.as_str()
        ))
    }
}

// ---------------------------------------------------------------------------------------------
// R-O1-04 (redo): Shutdown, StartTrip and GetEdgeFromVector of TrafficAutomaton.
// ---------------------------------------------------------------------------------------------

/// Edge directions: edges 0 to 3 point along -x, -z, +x and +z.
const EDGE_DIRECTIONS: [[f32; 3]; 4] = [[-1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];

impl TrafficAutomaton {
    /// Shuts down the automaton. If the occupant is initialized, clears its path and the lookahead deque.
    /// Then runs the base shutdown.
    pub fn shutdown(this: &dyn TrafficAutomatonClass) -> bool {
        let occ = this.as_occupant().expect("cSC4Automaton +0x8");
        if occ.is_initialized() {
            this.set_path(None, 0, None, false);
            this.traffic().clear_lookahead_deque();
        }
        this.automaton().shutdown(this.as_class())
    }

    /// Starts a trip for the occupant using the given path key.
    /// Reads the occupant's path info and the traffic network before the path info is checked for null, so the occupant is used unchecked.
    /// Looks up the path for the key. If there is none and `b` is set, finds the best path from the key's bytes and the current path position, which may rewrite the key.
    /// Fewer than 2 points: returns false.
    /// Otherwise sets the path, resets the network's lane tick for the key's low two bytes to zero, and returns true.
    pub fn start_trip(
        this: &dyn TrafficAutomatonClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        b: bool,
    ) -> bool {
        let pi = occ.expect("StartTrip: null occupant (the original crashes)").get_path_info();
        let mut k = key;
        let net = ctx().city().get_traffic_network();
        let Some(pi) = pi else { return false };
        let ty = (key >> 24) & 0xf;
        let mid = (key >> 8).trunc::<u8>();
        let mut path = pi.get_path_by_key(key, None);
        if b && path.is_none() {
            let pos = this.get_path_pos();
            path = pi.get_best_path(PathInfoPathType(ty), mid, key.trunc::<u8>(), &pos, Some(&mut k), None);
        }
        let Some(path) = path else { return false };
        if path.points.len() < 2 {
            return false;
        }
        this.set_path(occ, k, Some(&path), b);
        let net = net.expect("GetTrafficNetwork (the original does not test)");
        let layer = av_iface::AutomataManager_PopulateLayer(this.traffic().populate_layer.get());
        let tick = net.get_lane_tick(occ, layer, PathInfoPathType(ty), mid, key.trunc::<u8>());
        // SAFETY: the network map hands out a pointer into its own per-lane tables, as in the original.
        unsafe { *tick = 0 };
        true
    }

    /// Finds the edge whose direction best matches the vector. Starts with no edge and a best score of -2.0.
    /// For edges 0 to 3, computes the dot product of the vector with [`EDGE_DIRECTIONS`]. NaN scores never win.
    /// Without `check`, the best edge is chosen directly. With `check`, it is chosen only if the occupant has a path connection from the path key's group to that edge.
    /// Returns whether an edge was found and its score is at least 0.6.
    pub fn get_edge_from_vector(
        this: &dyn TrafficAutomatonClass,
        occ: &dyn NetworkOccupantInterface,
        v: &Vector3,
        edge: &mut u8,
        check: bool,
    ) -> bool {
        Self::get_edge_from_vector_with(v, edge, check, |e| {
            let ty = ((this.traffic().rd(|s| s.path_key) >> 24) & 0xf) as u8;
            occ.path_connection_exists(PathInfoPathType(u32::from(ty)), 0xff, e).trunc::<u8>() != 0
        })
    }

    /// Same as [`get_edge_from_vector`], with the connection check supplied as a closure.
    pub fn get_edge_from_vector_with(
        v: &Vector3,
        edge: &mut u8,
        check: bool,
        mut exists: impl FnMut(u8) -> bool,
    ) -> bool {
        *edge = 0xff;
        let mut best: f32 = -2.0;
        for (i, d) in EDGE_DIRECTIONS.iter().enumerate() {
            let x = d[0] * v.x;
            let yz = (v.y * d[1], v.z * d[2]);
            let s = yz.1 + (x + yz.0);
            if s > best && (!check || exists(i.trunc::<u8>())) {
                *edge = i.trunc::<u8>();
                best = s;
            }
        }
        *edge != 0xff && best >= 0.6
    }
}

impl TrafficAutomaton {
    /// Writes a version tag of 2 (3 when any route cell is past column or row 255, see below), then the base automaton's data; if the base write fails, it stops and
    /// returns that false result.
    /// Then writes the leader as a serializable, the populate layer as u32, the cell lifespan as u8,
    /// the network occupant as a serializable, the path key as u32, the path index as u32, the route
    /// count as u32, and each route entry's 3 bytes in deque order. Returns the base write's result.
    ///
    /// Version 3 is the same layout with each route entry's cell stored as two 16-bit values instead of two bytes
    /// (the travel type stays one byte). It is written only when a route cell needs it, so the save of any
    /// automaton whose route stays within 256 cells is byte-identical to version 2.
    pub fn write(this: &dyn TrafficAutomatonClass, os: &dyn OStream) -> bool {
        let wide = this.traffic().route_info.borrow().iter().any(PathFinder_RouteData::is_wide);
        os.set_uint16(if wide { ROUTE_VERSION_WIDE } else { 2 });
        if !this.automaton().write(this.as_class(), os) {
            return false;
        }
        let t = this.traffic();
        let leader = this.automaton().leader.borrow().clone();
        crate::automata::write_gz_serializable(os, leader.as_ref());
        os.set_uint32(t.populate_layer.get());
        os.set_uint8(t.rd(|s| s.cell_lifespan));
        let occ = t.network_occupant.borrow().clone();
        crate::automata::write_gz_serializable(os, occ.as_ref());
        os.set_uint32(t.rd(|s| s.path_key));
        os.set_uint32(t.path_index.get().cast_unsigned());
        let routes = t.route_info.borrow();
        os.set_uint32(routes.len().trunc::<u32>());
        for r in routes.iter() {
            if wide {
                os.set_uint16(r.x);
                os.set_uint16(r.z);
            } else {
                os.set_uint8(r.x.trunc::<u8>());
                os.set_uint8(r.z.trunc::<u8>());
            }
            os.set_uint8(r.travel_type);
        }
        true
    }

    /// Requires version tag 2 and a successful base read, otherwise returns false.
    /// Releases and reads back the leader as a serializable without adding a reference, reads the populate
    /// layer as u32, the cell lifespan as u8, then releases and reads the network occupant as a
    /// serializable.
    /// Reads the path key straight into `path_key` as u32, then `path_index` as u32. Clears the route
    /// deque and pushes back a u32 count of 3-byte route entries.
    /// Stream read errors are not checked: locals stay 0 where a read fails, and the key keeps its
    /// previous value. Returns true.
    pub fn read(this: &dyn TrafficAutomatonClass, is: &dyn IStream) -> bool {
        let mut version = 0u16;
        is.get_uint16(&mut version);
        if version != 2 && version != ROUTE_VERSION_WIDE {
            return false;
        }
        let wide = version == ROUTE_VERSION_WIDE;
        if !this.automaton().read(this.as_class(), is) {
            return false;
        }
        let t = this.traffic();
        {
            *this.automaton().leader.borrow_mut() = None;
            let leader: Option<Rc<dyn AutomatonInterface>> =
                ::av_lib::load_save::read_serializable(is, false).ok().flatten();
            *this.automaton().leader.borrow_mut() = leader;
        }
        // The original reads the populate layer and the path index through one local: a failed
        // second read leaves the first value. Its initial value is stack garbage; 0 here.
        let mut l64 = 0u32;
        is.get_uint32(&mut l64);
        t.populate_layer.set(l64);
        let mut life = t.rd(|s| s.cell_lifespan);
        is.get_uint8(&mut life);
        t.put_cell_lifespan(life);
        {
            *t.network_occupant.borrow_mut() = None;
            let occ: Option<Rc<dyn NetworkOccupantInterface>> =
                ::av_lib::load_save::read_serializable(is, false).ok().flatten();
            *t.network_occupant.borrow_mut() = occ;
        }
        let mut key = t.rd(|s| s.path_key);
        is.get_uint32(&mut key);
        t.put_path_key(key);
        is.get_uint32(&mut l64);
        t.path_index.set(l64.cast_signed());
        let mut routes = t.route_info.borrow_mut();
        routes.clear();
        let mut n = 0u32;
        is.get_uint32(&mut n);
        // One local for every entry (a failed read repeats the previous bytes; the first starts as
        // stack garbage in the original, 0 here).
        let mut r = PathFinder_RouteData::default();
        for _ in 0..n {
            if wide {
                is.get_uint16(&mut r.x);
                is.get_uint16(&mut r.z);
            } else {
                let (mut x, mut z) = (r.x.trunc::<u8>(), r.z.trunc::<u8>());
                is.get_uint8(&mut x);
                is.get_uint8(&mut z);
                (r.x, r.z) = (u16::from(x), u16::from(z));
            }
            is.get_uint8(&mut r.travel_type);
            routes.push_back(r);
        }
        true
    }
}

impl TrafficAutomaton {
    /// Holds the base and empty members; the full setup is done in `new`.
    pub fn blank(base: crate::automata::Automaton) -> Self {
        Self {
            base,
            st: RefCell::new(TrafficAutomatonState { cell_lifespan: 0, path_key: 0, path_offset: 0.0 }),
            path_index: Cell::new(0),
            populate_layer: Cell::new(0),
            network_occupant: RefCell::new(None),
            path_info: RefCell::new(None),
            path: RefCell::new(None),
            lookahead: RefCell::new(VecDeque::new()),
            route_info: Rc::new(RefCell::new(VecDeque::new())),
        }
    }

    /// Constructor. `base` is the automaton base built by the caller with the same manager and key.
    /// Then, in order: the cell lifespan = 0 (byte), the network occupant and path info null, the path,
    /// index, offset and the two deques zeroed, the occupant flags byte gets bit 0x10 set, the path key
    /// = 0xffff (a 32-bit store), and the populate layer = 7.
    pub fn new(base: crate::automata::Automaton) -> Self {
        let t = Self::blank(base);
        let occ = &t.base.occ;
        occ.set_all_flags(occ.get_flags() | 0x10);
        t.put_path_key(0xffff);
        t.populate_layer.set(7);
        t
    }

    // ---- triviais ----

    /// Returns the path offset.
    pub fn get_path_offset(&self) -> f32 {
        self.rd(|s| s.path_offset)
    }

    /// Returns the route deque.
    pub fn get_route_info(&self) -> Rc<RefCell<VecDeque<PathFinder_RouteData>>> {
        self.route_info.clone()
    }

    /// Returns the lookahead deque.
    pub fn get_lookahead_deque(&self) -> &RefCell<VecDeque<LookaheadNode>> {
        &self.lookahead
    }

    /// Returns the position.
    pub fn get_path_pos(&self) -> Vector3 {
        self.base.position.get()
    }

    // ---- functions ----

    /// Sets the populate layer. Adds a reference to the network occupant, clears the path with
    /// `set_path(None, key, None, true)`, stores the layer, re-applies the path to the occupant with
    /// `set_path(occupant, key, None, true)`, then releases the held reference.
    pub fn set_populate_layer(&self, this: &dyn TrafficAutomatonClass, layer: u32) {
        let occ = self.network_occupant.borrow().clone();
        let key = self.rd(|s| s.path_key);
        this.set_path(None, key, None, true);
        self.populate_layer.set(layer);
        this.set_path(occ.as_ref(), key, None, true);
        drop(occ);
    }

    /// Releases the occupant of every lookahead node, front to back, nulling each one, then clears the deque.
    pub fn clear_lookahead_deque(&self) {
        let n = self.lookahead.borrow().len();
        for i in 0..n {
            let occ = self.lookahead.borrow_mut()[i].occupant.take();
            drop(occ);
        }
        self.lookahead.borrow_mut().clear();
    }

    /// Handles removal of the network occupant by calling `Remove(false)`.
    pub fn handle_network_occupant_removed(&self, this: &dyn TrafficAutomatonClass) {
        this.remove(false);
    }

    /// Returns false without an occupant or path info. Otherwise picks a random path with `GetRandomPathWildcard`, using type = key >> 24 & 0xf, entry edge = key >> 8, wildcard 255, the shared random source, and the current key.
    /// When a path is found, sets it as the occupant's path.
    pub fn choose_random_path(
        &self,
        this: &dyn TrafficAutomatonClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
    ) -> bool {
        let Some(occ) = occ else { return false };
        let Some(pi) = occ.get_path_info() else { return false };
        if let Some((k, p)) =
            av_mods::site::vehicle_path(|| crate::mod_hooks::path(this, self.base.position.get(), key))
                .and_then(|k| Some((k, pi.get_path_by_key(k, None)?)))
        {
            this.set_path(Some(occ), k, Some(&p), true);
            return true;
        } // mod hook: VehicleHooks::choose_path (no mod: not called)
        let mut new_key = 0u32;
        let path = crate::automata::with_s_random(|random| {
            pi.get_random_path_wildcard(
                PathInfoPathType(key >> 24 & 0xf),
                (key >> 8).trunc::<u8>(),
                255,
                random,
                Some(&mut new_key),
                None,
            )
        });
        let Some(path) = path else { return false };
        this.set_path(Some(occ), new_key, Some(&path), true);
        true
    }

    /// Chooses a random path (`ChooseRandomPath`), then removes the automaton with `Remove(false)`, and returns false.
    pub fn handle_exit_network(
        &self,
        this: &dyn TrafficAutomatonClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        _lot: Option<&Rc<dyn av_iface::LotInterface>>,
        _rect: &GridRect<i32>,
    ) -> bool {
        self.choose_random_path(this, occ, key);
        this.remove(false);
        false
    }

    /// Returns true when a cell lifespan is set, the automaton is on layer 7 or 8 with automata flag 0x200000, or the occupant is of network type 2. Otherwise false.
    pub fn should_keep_alive(&self, this: &dyn TrafficAutomatonClass) -> bool {
        if self.rd(|s| s.cell_lifespan) != 0 || self.populate_layer.get().wrapping_sub(7) < 2 {
            return true;
        }
        if this.check_automata_flag(0x200000) {
            return true;
        }
        let occ = self.network_occupant.borrow().clone();
        if let Some(occ) = occ
            && occ.is_of_type(av_iface::NetworkManager_eNetworkType(2))
        {
            return true;
        }
        crate::mod_hooks::kept_alive(|| {
            crate::mod_hooks::lifespan(
                this,
                self.base.position.get(),
                self.populate_layer.get(),
                self.rd(|s| s.path_key),
            )
        }) // port-only mod site (no mod: false, the original's answer): VehicleKeepAlive, Lifespan
    }

    /// Clears flag 4 and stores the destination. Stores the unit vector toward it (its y component is
    /// computed as `d.y - d.y`), then moves toward it with None and that unit vector.
    /// If the distance is 0 (or NaN), sets flag 4 and sends callback 4.
    pub fn set_destination(&self, this: &dyn TrafficAutomatonClass, d: &[f32; 3]) {
        this.set_automata_flag(4, false);
        self.base.destination.set(Vector3 { x: d[0], y: d[1], z: d[2] });
        let pos = self.base.position.get();
        let dx = d[0] - pos.x;
        // Deliberate `d[1] - d[1]`: keeps the float result (NaN for a non-finite coordinate) of the original.
        #[allow(clippy::eq_op)]
        let dy = d[1] - d[1];
        let dz = d[2] - pos.z;
        let len = (dz * dz + (dy * dy + dx * dx)).sqrt();
        if len > 0.0 {
            let inv = K_ONE / len;
            let v = Vector3 { x: dx * inv, y: dy * inv, z: dz * inv };
            self.base.orientation.set(v);
            this.move_to(None, Some(&[v.x, v.y, v.z]));
        } else {
            this.set_automata_flag(4, true);
            this.send_callback_message(4, 0);
        }
    }

    /// The path defaults to `path` and the index to `path_index`. The walk is done by
    /// [`interpolate_along_path_with`], using the path-point offset hook.
    pub fn interpolate_along_path(
        &self,
        this: &dyn TrafficAutomatonClass,
        dist: f32,
        start: &Vector3,
        out: &mut Vector3,
        idx: Option<&Cell<i32>>,
        path: Option<&[Vector3]>,
        mut remaining: Option<&mut f32>,
    ) -> bool {
        if let Some(r) = remaining.as_deref_mut() {
            *r = 0.0;
        }
        let own = self.path.borrow();
        let path = match path {
            Some(p) => p,
            None => match own.as_ref() {
                Some(p) => &p.points[..],
                None => return false,
            },
        };
        interpolate_along_path_with(
            &|p| this.offset_path_point(p),
            dist,
            start,
            out,
            idx.unwrap_or(&self.path_index),
            path,
            remaining,
        )
    }

    /// Returns false without an occupant. If the chase vector check passes, the weight is set to 100.
    /// Otherwise a controller is required and flag 0x4000 must be unset.
    /// Then the chase vector is normalized (with no zero test), and the edge is looked up from the chase
    /// vector with the edge-lookup flag set.
    /// For an edge other than 255, each row i with a path i -> edge moves
    /// `max(w[opp], 100) * |weight| * 0.01` from the opposite edge to it. The `max(w[opp] - v, 0)` term
    /// keeps the rest.
    pub fn apply_attraction_weight(
        &self,
        this: &dyn TrafficAutomatonClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        weights: &mut [[f32; 4]],
    ) -> bool {
        let Some(occ) = occ else { return false };
        if let Some(chase) = this.get_chase_vector() {
            self.base.put_attraction_vector(chase);
            self.base.put_attraction_max_speed(100.0);
        } else {
            if self.base.controller.borrow().is_none() {
                return false;
            }
            if this.check_automata_flag(0x4000) {
                return false;
            }
        }
        let _ = this.get_traffic_automata_manager();
        let v = self.base.rd(|s| s.attraction_vector);
        let len = (v.z * v.z + (v.y * v.y + v.x * v.x)).sqrt();
        let inv = K_ONE / len;
        let n = Vector3 { x: v.x * inv, y: v.y * inv, z: inv * v.z };
        self.base.put_attraction_vector(n);
        let mut edge = 0u8;
        this.get_edge_from_vector(occ, &n, &mut edge, true);
        if edge == 0xff {
            return true;
        }
        let w = self.base.rd(|s| s.attraction_max_speed);
        // Absolute value as `w < 0 ? -w : w` (NaN keeps w), then multiplied by 0.01.
        let factor = (if w < 0.0 { -w } else { w }) * 0.01;
        let opp = (edge.wrapping_add(2) & 3) as usize;
        for i in 0..4u8 {
            if occ.path_connection_exists(PathInfoPathType(0), i, edge).trunc::<u8>() != 0 {
                let row = &mut weights[i as usize];
                // maxss: the second operand on NaN.
                let o = row[opp];
                let m = if o > 100.0 { o } else { 100.0 };
                let moved = m * factor;
                row[edge as usize] += moved;
                let rest = row[opp] - moved;
                row[opp] = if rest > 0.0 { rest } else { 0.0 };
            }
        }
        true
    }
}

/// The walk after the defaults are applied. `offset` (the path-point offset hook, vtable slot 164) is applied to each next point.
/// Starts at `start` and walks `dist` along the points after `idx`, advancing `idx` past each point reached. Returns true when it stops inside a segment.
/// At the end of the path, the remaining distance minus the last segment goes to `remaining`, and `out` overshoots along it (returns false).
/// Lengths are computed as `sqrt(dz² + (dx² + dy²))`. A segment longer than 1e-5 is normalized; shorter ones stay raw.
pub fn interpolate_along_path_with(
    offset: &dyn Fn(&mut Vector3),
    mut dist: f32,
    start: &Vector3,
    out: &mut Vector3,
    idx: &Cell<i32>,
    path: &[Vector3],
    remaining: Option<&mut f32>,
) -> bool {
    let last = (path.len() as u64).wrapping_sub(1);
    *out = *start;
    let mut i = idx.get();
    if i < 0 {
        idx.set(0);
        i = 0;
    } else if last <= i64::from(i).cast_unsigned() {
        if let Some(r) = remaining {
            *r = dist;
        }
        return false;
    }
    if last <= i64::from(i).cast_unsigned() {
        return false;
    }
    loop {
        let j = i64::from(i.wrapping_add(1)).wrap::<usize>();
        let mut p = path[j];
        offset(&mut p);
        let mut dx = p.x - out.x;
        let mut dy = p.y - out.y;
        let mut dz = p.z - out.z;
        let len = (dz * dz + (dx * dx + dy * dy)).sqrt();
        if len > 1e-5 {
            let inv = K_ONE / len;
            dx *= inv;
            dy *= inv;
            dz *= inv;
        }
        if len >= dist {
            out.x += dx * dist;
            out.y += dy * dist;
            out.z += dz * dist;
            return true;
        }
        let k = i64::from(idx.get()).wrapping_add(1);
        idx.set(k.trunc::<i32>());
        if last <= k.cast_unsigned() {
            if !(dist > 0.0) || !(len > 0.0) {
                return false;
            }
            if let Some(r) = remaining {
                *r = dist - len;
            }
            out.x += dx * dist;
            out.y += dy * dist;
            out.z += dz * dist;
            return false;
        }
        *out = p;
        dist -= len;
        i = idx.get();
        if last <= i64::from(i).cast_unsigned() {
            return false;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// R8-O0-22c: os getters/setters simples do TrafficAutomaton.
// ---------------------------------------------------------------------------------------------

impl TrafficAutomaton {
    /// Returns the network occupant.
    pub fn get_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.network_occupant.borrow().clone()
    }

    /// Sets the path offset.
    pub fn set_path_offset(&self, v: f32) {
        self.put_path_offset(v);
    }

    /// Returns false: this automaton is never a train.
    pub fn is_train(&self) -> bool {
        false
    }

    /// Returns the cell lifespan.
    pub fn get_cell_lifespan(&self) -> u8 {
        self.rd(|s| s.cell_lifespan)
    }

    /// Sets the cell lifespan.
    pub fn set_cell_lifespan(&self, v: u8) {
        self.put_cell_lifespan(v);
    }

    /// Returns the path key.
    pub fn get_path_key(&self) -> u32 {
        self.rd(|s| s.path_key)
    }

    /// Returns whether collision detection is enabled, i.e. automata flag 8 is set.
    pub fn get_detect_collisions(&self) -> bool {
        self.base.check_automata_flag(8)
    }

    /// Returns the byte of the shared tuning parameters, zero-extended.
    pub fn get_desired_lookahead_count(&self) -> i32 {
        crate::automata::with_tuning_params(|t| i32::from(t.byte_1e4))
    }

    /// Returns the destination cell of the base.
    pub fn get_dispatch_destination(&self) -> &Cell<Vector3> {
        &self.base.destination
    }
}

// ---------------------------------------------------------------------------------------------
// R8-O0-22b: FindLeader.
// ---------------------------------------------------------------------------------------------

/// The `TileInfo` as [`TrafficTileInfo`] (the av_iface type is the trait since J2: identity).
pub(crate) fn traffic_tile_info(info: &Rc<TrafficNetworkMap_TileInfo>) -> Rc<dyn TrafficTileInfo> {
    info.clone()
}

/// The network occupant of the tile info returned for a neighbouring edge.
pub fn tile_info_occupant(info: &Rc<TrafficNetworkMap_TileInfo>) -> Option<Rc<dyn NetworkOccupantInterface>> {
    traffic_tile_info(info).network_occupant()
}

impl TrafficAutomaton {
    /// With two or more nodes in the lookahead (`lookahead`), returns the first non-null leader found on
    /// each node's tile with key, masks 0x0fff00ff and 0x0fffff00, in deque order (None if none).
    /// Otherwise: without a network occupant (`network_occupant`), returns None. Else it looks for the
    /// leader on the tile itself, and finally on the neighboring tile across the key's edge.
    /// The neighbor lookup uses the traffic network map with the key
    /// `type << 24 | ((key << 8) + 0x200) & 0x300 | 0xff` and mask 0x0f00ff00.
    pub fn find_leader(&self, this: &dyn TrafficAutomatonClass) -> Option<Rc<dyn AutomatonInterface>> {
        let nodes: Vec<(Option<Rc<dyn NetworkOccupantInterface>>, u32)> =
            self.lookahead.borrow().iter().map(|n| (n.occupant.clone(), n.key)).collect();
        if nodes.len() >= 2 {
            for (occ, key) in &nodes {
                let l = Self::find_leader_in_tile(this, occ.as_ref(), *key, 0x0fff_00ff, 0x0fff_ff00);
                if l.is_some() {
                    return l;
                }
            }
            return None;
        }
        let occ = self.network_occupant.borrow().clone()?;
        let key = self.rd(|s| s.path_key);
        if let Some(l) = Self::find_leader_in_tile(this, Some(&occ), key, 0x0fff_00ff, 0x0fff_ff00) {
            return Some(l);
        }
        let map = ctx().traffic_network_map();
        let path_type = (key >> 24) & 0xf;
        let info =
            map.get_tile_info_at_neighbor_edge(Some(&occ), key.trunc::<u8>(), false, PathInfoPathType(path_type as _))?;
        let neighbor_key = (path_type << 24).wrapping_add((key << 8).wrapping_add(512) & 0x300).wrapping_add(255);
        let next = tile_info_occupant(&info);
        Self::find_leader_in_tile(this, next.as_ref(), neighbor_key, 0x0f00_ff00, 0x0f00_ff00)
    }
}

// ---- R9-O1-04: Init, HandleEnterState, HandleExitState ----

/// Calls the base automaton's init directly.
fn automaton_init(this: &dyn TrafficAutomatonClass) -> bool {
    this.automaton().init(this.as_class())
}

/// Base enter-state handling, not yet part of this port. The default of vtable slot 117 is also `todo!`.
fn automaton_handle_enter_state(
    this: &dyn TrafficAutomatonClass,
    s: Option<&Rc<RefCell<av_iface::tAutomataState>>>,
) -> bool {
    crate::automata::Automaton::handle_enter_state(this.as_class(), s)
}

/// Player drive command meaning inactive: -1.0.
const PLAYER_DRIVE_COMMAND_INACTIVE: f32 = -1.0;

/// The state as the tAutomataStatePlayerDrive state 16 is (the original's static cast).
fn pd_mut(st: &RefCell<av_iface::tAutomataState>) -> std::cell::RefMut<'_, crate::automata::AutomataStatePlayerDrive> {
    std::cell::RefMut::map(st.borrow_mut(), |b| {
        b.as_state_mut::<crate::automata::AutomataStatePlayerDrive>().expect("state 16 is tAutomataStatePlayerDrive")
    })
}

impl TrafficAutomaton {
    /// Returns true if already initialized (the initialized flag of the occupant subobject).
    /// Otherwise runs the base init. If the flag byte is set or the base init fails, returns the base's result.
    /// Without flag 0x4000, runs the attraction update. Without flag 0x2000, snaps to the path. Returns true.
    pub fn init(this: &dyn TrafficAutomatonClass) -> bool {
        let occ = this.as_occupant().expect("cSC4TrafficAutomaton+0x8 (cSC4Occupant)");
        if occ.is_initialized() {
            return true;
        }
        let r = automaton_init(this);
        if this.automaton().rd(|s| s.read_flag) != 0 || !r {
            return r;
        }
        if !this.check_automata_flag(0x4000) {
            this.update_attraction();
        }
        if !this.check_automata_flag(0x2000) {
            this.snap_to_path();
        }
        true
    }

    /// Handles entering a state. State 30 sets the speed to (0.0, 0.5) via vtable slot 36. State 16 (player drive) runs [`Self::enter_player_drive`].
    /// Always ends by calling the base's enter-state handler.
    pub fn handle_enter_state(
        this: &dyn TrafficAutomatonClass,
        s: Option<&Rc<RefCell<av_iface::tAutomataState>>>,
    ) -> bool {
        if let Some(st) = s {
            let id = st.borrow().base().qword_8.trunc::<u32>();
            if id == 30 {
                this.set_speed(0.0, 0.5);
            } else if id == 16 {
                Self::enter_player_drive(this, st);
            }
        }
        automaton_handle_enter_state(this, s)
    }

    /// Player drive enter: creates effect (0, 0, 5) for the occupant on the traffic effect manager from
    /// `effects` of the traffic automata manager (no null check), and stores it on the automaton.
    /// Initializes a dynamic particle system and stores it on the automaton. When that succeeds, adds a
    /// particle with no model, also stored on the automaton, at (x, z) = (position x, position z), height
    /// the vertical position, half size (1, 1), half height 1, inverse mass 1e-7, and all other values zero.
    /// Clears automata flag 64. Clears the route and lookahead (`lookahead`) deques.
    /// Calls the base's enter-state handler here and again at the end.
    /// When the network occupant (`network_occupant`) has any network flag from 0x403c1004 and network flag
    /// 0x80000, it is stored on the automaton, adding a reference and releasing the old one.
    /// If that first test passes, one field is set to 0 and another to `PLAYER_DRIVE_COMMAND_INACTIVE`.
    fn enter_player_drive(this: &dyn TrafficAutomatonClass, st: &Rc<RefCell<av_iface::tAutomataState>>) {
        use ::av_effects::dynamic_particle_effect::DynamicParticleEffect;
        use ::av_effects::rigid_body_simulator2_d::ObjectDesc;
        let mgr =
            this.get_traffic_automata_manager().expect("GetTrafficAutomataManager (the original does not test it)");
        let occ = this.as_occupant();
        let effect = mgr.create_effect(0, 0, 5, occ.as_ref());
        pd_mut(st).traffic_effect = Some(effect);
        let sys = DynamicParticleEffect::init_dynamic_particle_system();
        pd_mut(st).particle_system = Some(sys.clone());
        let a = this.automaton();
        let pos = a.position.get();
        let k = ::av_scene3d::utilities::SCENE_K_ZERO;
        let desc = ObjectDesc {
            pos: [pos.x, pos.z],
            vel: [0.0, 0.0],
            z: pos.y,
            vz: 0.0,
            angle: 0.0,
            angular_vel: 0.0,
            half_size: [1.0, 1.0],
            half_height: 1.0,
            inv_mass: f32::from_bits(0x33d6_bf95),
            friction: [0.0, 0.0],
            angular_friction: 0.0,
            has_friction: false,
            accel: [0.0, 0.0],
            contact_point: [k, k, k],
            contact_normal: [0.0, 0.0],
            collisions: 0,
        };
        let particle = sys.add_particle(&desc, None);
        pd_mut(st).particle = Some(particle);
        this.set_automata_flag(64, false);
        let t = this.traffic();
        t.route_info.borrow_mut().clear();
        t.lookahead.borrow_mut().clear();
        automaton_handle_enter_state(this, Some(st));
        let net = t.network_occupant.borrow().clone();
        if let Some(net) = net
            && net.has_any_network_flag(0x403c_1004)
        {
            if net.has_network_flag(0x80000) {
                let mut b = st.borrow_mut();
                let pd = b
                    .as_state_mut::<crate::automata::AutomataStatePlayerDrive>()
                    .expect("state 16 is tAutomataStatePlayerDrive");
                let same =
                    matches!(&pd.network, Some(o) if Rc::as_ptr(o).cast::<()>() == Rc::as_ptr(&net).cast::<()>());
                if !same {
                    let old = pd.network.replace(net.clone());
                    drop(old);
                }
            }
            let mut b = st.borrow_mut();
            let pd = b
                .as_state_mut::<crate::automata::AutomataStatePlayerDrive>()
                .expect("state 16 is tAutomataStatePlayerDrive");
            pd.speed_flag = 0;
            pd.command_press_times[4] = PLAYER_DRIVE_COMMAND_INACTIVE;
        }
    }

    /// Handles leaving a state. A null state or one with no case gets only the base handling.
    /// State 30: returns to default speed, clears flags 16 and 32, runs the base handling, and returns true. State 13 does the same steps without the base handling.
    /// State 21: if flag 1 is unset, snaps to the path. Returns true.
    /// State 16 (player drive): runs [`Self::exit_player_drive`], then the base handling.
    pub fn handle_exit_state(
        this: &dyn TrafficAutomatonClass,
        s: Option<&Rc<RefCell<av_iface::tAutomataState>>>,
    ) -> bool {
        if let Some(st) = s {
            let id = st.borrow().base().qword_8.trunc::<u32>();
            match id {
                16 => Self::exit_player_drive(this, st),
                30 => {
                    this.return_to_default_speed();
                    this.set_automata_flag(16, false);
                    this.set_automata_flag(32, false);
                    this.automaton().handle_exit_state(this.as_class(), s);
                    return true;
                }
                13 => {
                    this.return_to_default_speed();
                    this.set_automata_flag(16, false);
                    this.set_automata_flag(32, false);
                    return true;
                }
                21 => {
                    if !this.check_automata_flag(1) {
                        this.snap_to_path();
                    }
                    return true;
                }
                _ => {}
            }
        }
        this.automaton().handle_exit_state(this.as_class(), s)
    }

    /// Exit of player drive: if automata flag 1 and flag 0x2000 are both unset, snaps to the path.
    /// Stops and clears the effects in those two slots on the traffic effect manager (`effects`).
    /// Stops the damage effect (Stop(0)) and releases it.
    /// If a particle system exists, deletes the particle and clears it, shuts down the dynamic particle
    /// system, and clears the particle system.
    /// The damage effect is released without clearing the field, which leaves a stale pointer in the leaving state. Here the Rc is dropped, which performs the same release.
    fn exit_player_drive(this: &dyn TrafficAutomatonClass, st: &RefCell<av_iface::tAutomataState>) {
        use ::av_effects::dynamic_particle_effect::DynamicParticleEffect;
        if !this.check_automata_flag(1) {
            this.set_automata_flag(0x2000, false);
            this.snap_to_path();
        }
        let f78 = pd_mut(st).traffic_effect.clone();
        if let Some(e) = f78 {
            let mgr =
                this.get_traffic_automata_manager().expect("GetTrafficAutomataManager (the original does not test it)");
            mgr.stop_effect(&e);
            pd_mut(st).traffic_effect = None;
        }
        let f80 = pd_mut(st).accident.clone();
        if let Some(e) = f80 {
            let mgr =
                this.get_traffic_automata_manager().expect("GetTrafficAutomataManager (the original does not test it)");
            mgr.stop_effect(&e);
            pd_mut(st).accident = None;
        }
        let f98 = pd_mut(st).damage_effect.take();
        if let Some(fx) = f98 {
            fx.stop(av_iface::VisualEffectTransitionType(0));
            drop(fx);
        }
        let sys = pd_mut(st).particle_system.clone();
        if let Some(sys) = sys {
            let p = pd_mut(st).particle.take();
            if let Some(p) = p {
                sys.delete_particle(&p);
            }
            DynamicParticleEffect::shutdown_dynamic_particle_system();
            pd_mut(st).particle_system = None;
        }
    }
}

// Constants for the traffic automaton ticks, collision and lookahead.

/// What TrafficAutomaton reads of the manager its slot 181 (`GetTrafficAutomataManager`) returns.
pub trait TrafficAutomataManagerOps {
    /// Reports whether the given automaton is a traffic automaton.
    fn is_traffic_automaton(&self, a: Option<&Rc<dyn AutomatonInterface>>) -> bool;
    /// Clock multiplier for a populate layer.
    fn get_clock_multiplier(&self, layer: u32) -> f32;
    /// Computes the edge density for an occupant on a tile and population layer, writing per-edge values into a 4-element table.
    fn get_edge_density(
        &self,
        occ: &Rc<dyn NetworkOccupantInterface>,
        tile: Option<&Rc<av_iface::TrafficNetworkMap_TileInfo>>,
        layer: u32,
        density: f32,
        out: &mut [[f32; 4]; 4],
    );
    /// Returns the edge-density multiplier for a population layer as an f64.
    fn get_edge_density_multiplier(&self, layer: u32) -> f64;
    /// The original casts an AutomatonInterface* it knows is traffic to TrafficAutomaton*.
    fn as_traffic(&self, a: &Rc<dyn AutomatonInterface>) -> Rc<dyn TrafficAutomatonOps>;
    /// Returns the default path type for this automaton.
    fn get_default_path_type(&self, a: &dyn TrafficAutomatonOps) -> u32;
    /// Creates an accident effect on the given occupant with the given radius and time. Non-virtual; called on the occupant returned by the trip-start hook. Returns the new effect.
    fn create_accident(
        &self,
        occupant: &Rc<dyn OccupantInterface>,
        radius: i32,
        time: u32,
    ) -> Rc<RefCell<TrafficEffect>>;
    /// Creates a traffic effect through the effect manager, called directly on the occupant returned by the enter-state handler.
    fn create_effect(
        &self,
        x: i32,
        z: i32,
        radius: i32,
        occupant: Option<&Rc<dyn OccupantInterface>>,
    ) -> Rc<RefCell<TrafficEffect>>;
    /// Stops a traffic effect through the effect manager, called from the exit-state handler.
    fn stop_effect(&self, effect: &Rc<RefCell<TrafficEffect>>) -> bool;
}

/// Virtual slots 91 to 93 are this manager's own overrides.
impl TrafficManagerVirtuals for TrafficAutomataManager {
    fn get_edge_density_curve(&self, layer: u32) -> u32 {
        TrafficAutomataManager::get_edge_density_curve(self, layer)
    }
    fn get_max_autos_per_second(&self, layer: u32) -> f32 {
        TrafficAutomataManager::get_max_autos_per_second(self, layer)
    }
    fn get_commotion_multiplier(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, layer: u32) -> f32 {
        TrafficAutomataManager::get_commotion_multiplier(
            self,
            occ.expect("GetCommotionMultiplier: null occupant"),
            layer,
        )
    }
}

impl TrafficAutomataManagerOps for TrafficAutomataManager {
    fn is_traffic_automaton(&self, a: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        TrafficAutomataManager::is_traffic_automaton(self, a)
    }
    fn get_clock_multiplier(&self, layer: u32) -> f32 {
        self.me().get_clock_multiplier(AutomataManager_PopulateLayer(layer))
    }
    fn get_edge_density(
        &self,
        occ: &Rc<dyn NetworkOccupantInterface>,
        tile: Option<&Rc<av_iface::TrafficNetworkMap_TileInfo>>,
        layer: u32,
        density: f32,
        out: &mut [[f32; 4]; 4],
    ) {
        TrafficAutomataManager::get_edge_density(
            self,
            self,
            occ,
            &**tile.expect("TileInfo (the original does not test)"),
            layer,
            density,
            out,
        );
    }
    fn get_edge_density_multiplier(&self, layer: u32) -> f64 {
        TrafficAutomataManager::get_edge_density_multiplier(self, self, layer)
    }
    fn as_traffic(&self, a: &Rc<dyn AutomatonInterface>) -> Rc<dyn TrafficAutomatonOps> {
        self.base.as_traffic(a)
    }
    fn get_default_path_type(&self, a: &dyn TrafficAutomatonOps) -> u32 {
        TrafficAutomataManager::get_default_path_type(self, a)
    }
    fn create_accident(
        &self,
        occupant: &Rc<dyn OccupantInterface>,
        radius: i32,
        time: u32,
    ) -> Rc<RefCell<TrafficEffect>> {
        TrafficAutomataManager::create_accident(self, occupant, radius, time)
    }
    framework::delegate! { to self.effects.borrow_mut();
        fn create_effect(&self, x: i32, z: i32, radius: i32, occupant: Option<&Rc<dyn OccupantInterface>>) -> Rc<RefCell<TrafficEffect>>;
        fn stop_effect(&self, effect: &Rc<RefCell<TrafficEffect>>) -> bool;
    }
}

impl TrafficAutomataManager {
    /// Scans exemplars. This manager's override of the base automata manager's scan.
    pub fn scan_exemplars(&self) -> bool {
        self.base.base_scan_exemplars()
    }

    /// Animation tick for the manager. Updates the effect manager. When there are automata (count above zero, signed) and the manager is neither flagged nor sim-paused, it populates the visible area if a flag is set, and updates the response list when it is non-empty. Then runs the base tick.
    pub fn do_animation_tick(&self, this: &dyn TrafficManagerVirtuals, ticks: u32, dt: f32) -> bool {
        // port-only mod sites (no mod: not called): a changed network first, then the frame and the
        // draw into this frame's car buffer, which the renderer draws through `ModCarsView`.
        if av_mods::site::active() {
            crate::mod_cars_view::ensure_in_renderer();
            if crate::mod_hooks::take_network_dirty() {
                av_mods::site::traffic_network(|| self.mod_road_network());
            }
            let seconds = if crate::automata::sim_speed_paused() { 0.0 } else { dt };
            crate::mod_hooks::with_mod_cars(|cars| {
                cars.clear();
                let net = self.network();
                av_mods::site::traffic_frame(|| crate::mod_hooks::traffic_frame(&*net, seconds), cars);
                av_mods::site::traffic_draw(
                    || avenue_mod_api::TrafficDrawEvent { view: crate::mod_hooks::visible_cells(&*net) },
                    cars,
                );
            });
        }
        self.effects.borrow_mut().update();
        if self.base.automata_count() > 0 && !(self.base.f75() | crate::automata::sim_speed_paused()) {
            if self.base.f74() {
                self.populate_visible_area(this, dt);
            }
            if !self.responses.borrow().is_empty() {
                self.update_response_list(dt);
            }
        }
        self.base.base_do_animation_tick(ticks, dt)
    }
}

/// Interface ID that the traffic automaton's the interface lookup adds on top of the base.
pub const IID_TRAFFIC_AUTOMATON: u32 = 0x8b99_ee7c;

/// The interface lookup: this IID returns this; every other IID is delegated to the base automaton's query. Subclasses answer it in `query_rc`: true means this, false means ask the base.
pub fn traffic_automaton_qi_is_this(iid: u32) -> bool {
    iid == IID_TRAFFIC_AUTOMATON
}

/// `minss a, b`: a when a < b, else b (also on NaN).
fn minss(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

/// The `TileInfo` (`dyn Any` in the av_iface) as the traffic network map's struct: the automata
/// field, and the next `TileInfo` of the cell (through [`traffic_tile_info`]).
fn tile_info_ops(info: &Rc<TrafficNetworkMap_TileInfo>) -> Rc<dyn TrafficTileInfo> {
    traffic_tile_info(info)
}

/// Stores a new leader in the leader field when it differs, adding a reference to the new one
/// and releasing the old one.
fn swap_leader(b: &crate::automata::Automaton, new: Option<Rc<dyn AutomatonInterface>>) {
    let same = match (&*b.leader.borrow(), &new) {
        (Some(a), Some(c)) => Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(c).cast::<()>(),
        (None, None) => true,
        _ => false,
    };
    if !same {
        let old = b.leader.replace(new);
        drop(old);
    }
}

/// Unit vector from pos to p, or (0, 0, 1) when its length is at most 1e-5 (a NaN length normalizes). The length is sqrt(dz² + (dx² + dy²)), then one over the length times each component.
pub fn orientation_to(pos: &Vector3, p: &Vector3) -> Vector3 {
    let dx = p.x - pos.x;
    let dy = p.y - pos.y;
    let dz = p.z - pos.z;
    let len = (dz * dz + (dx * dx + dy * dy)).sqrt();
    if 1e-5_f32 >= len {
        return Vector3 { x: 0.0, y: 0.0, z: 1.0 };
    }
    let inv = K_ONE / len;
    Vector3 { x: dx * inv, y: dy * inv, z: dz * inv }
}

/// Whether the destination is within reach: (`limit_byte` << 4) as a float must be at least the distance from pos to dest, computed as dz² + (dy² + dx²).
pub fn close_enough_with(dest: &Vector3, pos: &Vector3, limit_byte: u8) -> bool {
    let dy = dest.y - pos.y;
    let dx = dest.x - pos.x;
    let dz = dest.z - pos.z;
    let len = (dz * dz + (dy * dy + dx * dx)).sqrt();
    ((i32::from(limit_byte) << 4).to_f32_lossy()) >= len
}

/// Distance from pos to the path's last point minus radius, or 0 when the distance is under 1.0.
pub fn safe_distance_to_path_end(pos: &Vector3, last: &Vector3, radius: f32) -> f32 {
    let dx = last.x - pos.x;
    let dy = last.y - pos.y;
    let dz = last.z - pos.z;
    let v = (dz * dz + (dx * dx + dy * dy)).sqrt() - radius;
    if 1.0 > v { 0.0 } else { v }
}

/// Distance from pos to the leader's collide position minus radius, then minus 3.0.
pub fn safe_distance_to_leader(pos: &Vector3, collide: &Vector3, radius: f32) -> f32 {
    let tx = collide.x - pos.x;
    let ty = collide.y - pos.y;
    let tz = collide.z - pos.z;
    let len = (tz * tz + (ty * ty + tx * tx)).sqrt();
    (len - radius) + -3.0
}

/// Tail of the intersection density check: v = mult * density * 10 as a float, rounded to an integer with the 1.5·2^23 magic-number trick (with a correction when the result equals v exactly). True when that is at least count (unsigned).
pub fn intersection_density_allows(mult: f64, density: f32, count: u32) -> bool {
    let v = ((mult * f64::from(density)).to_f32_lossy()) * 10.0;
    let bits = ((-0.5f32 + v) + 12_582_912.0f32).to_bits();
    let lo = bits.wrapping_sub(0x4b40_0000);
    let hi = bits.wrapping_add(0xb4c0_0001);
    let r = if v == hi.cast_signed().to_f32_lossy() { hi } else { lo };
    r >= count
}

impl TrafficAutomaton {
    /// Resets the path offset to zero.
    pub fn recalculate_path_offset(&self) {
        self.put_path_offset(0.0);
    }

    /// Writes the orientation from this automaton's position toward p, via [`orientation_to`].
    pub fn update_orientation(&self, p: &Vector3, out: &mut Vector3) {
        *out = orientation_to(&self.base.position.get(), p);
    }

    /// Animation tick for the automaton. Advances the speed tween by dt / 1000 while its duration is ahead; once reached, it ends (duration and elapsed set to 0, start set to end). Then updates opacity and animation.
    /// For a self-controlled automaton with no state tick: unless at the destination, runs `DoPathTick` (on a path not flagged 0x2000 with its path fields set) or `DoStraightLineTick`, whose result is returned. At the destination, chooses a new destination and removes the automaton when that fails (unless already marked for removal). Then updates attraction. Always ends with event 0.
    pub fn do_animation_tick(this: &dyn TrafficAutomatonClass, _ticks: u32, dt: f32) -> bool {
        let b = this.automaton();
        let mut tw = b.rd(|s| s.speed_tween);
        let (dur, el) = (tw[2], tw[3]);
        if dur > el {
            let e = dt / 1000.0 + el;
            tw[3] = e;
            if e >= dur {
                tw[2] = 0.0;
                tw[3] = 0.0;
                tw[0] = tw[1];
            }
            b.put_speed_tween(tw);
        }
        this.update_opacity(dt);
        this.update_animation(dt);
        let mut ret = true;
        if this.get_self_controlling() && !this.do_state_tick(dt) {
            if !this.get_reached_destination() {
                let t = this.traffic();
                let on_path = !this.check_automata_flag(0x2000)
                    && t.network_occupant.borrow().is_some()
                    && t.path_info.borrow().is_some()
                    && t.path.borrow().is_some();
                ret = if on_path { this.do_path_tick(dt) } else { this.do_straight_line_tick(dt) };
            }
            if this.get_reached_destination() && !this.get_marked_for_remove() && !this.choose_new_destination() {
                this.remove(false);
            }
            this.update_attraction();
        }
        this.send_callback_message(0, 0);
        ret
    }

    /// Path movement step. A finished special route (no route cells, no lookahead, flag 0x20) calls `HandleReachedRouteDestination` and returns true.
    /// Otherwise the step is speed * modifier * dt. Collisions are updated. Within a safe distance of 16, the leader is slowed to speed 0.5. The distance moved is the smaller of the step and the safe distance.
    /// When positive, the automaton interpolates along the path toward its destination, clamped per axis to [0, city size - 0.5] (0 when negative). If interpolation fails, flag 4 is set and event 4 fires. If it moved more than 0.001 in xz, flag 0x20 is cleared, altitude comes from the occupant when the path has no elevation, and the orientation is set before moving. Otherwise it moves without orientation and sets flag 0x20.
    /// When not positive, flag 0x20 is set. If the automaton is past -radius, it is removed (returns false) unless flag 0x40 is set.
    pub fn do_path_tick(this: &dyn TrafficAutomatonClass, dt: f32) -> bool {
        let t = this.traffic();
        let b = this.automaton();
        let mut orient = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
        let city = ctx().city();
        let _ = city.get_traffic_network();
        let _ = this.get_traffic_automata_manager();
        let speed = this.get_current_speed();
        let modifier = this.get_speed_modifier();
        if crate::automata::Automaton::get_special_route_flag(this.as_class())
            && t.route_info.borrow().is_empty()
            && t.lookahead.borrow().is_empty()
            && this.check_automata_flag(0x20)
        {
            this.handle_reached_route_destination();
            return true;
        }
        let step = speed * modifier * dt;
        this.update_collision();
        let safe = this.get_safe_distance();
        if 16.0 > safe {
            let leader = b.leader.borrow().clone();
            if let Some(l) = leader {
                let s = l.get_current_speed();
                this.set_speed(s, 0.5);
            }
        }
        let d = minss(step, safe);
        if d > 0.0 {
            let start = b.position.get();
            let mut out = b.destination.get();
            let ok = this.interpolate_along_path_slot(d, &start, &mut out);
            b.destination.set(out);
            if !ok {
                this.set_automata_flag(4, true);
                this.send_callback_message(4, 0);
            }
            let mut dest = b.destination.get();
            let x = dest.x;
            let mx = minss(city.size_x() + -0.5, x);
            dest.x = if x < 0.0 { 0.0 } else { mx };
            b.destination.set(dest);
            let z = dest.z;
            let mz = minss(city.size_z() + -0.5, z);
            dest.z = if z < 0.0 { 0.0 } else { mz };
            b.destination.set(dest);
            let pos = b.position.get();
            let dx = dest.x - pos.x;
            let dz = dest.z - pos.z;
            let len = (dz * dz + (0.0 + dx * dx)).sqrt();
            if len > 0.001 {
                this.set_automata_flag(0x20, false);
                // The path info and network occupant vanish when the network is demolished under the vehicle.
                let Some(pi) = t.path_info.borrow().clone() else { return true };
                if !pi.use_elevation() {
                    let Some(occ) = t.network_occupant.borrow().clone() else { return true };
                    let mut d2 = b.destination.get();
                    d2.y = occ.get_altitude(d2.x, d2.z);
                    b.destination.set(d2);
                }
                let dest = b.destination.get();
                this.update_orientation(&dest, &mut orient);
                this.move_to(Some(&[dest.x, dest.y, dest.z]), Some(&[orient.x, orient.y, orient.z]));
            } else {
                let dest = b.destination.get();
                this.move_to(Some(&[dest.x, dest.y, dest.z]), None);
                this.set_automata_flag(0x20, true);
            }
            return true;
        }
        this.set_automata_flag(0x20, true);
        let r = this.get_radius();
        if -r > d && !this.check_automata_flag(0x40) {
            this.remove(false);
            return false;
        }
        true
    }

    /// Collision update. Detects collisions with a leader that has left (flag 1) or that is stopped (flag 0x10), and re-finds the leader via `FindLeader`.
    /// If flag 0x800 is set, or the occupant lacks flag 4 and has flag 0x200000: clears flag 0x10 and, without a leader, returns to default speed.
    /// Otherwise, except for behavior 13: an intersection on a non-train path counts as distance 1.7; otherwise the traffic network's `CheckIntersection` decides. A non-zero result sets flag 0x10. If the result is 1 and flag 0x20 is set, a stop state 13 is entered whose timer is a tuning value times 1000, and the automaton slows for the stop light.
    /// When stopped and under 0.7, it slows for the stop light; otherwise clears flag 0x10 and returns to default speed.
    /// The automaton is passed to the intersection check as this automaton's Rc<dyn AutomatonInterface>.
    pub fn update_collision(this: &dyn TrafficAutomatonClass) {
        let t = this.traffic();
        let b = this.automaton();
        let net = ctx().city().get_traffic_network();
        if this.check_automata_flag(8) {
            let leader = b.leader.borrow().clone();
            if let Some(l) = leader
                && (l.check_automata_flag(1) || (b.leader.borrow().is_some() && this.check_automata_flag(0x10)))
            {
                swap_leader(b, this.find_leader());
            }
        }
        let to_default = this.check_automata_flag(0x800) || {
            let flags = this.as_occupant().expect("cSC4Automaton +0x8").get_flags();
            flags & 4 == 0 && this.check_automata_flag(0x200000)
        };
        if to_default {
            this.set_automata_flag(0x10, false);
            if b.leader.borrow().is_some() {
                return;
            }
            this.return_to_default_speed();
            return;
        }
        if this.get_behavior() == 13 {
            return;
        }
        let mut dist = 0.0f32;
        let mut intersection = false;
        if !this.is_train() {
            let pi = t.path_info.borrow().clone();
            if let Some(pi) = pi
                && pi.is_intersection(PathInfoPathType((t.rd(|s| s.path_key) >> 24) & 0xf))
            {
                dist = 1.7;
                intersection = true;
            }
        }
        if !intersection {
            let net = net.expect("GetTrafficNetwork (the original does not test)");
            let occ = t.network_occupant.borrow().clone();
            let key = this.get_path_key();
            let me = this.me_automaton().and_then(|a| traffic_ops(&a)).expect("this");
            let r = net.check_intersection(occ.as_ref(), &me, key, &mut dist);
            if r != 0 {
                this.set_automata_flag(0x10, true);
                let f = this.check_automata_flag(0x20);
                if r == 1 && f {
                    let time = crate::automata::with_tuning_params(|p| p.floats_120[1]) * 1000.0;
                    this.push_state(13, None, time, false, 0, 0, None);
                }
                this.slow_down_for_stop_light();
                return;
            }
        }
        if this.check_automata_flag(0x10) && 0.7 > dist {
            this.slow_down_for_stop_light();
            return;
        }
        this.set_automata_flag(0x10, false);
        this.return_to_default_speed();
    }

    /// State tick dispatch. Top state 13 runs `DoStopSignTick`, state 30 runs `DoStopAtStationTick`, and any other state uses the base's state tick.
    pub fn do_state_tick(this: &dyn TrafficAutomatonClass, dt: f32) -> bool {
        let top = this.automaton().state_stack.borrow().last().cloned();
        if let Some(s) = top {
            let id = s.borrow().base().qword_8.trunc::<u32>();
            if id == 13 {
                return this.do_stop_sign_tick(dt);
            }
            if id == 30 {
                return this.do_stop_at_station_tick(dt);
            }
        }
        this.automaton().do_state_tick(this.as_class(), dt)
    }

    /// Station stop tick. While the speed tween is positive, runs `DoPathTick`. Then calls the base's state tick directly. Returns true.
    pub fn do_stop_at_station_tick(this: &dyn TrafficAutomatonClass, dt: f32) -> bool {
        if crate::automata::tween_value(this.automaton().rd(|s| s.speed_tween)) > 0.0 {
            this.do_path_tick(dt);
        }
        this.automaton().do_state_tick(this.as_class(), dt);
        true
    }

    /// Stop sign tick. While stopped (flag 0x20), a positive state timer counts down by the speed modifier times dt; when not stopped, returns false. While the timer is positive, returns true.
    /// Then returns to default speed, clears flags 0x20 and 0x10, and pops the state when the intersection check allows it (returns 0). Returns false.
    pub fn do_stop_sign_tick(this: &dyn TrafficAutomatonClass, dt: f32) -> bool {
        let top =
            this.automaton().state_stack.borrow().last().cloned().expect("top state (the original reads f100[-1])");
        if top.borrow().base().float_1c > 0.0 {
            if !this.check_automata_flag(0x20) {
                return false;
            }
            let m = crate::automata::Automaton::get_speed_modifier(this.as_class());
            let v = top.borrow().base().float_1c - m * dt;
            top.borrow_mut().base_mut().float_1c = v;
            if v > 0.0 {
                return true;
            }
        }
        this.return_to_default_speed();
        this.set_automata_flag(0x20, false);
        this.set_automata_flag(0x10, false);
        let net = ctx().city().get_traffic_network().expect("GetTrafficNetwork");
        let occ = this.traffic().network_occupant.borrow().clone();
        let key = this.get_path_key();
        let me = this.me_automaton().and_then(|a| traffic_ops(&a)).expect("this");
        // The original passes an uninitialized float (-0x28).
        let mut f = 0.0f32;
        if net.check_intersection(occ.as_ref(), &me, key, &mut f) == 0 {
            this.pop_state();
        }
        false
    }

    /// Intersection density check. Without a manager, returns true. Walks the leaders from this automaton while they are stopped (flags 0x10 and 0x20), counting those without flag 1 (up to 50) and keeping the last traffic automaton.
    /// With one and at least 3 counted, its occupant's edge density (via `get_edge_density`, with the clock multiplier) at [entry][exit] of its path key decides, via [`intersection_density_allows`].
    pub fn check_intersection_density(this: &dyn TrafficAutomatonClass) -> bool {
        let Some(mgr) = this.get_traffic_automata_manager() else { return true };
        let mut count: u32 = 0;
        let mut last: Option<Rc<dyn AutomatonInterface>> = None;
        let mut a: Rc<dyn AutomatonInterface> = this.me_automaton().expect("this");
        loop {
            if !a.check_automata_flag(0x10) || !a.check_automata_flag(0x20) {
                break;
            }
            count += u32::from(!a.check_automata_flag(1));
            if mgr.is_traffic_automaton(Some(&a)) {
                last = Some(a.clone());
            }
            match a.get_leader() {
                Some(n) => a = n,
                None => break,
            }
            if count >= 50 {
                break;
            }
        }
        let Some(last) = last else { return true };
        if count < 3 {
            return true;
        }
        let layer = this.traffic().populate_layer.get();
        let mult = mgr.get_edge_density_multiplier(layer);
        let lt = mgr.as_traffic(&last);
        let Some(occ) = lt.network_occupant() else { return true };
        let net = ctx().city().get_traffic_network().expect("GetTrafficNetwork");
        let tile = net.get_tile_info_by_network(Some(&occ));
        let clock = mgr.get_clock_multiplier(layer);
        let mut dens = [[0f32; 4]; 4];
        mgr.get_edge_density(&occ, tile.as_ref(), layer, clock, &mut dens);
        let k1 = lt.get_path_key();
        let k2 = lt.get_path_key();
        intersection_density_allows(mult, dens[((k1 >> 8) & 0xff) as usize][(k2 & 0xff) as usize], count)
    }

    /// Straight-line movement tick. A destination with a negative component is replaced by the current position. Computes the xz direction to the destination and the step speed * modifier * dt.
    /// When both are positive, moves by unit * step if that is shorter than the distance (zero when a colliding automaton exists under flag 8). Clears flag 0x20. Returns false outside the city (negative, or at or beyond the city size). Otherwise sets the orientation, applies the network tile constraint (mode 2 for trains, 0xc49; sets altitude on success, removes the automaton on failure; skipped when flag 0x20000 is set), moves, and returns true.
    /// Otherwise sets flags 0x20 and 4, fires event 4, and returns true.
    pub fn do_straight_line_tick(this: &dyn TrafficAutomatonClass, dt: f32) -> bool {
        let b = this.automaton();
        let pos = b.position.get();
        let mut dest = b.destination.get();
        if 0.0 > dest.x || 0.0 > dest.y || 0.0 > dest.z {
            dest = pos;
            b.destination.set(dest);
        }
        let dx = dest.x - pos.x;
        // Deliberate `dest.y - dest.y`: keeps the float result (NaN for a non-finite coordinate) of the original.
        #[allow(clippy::eq_op)]
        let dy = dest.y - dest.y;
        let dz = dest.z - pos.z;
        let len = (dz * dz + (dy * dy + dx * dx)).sqrt();
        let speed = this.get_current_speed();
        let modifier = this.get_speed_modifier();
        if len > 0.0 {
            let step = speed * modifier * dt;
            if step > 0.0 {
                let mut limit = len;
                if this.check_automata_flag(8) && this.get_colliding_automaton(1.0).is_some() {
                    limit = 0.0;
                }
                let inv = K_ONE / len;
                let mx = dx * inv * step;
                let my = dy * inv * step;
                let mz = dz * inv * step;
                let mlen = (mz * mz + (my * my + mx * mx)).sqrt();
                if !(mlen >= limit) {
                    this.set_automata_flag(0x20, false);
                    let p = b.position.get();
                    let mut np = Vector3 { x: mx + p.x, y: my + p.y, z: mz + p.z };
                    if 0.0 > np.x || 0.0 > np.z {
                        return false;
                    }
                    let city = ctx().city();
                    if np.x >= city.size_x() || np.z >= city.size_z() {
                        return false;
                    }
                    let mut orient = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
                    this.update_orientation(&np, &mut orient);
                    let net = city.get_traffic_network().expect("GetTrafficNetwork");
                    if !this.check_automata_flag(0x20000) {
                        let mode = if this.is_train() { 2 } else { 0xc49 };
                        if net.constrain_vector_to_network_tile(&b.position.get(), &mut np, mode) {
                            np.y = net.get_road_altitude(np.x, np.z);
                        } else {
                            this.remove(false);
                        }
                    }
                    this.move_to(Some(&[np.x, np.y, np.z]), Some(&[orient.x, orient.y, orient.z]));
                    return true;
                }
            }
        }
        this.set_automata_flag(0x20, true);
        this.set_automata_flag(4, true);
        this.send_callback_message(4, 0);
        true
    }

    /// Chooses a new destination. Requires a manager, an occupant, and no flag 0x2000; otherwise returns false. Chooses lookahead tiles. The front node is released and dropped; if it was an end node, the automaton is removed and false is returned.
    /// With nodes left, from the end of the current path (or the path position), chooses each node's path in order; each next start is that path's last point. The lifespan is decremented by one. The trip starts on the front node, and when it ends the route, the automaton is removed (or handles reaching the route destination on a special route). Returns true when a path was chosen.
    /// With no nodes, removes the automaton and returns false.
    pub fn choose_new_destination(this: &dyn TrafficAutomatonClass) -> bool {
        if this.get_traffic_automata_manager().is_none() {
            return false;
        }
        let t = this.traffic();
        if t.network_occupant.borrow().is_none() || this.check_automata_flag(0x2000) {
            return false;
        }
        this.choose_lookahead_tiles();
        if !t.lookahead.borrow().is_empty() {
            let (occ, end) = {
                let mut q = t.lookahead.borrow_mut();
                (q[0].occupant.take(), q[0].end)
            };
            drop(occ);
            if end {
                this.remove(false);
                t.lookahead.borrow_mut().pop_front();
                return false;
            }
            t.lookahead.borrow_mut().pop_front();
            if !t.lookahead.borrow().is_empty() {
                let path_end = t.path.borrow().as_ref().map(|p| *p.points.last().expect("tPath (end[-1])"));
                let mut p = match path_end {
                    Some(v) => v,
                    None => this.get_path_pos(),
                };
                let mut key = 0u32;
                let mut dist = 0f32;
                let mut found = false;
                let mut i = 0usize;
                while i != t.lookahead.borrow().len() {
                    if this.choose_best_path(i, &p, &mut key, &mut dist) {
                        let occ = {
                            let mut q = t.lookahead.borrow_mut();
                            q[i].key = key;
                            q[i].occupant.clone()
                        };
                        let pi = occ.expect("node occupant (the original does not test)").get_path_info();
                        if let Some(pi) = pi
                            && let Some(path) = pi.get_path_by_key(key, None)
                        {
                            p = *path.points.last().expect("tPath (end[-1])");
                        }
                        found = true;
                    }
                    i += 1;
                }
                if t.rd(|s| s.cell_lifespan) != 0 {
                    t.put_cell_lifespan(t.rd(|s| s.cell_lifespan) - 1);
                }
                let front = t.lookahead.borrow().front().cloned();
                if let Some(front) = front {
                    this.start_trip(front.occupant.as_ref(), front.key, true);
                    if front.end {
                        if crate::automata::Automaton::get_special_route_flag(this.as_class()) {
                            this.handle_reached_route_destination();
                        } else {
                            this.remove(false);
                        }
                    }
                }
                return found;
            }
        }
        this.remove(false);
        false
    }

    /// Chooses lookahead tiles. An empty queue is seeded with the current path's two stored values. Then, up to the desired lookahead count plus one nodes, the next tile after the last node is chosen by density (or by route when flag 0x40 is set). A failed choice marks the last node as the end. A node without an occupant stops the walk and returns false.
    pub fn choose_lookahead_tiles(this: &dyn TrafficAutomatonClass) -> bool {
        let t = this.traffic();
        if t.lookahead.borrow().is_empty() {
            let node =
                LookaheadNode { occupant: t.network_occupant.borrow().clone(), key: t.rd(|s| s.path_key), end: false };
            t.lookahead.borrow_mut().push_back(node);
        }
        let want = this.get_desired_lookahead_count().wrapping_add(1);
        let mut ok = true;
        if (t.lookahead.borrow().len() as u64) < u64::from(want) {
            loop {
                let last = t.lookahead.borrow().back().cloned().expect("lookahead node");
                if last.end {
                    break;
                }
                let mut next = LookaheadNode::default();
                let cont;
                if last.occupant.is_none() {
                    cont = true;
                    ok = false;
                } else {
                    ok = if this.check_automata_flag(0x40) {
                        this.choose_lookahead_tile_by_route(&last, &mut next)
                    } else {
                        this.choose_lookahead_tile_by_density(&last, &mut next)
                    };
                    if ok {
                        t.lookahead.borrow_mut().push_back(next.clone());
                        cont = true;
                    } else {
                        next.occupant = None;
                        t.lookahead.borrow_mut().back_mut().expect("lookahead node").end = true;
                        cont = false;
                    }
                }
                drop(next);
                if !cont || t.lookahead.borrow().len() as u64 >= u64::from(want) || !ok {
                    break;
                }
            }
        }
        ok
    }

    /// Chooses the best path for a node. The node's path info lists paths near p (radius 4, or 32 with flag 0x40) between its entry and exit edges. None returns false; one returns its key and the distance to its first point.
    /// With more, keeps the cheapest: distance, plus the next node's best (recursing while there is a next node; a failed recursion skips that key), plus lane count times a tuning value. The cost must not be negative. The best starts at the maximum float, with key 0.
    pub fn choose_best_path(
        this: &dyn TrafficAutomatonClass,
        idx: usize,
        p: &Vector3,
        out_key: &mut u32,
        out_dist: &mut f32,
    ) -> bool {
        let t = this.traffic();
        let node = t.lookahead.borrow()[idx].clone();
        let key = node.key;
        let ty = PathInfoPathType((key >> 24) & 0xf);
        let occ = node.occupant.clone().expect("node occupant (the original does not test)");
        let pi = occ.get_path_info().expect("GetPathInfo (the original does not test)");
        let radius = if this.check_automata_flag(0x40) { 32.0 } else { 4.0 };
        let keys = pi.get_paths_near_start_point(ty, p, (key >> 8).trunc::<u8>(), key.trunc::<u8>(), radius);
        if keys.is_empty() {
            return false;
        }
        let dist_to_first = |k: u32| {
            let path = pi.get_path_by_key(k, None).expect("GetPath (the original does not test)");
            let f = path.points[0];
            let dx = f.x - p.x;
            let dy = f.y - p.y;
            let dz = f.z - p.z;
            ((dz * dz + (dy * dy + dx * dx)).sqrt(), path)
        };
        if keys.len() == 1 {
            *out_key = keys[0];
            *out_dist = dist_to_first(keys[0]).0;
            return true;
        }
        *out_dist = f32::MAX;
        *out_key = 0;
        let mut found = false;
        for &k in &keys {
            let (mut d, path) = dist_to_first(k);
            let len = t.lookahead.borrow().len();
            if len != idx && len != idx + 1 {
                let last = *path.points.last().expect("tPath (end[-1])");
                let mut sub_key = 0u32;
                let mut sub = 0f32;
                if !this.choose_best_path(idx + 1, &last, &mut sub_key, &mut sub) {
                    continue;
                }
                d += sub;
            }
            let map = ctx().traffic_network_map();
            let lanes = map.get_automata_count_for_lane(Some(&occ), k).trunc::<u16>();
            let cost = d + f32::from(lanes) * crate::automata::with_tuning_params(|tp| tp.float_1e8);
            if cost >= 0.0 && *out_dist > cost {
                *out_dist = cost;
                *out_key = k;
                found = true;
            }
        }
        found
    }

    /// Chooses an exit edge. Takes the manager's edge density for the layer (with clock multiplier), applies the attraction weight, then picks a weighted edge from the traffic network's row for the entry edge.
    pub fn choose_exit_edge(
        this: &dyn TrafficAutomatonClass,
        occ: &Rc<dyn NetworkOccupantInterface>,
        tile: Option<&Rc<av_iface::TrafficNetworkMap_TileInfo>>,
        entry: u8,
        out: &mut [u8; 4],
    ) -> u8 {
        let net = ctx().city().get_traffic_network().expect("GetTrafficNetwork");
        let mgr = this.get_traffic_automata_manager().expect("slot 181 (the original does not test)");
        let layer = this.traffic().populate_layer.get();
        let clock = mgr.get_clock_multiplier(layer);
        let mut w = [[0f32; 4]; 4];
        mgr.get_edge_density(occ, tile, layer, clock, &mut w);
        this.apply_attraction_weight(Some(occ), &mut w);
        net.choose_weighted_edge(&w[entry as usize], out).trunc::<u8>()
    }

    /// Chooses the lookahead tile past the node's exit edge by density. Each edge is ranked by `ChooseExitEdge`, and a train never goes back out its entry edge. The first ranked edge with a path from the new entry edge becomes the key.
    /// Once the ranked edges run out, unless kept alive, a random path wildcard ends the route there.
    pub fn choose_lookahead_tile_by_density(
        this: &dyn TrafficAutomatonClass,
        from: &LookaheadNode,
        to: &mut LookaheadNode,
    ) -> bool {
        let net = ctx().city().get_traffic_network().expect("GetTrafficNetwork");
        let key = from.key;
        let ty = (key >> 24) & 0xf;
        let Some(info) =
            net.get_tile_info_at_neighbor_edge(from.occupant.as_ref(), key.trunc::<u8>(), false, PathInfoPathType(ty))
        else {
            return false;
        };
        to.occupant = tile_info_occupant(&info);
        let Some(occ) = to.occupant.clone() else { return false };
        let back = (key >> 8).trunc::<u8>();
        let entry = (key.trunc::<u8>()).wrapping_add(2) & 3;
        // port-only mod site (no mod: not called): VehiclePath, a mod's exit edge for this tile (a
        // train never goes back out its entry, as below).
        if let Some(e) = crate::mod_hooks::lookahead_exit(this, &occ, ty, entry)
            && (e != back || !this.is_train())
        {
            to.key = ty << 24 | u32::from(entry) << 8 | u32::from(e);
            return true;
        }
        let pi = occ.get_path_info();
        let mut edges = [0u8; 4];
        let n = Self::choose_exit_edge(this, &occ, Some(&info), entry, &mut edges);
        // This exists only in Avenue, for live play (`crate::no_fade`): a free-flowing car goes on
        // through any connected exit before the route ends on the tile; otherwise, the original's walk.
        let keeps_driving = crate::no_fade::port_no_fade_enabled()
            && this.me_automaton().is_some_and(|a| {
                let leader = this.traffic().base.leader.borrow().clone();
                crate::no_fade::keeps_driving(true, this.is_train(), crate::no_fade::queued(&*a, leader.as_ref()))
            });
        match crate::no_fade::resolve_lookahead_exit(
            &edges,
            n,
            back,
            keeps_driving,
            || this.is_train(),
            |e| occ.path_connection_exists(PathInfoPathType(ty), entry, e) != 0,
            || this.traffic().should_keep_alive(this),
        ) {
            crate::no_fade::LookaheadExit::Continue(e) => {
                to.key = ty << 24 | u32::from(entry) << 8 | u32::from(e);
                true
            }
            crate::no_fade::LookaheadExit::End => {
                let pi = pi.expect("GetPathInfo (the original does not test)");
                crate::automata::with_s_random(|random| {
                    pi.get_random_path_wildcard(PathInfoPathType(ty), entry, 255, random, Some(&mut to.key), None)
                });
                to.end = true;
                true
            }
            crate::no_fade::LookaheadExit::None => false,
        }
    }

    /// Chooses the lookahead tile by route. Returns false without route cells. Pops the front cell (its tile info chain). If it was the last cell, the route ends on the tile past the node's exit edge (the first exit with a path, taken from the node).
    /// Otherwise the exit points toward the next cell: smaller z gives 1, larger z gives 3, same z gives 2 when x is not smaller and 0 otherwise. It uses the first network on the cell with that path.
    pub fn choose_lookahead_tile_by_route(
        this: &dyn TrafficAutomatonClass,
        from: &LookaheadNode,
        to: &mut LookaheadNode,
    ) -> bool {
        let net = ctx().city().get_traffic_network().expect("GetTrafficNetwork");
        let t = this.traffic();
        if t.route_info.borrow().is_empty() {
            return false;
        }
        let ty = (from.key >> 24) & 0xf;
        let entry = (from.key.trunc::<u8>()).wrapping_add(2) & 3;
        let front = t.route_info.borrow()[0];
        let (x, z) = (front.x, front.z);
        let mut cand = net.safe_get_tile_info_at_cell(i32::from(x), i32::from(z));
        t.route_info.borrow_mut().pop_front();
        if t.route_info.borrow().is_empty() {
            to.end = true;
            let Some(info) = net.get_tile_info_at_neighbor_edge(
                from.occupant.as_ref(),
                from.key.trunc::<u8>(),
                true,
                PathInfoPathType(ty),
            ) else {
                return false;
            };
            to.occupant = tile_info_occupant(&info);
            let mut e = from.key.trunc::<u8>();
            for _ in 0..4 {
                let e3 = e & 3;
                let o = to.occupant.clone().expect("+0x0 (the original does not test)");
                if o.path_connection_exists(PathInfoPathType(ty), entry, e3) != 0 {
                    to.key = ty << 24 | u32::from(entry) << 8 | u32::from(e3);
                    return true;
                }
                e = e3 + 1;
            }
            return false;
        }
        let next = t.route_info.borrow()[0];
        let dz = i32::from(next.z) - i32::from(z);
        let exit: u8 = match dz.cmp(&0) {
            std::cmp::Ordering::Less => 1,
            std::cmp::Ordering::Equal => u8::from(next.x >= x) << 1,
            std::cmp::Ordering::Greater => 3,
        };
        while let Some(c) = cand {
            if let Some(o) = tile_info_occupant(&c)
                && o.path_connection_exists(PathInfoPathType(ty), entry, exit) != 0
            {
                to.occupant = Some(o);
                to.key = ty << 24 | u32::from(entry) << 8 | u32::from(exit);
                to.end = false;
                return true;
            }
            cand = tile_info_ops(&c).next();
        }
        false
    }

    /// Sets detect-collisions only when the value changes. Sets flag 8. When turned on, finds a new leader via `FindLeader`. Then recalculates the leaders.
    pub fn set_detect_collisions(this: &dyn TrafficAutomatonClass, on: bool) {
        if this.get_detect_collisions() == on {
            return;
        }
        this.set_automata_flag(8, on);
        if on {
            swap_leader(this.automaton(), this.find_leader());
        }
        this.recalculate_leaders();
    }

    /// Safe distance. The smaller of: the distance to the path end while stopped (flag 0x10; [`safe_distance_to_path_end`]; 16 otherwise), and, when detecting collisions behind a leader, the distance to its collide position ([`safe_distance_to_leader`]; 16 otherwise).
    pub fn get_safe_distance(this: &dyn TrafficAutomatonClass) -> f32 {
        let mut p = [0f32; 3];
        this.get_position(&mut p);
        let pos = Vector3 { x: p[0], y: p[1], z: p[2] };
        let t = this.traffic();
        let mut d_path = 16.0f32;
        if t.path.borrow().is_some() && this.check_automata_flag(0x10) {
            let last = *t.path.borrow().as_ref().map(|p| p.points.last().expect("tPath (end[-1])")).unwrap();
            d_path = safe_distance_to_path_end(&pos, &last, this.get_radius());
        }
        let mut d_leader = 16.0f32;
        let leader = this.automaton().leader.borrow().clone();
        if let Some(l) = leader
            && this.get_detect_collisions()
        {
            let mut c = Vector3 { x: 0.0, y: 0.0, z: 0.0 };
            l.get_collide_position(&mut c);
            d_leader = safe_distance_to_leader(&pos, &c, this.get_radius());
        }
        minss(d_path, d_leader)
    }

    /// Gets the stop point. Uses the path info's stop point for (type, entry edge, 255). Failing that, uses the stop point of the tile past the exit edge, with entry edge (exit + 2) & 3. The fifth argument is passed as 0.
    pub fn get_stop_point(this: &dyn TrafficAutomatonClass, out: &mut Vector3) -> bool {
        let t = this.traffic();
        let Some(pi) = t.path_info.borrow().clone() else { return false };
        let key = t.rd(|s| s.path_key);
        let ty = PathInfoPathType((key >> 24) & 0xf);
        if pi.get_stop_point(out, ty, (key >> 8).trunc::<u8>(), 255, 0) {
            return true;
        }
        let map = ctx().traffic_network_map();
        let occ = t.network_occupant.borrow().clone();
        let Some(info) = map.get_tile_info_at_neighbor_edge(occ.as_ref(), key.trunc::<u8>(), true, ty) else {
            return false;
        };
        let Some(next) = tile_info_occupant(&info) else { return false };
        let Some(pi2) = next.get_path_info() else { return false };
        pi2.get_stop_point(out, ty, (key.trunc::<u8>()).wrapping_add(2) & 3, 255, 0)
    }

    /// Slows down for a stop light. Sets speed to 0 at a rate of 1 divided by the modifier, times 1.5; uses a rate of 0.1 when the modifier is not positive.
    pub fn slow_down_for_stop_light(this: &dyn TrafficAutomatonClass) {
        let m = this.get_speed_modifier();
        let rate = if m > 0.0 { 1.0 / m * 1.5 } else { 0.1 };
        this.set_speed(0.0, rate);
    }

    /// Removes surrounding automata. Without an occupant, uses this automaton's occupant (with flag 0x2000, the one at the position's cell).
    /// On its tile, every other self-controlled automaton of this occupant type (flag 2; excluding those with 0x40 or 0x200000, those marked for removal, and those in state 16) is removed and faded to opacity 0 over a tuning value times 0.25. Then, while depth is non-negative, the four neighbor tiles are processed with depth minus 1.
    pub fn remove_surrounding_automata(
        this: &dyn TrafficAutomatonClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        depth: i32,
    ) {
        let city = ctx().city();
        let net = city.get_traffic_network().expect("GetTrafficNetwork");
        let mut occ = occ.cloned();
        if occ.is_none() {
            occ = this.get_network_occupant();
            if this.check_automata_flag(0x2000) {
                let p = this.automaton().position.get();
                let (mut x, mut z) = (0i32, 0i32);
                city.position_to_cell(p.x, p.z, &mut x, &mut z);
                occ = net.find_network_occupant(x, z);
            }
        }
        let Some(occ) = occ else { return };
        let Some(tile) = net.get_tile_info_by_network(Some(&occ)) else { return };
        let me = std::ptr::from_ref::<dyn TrafficAutomatonClass>(this).cast::<()>();
        for a in tile_info_ops(&tile).automata() {
            let a = a.as_automaton();
            if Rc::as_ptr(&a).cast::<()>() == me {
                continue;
            }
            if !a.check_automata_flag(0x40)
                && a.check_automata_flag(2)
                && !crate::automata::automaton_class(&a).get_marked_for_remove()
                && a.find_state(16).is_none()
                && !a.check_automata_flag(0x200000)
            {
                let ta = a.as_occupant().expect("+0x8").get_type();
                let tt = this.as_occupant().expect("+0x8").get_type();
                if ta == tt {
                    a.remove(false);
                    a.set_opacity(0.0, crate::automata::with_tuning_params(|p| p.floats_120[5]) * 0.25);
                }
            }
        }
        if depth < 0 {
            return;
        }
        for e in 0..4u8 {
            if let Some(n) = net.get_tile_info_at_neighbor_edge(Some(&occ), e, false, PathInfoPathType(0)) {
                let next = tile_info_occupant(&n);
                this.remove_surrounding_automata(next.as_ref(), depth - 1);
            }
        }
    }

    /// Whether the automaton is close enough to its dispatch destination, using `close_enough_with` with the dispatch destination, the position, and the tuning limit.
    pub fn close_enough_to_dispatch_destination(this: &dyn TrafficAutomatonClass) -> bool {
        let d = this.get_dispatch_destination();
        close_enough_with(&d, &this.automaton().position.get(), crate::automata::with_tuning_params(|p| p.bytes_174[0]))
    }

    /// Finds the best neighbor connection. Needs the city, neighbors-sim and traffic-sim services, and a path finder from `CreatePathFinder`; without them returns none. The start is the cell of the position.
    /// Candidates are the neighbor connections of types 3, 12, 8, 2 and 10, in that order; each lookup clears the temporary list, which is then appended to. Each connection's cell is clamped into the grid (below 0 to 0, at or above the count to count minus 1). The start and end rects are set to that cell, traffic is configured (travel-type flag 2 on, density 0, flag 1 on, trip destination filter 3, route info set), and a path is found.
    /// A result of 1 with fewer routes than the best so far (signed, starting at `i32::MAX`) becomes the best, recording the connection and its clamped cell. The path finder is reset and the route deque cleared on every iteration.
    /// With a best and a traffic network map, returns the network occupant on the tile at the best cell. The reference is counted and released before the raw pointer is returned.
    pub fn find_best_neighbor_connection(this: &dyn TrafficAutomatonClass) -> Option<Rc<dyn NetworkOccupantInterface>> {
        Self::find_best_neighbor_connection_at(&this.automaton().position.get())
    }

    /// The body of [`find_best_neighbor_connection`] for a given position; it reads only that position.
    pub fn find_best_neighbor_connection_at(pos: &Vector3) -> Option<Rc<dyn NetworkOccupantInterface>> {
        use av_iface::{
            NeighborConnectionInterface, NeighborsSimulator_ConnectionType, PathFinder_TripDestinationFilter,
            PathFinder_TripSettings, TrafficSimulator_TravelTypeFlag,
        };
        let city = ctx().try_city()?;
        let neighbors = ctx().try_neighbors_sim()?;
        let traffic = ctx().try_traffic_sim()?;
        let mut finder = None;
        traffic.create_path_finder(&mut finder);
        let finder = finder?;
        let count_x = city.cell_count_x();
        let count_z = city.cell_count_z();
        let (mut sx, mut sz) = (0i32, 0i32);
        city.position_to_cell(pos.x, pos.z, &mut sx, &mut sz);
        let routes = Rc::new(RefCell::new(VecDeque::new()));
        let mut all: Vec<Rc<dyn NeighborConnectionInterface>> = Vec::new();
        let mut part: Vec<Rc<dyn NeighborConnectionInterface>> = Vec::new();
        neighbors.get_connections_of_type(NeighborsSimulator_ConnectionType(3), &mut all);
        for t in [12, 8, 2, 10] {
            neighbors.get_connections_of_type(NeighborsSimulator_ConnectionType(t), &mut part);
            all.extend(part.iter().cloned());
        }
        let start = GridRect { x1: sx, y1: sz, x2: sx, y2: sz };
        let mut best: Option<Rc<dyn NeighborConnectionInterface>> = None;
        let mut best_routes = i32::MAX;
        let (mut bx, mut bz) = (0i32, 0i32);
        for c in &all {
            let (mut x, mut z) = (0i32, 0i32);
            c.get_connection_cell(&mut x, &mut z);
            if x < 0 {
                x = 0;
            } else if x >= count_x {
                x = count_x.wrapping_sub(1);
            }
            if z < 0 {
                z = 0;
            } else if z >= count_z {
                z = count_z.wrapping_sub(1);
            }
            finder.set_start_rect(start);
            finder.set_travel_type_flag(TrafficSimulator_TravelTypeFlag(2), true);
            finder.set_traffic_density(0);
            finder.set_flag(PathFinder_TripSettings(1));
            finder.set_trip_destination_filter(PathFinder_TripDestinationFilter(3));
            finder.set_route_info(Some(routes.clone()));
            finder.set_end_rect(GridRect { x1: x, y1: z, x2: x, y2: z });
            if finder.find_path() == 1 {
                // The deque's size, read as a 32-bit int.
                let n = routes.borrow().len().trunc::<i32>();
                if best_routes > n {
                    best = Some(c.clone());
                    bx = x;
                    bz = z;
                    best_routes = n;
                }
            }
            finder.reset();
            routes.borrow_mut().clear();
        }
        drop(all);
        drop(finder);
        best?;
        let map = ctx().try_traffic_network_map()?;
        let tile = map.safe_get_tile_info_at_cell(bx, bz)?;
        tile_info_occupant(&tile)
    }
}

// ---------------------------------------------------------------------------------------------
// T-Automata-05: FindLeaderInTile, SetPath, SnapToPath, SetRouteInfo, OffsetPathPoint,
// ReturnToDefaultSpeed (TrafficAutomaton).
// ---------------------------------------------------------------------------------------------

/// Tolerance of 1e-4: the minimum offset applied by `offset_path_point`, and the test for an uninitialised 3D vector in `snap_to_path`.
const K_EPS_1E4: f32 = f32::from_bits(0x38d1_b717);
/// Minimum vector length of 1e-5 used by `snap_to_path`.
const K_EPS_1E5: f32 = f32::from_bits(0x3727_c5ac);
/// Square root of 2 as a float; `offset_path_point` normalizes (1, 0, 1) with it.
const K_SQRT2: f32 = f32::from_bits(0x3fb5_04f3);
/// Side of the offset vector, indexed by whether the dot product is negative.
const K_OFFSET_SIDE: [f32; 2] = [-1.0, 1.0];

fn arr3(v: &Vector3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// Yaw angle in the xz plane, computed as `atan2` of the negated arguments.
fn yaw_angle_2d(x: f32, z: f32) -> f32 {
    framework::x86_libm::atan2f(-x, -z)
}

impl TrafficAutomaton {
    /// Finds the leader for `occ` within its tile. Returns none if `occ` has no tile. For this automaton's own occupant, the walk of the tile's list starts at this automaton (none if it is not in the list). Candidates are automata not marked for removal that collide with this one and that either have flag 0x2000 or a path key matching `key` under `mask_a` or `mask_b`. The nearest in xz by path position wins, starting from `f32::MAX`.
    pub fn find_leader_in_tile(
        this: &dyn TrafficAutomatonClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        mask_a: u32,
        mask_b: u32,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let map = ctx().traffic_network_map();
        let info = map.get_tile_info_by_network(occ)?;
        let pos = this.get_path_pos();
        let list = traffic_tile_info(&info).automata();
        let me = std::ptr::from_ref::<dyn TrafficAutomatonClass>(this).cast::<()>();
        let own = same_rc(this.traffic().network_occupant.borrow().as_ref(), occ);
        let start =
            if own { list.iter().position(|a| std::ptr::addr_eq(Rc::as_ptr(&a.as_automaton()), me))? } else { 0 };
        // Deliberate `pos.y - pos.y`: keeps the float result (NaN for a non-finite coordinate) of the original.
        #[allow(clippy::eq_op)]
        let dy = pos.y - pos.y;
        let dy2 = dy * dy;
        let mut best = f32::MAX;
        let mut found: Option<Rc<dyn AutomatonInterface>> = None;
        for a in &list[start..] {
            let other = a.as_automaton();
            if crate::automata::automaton_class(&other).get_marked_for_remove() {
                continue;
            }
            if !this.should_collide(&other) {
                continue;
            }
            let ok = other.check_automata_flag(0x2000)
                || (a.get_path_key() ^ key) & mask_a == 0
                || (a.get_path_key() ^ key) & mask_b == 0;
            if !ok {
                continue;
            }
            let mut p = [0.0f32; 3];
            other.get_position(&mut p);
            let dx = p[0] - pos.x;
            let dz = p[2] - pos.z;
            let d = (dz * dz + (dy2 + dx * dx)).sqrt();
            if best > d {
                found = Some(other.clone());
            }
            best = if d < best { d } else { best };
        }
        found
    }

    /// Replaces this automaton's occupant with `occ`, keeping the old occupant and its path key. Takes the new occupant's path info, and fetches a path by key when none is given. With both a key and a path, stores them and resets the index to 0; with `keep` it only clears automata flag 4. Otherwise it sets the first two offset points (with altitude from the occupant when the path info does not use elevation), turns to the second point and sets it as the destination. Without a path, it clears the path, path info and index. When the occupant changes and it supports the tunnel interface (flag 0x80000), the tunnel fades out and back in. The old key is then removed from the city's traffic network. For a new occupant, the automaton resets to default speed, enters the network and, with collisions enabled, finds its leader. Always returns true.
    pub fn set_path(
        this: &dyn TrafficAutomatonClass,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
        path: Option<&PathInfoPath>,
        keep: bool,
    ) -> bool {
        let t = this.traffic();
        let old = t.network_occupant.borrow().clone();
        let old_key = this.get_path_key();
        let new = occ.cloned();
        if !same_rc(old.as_ref(), new.as_ref()) {
            let prev = std::mem::replace(&mut *t.network_occupant.borrow_mut(), new.clone());
            drop(prev);
        }
        let mut pi: Option<Rc<dyn PathInfoInterface>> = None;
        let mut path = path.cloned();
        if new.is_some() {
            let cur = t.network_occupant.borrow().clone().expect("+0x310");
            pi = cur.get_path_info();
            if let Some(p) = &pi
                && path.is_none()
            {
                path = p.get_path_by_key(key, None);
            }
        }
        if let (Some(p), Some(info)) = (path, pi.clone()) {
            t.put_path_key(key);
            if !same_rc(t.path_info.borrow().as_ref(), Some(&info)) {
                let prev = (*t.path_info.borrow_mut()).replace(info.clone());
                drop(prev);
            }
            *t.path.borrow_mut() = Some(p.clone());
            t.path_index.set(0);
            if keep {
                this.set_automata_flag(4, false);
            } else {
                let mut a = p.points[0];
                this.offset_path_point(&mut a);
                if !info.use_elevation() {
                    let o = t.network_occupant.borrow().clone().expect("+0x310");
                    a.y = o.get_altitude(a.x, a.z);
                }
                let mut b = t.path.borrow().as_ref().expect("+0x328").points[1];
                this.offset_path_point(&mut b);
                if !info.use_elevation() {
                    let o = t.network_occupant.borrow().clone().expect("+0x310");
                    b.y = o.get_altitude(b.x, b.z);
                }
                let dx = b.x - a.x;
                let dy = b.y - a.y;
                let dz = b.z - a.z;
                let len = (dz * dz + (dx * dx + dy * dy)).sqrt();
                let inv = K_ONE / len;
                let dir = [dx * inv, dy * inv, inv * dz];
                this.move_to(Some(&arr3(&a)), Some(&dir));
                this.set_destination(&arr3(&b));
            }
        } else {
            *t.path.borrow_mut() = None;
            let prev = t.path_info.borrow_mut().take();
            drop(prev);
            t.path_index.set(0);
        }
        let cur = t.network_occupant.borrow().clone();
        if !same_rc(cur.as_ref(), old.as_ref()) {
            // The QI'd interfaces are only tested (and Released at the end in the original).
            let tunnel = |o: &Option<Rc<dyn NetworkOccupantInterface>>| -> bool {
                match o {
                    Some(o) if o.has_network_flag(0x80000) => {
                        // Tests whether the occupant supports the network tunnel interface, which decides the tunnel fade.
                        o.as_tunnel_occupant().is_some()
                    }
                    _ => false,
                }
            };
            let into = tunnel(&cur);
            let from = tunnel(&old);
            if into && !from {
                this.set_opacity(0.0, 0.8);
                if this.find_state(16).is_some() {
                    ::av_lib::sl_accessor::aems()
                        .expect("SL::AEMS")
                        .start_sound(av_iface::AEMSEvents_AEMSEventType(14));
                }
            } else if from {
                this.set_opacity(1.0, 0.1);
                if this.find_state(16).is_some() {
                    ::av_lib::sl_accessor::aems().expect("SL::AEMS").end_sound(av_iface::AEMSEvents_AEMSEventType(14));
                }
            }
        }
        if let Some(map) = ctx().city().get_traffic_network() {
            let me = this.me_automaton().and_then(|a| traffic_ops(&a)).expect("this");
            if old.is_some() {
                map.exit_network(&me, old.as_ref(), old_key);
            }
            if t.network_occupant.borrow().is_some() {
                this.return_to_default_speed();
                let cur = t.network_occupant.borrow().clone();
                map.enter_network(&me, cur.as_ref());
                if this.get_detect_collisions() {
                    let l = this.find_leader();
                    let leader = &this.automaton().leader;
                    if !same_rc(leader.borrow().as_ref(), l.as_ref()) {
                        let prev = std::mem::replace(&mut *leader.borrow_mut(), l);
                        drop(prev);
                    }
                }
            }
        }
        drop(old);
        drop(pi);
        true
    }

    /// Snaps this automaton onto the nearest path and returns true on success. Returns false if the position is uninitialised (every axis within 1e-4). Looks up the cell at the position and its network occupant and path info, returning false if any is missing. The entry edge comes from the normalized chase vector or, without flag 0x4000 and with a controller, from the stored edge vector when it is longer than 1e-5 (normalized in place). Finds the best path for the default path type, that edge and the position, or returns false. Sets the path on the occupant, stores the snapped point and index (at least 0), then moves to the point with a heading. With one point the raw orientation is used; otherwise the first segment, the whole path, or the orientation (first segment longer than 1e-5), normalized.
    pub fn snap_to_path(this: &dyn TrafficAutomatonClass) -> bool {
        let a = this.automaton();
        let pos = a.position.get();
        let k = crate::automata::K_UNINIT_3D_VECTOR;
        let abs = |v: f32| if v < 0.0 { -v } else { v };
        if K_EPS_1E4 > abs(pos.x - k[0]) && K_EPS_1E4 > abs(pos.y - k[1]) && K_EPS_1E4 > abs(pos.z - k[2]) {
            return false;
        }
        let city = ctx().city();
        let net = city.get_traffic_network();
        let mgr = this.get_traffic_automata_manager();
        let (mut cx, mut cz) = (0i32, 0i32);
        let pos = a.position.get();
        city.position_to_cell(pos.x, pos.z, &mut cx, &mut cz);
        let Some(occ) =
            net.expect("spCity->GetTrafficNetwork() (the original does not test)").find_network_occupant(cx, cz)
        else {
            return false;
        };
        let Some(pi) = occ.get_path_info() else {
            return false;
        };
        let mgr = mgr.expect("GetTrafficAutomataManager (the original does not test)");
        let me = this.me_automaton().expect("this as cISC4Automaton");
        let ty = mgr.get_default_path_type(&*mgr.as_traffic(&me));
        let mut edge: u8 = 0xff;
        if let Some(chase) = this.get_chase_vector() {
            a.put_attraction_vector(chase);
            let v = a.rd(|s| s.attraction_vector);
            let inv = K_ONE / (v.z * v.z + (v.y * v.y + v.x * v.x)).sqrt();
            a.put_attraction_vector(Vector3 { x: v.x * inv, y: v.y * inv, z: inv * v.z });
            this.get_edge_from_vector(&occ, &a.rd(|s| s.attraction_vector), &mut edge, true);
        } else if !this.check_automata_flag(0x4000) && a.controller.borrow().is_some() {
            let v = a.rd(|s| s.attraction_vector);
            let len = (v.z * v.z + (v.x * v.x + v.y * v.y)).sqrt();
            if len > K_EPS_1E5 {
                let inv = K_ONE / len;
                a.put_attraction_vector(Vector3 { x: v.x * inv, y: v.y * inv, z: v.z * inv });
                this.get_edge_from_vector(&occ, &a.rd(|s| s.attraction_vector), &mut edge, true);
            }
        }
        let mut key = 0u32;
        let Some(path) =
            pi.get_best_path(PathInfoPathType(ty as _), 0xff, edge, &a.position.get(), Some(&mut key), None)
        else {
            return false;
        };
        this.set_path(Some(&occ), key, Some(&path), true);
        let mut p = a.position.get();
        let idx = pi.snap_point_to_path(&mut p, Some(&path.points));
        this.traffic().path_index.set(idx.max(0));
        let dir = snap_heading(&path.points, a.orientation.get());
        this.move_to(Some(&arr3(&p)), Some(&arr3(&dir)));
        true
    }

    /// Sets the route. Returns false if the route is empty. Otherwise stores the route, begins it (returning false if that fails), resets to default speed and returns true.
    pub fn set_route_info(
        this: &dyn TrafficAutomatonClass,
        route: &VecDeque<PathFinder_RouteData>,
        begin: bool,
        b: bool,
    ) -> bool {
        if route.is_empty() {
            return false;
        }
        *this.traffic().route_info.borrow_mut() = route.clone();
        if begin && !this.begin_route(b) {
            return false;
        }
        this.return_to_default_speed();
        true
    }

    /// Starts the route. Returns false without a traffic manager. Clears the lookahead, sets the special route flag and clears flag 0x2000. If `b` is set, returns true here. Otherwise pops the front route cell; the exit edge is 255 when the route is now empty, else it points toward the next cell (smaller z: 1, larger z: 3, same z: 2 when x is not smaller, else 0). Searches the cell's tile chain for the first network occupant whose path info yields a random path matching the default path type, wildcard 255 and that exit, then sets that path. The direction is last minus first point, normalized when longer than 1e-5, else (0, 0, 1). An empty route puts the position at the path midpoint and sets automata flag 4; otherwise it uses the first point. Moves there directly and returns true. Returns false if no tile has a matching path.
    pub fn begin_route(this: &dyn TrafficAutomatonClass, b: bool) -> bool {
        let net = ctx().city().get_traffic_network();
        let Some(mgr) = this.get_traffic_automata_manager() else { return false };
        let t = this.traffic();
        t.clear_lookahead_deque();
        crate::automata::Automaton::set_special_route_flag(this.as_class(), true);
        this.set_automata_flag(0x2000, false);
        if b {
            return true;
        }
        let front = t.route_info.borrow()[0];
        let (x, z) = (front.x, front.z);
        t.route_info.borrow_mut().pop_front();
        let route_empty = t.route_info.borrow().is_empty();
        let exit: u8 = if route_empty {
            255
        } else {
            let next = t.route_info.borrow()[0];
            let dz = i32::from(next.z) - i32::from(z);
            match dz.cmp(&0) {
                std::cmp::Ordering::Less => 1,
                std::cmp::Ordering::Equal => u8::from(next.x >= x) << 1,
                std::cmp::Ordering::Greater => 3,
            }
        };
        let net = net.expect("GetTrafficNetwork (the original does not test)");
        let mut tile = net.safe_get_tile_info_at_cell(i32::from(x), i32::from(z));
        while let Some(ti) = tile {
            if let Some(occ) = ti.network_occupant()
                && let Some(pi) = occ.get_path_info()
            {
                let me = this.me_automaton().expect("this as cISC4Automaton");
                let ty = mgr.get_default_path_type(&*mgr.as_traffic(&me));
                let mut key = 0u32;
                let path = crate::automata::with_s_random(|r| {
                    pi.get_random_path_wildcard(PathInfoPathType(ty), 255, exit, r, Some(&mut key), None)
                });
                if let Some(path) = path {
                    this.set_path(Some(&occ), key, Some(&path), true);
                    let first = path.points[0];
                    let last = *path.points.last().expect("path end");
                    let mut dx = last.x - first.x;
                    let mut dy = last.y - first.y;
                    let mut dz = last.z - first.z;
                    let len = (dz * dz + (dx * dx + dy * dy)).sqrt();
                    let dir = if len > 1e-5f32 {
                        let k = K_ONE / len;
                        dx *= k;
                        dy *= k;
                        dz *= k;
                        [dx, dy, dz]
                    } else {
                        [0.0, 0.0, 1.0]
                    };
                    let pos = if route_empty {
                        let mut mid = Vector3::default();
                        pi.get_path_midpoint(Some(&path.points), &mut mid);
                        this.set_automata_flag(4, true);
                        [mid.x, mid.y, mid.z]
                    } else {
                        [first.x, first.y, first.z]
                    };
                    this.automaton().move_to(this.as_class(), Some(&pos), Some(&dir));
                    return true;
                }
            }
            tile = ti.next();
        }
        false
    }

    /// Offsets the point by this automaton's lateral offset plus, when a state is set, the extra offset from its behaviour template. See `offset_path_point_with`.
    pub fn offset_path_point(this: &dyn TrafficAutomatonClass, p: &mut Vector3) {
        let t = this.traffic();
        let mut extra = None;
        if !this.automaton().state_stack.borrow().is_empty()
            && let Some(st) = this.get_state()
        {
            let f30 = st.borrow().base().cleared_30;
            if f30 != 0 {
                // The `tBehaviorTemplate` pointer that PushState stored (automata.rs `base.f30`).
                // SAFETY: `f30` is the live tBehaviorTemplate pointer stored by PushState (see above).
                let tmpl = unsafe { &*(f30 as *const av_iface::tBehaviorTemplate) };
                extra = Some(f32::from_bits(tmpl.value_64.cast_unsigned()));
            }
        }
        let path = t.path.borrow().clone().expect("+0x328 (the original does not test)");
        offset_path_point_with(t.rd(|s| s.path_offset), extra, &path.points, p);
    }

    /// Sets speed to the default speed, over time (1 / modifier) * 0.3 when the speed modifier is positive, otherwise over 0.1.
    pub fn return_to_default_speed(this: &dyn TrafficAutomatonClass) {
        let m = this.get_speed_modifier();
        let time = if m > 0.0 { (1.0f32 / m) * f32::from_bits(0x3e99_999a) } else { f32::from_bits(0x3dcc_cccd) };
        this.set_speed(this.get_default_speed(), time);
    }
}

/// Heading for a snapped point. With fewer than two points, returns the orientation unchanged. Otherwise uses the first segment; if that is shorter than 1e-5, uses last minus first; if still too short, uses the orientation. The result is normalized.
pub fn snap_heading(pts: &[Vector3], orientation: Vector3) -> Vector3 {
    if pts.len() < 2 {
        return orientation;
    }
    let len = |v: &Vector3| (v.z * v.z + (v.x * v.x + v.y * v.y)).sqrt();
    let sub = |a: &Vector3, b: &Vector3| Vector3 { x: a.x - b.x, y: a.y - b.y, z: a.z - b.z };
    let mut v = sub(&pts[1], &pts[0]);
    if K_EPS_1E5 > len(&v) {
        v = sub(&pts[pts.len() - 1], &pts[0]);
        if K_EPS_1E5 > len(&v) {
            v = orientation;
        }
    }
    let inv = K_ONE / (v.z * v.z + (v.y * v.y + v.x * v.x)).sqrt();
    Vector3 { x: v.x * inv, y: v.y * inv, z: inv * v.z }
}

/// Applies the lateral offset to `p`. The offset is the base value plus the optional extra, and nothing is done when its magnitude is below 1e-4. The path direction (last minus first, normalized) is compared with (1, 0, 1) / sqrt(2) to pick a side: the vector (-1, 0, 0) rotated about y by the direction's yaw, or its negation when the dot is negative. `p` gets that rotated vector times the offset added, in this operand order.
pub fn offset_path_point_with(off0: f32, extra: Option<f32>, pts: &[Vector3], p: &mut Vector3) {
    let off = match extra {
        Some(e) => off0 + e,
        None => off0,
    };
    let a = if off < 0.0 { -off } else { off };
    if K_EPS_1E4 > a {
        return;
    }
    let u = K_ONE / K_SQRT2;
    let uy = u * 0.0;
    let first = pts[0];
    let last = pts[pts.len() - 1];
    let dx = last.x - first.x;
    let dy = last.y - first.y;
    let dz = last.z - first.z;
    let len = (dz * dz + (dy * dy + dx * dx)).sqrt();
    let inv = K_ONE / len;
    let nx = dx * inv;
    let ny = inv * dy;
    let nz = inv * dz;
    let dot = uz_dot(u, uy, nx, ny, nz);
    let yaw = yaw_angle_2d(nx, nz);
    let (sin, cos) = framework::x86_libm::sincosf(yaw);
    // identity rotation (Matrix3) then the y rotation of the machine code
    let (m00, m01, m02) = (1.0f32, 0.0f32, 0.0f32);
    let (m10, m11, m12) = (0.0f32, 1.0f32, 0.0f32);
    let (m20, m21, m22) = (0.0f32, 0.0f32, 1.0f32);
    let n00 = cos * m00 - sin * m02;
    let n10 = cos * m10 - sin * m12;
    let n20 = cos * m20 - sin * m22;
    let n02 = m02 * cos + m00 * sin;
    let n12 = m12 * cos + m10 * sin;
    let n22 = cos * m22 + sin * m20;
    let neg = 0.0 > dot;
    let s = K_OFFSET_SIDE[usize::from(neg)];
    let w = if neg { -0.0f32 } else { 0.0f32 };
    let scale = 1.0f32;
    let rx = ((n00 * s + m01 * w) + n02 * w) * scale * off;
    let ry = ((m11 * w + n10 * s) + n12 * w) * scale * off;
    let rz = ((m21 * w + n20 * s) + n22 * w) * scale * off;
    p.x += rx;
    p.y += ry;
    p.z += rz;
}

/// Dot product of (u, uy, u) with (x, y, z), summed as (u*x + uy*y) + u*z.
fn uz_dot(u: f32, uy: f32, x: f32, y: f32, z: f32) -> f32 {
    (u * x + uy * y) + u * z
}

/// Save version of a traffic automaton whose route cells are 16 bits wide (version 2 stores them as bytes).
pub const ROUTE_VERSION_WIDE: u16 = 3;

/// The cell of a route entry as wide coordinates, so a vehicle on cell 256..511 of a city wider than 256 cells is
/// not mistaken for one on cell 0..255. The entry holds its cell as 16-bit coordinates, so every cell of a 512-cell city comes out unchanged.
pub fn route_cell_of_data(r: &PathFinder_RouteData) -> (u16, u16) {
    (r.x, r.z)
}

/// The top-left cell of a bounding rectangle as wide coordinates (the tile an edge density is read for).
pub fn route_cell_of_rect(rect: &GridRect<i32>) -> (u16, u16) {
    (rect.x1.trunc::<u16>(), rect.y1.trunc::<u16>())
}

#[cfg(test)]
mod tests_mod_traffic_hooks;

#[cfg(test)]
mod tests_offset_path_point;

#[cfg(test)]
mod tests_orientation_and_safe_distance;

#[cfg(test)]
mod tests_spawn;

#[cfg(test)]
mod tests_state16;

#[cfg(test)]
mod tests_vehicle_objects;

#[cfg(test)]
mod tests_wide_route_cells;

#[cfg(test)]
mod state_tests {
    use super::*;

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<TrafficAutomataManagerState>();
        ok::<TrafficAutomatonState>();
    };

    #[test]
    fn automaton_accessor_round_trip() {
        let base =
            crate::automata::Automaton::new(None, PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 });
        let t = TrafficAutomaton::new(base);
        // A freshly constructed traffic automaton starts on populate layer 7.
        assert_eq!(t.populate_layer.get(), 7);
        t.populate_layer.set(3);
        t.put_path_offset(t.rd(|s| s.path_offset) + 0.5);
        assert_eq!(t.populate_layer.get(), 3);
        assert_eq!(t.rd(|s| s.path_offset), 0.5);
    }
}
