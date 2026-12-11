//! Occupant filter for the traffic network map. Both filters share the occupant-filter base, which lives in `view_input_control_query.rs`.
//! Their destructors have no body, so there is no `Drop` impl.

use av_iface::prelude::ctx;
use std::rc::Rc;

use av_iface::*;

use crate::query_helpers::{OCCUPANT_TYPE_NETWORK, OccupantFilter, occ_ref, qi_network, stoplight_prop_included};

/// Network flags the traffic map accepts (the `HasAnyNetworkFlag` check against 8143).
pub const NETWORK_MAP_FLAGS: u32 = 0x1fcf;

/// `cTrafficNetworkFilter_NetworkMap` (sizeof 0x18).
#[derive(Default)]
pub struct TrafficNetworkFilterNetworkMap {
    pub base: OccupantFilter,
    /// The object's own `Rc` once it is one (set by `into_rc`).
    pub me: ::av_lib::occupant_filter::ComSelf<Self>,
}
::av_lib::occupant_filter_com!(TrafficNetworkFilterNetworkMap, base, into_rc me);

// Destructor has no body, so there is nothing to clean up.

impl OccupantFilterInterface for TrafficNetworkFilterNetworkMap {
    /// Includes network occupants that carry any of the flags `0x1fcf`.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ_ref(occupant);
        if occ.get_type() != OCCUPANT_TYPE_NETWORK {
            return false;
        }
        let Some(net) = qi_network(&**occ) else { return false };
        net.has_any_network_flag(NETWORK_MAP_FLAGS)
    }
    framework::delegate! { to self.base;
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

/// cStoplightPropFilter (sizeof 0x18).
#[derive(Default)]
pub struct StoplightPropFilter {
    pub base: OccupantFilter,
    /// The object's own `Rc` once it is one (set by `into_rc`).
    pub me: ::av_lib::occupant_filter::ComSelf<Self>,
}
::av_lib::occupant_filter_com!(StoplightPropFilter, base, into_rc me);

impl OccupantFilterInterface for StoplightPropFilter {
    /// Includes props in groups `0x5002` or `0x5003`.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        stoplight_prop_included(&**occ_ref(occupant))
    }
    framework::delegate! { to self.base;
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

// Traffic network map state. Fields sit in `Cell`/`RefCell` so methods take `&self`, matching the `TrafficNetworkMapInterface` trait.
// Offsets in the field docs describe the layout.
// The class's own virtual methods are called directly, since it has no derived classes.

use ::av_lib::load_save_help::LoadError;
use std::cell::RefCell;
use std::rc::Weak;

use framework::libcxx::{ByAddress, LibcxxHash, UnorderedMap};
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::random::RandomSuper;

use crate::twenty_four_hour_clock::Timer;

/// Hashes a network occupant by its pointer value. When adding an intersection, the key is used directly as the bucket hash.
pub struct HashNetworkOccupant;
impl LibcxxHash<ByAddress<Rc<dyn NetworkOccupantInterface>>> for HashNetworkOccupant {
    fn hash(key: &ByAddress<Rc<dyn NetworkOccupantInterface>>) -> usize {
        key.address() as usize
    }
}

/// Key of the intersection and train-junction maps (the NetworkOccupantInterface*, with `AddRef`).
pub type OccupantKey = ByAddress<Rc<dyn NetworkOccupantInterface>>;

/// Per-edge intersection info, 20 bytes, one entry per edge.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct IntersectionInfo {
    /// Edge type: 0 none, 1 rail/stop, 2 signal, 3 uncontrolled.
    pub edge_type: i32,
    /// Flag for green (free); it is cleared together with it.
    pub green: u8,
    pub yellow: u8,
    /// Times, in seconds (float).
    pub green_time: f32,
    pub red_time: f32,
    pub time_remaining: f32,
}

/// Intersection array, 0x90 bytes; the map value sits at offset 0x40.
#[derive(Default)]
pub struct IntersectionArray {
    /// One entry per edge (four in total).
    pub info: [IntersectionInfo; 4],
    /// Byte cleared by `InitializeIntersection`.
    pub byte_50: u8,
    /// The traffic lights, held with a reference count.
    pub props: Vec<Rc<dyn PropOccupantInterface>>,
    /// The list of automata, held with a reference count; its length is kept in `props`.
    pub automata: Vec<Rc<dyn AutomatonInterface>>,
    /// Needs to update the props.
    pub dirty: u8,
}

/// One edge of the `TrainJunctionArray`, 32 bytes: a vector of junction keys (path types 3 or 7),
/// followed by a u16 index of the key in use.
/// The index is zeroed when a junction is added and advanced when it is toggled.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct TrainJunctionEdge {
    pub keys: Vec<u32>,
    pub index: u16,
}

/// Train junction array, 0x80 bytes, with the map value stored after the four edges. It holds one
/// entry per edge.
/// Adding a junction copies all four entries with a 32-byte stride.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct TrainJunctionArray {
    pub edges: [TrainJunctionEdge; 4],
}

/// Lane tick entry: the key (`tPathType << 24 | a5 << 8 | a6`), the lane tick (f32), autos per second (f32),
/// and the automaton count (u16).
/// Write and read only touch the key and the lane tick.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct LaneTickEntry {
    pub key: u32,
    pub tick: f32,
    pub autos_per_second: f32,
    pub count: u16,
}

/// Frequency entry, stored in a vector inside `TileInfo`: the path type, autos per second (f32), and the count (u16).
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct FrequencyEntry {
    pub path_type: u32,
    pub autos_per_second: f32,
    pub count: u16,
}

/// Plain-data part of a [`TileInfo`]: no interior mutability, `Send + Sync`.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileData {
    /// Neighbor-occupancy masks (`CheckCellOccupancy`).
    pub purpose_mask_50: u32,
    pub wealth_mask: u32,
    pub purpose_mask_58: u32,
    /// Occupancy per edge (u16[4]).
    pub a5c: [u16; 4],
    /// Trip density from edge to edge (u16[4][4]).
    pub trip_edge_density: [[u16; 4]; 4],
}

/// Concrete tile info type, stored behind `dyn Any`. Its destructor is just drop glue.
#[derive(Default)]
pub struct TileInfo {
    /// The occupant, held with a reference count.
    pub occupant: RefCell<Option<Rc<dyn NetworkOccupantInterface>>>,
    /// Lane ticks, as a vector of vectors.
    pub lane_ticks: RefCell<Vec<Vec<LaneTickEntry>>>,
    /// Frequency entries.
    pub freq: RefCell<Vec<FrequencyEntry>>,
    /// The automata, held with a reference count; `EnterNetwork` puts at the front, Read at the end.
    pub automata: RefCell<Vec<Rc<dyn AutomatonInterface>>>,
    /// The plain-data masks, occupancy and trip density of the tile.
    pub data: RefCell<TileData>,
    /// The next `TileInfo` of the same cell.
    pub next: RefCell<Option<Rc<TileInfo>>>,
}

/// View utilities, reached through the services slot via `with_view_utilities`. The traffic map reads their fields.
fn with_vu<R>(
    vu: &Rc<dyn av_iface::ViewUtilitiesInterface>,
    f: impl FnOnce(&::av_render::view_utilities::ViewUtilities) -> R,
) -> R {
    ::av_render::view_utilities::with_view_utilities(vu, f)
}

fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

fn same_object<A: ?Sized, B: ?Sized>(a: &Rc<A>, b: &Rc<B>) -> bool {
    Rc::as_ptr(a).cast::<()>() == Rc::as_ptr(b).cast::<()>()
}

/// Notifications registered by `init` and removed by `shutdown`, in call order.
pub const TNM_NOTIFICATIONS: av_iface::msg::Subscriptions = av_iface::msg::subscriptions![
    av_iface::msg::ViewChanged,
    av_iface::msg::ViewRotated,
    av_iface::msg::OccupantInserted,
    av_iface::msg::NetworkOccupantChanged,
    av_iface::msg::OccupantRemoved,
    av_iface::msg::ViewDirty,
    av_iface::msg::CityPostInit,
    av_iface::msg::ScrollBegin,
    av_iface::msg::ScrollEnd,
];
/// Priority of AddTickableObject/RemoveTickableObject on `SL::ATM()`.
pub const TNM_TICK_PRIORITY: u32 = 192;

/// the original's round-to-int: `bits(x + 12582912.0f) - 0x4b400000`.
fn magic_round(x: f32) -> u32 {
    (x + 12582912.0f32).to_bits().wrapping_sub(0x4b40_0000)
}

/// Plain-data scalar core of [`TrafficNetworkMap`]: flags, counters, cursors and timings with no interior mutability.
pub struct TrafficNetworkMapState {
    /// Initialization done.
    pub initialized: bool,
    /// Reference count (AddRef/Release of sheets 09c/09d).
    pub ref_count: u32,
    /// City cells, along x and z.
    pub cell_count_x: i32,
    pub cell_count_z: i32,
    /// Tunnels read (Read).
    pub tunnels_read: bool,
    /// Some intersection initialized.
    pub intersection_initialized: bool,
    /// Zeroed by the constructor.
    pub qword_98: u64,
    /// Dirty view: `DoAnimationTick` redoes the neighborhood of the visible area.
    pub view_dirty: bool,
    /// Visible cells, as a rectangle of ints (x1, z1, x2, z2).
    pub visible_x1: i32,
    pub visible_z1: i32,
    pub visible_x2: i32,
    pub visible_z2: i32,
    /// Last camera target (`last_camera_target`, fb8, fbc).
    pub last_camera_target: [f32; 3],
    /// Scroll in progress.
    pub scrolling: bool,
    /// Cursor state for `TickIntersections`, starting at -1 for x and 0 for z (R-O1-09b).
    pub tick_cursor_x: i32,
    pub tick_cursor_z: u32,
    /// Street cycle time and phase, and the same values for avenues.
    pub street_cycle_time: f32,
    pub street_phase: u8,
    pub avenue_cycle_time: f32,
    pub avenue_phase: u8,
    /// Cursor for `GarbageCollectPathInfo`.
    pub gc_x: i32,
    pub gc_z: i32,
    /// Time accumulated until the next `GarbageCollectPathInfo` (ms).
    pub gc_timer_ms: f32,
}

impl TrafficNetworkMapState {
    /// The state of a freshly constructed map.
    pub fn new() -> Self {
        Self {
            initialized: false,
            ref_count: 0,
            cell_count_x: 0,
            cell_count_z: 0,
            tunnels_read: false,
            intersection_initialized: false,
            qword_98: 0,
            view_dirty: false,
            visible_x1: 0,
            visible_z1: 0,
            visible_x2: 0,
            visible_z2: 0,
            last_camera_target: [0.0; 3],
            scrolling: false,
            tick_cursor_x: -1,
            tick_cursor_z: 0,
            street_cycle_time: 0.0,
            street_phase: 1,
            avenue_cycle_time: 0.0,
            avenue_phase: 1,
            gc_x: -1,
            gc_z: -1,
            gc_timer_ms: 0.0,
        }
    }
}

impl Default for TrafficNetworkMapState {
    fn default() -> Self {
        Self::new()
    }
}

/// Drops the three maps held by the struct; this is the drop glue.
pub struct TrafficNetworkMap {
    me: RefCell<Weak<TrafficNetworkMap>>,
    /// Plain-data scalar state, kept behind one short-lived borrow.
    pub st: RefCell<TrafficNetworkMapState>,
    /// The chain of each cell, indexed by `x << shift | z`.
    pub tiles: RefCell<Option<Vec<Option<Rc<TileInfo>>>>>,
    /// Map from occupant to `IntersectionArray`, with a max load factor of 1.0.
    pub intersections: RefCell<UnorderedMap<OccupantKey, IntersectionArray, HashNetworkOccupant>>,
    /// The cells whose tile chains hold an intersection, kept in step with `tiles` and `intersections`.
    intersection_cells: RefCell<IntersectionCells>,
    /// Map from occupant to `TrainJunctionArray`.
    pub train_junctions: RefCell<UnorderedMap<OccupantKey, TrainJunctionArray, HashNetworkOccupant>>,
    /// Random number generator, seeded with -1.
    pub random: RefCell<RandomSuper>,
    /// The view utilities interface.
    pub view_utilities: RefCell<Option<Rc<dyn av_iface::ViewUtilitiesInterface>>>,
    /// The occupant manager, held with a reference count.
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// The network map filter.
    pub network_filter: RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
    /// The stoplight prop filter.
    pub stoplight_filter: RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
    /// Unusable occupants per cell: an unordered map from an unsigned int cell key to a list of
    /// `NetworkOccupantInterface`, where the key is `z | x << 16`.
    pub unusable_roads: RefCell<UnorderedMap<u32, Vec<Rc<dyn NetworkOccupantInterface>>>>,
}

impl TrafficNetworkMap {
    /// Zeroes the fields, sets `max_load_factor` to 1.0 on the three maps, seeds the random source with -1, and sets the GC cursor to (-1, -1) and both phases to 1.
    /// `tick_cursor_z` and `street_cycle_time` are zeroed together, along with one dword and the two phase bytes.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| TrafficNetworkMap {
            me: RefCell::new(me.clone()),
            st: RefCell::new(TrafficNetworkMapState::new()),
            tiles: RefCell::new(None),
            intersections: RefCell::new(UnorderedMap::new()),
            intersection_cells: RefCell::new(IntersectionCells::default()),
            train_junctions: RefCell::new(UnorderedMap::new()),
            random: RefCell::new(RandomSuper::new(u32::MAX)),
            view_utilities: RefCell::new(None),
            occupant_manager: RefCell::new(None),
            network_filter: RefCell::new(None),
            stoplight_filter: RefCell::new(None),
            unusable_roads: RefCell::new(UnorderedMap::new()),
        })
    }

    fn target(&self) -> TargetRef {
        let me: Rc<TrafficNetworkMap> = self.me.borrow().upgrade().expect("cSC4TrafficNetworkMap vivo");
        me
    }

    fn city() -> Rc<dyn CityInterface> {
        ctx().city()
    }

    // ---- calls to functions from other sheets (the body is theirs) ----

    /// The entry of cell (x, z) in `tiles`, which holds the map row by row: `z * cell_count_x + x`. The original
    /// shifts `z` by log2 of the width, the same index for its power-of-two widths; a giant city may be 384, 640 or
    /// 768 cells wide.
    fn tile_index(&self, x: i32, z: i32) -> usize {
        z.wrapping_mul(self.st.borrow().cell_count_x).wrapping_add(x).wrap::<usize>()
    }

    /// Indexes `tiles` at [`Self::tile_index`] with no bounds check; a cell outside the vector panics.
    pub fn get_tile_info_at_cell_rc(&self, x: i32, z: i32) -> Option<Rc<TileInfo>> {
        let idx = self.tile_index(x, z);
        self.tiles.borrow().as_ref().expect("GetTileInfoAtCell: +0x28 null")[idx].clone()
    }
    /// Returns the first occupant in the cell's chain that has any of the given flags (checked via `HasAnyNetworkFlag`).
    /// If none matches and `b` is set, returns the first of the cell's unusable occupants (keyed by `x << 16 | z`) that has the flags.
    pub fn find_network_occupant_of_type(
        &self,
        x: i32,
        z: i32,
        flags: u32,
        b: bool,
    ) -> Option<Rc<dyn NetworkOccupantInterface>> {
        let mut cur = self.safe_get_tile_info_at_cell_rc(x, z);
        while let Some(ti) = cur {
            let occ = ti.occupant.borrow().clone();
            if let Some(occ) = occ
                && occ.has_any_network_flag(flags)
            {
                return Some(occ);
            }
            cur = ti.next.borrow().clone();
        }
        if !b {
            return None;
        }
        let key = (x.cast_unsigned()) << 16 | z.cast_unsigned();
        let m = self.unusable_roads.borrow();
        let v = m.get(&key)?;
        v.iter().find(|o| o.has_any_network_flag(flags)).cloned()
    }
    /// Only valid after Init. Walks the cell's chain and returns the first `TileInfo` whose occupant's position has `lo <= y <= hi`.
    /// The position vector is zeroed once before the loop.
    pub fn find_network_tile_rc(&self, x: i32, z: i32, lo: f32, hi: f32) -> Option<Rc<TileInfo>> {
        if !self.st.borrow().initialized {
            return None;
        }
        let mut pos = [0.0f32; 3];
        let mut cur = self.safe_get_tile_info_at_cell_rc(x, z);
        while let Some(ti) = cur {
            let occ = ti.occupant.borrow().clone().expect("TileInfo without an occupant (the original does not test)");
            let o = occ.as_occupant().expect("AsOccupant");
            o.get_position(&mut pos);
            let y = pos[1];
            if y >= lo && hi >= y {
                return Some(ti);
            }
            cur = ti.next.borrow().clone();
        }
        None
    }

    // ---- R-O1-09a ----

    /// Always returns `false`.
    pub fn do_message_gz(&self) -> bool {
        false
    }

    /// For each occupant with the tunnel flag `0x80000` that is a tunnel occupant, builds the tunnel paths using the tunnel's other mouth.
    pub fn initialize_tunnel_paths(&self) {
        let n = self.st.borrow().cell_count_x.wrapping_mul(self.st.borrow().cell_count_z);
        for i in 0..n.max(0) {
            let mut cur = self.tiles.borrow().as_ref().and_then(|t| t[i.wrap::<usize>()].clone());
            while let Some(ti) = cur {
                let occ = ti.occupant.borrow().clone();
                if let Some(occ) = occ
                    && occ.has_network_flag(0x80000)
                {
                    let tunnel = occ.as_tunnel_occupant();
                    if let Some(tunnel) = tunnel {
                        let pi = occ.get_path_info();
                        let other = tunnel.get_other_end_occupant();
                        if let (Some(pi), Some(other)) = (pi, other) {
                            pi.make_tunnel_paths(Some(&occ), Some(&other));
                        }
                        // Release of the QI: the drop of `tunnel`.
                    }
                }
                cur = ti.next.borrow().clone();
            }
        }
    }

    pub fn init(&self) -> bool {
        if self.st.borrow().initialized {
            return true;
        }
        self.st.borrow_mut().initialized = true;
        let city = Self::city();
        self.st.borrow_mut().cell_count_x = city.cell_count_x();
        self.st.borrow_mut().cell_count_z = city.cell_count_z();
        let w = self.st.borrow().cell_count_x;
        if self.tiles.borrow().is_none() {
            let n = w.wrapping_mul(self.st.borrow().cell_count_z);
            *self.tiles.borrow_mut() = Some(vec![None; n.max(0).wrap::<usize>()]);
            self.intersection_cells.borrow_mut().tiles_cleared();
        }
        if self.view_utilities.borrow().is_none() {
            *self.view_utilities.borrow_mut() = ctx().try_view_utilities();
        }
        if self.occupant_manager.borrow().is_none() {
            *self.occupant_manager.borrow_mut() = ctx().try_occupant_manager();
        }
        if self.network_filter.borrow().is_none() {
            let f: Rc<dyn OccupantFilterInterface> = TrafficNetworkFilterNetworkMap::default().into_rc();
            *self.network_filter.borrow_mut() = Some(f);
        }
        if self.stoplight_filter.borrow().is_none() {
            let f: Rc<dyn OccupantFilterInterface> = StoplightPropFilter::default().into_rc();
            *self.stoplight_filter.borrow_mut() = Some(f);
        }
        if let Some(ms2) = ms2() {
            let t = self.target();
            TNM_NOTIFICATIONS.add(&*ms2, &t);
        }
        if let Some(atm) = ::av_effects::dynamic_particle_effect::sl_atm() {
            atm.add_tickable_object(Some(&self.target()), TNM_TICK_PRIORITY);
        }
        if !self.st.borrow().tunnels_read {
            return true;
        }
        self.initialize_tunnel_paths();
        true
    }

    /// Releases the occupant and the automatons of the tile info, then clears the automaton list.
    pub fn release_tile_info(&self, ti: Option<&TileInfo>) {
        let Some(ti) = ti else { return };
        drop(ti.occupant.borrow_mut().take());
        ti.automata.borrow_mut().clear();
    }

    pub fn clear_network_tile_info(&self) {
        let n = (i64::from(self.st.borrow().cell_count_z) * i64::from(self.st.borrow().cell_count_x)).trunc::<i32>();
        if n > 0 {
            for i in 0..n.wrap::<usize>() {
                let mut cur =
                    self.tiles.borrow_mut().as_mut().and_then(|t| t.get_mut(i).and_then(std::option::Option::take));
                while let Some(ti) = cur {
                    self.release_tile_info(Some(&ti));
                    cur = ti.next.borrow_mut().take();
                }
            }
        }
        *self.tiles.borrow_mut() = None;
        self.intersection_cells.borrow_mut().tiles_cleared();
    }

    /// Releases the key and props of each intersection, then clears the map.
    pub fn clear_intersection_map(&self) {
        let mut m = self.intersections.borrow_mut();
        for (_, ia) in m.iter_mut() {
            ia.props.clear();
        }
        m.clear();
        self.intersection_cells.borrow_mut().intersections_cleared();
    }

    pub fn clear_train_junction_map(&self) {
        self.train_junctions.borrow_mut().clear();
    }

    pub fn clear_unusable_roads_map(&self) {
        self.unusable_roads.borrow_mut().clear();
    }

    pub fn shutdown(&self) -> bool {
        if !self.st.borrow().initialized {
            return true;
        }
        self.clear_network_tile_info();
        self.clear_intersection_map();
        self.clear_train_junction_map();
        self.clear_unusable_roads_map();
        if let Some(atm) = ::av_effects::dynamic_particle_effect::sl_atm() {
            atm.remove_tickable_object(Some(&self.target()), TNM_TICK_PRIORITY);
        }
        if let Some(ms2) = ms2() {
            let t = self.target();
            TNM_NOTIFICATIONS.remove(&*ms2, &t);
        }
        *self.view_utilities.borrow_mut() = None;
        drop(self.network_filter.borrow_mut().take());
        drop(self.stoplight_filter.borrow_mut().take());
        drop(self.occupant_manager.borrow_mut().take());
        self.st.borrow_mut().initialized = false;
        true
    }

    /// Sets each traffic light in group 0x5002 (property 0x4a70d491) to the state of the edge it points to, and those in group 0x5003 to the stop state.
    pub fn update_intersection_props(
        &self,
        _occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        ia: &mut IntersectionArray,
        b: bool,
    ) {
        let mut uncontrolled = false;
        for i in 0..4 {
            if ia.info[i].edge_type == 3 && ia.info[i].green == 0 {
                uncontrolled = true;
                break;
            }
        }
        // spCity->GetOccupantManager() (slot 34): the result is not used.
        let _ = Self::city().get_occupant_manager();
        for prop in &ia.props {
            let occ = prop.as_occupant().expect("cISC4PropOccupant::AsOccupant");
            let ph = occ.as_property_holder();
            let in_group = occ.is_occupant_group(0x5002);
            if in_group && ph.as_ref().expect("AsPropertyHolder").has_property(0x4a70d491) {
                let occ2 = prop.as_occupant().expect("cISC4PropOccupant::AsOccupant");
                let flipped = occ2.is_flag_set(0x80);
                let orient = prop.get_orientation();
                let mut edge = orient.trunc::<u8>();
                if !flipped {
                    edge = ((orient.cast_signed()).wrapping_add(2) % 4).trunc::<u8>();
                }
                let info = ia.info[edge as usize];
                if info.edge_type == 2 {
                    if info.green == 0 {
                        prop.set_state(2);
                    } else if !(info.time_remaining <= 0.75f32) {
                        prop.set_state(0);
                    } else {
                        prop.set_state(1);
                    }
                }
            } else {
                let occ3 = prop.as_occupant().expect("cISC4PropOccupant::AsOccupant");
                if occ3.is_occupant_group(0x5003) {
                    let state = prop.get_state();
                    if !uncontrolled {
                        if state.wrapping_sub(1) >= 2 {
                            prop.set_state(u32::from(b) + 1);
                        }
                    } else if state != 0 && state != 3 {
                        prop.set_state(if b { 0 } else { 3 });
                    }
                }
            }
        }
        ia.dirty = 0;
    }

    /// Records the type of the neighboring building and stores the trip population.
    pub fn check_cell_occupancy(&self, x: i32, z: i32, edge: u8, ti: &TileInfo) -> bool {
        if x < 0 || z < 0 || self.st.borrow().cell_count_x <= x || self.st.borrow().cell_count_z <= z {
            return false;
        }
        let lm = Self::city().get_lot_manager().expect("GetLotManager");
        let Some(lot) = lm.get_lot(x, z, false) else { return false };
        if !lot.is_in_livable_state() {
            return false;
        }
        let Some(building) = lot.get_building() else { return false };
        let prof = building.get_building_profile();
        let (wealth_bits, purpose_bits, purpose_bits2) = occupancy_tables();
        let wealth_index = (prof.wealth.cast_signed()).wrapping_sub(1);
        if (wealth_index.cast_unsigned()) <= 2 {
            ti.data.borrow_mut().wealth_mask |= wealth_bits[wealth_index.wrap::<usize>()];
        }
        let purpose_index = (prof.purpose.cast_signed()).wrapping_sub(1);
        if (purpose_index.cast_unsigned()) <= 7 {
            ti.data.borrow_mut().purpose_mask_58 |= purpose_bits[purpose_index.wrap::<usize>()];
            ti.data.borrow_mut().purpose_mask_50 |= purpose_bits2[purpose_index.wrap::<usize>()];
        }
        let (m150, m14c) = ::av_automata::automata::with_tuning_params(|t| (t.layer_masks[1], t.layer_masks[0]));
        if prof.purpose == 0
            || (ti.data.borrow().purpose_mask_58 & m150.cast_unsigned()) == 0
            || (ti.data.borrow().purpose_mask_50 & m14c.cast_unsigned()) == 0
        {
            return true;
        }
        let bds = ctx().building_development_sim();
        let wealth = lot.get_occupant_wealth();
        let dt = bds.get_developer_type(BuildingOccupant_PurposeType(prof.purpose), wealth);
        let pop = lot.get_travel_population(dt).trunc::<u16>();
        let rounded_pop = magic_round(f32::from(pop));
        ti.data.borrow_mut().a5c[edge as usize] = if rounded_pop < 65535 { rounded_pop.trunc::<u16>() } else { 65535 };
        true
    }

    /// Searches up to 3 cells outward on sides 0 (west), 2 (east) and 3 (south); side 1 is not swept.
    pub fn update_road_neighbor_info(&self, occ: &dyn NetworkOccupantInterface, ti: &TileInfo) {
        {
            let mut d = ti.data.borrow_mut();
            d.purpose_mask_50 = 0;
            d.wealth_mask = 0;
            d.purpose_mask_58 = 0;
            d.a5c = [0; 4];
        }
        let mut r = GridRect::<i32>::default();
        occ.as_occupant().expect("AsOccupant").get_bounding_city_cells(&mut r);
        if Self::city().get_lot_manager().is_none() {
            return;
        }
        let mut z = r.y1;
        if z <= r.y2 {
            let mut found = false;
            loop {
                if !found {
                    let mut x = r.x1;
                    loop {
                        let nx = x - 1;
                        found = self.check_cell_occupancy(nx, z, 0, ti);
                        if x <= r.x1 - 2 || found {
                            break;
                        }
                        x = nx;
                    }
                }
                if z >= r.y2 {
                    break;
                }
                z += 1;
                if found {
                    break;
                }
            }
            z = r.y1;
        }
        if z <= r.y2 {
            let mut found = false;
            loop {
                if !found {
                    let mut x = r.x2;
                    loop {
                        let nx = x + 1;
                        found = self.check_cell_occupancy(nx, z, 2, ti);
                        if x >= r.x2 + 2 || found {
                            break;
                        }
                        x = nx;
                    }
                }
                if z >= r.y2 {
                    break;
                }
                z += 1;
                if found {
                    break;
                }
            }
        }
        let mut x = r.x1;
        if x > r.x2 {
            return;
        }
        let mut found = false;
        loop {
            if !found {
                let mut zz = r.y2;
                loop {
                    let nz = zz + 1;
                    found = self.check_cell_occupancy(x, nz, 3, ti);
                    if zz >= r.y2 + 2 || found {
                        break;
                    }
                    zz = nz;
                }
            }
            if x >= r.x2 {
                return;
            }
            x += 1;
            if found {
                return;
            }
        }
    }

    /// Sums the occupancy of edges that have no neighbor, weighted by `(depth - 1)` divided by a tuning parameter, and follows the network through the connected edge.
    pub fn walk_neighbor_occupancy(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        edge: u8,
        depth: u8,
        acc: &RefCell<TileData>,
        acc_edge: usize,
    ) {
        let Some(occ) = occ else { return };
        let divisor = i32::from(::av_automata::automata::with_tuning_params(|t| t.byte_148));
        let mut r = GridRect::<i32>::default();
        occ.as_occupant().expect("AsOccupant").get_bounding_city_cells(&mut r);
        let Some(ti) = self.get_tile_info_at_cell_rc(r.x1, r.y1) else { return };
        let depth_steps = (i32::from(depth) - 1).to_f32_lossy();
        let weight = depth_steps / divisor.to_f32_lossy();
        for e in 0..4u8 {
            if self.get_tile_info_at_neighbor_edge_rc(Some(occ), e, false, 0).is_none() {
                // `acc` may be this very tile when the walk loops back, so both reads see the running total.
                let scaled = f32::from(ti.data.borrow().a5c[e as usize]) * weight;
                let sum = (scaled + 12582912.0f32)
                    .to_bits()
                    .wrapping_add(u32::from(acc.borrow().a5c[acc_edge]))
                    .wrapping_sub(0x4b40_0000);
                acc.borrow_mut().a5c[acc_edge] = if sum >= 65535 { 65535 } else { sum.trunc::<u16>() };
            }
        }
        if depth > 1 {
            let mut e = edge;
            loop {
                if let Some(nb) = self.get_tile_info_at_neighbor_edge_rc(Some(occ), e, false, 0) {
                    let back = (edge.wrapping_add(2)) & 3;
                    if occ.path_connection_exists(PathInfoPathType(0), back, e).trunc::<u8>() != 0 {
                        let next = nb.occupant.borrow().clone();
                        let Some(next) = next else { return };
                        self.walk_neighbor_occupancy(Some(&next), e, depth - 1, acc, acc_edge);
                        return;
                    }
                }
                e = e.wrapping_add(1) & 3;
                if e == edge {
                    break;
                }
            }
        }
    }

    /// Computes per-edge occupancy (via `walk_neighbor_occupancy`) and the edge-to-edge density matrix, applying a random factor from the tuning-parameter range [lo, hi).
    pub fn update_network_occupancy_info(&self, occ: &Rc<dyn NetworkOccupantInterface>, ti: &TileInfo) {
        let depth = ::av_automata::automata::with_tuning_params(|t| t.byte_148);
        for e in 0..4u8 {
            if let Some(nb) = self.get_tile_info_at_neighbor_edge_rc(Some(occ), e, false, 0) {
                let next = nb.occupant.borrow().clone();
                self.walk_neighbor_occupancy(next.as_ref(), e, depth, &ti.data, e as usize);
            }
        }
        ti.data.borrow_mut().trip_edge_density = [[0; 4]; 4];
        let a: [u16; 4] = ti.data.borrow().a5c;
        let total =
            u32::from(a[0]).wrapping_add(u32::from(a[1])).wrapping_add(u32::from(a[2])).wrapping_add(u32::from(a[3]));
        let (lo, hi) = ::av_automata::automata::with_tuning_params(|t| (t.floats_120[8], t.floats_120[9]));
        let mut m = ti.data.borrow().trip_edge_density;
        for i in 0..4 {
            if a[i] != 0 {
                for j in 0..4 {
                    if i != j {
                        let density = (u32::from(a[i]).wrapping_mul(u32::from(a[j])) / total).to_f32_lossy();
                        let r = self.random.borrow_mut().random_double_range_uniform(f64::from(lo), f64::from(hi));
                        let rounded = magic_round((f64::from(density) * r).to_f32_lossy());
                        m[i][j] = if rounded >= 65535 { 65535 } else { rounded.trunc::<u16>() };
                        ti.data.borrow_mut().trip_edge_density = m;
                    }
                }
            }
        }
    }

    /// Releases path info of occupants outside the view (all of them if there are no active automatons), for up to 5 ms.
    pub fn garbage_collect_path_info(&self) {
        let (w, h) = (self.st.borrow().cell_count_x, self.st.borrow().cell_count_z);
        if self.st.borrow().gc_x < 0 || self.st.borrow().gc_x >= w {
            self.st.borrow_mut().gc_x = 0;
        }
        if self.st.borrow().gc_z < 0 || self.st.borrow().gc_z >= h {
            self.st.borrow_mut().gc_z = 0;
        }
        let city = Self::city();
        let active = if city.get_vehicle_manager().expect("GetVehicleManager").is_active() {
            true
        } else {
            city.get_pedestrian_manager().expect("GetPedestrianManager").is_active()
        };
        let mut timer = Timer::new(4);
        timer.start();
        while self.st.borrow().gc_x < w {
            let x = self.st.borrow().gc_x;
            let z = self.st.borrow().gc_z;
            if z >= h {
                break;
            }
            if !active
                || x < self.st.borrow().visible_x1
                || z < self.st.borrow().visible_z1
                || x > self.st.borrow().visible_x2
                || z > self.st.borrow().visible_z2
            {
                let mut cur = self.get_tile_info_at_cell_rc(x, z);
                while let Some(ti) = cur {
                    let occ = ti.occupant.borrow().clone();
                    if let Some(occ) = occ
                        && !occ.has_network_flag(0x80000)
                    {
                        occ.release_path_info();
                    }
                    cur = ti.next.borrow().clone();
                }
            }
            {
                let mut st = self.st.borrow_mut();
                st.gc_x = st.gc_x + 1;
            }
            if self.st.borrow().gc_x >= w {
                self.st.borrow_mut().gc_x = 0;
                {
                    let mut st = self.st.borrow_mut();
                    st.gc_z = st.gc_z + 1;
                }
            }
            // Elapsed time in milliseconds.
            let elapsed = timer.get_elapsed_time().to_f32_lossy();
            if elapsed >= 5.0f32 {
                break;
            }
        }
        timer.stop();
    }

    /// Animation tick; the tick count argument is unused.
    // The two branches test different managers (each lookup may panic), so the conditions cannot be merged.
    #[allow(clippy::if_same_then_else)]
    pub fn do_animation_tick(&self, _ticks: u32, dt: f32) {
        let city = Self::city();
        if city.get_vehicle_manager().expect("GetVehicleManager").is_active() {
            self.tick_intersections_impl(dt);
        } else if city.get_pedestrian_manager().expect("GetPedestrianManager").is_active() {
            self.tick_intersections_impl(dt);
        }
        if self.st.borrow().view_dirty {
            self.st.borrow_mut().view_dirty = false;
            let mut x = self.st.borrow().visible_x1;
            if x <= self.st.borrow().visible_x2 {
                loop {
                    let mut z = self.st.borrow().visible_z1;
                    if z <= self.st.borrow().visible_z2 {
                        loop {
                            let mut cur = self.get_tile_info_at_cell_rc(x, z);
                            while let Some(ti) = cur {
                                let occ = ti.occupant.borrow().clone();
                                if let Some(occ) = occ {
                                    self.update_road_neighbor_info(&*occ, &ti);
                                    self.update_network_occupancy_info(&occ, &ti);
                                }
                                cur = ti.next.borrow().clone();
                            }
                            let more = z < self.st.borrow().visible_z2;
                            z += 1;
                            if !more {
                                break;
                            }
                        }
                    }
                    let more = x < self.st.borrow().visible_x2;
                    x += 1;
                    if !more {
                        break;
                    }
                }
            }
        }
        let gc_timer = dt + self.st.borrow().gc_timer_ms;
        self.st.borrow_mut().gc_timer_ms = gc_timer;
        if !(gc_timer >= 1000.0f32) {
            return;
        }
        self.st.borrow_mut().gc_timer_ms = 0.0;
        self.garbage_collect_path_info();
    }

    /// `edge_index` identifies the `IntersectionInfo` in `ia`; the caller always passes `edge`.
    pub fn initialize_intersection_edge(
        &self,
        occ: &dyn NetworkOccupantInterface,
        other: Option<&Rc<dyn NetworkOccupantInterface>>,
        ia: &mut IntersectionArray,
        edge_index: usize,
        edge: u8,
    ) {
        let d = i32::from(edge);
        let no_link = if occ.connects_to_neighbor(d, NetworkManager_eNetworkType(0)) {
            false
        } else if !occ.connects_to_neighbor(d, NetworkManager_eNetworkType(3))
            && !occ.connects_to_neighbor(d, NetworkManager_eNetworkType(1))
            && !occ.connects_to_neighbor(d, NetworkManager_eNetworkType(7))
            && !occ.connects_to_neighbor(d, NetworkManager_eNetworkType(8))
        {
            !occ.connects_to_neighbor(d, NetworkManager_eNetworkType(6))
        } else {
            false
        };
        let automata_empty = ia.automata.is_empty();
        let info = &mut ia.info[edge_index];
        info.edge_type = 0;
        info.green = 1;
        info.yellow = 0;
        let pi = occ.get_path_info().expect("GetPathInfo");
        let stops = pi.get_stop_point_count(PathInfoPathType(0), edge, 255, 255);
        if no_link || stops == 0 {
            return;
        }
        let tp = ::av_automata::automata::with_tuning_params(|t| {
            (t.floats_120[1], t.floats_120[2], t.floats_120[3], t.floats_120[4])
        });
        if !occ.is_of_type(NetworkManager_eNetworkType(1)) && !occ.is_of_type(NetworkManager_eNetworkType(8)) {
            if other.is_some_and(|o| o.is_of_type(NetworkManager_eNetworkType(3))) {
                info.edge_type = 1;
                info.red_time = tp.0;
                info.green_time = tp.1;
            } else {
                info.edge_type = 2;
                if occ.is_of_type(NetworkManager_eNetworkType(3)) {
                    info.red_time = tp.1;
                } else if occ.is_of_type(NetworkManager_eNetworkType(0)) {
                    info.red_time = tp.2;
                } else if occ.is_of_type(NetworkManager_eNetworkType(6)) {
                    info.red_time = tp.3;
                }
                match other {
                    Some(o) if !o.is_of_type(NetworkManager_eNetworkType(0)) => {
                        if o.is_of_type(NetworkManager_eNetworkType(6)) {
                            info.green_time = tp.3;
                        }
                    }
                    _ => info.green_time = tp.2,
                }
            }
        } else {
            info.edge_type = 3;
            info.red_time = 0.0;
            info.green_time = 0.0;
        }
        if info.edge_type == 3 {
            info.green = u8::from(automata_empty);
            info.time_remaining = 0.0;
            return;
        }
        let edge_flags = edge | 2;
        if info.edge_type == 1 {
            info.green = 0;
            info.time_remaining = info.red_time;
            return;
        }
        let (cycle, phase, base) = if occ.is_of_type(NetworkManager_eNetworkType(0)) {
            (self.st.borrow().street_cycle_time, self.st.borrow().street_phase, tp.2)
        } else {
            if !occ.is_of_type(NetworkManager_eNetworkType(6)) {
                return;
            }
            (self.st.borrow().avenue_cycle_time, self.st.borrow().avenue_phase, tp.3)
        };
        info.green = u8::from((phase != 0) ^ (edge_flags == 3) ^ true);
        info.time_remaining = base - cycle;
    }

    /// Initializes the intersection for the occupant, within the given intersection array.
    pub fn initialize_intersection(&self, occ: &Rc<dyn NetworkOccupantInterface>, ia: &mut IntersectionArray) {
        if occ.get_path_info().is_none() {
            return;
        }
        ia.byte_50 = 0;
        ia.dirty = 1;
        for e in 0..4u8 {
            let other = self
                .get_tile_info_at_neighbor_edge_rc(Some(occ), e, false, 0)
                .and_then(|t| t.occupant.borrow().clone());
            self.initialize_intersection_edge(&**occ, other.as_ref(), ia, e as usize, e);
        }
        self.update_intersection_props(None, ia, true);
        self.st.borrow_mut().intersection_initialized = true;
    }

    fn init_cell_intersections(&self, mut cur: Option<Rc<TileInfo>>) {
        while let Some(ti) = cur {
            let occ = ti.occupant.borrow().clone();
            if let Some(occ) = occ {
                let mut m = self.intersections.borrow_mut();
                if let Some(ia) = m.get_mut(&ByAddress(occ.clone())) {
                    self.initialize_intersection(&occ, ia);
                }
            }
            cur = ti.next.borrow().clone();
        }
    }

    /// Stores the new visible rectangle (with 5 cells of margin) and initializes intersections on the cells that came into view.
    pub fn handle_view_changed(&self) -> bool {
        let (ox1, oz1, ox2, oz2) = (
            self.st.borrow().visible_x1,
            self.st.borrow().visible_z1,
            self.st.borrow().visible_x2,
            self.st.borrow().visible_z2,
        );
        let vu = self.view_utilities.borrow().clone().expect("SL::spViewUtilities");
        // The visible ground rectangle (x1, z1, x2, z2).
        let [g0, g1, g2, g3] = with_vu(&vu, |v| {
            [
                v.visible_terrain_metrics[4],
                v.visible_terrain_metrics[5],
                v.visible_terrain_max_x,
                v.visible_terrain_max_z,
            ]
        });
        let city = Self::city();
        let (mut cx, mut cz) = (0i32, 0i32);
        city.position_to_cell(g0, g1, &mut cx, &mut cz);
        self.st.borrow_mut().visible_x1 = cx;
        self.st.borrow_mut().visible_z1 = cz;
        city.position_to_cell(g2, g3, &mut cx, &mut cz);
        let (x2, z2) = (cx, cz);
        let wm = self.st.borrow().cell_count_x - 1;
        let nx1 = if self.st.borrow().visible_x1 < 5 { 0 } else { (self.st.borrow().visible_x1 - 5).min(wm) };
        let nx2 = if x2 < -5 {
            0
        } else if x2 + 5 < wm {
            x2 + 5
        } else {
            wm
        };
        let hm = self.st.borrow().cell_count_z - 1;
        let nz1 = if self.st.borrow().visible_z1 < 5 { 0 } else { (self.st.borrow().visible_z1 - 5).min(hm) };
        let nz2 = if z2 < -5 {
            0
        } else if z2 + 5 < hm {
            z2 + 5
        } else {
            hm
        };
        self.st.borrow_mut().visible_x1 = nx1;
        self.st.borrow_mut().visible_x2 = nx2;
        self.st.borrow_mut().visible_z1 = nz1;
        self.st.borrow_mut().visible_z2 = nz2;
        let mut z = nz1;
        if z > nz2 {
            return true;
        }
        let mut x1 = nx1;
        loop {
            let mut x = x1;
            if x <= self.st.borrow().visible_x2 {
                loop {
                    if x < ox1 || z > oz2 || x > ox2 || z < oz1 {
                        self.init_cell_intersections(self.get_tile_info_at_cell_rc(x, z));
                    }
                    let more = x < self.st.borrow().visible_x2;
                    x += 1;
                    if !more {
                        break;
                    }
                }
            }
            if z >= self.st.borrow().visible_z2 {
                return true;
            }
            z += 1;
            x1 = self.st.borrow().visible_x1;
        }
    }

    /// Stores the occupant (adding a reference) in the list for the cell keyed by `z | x << 16`.
    pub fn handle_insert_network_occupant(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        let Some(occ) = occ else { return true };
        let mut r = GridRect::<i32>::default();
        occ.as_occupant().expect("AsOccupant").get_bounding_city_cells(&mut r);
        let key = (r.y1 | r.x1 << 16).cast_unsigned();
        let mut m = self.unusable_roads.borrow_mut();
        if !m.contains(&key) && !m.insert(key, Vec::new()) {
            return false;
        }
        let v = m.get_mut(&key).expect("inserido");
        if v.iter().any(|o| same_object(o, occ)) {
            return true;
        }
        v.push(occ.clone());
        true
    }

    pub fn remove_unusable_network_occupant(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        rect: Option<&GridRect<i32>>,
    ) {
        let Some(occ) = occ else { return };
        let key = match rect {
            None => {
                let mut r = GridRect::<i32>::default();
                occ.as_occupant().expect("AsOccupant").get_bounding_city_cells(&mut r);
                (r.y1 | r.x1 << 16).cast_unsigned()
            }
            Some(r) => (r.y1 | r.x1 << 16).cast_unsigned(),
        };
        let mut m = self.unusable_roads.borrow_mut();
        let Some(v) = m.get_mut(&key) else { return };
        let Some(pos) = v.iter().position(|o| same_object(o, occ)) else { return };
        drop(v.remove(pos));
        if v.is_empty() {
            m.remove(&key);
        }
    }

    /// Creates the intersection (intersection path of type 1 or 3) and reinitializes neighboring intersections using the edge deltas and safe tile lookup.
    pub fn add_intersection(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>) {
        let Some(occ) = occ else { return };
        if let Some(pi) = occ.get_path_info()
            && (pi.is_intersection(PathInfoPathType(1)) || pi.is_intersection(PathInfoPathType(3)))
        {
            if self.insert_intersection(occ) {
                let mut m = self.intersections.borrow_mut();
                let ia = m.get_mut(&ByAddress(occ.clone())).expect("inserida");
                self.initialize_intersection(occ, ia);
            }
        }
        let mut r = GridRect::<i32>::default();
        occ.as_occupant().expect("AsOccupant").get_bounding_city_cells(&mut r);
        for d in edge_deltas() {
            let cur = self
                .safe_get_tile_info_at_cell_rc(r.x1.wrapping_add(i32::from(d.0)), r.y1.wrapping_add(i32::from(d.1)));
            self.init_cell_intersections(cur);
        }
    }

    pub fn do_message2(&self, msg: &MessageRef) -> bool {
        let t = msg.get_type();
        match t {
            <av_iface::msg::OccupantInserted as av_iface::msg::MessageId>::ID
            | <av_iface::msg::OccupantRemoved as av_iface::msg::MessageId>::ID => {
                let Some(occ) = msg_occupant(msg) else { return true };
                let nf = self.network_filter.borrow().clone().expect("+0xaa0");
                if !nf.is_occupant_included(Some(&occ)) {
                    if t == <av_iface::msg::OccupantInserted as av_iface::msg::MessageId>::ID {
                        let sf = self.stoplight_filter.borrow().clone().expect("+0xaa8");
                        if !sf.is_occupant_included(Some(&occ)) {
                            return true;
                        }
                        let p = occupant_position(&*occ);
                        let (mut x, mut z) = (0i32, 0i32);
                        Self::city().position_to_cell(p[0], p[2], &mut x, &mut z);
                        let Some(net) = self.find_network_occupant_at_cell(x, z) else { return true };
                        let mut m = self.intersections.borrow_mut();
                        if let Some(ia) = m.get_mut(&ByAddress(net)) {
                            self.update_intersection_props(None, ia, true);
                        }
                        return true;
                    }
                    if occ.get_type() != 0xc7cc75f1 || !occ.is_occupant_group(0x4005) {
                        return true;
                    }
                    let mut m = self.intersections.borrow_mut();
                    for (_, ia) in m.iter_mut() {
                        let mut i = 0;
                        while i < ia.automata.len() {
                            let hit = ia.automata[i].as_occupant().is_some_and(|o| same_object(&o, &occ));
                            if hit {
                                drop(ia.automata.remove(i));
                                if ia.automata.is_empty() {
                                    ia.dirty = 1;
                                }
                            } else {
                                i += 1;
                            }
                        }
                    }
                    return true;
                }
                let Some(net) = occ.as_network_occupant() else {
                    return true;
                };
                if t == <av_iface::msg::OccupantInserted as av_iface::msg::MessageId>::ID {
                    if net.is_of_type(NetworkManager_eNetworkType(7)) {
                        self.handle_network_occupant_usable(Some(&net), true);
                    } else if net.as_tunnel_occupant().is_none() {
                        self.handle_insert_network_occupant(Some(&net));
                    } else {
                        self.handle_network_occupant_usable(Some(&net), true);
                    }
                } else {
                    self.handle_remove_network_occupant(Some(&net));
                }
                true
            }
            <msg::NetworkOccupantChanged as framework::message2::MessageId>::ID => {
                // The message's unknown pointer is used directly as the network occupant, with no interface lookup; network occupants post the same object (IID `0xa821ef94`).
                // The data is read from offset 0x48.
                let m = framework::message2::receive::<msg::NetworkOccupantChanged>(&**msg).expect("type checked");
                let Some(net) = m.occupant else { return true };
                if !m.flag_set {
                    return true;
                }
                let nf = self.network_filter.borrow().clone().expect("+0xaa0");
                if !nf.is_occupant_included(net.as_occupant().as_ref()) {
                    return true;
                }
                self.handle_network_occupant_usable(Some(&net), true);
                true
            }
            <av_iface::msg::AnimationTick as av_iface::msg::MessageId>::ID => {
                let ticks = msg.get_data(2).trunc::<u32>();
                let dt = f32::from_bits(msg.get_data(3).trunc::<u32>());
                self.do_animation_tick(ticks, dt);
                true
            }
            <av_iface::msg::ViewDirty as av_iface::msg::MessageId>::ID => {
                self.st.borrow_mut().view_dirty = true;
                true
            }
            <av_iface::msg::ScrollBegin as av_iface::msg::MessageId>::ID => {
                self.st.borrow_mut().scrolling = true;
                true
            }
            <av_iface::msg::ScrollEnd as av_iface::msg::MessageId>::ID => {
                self.st.borrow_mut().scrolling = false;
                self.handle_view_changed()
            }
            <av_iface::msg::CityPostInit as av_iface::msg::MessageId>::ID => {
                self.handle_post_city_init();
                true
            }
            <av_iface::msg::ViewRotated as av_iface::msg::MessageId>::ID => {
                if self.st.borrow().scrolling {
                    return true;
                }
                // Uses the global view utilities rather than the copy stored on the struct.
                let vu = ctx().view_utilities();
                // The camera target; the zoom.
                let (target, zoom) = with_vu(&vu, |v| ([v.camera_x, v.camera_y, v.camera_z], v.zoom));
                let d = ::av_lib::geometry_utilities::GeometryUtilities::length_of_line_squared(
                    &self.st.borrow().last_camera_target,
                    &target,
                );
                if d > scroll_granularity_squared(zoom) {
                    self.st.borrow_mut().last_camera_target = target;
                    return self.handle_view_changed();
                }
                true
            }
            <av_iface::msg::ViewChanged as av_iface::msg::MessageId>::ID => self.handle_view_changed(),
            _ => true,
        }
    }
}

/// Network flags used when looking up the occupant for road altitude.
const ROAD_ALTITUDE_NETWORK_FLAGS: u32 = 0x1f4f;
/// `GetRoadAltitude`: with one of these flags (772) the height comes from `SnapPointToAnyPath`.
const ROAD_ALTITUDE_SNAP_FLAGS: u32 = 0x304;

use framework::x86::cvttss2si as cvtt;

/// Rounds `v` down to an integer using the float-bit trick: adds -0.5 and 12582912.0, takes the bits, and subtracts 0x4b400000.
/// When `v` is exactly that value, the neighbor above is used.
fn magic_floor(v: f32) -> i32 {
    let b = ((v + -0.5f32) + 12582912.0f32).to_bits().cast_signed();
    let lo = b.wrapping_sub(0x4b40_0000);
    let hi = b.wrapping_sub(0x4b3f_ffff);
    if v == hi.to_f32_lossy() { hi } else { lo }
}

/// The TrafficAutomaton* as its AutomatonInterface (the `TrafficAutomatonOps` trait of av_iface gives
/// `as_automaton`; the inherent methods already receive the `Rc<dyn AutomatonInterface>`).
fn automaton_of(a: Option<&Rc<dyn AutomatonInterface>>) -> Option<Rc<dyn AutomatonInterface>> {
    a.cloned()
}

/// The `TileInfo`'s occupant has any of the flags (`HasAnyNetworkFlag`, slot 9).
fn tile_has_flags(ti: Option<&Rc<TileInfo>>, flags: u32) -> bool {
    ti.and_then(|t| t.occupant.borrow().clone()).is_some_and(|o| o.has_any_network_flag(flags))
}

impl TrafficNetworkMap {
    /// Like `get_tile_info_at_cell`, but returns nothing outside the city.
    pub fn safe_get_tile_info_at_cell_rc(&self, x: i32, z: i32) -> Option<Rc<TileInfo>> {
        if x < 0 || z < 0 || self.st.borrow().cell_count_x <= x || self.st.borrow().cell_count_z <= z {
            return None;
        }
        self.get_tile_info_at_cell_rc(x, z)
    }

    /// Returns the occupant of the cell's first `TileInfo`.
    pub fn find_network_occupant_at_cell(&self, x: i32, z: i32) -> Option<Rc<dyn NetworkOccupantInterface>> {
        let ti = self.safe_get_tile_info_at_cell_rc(x, z)?;

        ti.occupant.borrow().clone()
    }

    /// Returns the occupant found via `find_network_tile`.
    pub fn find_network_occupant_at(
        &self,
        x: i32,
        z: i32,
        fx: f32,
        fz: f32,
    ) -> Option<Rc<dyn NetworkOccupantInterface>> {
        let ti = self.find_network_tile_rc(x, z, fx, fz)?;

        ti.occupant.borrow().clone()
    }

    /// Returns the occupant's `TileInfo` in the cell it occupies.
    pub fn get_tile_info_by_network(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>) -> Option<Rc<TileInfo>> {
        let occ = occ.expect("GetTileInfoByNetwork: the original does not test null");
        let (mut x, mut z) = (0u32, 0u32);
        occ.get_occupied_cell(&mut x, &mut z);
        let mut cur = self.safe_get_tile_info_at_cell_rc(x.cast_signed(), z.cast_signed());
        while let Some(ti) = cur {
            if ti.occupant.borrow().as_ref().is_some_and(|o| same_object(o, occ)) {
                return Some(ti);
            }
            cur = ti.next.borrow().clone();
        }
        None
    }

    /// Without a `TileInfo` in the neighboring cell, a tunnel looks at the other mouth if it is on the edge's side.
    pub fn get_tile_info_at_neighbor_edge_rc(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        edge: u8,
        b: bool,
        path_type: u32,
    ) -> Option<Rc<TileInfo>> {
        let occ = occ?;
        let (mut ux, mut uz) = (0u32, 0u32);
        occ.get_occupied_cell(&mut ux, &mut uz);
        let (x, z) = (ux.cast_signed(), uz.cast_signed());
        let d = edge_delta(edge);
        let mut ti = self.safe_get_tile_info_at_cell_rc(x.wrapping_add(i32::from(d.0)), z.wrapping_add(i32::from(d.1)));
        if ti.is_none() {
            let tunnel = occ.as_tunnel_occupant();
            if let Some(tunnel) = tunnel
                && let Some(other) = tunnel.get_other_end_occupant()
            {
                let (mut uox, mut uoz) = (0u32, 0u32);
                other.get_occupied_cell(&mut uox, &mut uoz);
                let (ox, oz) = (uox.cast_signed(), uoz.cast_signed());
                let take = match edge {
                    0 => ox < x,
                    2 => ox > x,
                    3 => oz > z,
                    1 => oz < z,
                    _ => false,
                };
                if take {
                    ti = self.safe_get_tile_info_at_cell_rc(ox, oz);
                }
            }
            // Release of the QI: the drop of `tunnel`.
        }
        if !b {
            if path_type == 0 {
                return ti;
            }
            let mut cur = ti;
            while let Some(t) = cur {
                let o = t.occupant.borrow().clone().expect("TileInfo without occupant");
                if o.is_usable() && o.path_connection_exists(PathInfoPathType(path_type), 255, 255) != 0 {
                    return Some(t);
                }
                cur = t.next.borrow().clone();
            }
            return None;
        }
        let mut cur = ti;
        while let Some(t) = cur {
            let o = t.occupant.borrow().clone().expect("TileInfo without occupant");
            if o.is_usable()
                && occ.path_connection_exists(PathInfoPathType(0), 255, edge) != 0
                && o.path_connection_exists(PathInfoPathType(path_type), edge, 255) != 0
            {
                return Some(t);
            }
            cur = t.next.borrow().clone();
        }
        None
    }

    pub fn connection_exists_2(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        from: u8,
        to: u8,
        pt: PathInfoPathType,
    ) -> bool {
        let Some(occ) = occ else { return false };
        occ.path_connection_exists(pt, from, to) != 0
    }

    /// Checks whether any occupant of the cell links the two edges.
    pub fn connection_exists(&self, x: i32, z: i32, from: u8, to: u8, pt: PathInfoPathType) -> bool {
        let mut cur = self.safe_get_tile_info_at_cell_rc(x, z);
        while let Some(ti) = cur {
            let occ = ti.occupant.borrow().clone();
            if self.connection_exists_2(occ.as_ref(), from, to, pt) {
                return true;
            }
            cur = ti.next.borrow().clone();
        }
        false
    }

    /// Outside the city it returns 0.0. If the path info's `SnapPointToAnyPath` is not -1, it returns the y of the snapped point. Otherwise it returns the terrain height or the occupant's height.
    pub fn get_road_altitude(&self, x: f32, z: f32) -> f32 {
        let city = Self::city();
        if !city.location_is_in_bounds(x, z) {
            return 0.0;
        }
        let cx = magic_floor(x * 0.0625f32);
        let cz = magic_floor(0.0625f32 * z);
        let terrain_altitude = |x: f32, z: f32| city.get_terrain().expect("GetTerrain").get_altitude(x, z);
        let Some(occ) = self.find_network_occupant_of_type(cx, cz, ROAD_ALTITUDE_NETWORK_FLAGS, true) else {
            return terrain_altitude(x, z);
        };
        if !occ.has_any_network_flag(ROAD_ALTITUDE_SNAP_FLAGS) {
            return occ.get_altitude(x, z);
        }
        let mut p = [0f32; 3];
        occ.as_occupant().expect("AsOccupant").get_position(&mut p);
        let mut v = Vector3 { x, y: p[1], z };
        if let Some(pi) = occ.get_path_info()
            && pi.snap_point_to_any_path(&mut v, PathInfoPathType(0), None) != -1
        {
            return v.y;
        }
        terrain_altitude(x, z)
    }

    /// Moves the point onto the network. If its cell already has network with the flags, it stays where it is. Otherwise it moves to the nearest of the 5x5 surrounding cells that has such network, at street height.
    // `p.y - p.y` is deliberate: it is NaN for a non-finite `y`, like the original's subtraction.
    #[allow(clippy::eq_op)]
    pub fn constrain_point_to_network_tile(&self, p: &mut Vector3, flags: u32) -> bool {
        let cx = cvtt(p.x * 0.0625f32);
        let cz = cvtt(0.0625f32 * p.z);
        if tile_has_flags(self.safe_get_tile_info_at_cell_rc(cx, cz).as_ref(), flags) {
            return true;
        }
        let (mut best_x, mut best_z, mut best) = (0f32, 0f32, f32::MAX);
        let mut found = false;
        let x0 = cx.wrapping_shl(4).wrapping_sub(16);
        let mut z = cz.wrapping_sub(2);
        loop {
            let z16 = z.wrapping_shl(4);
            let tile_z_min = z16.to_f32_lossy();
            let tile_z_max = z16.wrapping_add(16).to_f32_lossy();
            let mut x = cx.wrapping_sub(3);
            let mut tile_x_min = x0;
            loop {
                x = x.wrapping_add(1);
                if tile_has_flags(self.safe_get_tile_info_at_cell_rc(x, z).as_ref(), flags) {
                    let orig_x = p.x;
                    let clamp_lo = tile_x_min.wrapping_sub(16).to_f32_lossy();
                    let clamp_hi = tile_x_min.to_f32_lossy();
                    let px = if orig_x < clamp_lo {
                        clamp_lo
                    } else if clamp_hi < orig_x {
                        clamp_hi
                    } else {
                        orig_x
                    };
                    let pz = if p.z < tile_z_min {
                        tile_z_min
                    } else if tile_z_max < p.z {
                        tile_z_max
                    } else {
                        p.z
                    };
                    let dx = orig_x - px;
                    let dz = p.z - pz;
                    let dy = p.y - p.y;
                    let dist = (dz * dz + (dx * dx + dy * dy)).sqrt();
                    if best > dist {
                        best_x = px;
                        best_z = pz;
                        best = dist;
                        found = true;
                    }
                }
                tile_x_min = tile_x_min.wrapping_add(16);
                if x >= cx.wrapping_add(2) {
                    break;
                }
            }
            let more = z < cz.wrapping_add(2);
            z = z.wrapping_add(1);
            if !more {
                break;
            }
        }
        if !found {
            return false;
        }
        p.x = best_x;
        p.z = best_z;
        p.y = self.get_road_altitude(best_x, best_z);
        true
    }

    /// Moves `to` to where the segment from `from` leaves the cell of `from`, checking up to two crossings (x before z), if there is network there. Otherwise it clamps `to` to the cell of `from`. The crossing formulas (sign * distance, without the slope) have not been checked against a reference.
    pub fn constrain_vector_to_network_tile(&self, from: &Vector3, to: &mut Vector3, flags: u32) -> bool {
        let cx = cvtt(to.x * 0.0625f32);
        let cz = cvtt(to.z * 0.0625f32);
        if tile_has_flags(self.safe_get_tile_info_at_cell_rc(cx, cz).as_ref(), flags) {
            return true;
        }
        let to_x = to.x;
        let from_x = from.x;
        let dx = to_x - from_x;
        let (ty, tz) = (to.y, to.z);
        let dy = ty - from.y;
        let dz = tz - from.z;
        let len = (dz * dz + (dx * dx + dy * dy)).sqrt();
        if !(len > 1e-5f32) {
            return self.constrain_point_to_network_tile(to, flags);
        }
        let from_tile_x = cvtt(from_x * 0.0625f32).wrapping_shl(4);
        let from_tile_z = cvtt(from.z * 0.0625f32).wrapping_shl(4);
        let tile_x_min = from_tile_x.to_f32_lossy();
        let tile_x_max = from_tile_x.wrapping_add(16).to_f32_lossy();
        let tile_z_min = from_tile_z.to_f32_lossy();
        let tile_z_max = from_tile_z.wrapping_add(16).to_f32_lossy();
        let sign_x = if dx < 0.0f32 { -1.0f32 } else { 1.0f32 };
        let sign_z = if dz < 0.0f32 { -1.0f32 } else { 1.0f32 };
        let mut pts = [Vector3::default(); 3];
        let n: usize = if tile_x_min > to_x {
            pts[0] = Vector3 { x: tile_x_min, y: ty, z: sign_z * (tile_x_min - to_x) + tz };
            1
        } else if to_x >= tile_x_max {
            pts[0] = Vector3 { x: -0.01f32 + tile_x_max, y: ty, z: sign_z * (to_x - tile_x_max) + tz };
            1
        } else {
            0
        };
        let count = if tile_z_min > tz {
            pts[n] = Vector3 { x: sign_x * (tile_z_min - tz) + to_x, y: ty, z: tile_z_min };
            n + 1
        } else if tz >= tile_z_max {
            pts[n] = Vector3 { x: sign_x * (tz - tile_z_max) + to_x, y: ty, z: -0.01f32 + tile_z_max };
            n + 1
        } else {
            if n == 0 {
                // With no crossing, the result is that of constraining `to` as a point.
                return self.constrain_point_to_network_tile(to, flags);
            }
            1
        };
        for pt in pts.iter().take(count) {
            let ti = self.safe_get_tile_info_at_cell_rc(cvtt(pt.x * 0.0625f32), cvtt(pt.z * 0.0625f32));
            if tile_has_flags(ti.as_ref(), flags) {
                to.x = pt.x;
                to.y = pt.y;
                to.z = pt.z;
                to.y = self.get_road_altitude(to.x, pt.z);
                return true;
            }
        }
        let x_hi = tile_x_max + -0.01f32;
        let x = to.x;
        to.x = if x < tile_x_min {
            tile_x_min
        } else if x_hi < x {
            x_hi
        } else {
            x
        };
        let clamp_x = tile_z_max + -0.01f32;
        let z = to.z;
        let nz = if z < tile_z_min {
            tile_z_min
        } else if clamp_x < z {
            clamp_x
        } else {
            z
        };
        to.z = nz;
        to.y = self.get_road_altitude(to.x, nz);
        false
    }

    /// Redoes the occupant's entry with the junction keys of each edge (path type 3, otherwise 7). Without any key there is no entry.
    pub fn add_train_junction(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>) {
        let Some(occ) = occ else { return };
        let Some(pi) = occ.get_path_info() else { return };
        let key = ByAddress(occ.clone());
        {
            let mut m = self.train_junctions.borrow_mut();
            if m.contains(&key) {
                // __erase_unique + Release of the key: the drop.
                m.remove(&key);
            }
        }
        let mut arr = TrainJunctionArray::default();
        let mut none = true;
        for e in 0..4u8 {
            let edge = &mut arr.edges[e as usize];
            if pi.get_junction_keys(PathInfoPathType(3), e, &mut edge.keys)
                || pi.get_junction_keys(PathInfoPathType(7), e, &mut edge.keys)
            {
                edge.index = 0;
                none = false;
            }
        }
        if !none {
            // The TrainJunctionArray copy goes into the node; the key's AddRef only when it was inserted.
            self.train_junctions.borrow_mut().insert(key, arr);
        }
    }

    /// Adds a new `TileInfo` (taking a reference) at the front of each cell's chain for the occupant. When `usable` is set, it leaves the unusable list. If the network filter accepts it, the intersection and train junction are handled.
    pub fn handle_network_occupant_usable(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, usable: bool) -> bool {
        let Some(occ) = occ else { return true };
        let mut r = GridRect::<i32>::default();
        occ.as_occupant().expect("AsOccupant").get_bounding_city_cells(&mut r);
        let mut x = r.x1;
        if x <= r.x2 {
            loop {
                let mut z = r.y1;
                if z <= r.y2 {
                    loop {
                        self.push_tile(self.tile_index(x, z), occ);
                        let more = z < r.y2;
                        z += 1;
                        if !more {
                            break;
                        }
                    }
                }
                let more = x < r.x2;
                x += 1;
                if !more {
                    break;
                }
            }
        }
        if usable {
            self.remove_unusable_network_occupant(Some(occ), Some(&r));
        }
        let nf = self.network_filter.borrow().clone().expect("+0xaa0");
        if nf.is_occupant_included(occ.as_occupant().as_ref()) {
            self.add_intersection(Some(occ));
            self.add_train_junction(Some(occ));
        }
        true
    }

    /// Adds a new tile of `occ` at the front of the chain of cell `idx`.
    fn push_tile(&self, idx: usize, occ: &Rc<dyn NetworkOccupantInterface>) {
        let mut tiles = self.tiles.borrow_mut();
        let slot = &mut tiles.as_mut().expect("+0x28")[idx];
        let ti = TileInfo {
            occupant: RefCell::new(Some(occ.clone())),
            next: RefCell::new(slot.take()),
            ..TileInfo::default()
        };
        *slot = Some(Rc::new(ti));
        drop(tiles);
        self.note_tile_added(occ, idx);
    }

    /// Records a tile of `occ` newly linked into cell `idx` in the intersection cells.
    fn note_tile_added(&self, occ: &Rc<dyn NetworkOccupantInterface>, idx: usize) {
        let is_intersection = self.intersections.borrow().get(&ByAddress(occ.clone())).is_some();
        self.intersection_cells.borrow_mut().tile_added(occupant_address(occ), idx, is_intersection);
    }

    /// Adds `occ` to the intersection map with an empty array; false when it already is there.
    fn insert_intersection(&self, occ: &Rc<dyn NetworkOccupantInterface>) -> bool {
        let inserted = self.intersections.borrow_mut().insert(ByAddress(occ.clone()), IntersectionArray::default());
        if inserted {
            self.intersection_cells.borrow_mut().intersection_added(occupant_address(occ));
        }
        inserted
    }

    /// Releases the key, the props and the automatons, and erases the node.
    pub fn remove_intersection(&self, occ: &Rc<dyn NetworkOccupantInterface>) {
        let removed = self.intersections.borrow_mut().remove(&ByAddress(occ.clone()));
        if removed.is_some() {
            self.intersection_cells.borrow_mut().intersection_removed(occupant_address(occ));
        }
        drop(removed);
    }

    pub fn remove_train_junction(&self, occ: &Rc<dyn NetworkOccupantInterface>) {
        let removed = self.train_junctions.borrow_mut().remove(&ByAddress(occ.clone()));
        drop(removed);
    }

    /// Removes the occupant from the intersections, the junctions, the `TileInfo` chains of its cells (releasing each tile info), and the unusable list.
    pub fn handle_remove_network_occupant(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        let occ = occ.expect("HandleRemoveNetworkOccupant: the original does not test null");
        self.remove_intersection(occ);
        self.remove_train_junction(occ);
        let mut r = GridRect::<i32>::default();
        occ.as_occupant().expect("AsOccupant").get_bounding_city_cells(&mut r);
        let mut x = r.x1;
        if x <= r.x2 {
            loop {
                let mut z = r.y1;
                if z <= r.y2 {
                    loop {
                        let idx = self.tile_index(x, z);
                        self.unlink_occupant_tiles(idx, occ);
                        let more = z < r.y2;
                        z += 1;
                        if !more {
                            break;
                        }
                    }
                }
                let more = x < r.x2;
                x += 1;
                if !more {
                    break;
                }
            }
        }
        self.remove_unusable_network_occupant(Some(occ), Some(&r));
        true
    }

    /// Unlinks every `TileInfo` of the occupant from the chain of cell `idx`.
    fn unlink_occupant_tiles(&self, idx: usize, occ: &Rc<dyn NetworkOccupantInterface>) {
        let head = self.tiles.borrow().as_ref().expect("+0x28")[idx].clone();
        let mut prev: Option<Rc<TileInfo>> = None;
        let mut cur = head;
        let mut unlinked = 0;
        while let Some(ti) = cur {
            let next = ti.next.borrow().clone();
            let mine = ti.occupant.borrow().as_ref().is_some_and(|o| same_object(o, occ));
            if mine {
                match &prev {
                    None => self.tiles.borrow_mut().as_mut().expect("+0x28")[idx] = next.clone(),
                    Some(p) => *p.next.borrow_mut() = next.clone(),
                }
                self.release_tile_info(Some(&ti));
                *ti.next.borrow_mut() = None;
                unlinked += 1;
            } else {
                prev = Some(ti);
            }
            cur = next;
        }
        if unlinked != 0 {
            let is_intersection = self.intersections.borrow().get(&ByAddress(occ.clone())).is_some();
            self.intersection_cells.borrow_mut().tiles_removed(occupant_address(occ), idx, unlinked, is_intersection);
        }
    }

    /// The props of the intersection's cell that pass the traffic-light filter and support the interface with ID 0xe9793a65.
    pub fn init_intersection_props(&self, occ: &dyn NetworkOccupantInterface, ia: &mut IntersectionArray) {
        let (mut x, mut z) = (0u32, 0u32);
        occ.get_occupied_cell(&mut x, &mut z);
        let om = Self::city().get_occupant_manager().expect("GetOccupantManager");
        ia.props.clear();
        let cell = [x.cast_signed(), z.cast_signed()];
        let filter = self.stoplight_filter.borrow().clone();
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&cell), Some(&cell), filter.as_ref(), u32::MAX);
        for o in &list {
            if let Some(prop) = o.as_prop_occupant() {
                ia.props.push(prop);
            }
        }
        om.release_occupant_list(&mut list);
    }

    /// After a read, occupants that were unusable become usable (clears flag `0x4000`, sets flag
    /// `0x1000_0000`), the intersections' props are reread, and occupants with flag `0x30` leave the map.
    pub fn handle_post_city_init(&self) -> bool {
        if !self.st.borrow().tunnels_read {
            return true;
        }
        let pending: Vec<Rc<dyn NetworkOccupantInterface>> =
            self.unusable_roads.borrow().values().flat_map(|v| v.iter().cloned()).collect();
        for occ in &pending {
            occ.clear_network_flag(0x4000);
            occ.set_network_flag(0x1000_0000);
            self.handle_network_occupant_usable(Some(occ), false);
        }
        drop(pending);
        self.unusable_roads.borrow_mut().clear();
        self.update_intersection_props_all();
        let n =
            (self.st.borrow().cell_count_x.cast_unsigned()).wrapping_mul(self.st.borrow().cell_count_z.cast_unsigned());
        if n != 0 {
            let mut to_remove: Vec<Rc<dyn NetworkOccupantInterface>> = Vec::new();
            for i in 0..n as usize {
                let mut cur = self.tiles.borrow().as_ref().and_then(|t| t[i].clone());
                while let Some(ti) = cur {
                    let occ = ti.occupant.borrow().clone();
                    if let Some(occ) = occ {
                        self.add_train_junction(Some(&occ));
                        if occ.has_any_network_flag(0x30) {
                            to_remove.push(occ);
                        }
                    }
                    cur = ti.next.borrow().clone();
                }
            }
            for occ in to_remove {
                self.handle_remove_network_occupant(Some(&occ));
            }
        }
        true
    }

    /// `InitIntersectionProps` on each intersection, in map order (the loop of `HandlePostCityInit` and of
    /// `UpdateIntersectionMap`).
    fn update_intersection_props_all(&self) {
        let mut m = self.intersections.borrow_mut();
        for (k, ia) in m.iter_mut() {
            self.init_intersection_props(&*k.0, ia);
        }
    }

    /// Reinitialises the intersection on each of them.
    pub fn handle_tuning_parameters_changed(&self) -> bool {
        let mut m = self.intersections.borrow_mut();
        for (k, ia) in m.iter_mut() {
            self.initialize_intersection(&k.0, ia);
        }
        true
    }

    /// Rereads the intersection props on each of them. The prop-manager lookup is not used.
    pub fn update_intersection_map(&self) {
        let _ = Self::city().get_prop_manager();
        self.update_intersection_props_all();
    }

    /// Subtracts the elapsed time from the signals (type 2). When it reaches zero, the colour changes and the timing reloads. Below 0.75 it marks the signal yellow.
    pub fn tick_single_intersection(
        &self,
        _occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        ia: &mut IntersectionArray,
        dt: f32,
    ) {
        for i in 0..4 {
            let info = &mut ia.info[i];
            if info.edge_type != 2 {
                continue;
            }
            let new_time = info.time_remaining - dt;
            info.time_remaining = new_time;
            if new_time <= 0.0f32 {
                info.green ^= 1;
                info.yellow = 0;
                ia.dirty = 1;
                info.time_remaining = if info.green != 0 { info.green_time } else { info.red_time };
            } else if new_time < 0.75f32 && info.yellow == 0 {
                info.yellow = 1;
                ia.dirty = 1;
            }
        }
        if ia.dirty == 0 {
            return;
        }
        self.update_intersection_props(None, ia, false);
    }

    /// The intersection array parameter is not used, so it is not passed. The caller does not hold the map borrow.
    /// 1. Searches from `occ` using three ordered sets: a queue, signed intersections and unsigned intersections. It takes the first from the queue. If it is in the map with some type-2 edge, it goes into the signed set and its neighbours across the 4 edges that are in the map and in neither set join the queue. Otherwise it goes into the unsigned set.
    /// 2. For each signed one, sums the traffic-edge density of its cell (as a 32-bit integer): rows 1 and 3 go into `a`, rows 0 and 2 into `b`. The ratio `a/b` is clamped to [0.5, 2]. If only `b` is above zero the ratio is 0.5, if only `a` is above zero it is 2.0, and if neither is it is 1.0.
    /// 3. The cycle length comes from the tuning parameters: the street value, or the alternate value for type 0 or type 6. `t1 = 2c / (ratio + 1)` and `t0 = 2c - t1`. The first intersection in set order fixes the phase from its first signed edge `k`: `al = ((k | 2) == 2) ^ f4[k]`, with remaining time `f10[k]`. Even edges get (t1, t0) and `f4 = !al` when `f4 == al`. Odd edges get (t0, t1) and `f4 = al`. All get `f10 = f10[k]` of the first. An intersection with no signal before the first ends the function.
    ///    The caller that changed the timing then calls `UpdateIntersectionProps` with `false`. The port passes `None` for the occupant, since the function does not read it.
    // The four phase columns are indexed in lockstep; the bound is the grid width, not one slice length.
    pub fn update_intersection_timing(&self, occ: &Rc<dyn NetworkOccupantInterface>) {
        use std::collections::BTreeMap;
        type PtrSet = BTreeMap<usize, Rc<dyn NetworkOccupantInterface>>;
        let addr = |o: &Rc<dyn NetworkOccupantInterface>| Rc::as_ptr(o).cast::<()>() as usize;
        let mut queue = PtrSet::new();
        let mut signals = PtrSet::new();
        let mut plain = PtrSet::new();
        queue.insert(addr(occ), occ.clone());
        while let Some((k, x)) = queue.iter().next().map(|(k, x)| (*k, x.clone())) {
            let signal = self
                .intersections
                .borrow()
                .get(&ByAddress(x.clone()))
                .is_some_and(|ia| ia.info.iter().any(|i| i.edge_type == 2));
            if signal {
                signals.entry(k).or_insert_with(|| x.clone());
                for edge in 0..4u8 {
                    let Some(t) = self.get_tile_info_at_neighbor_edge_rc(Some(&x), edge, true, 1) else { continue };
                    let Some(y) = t.occupant.borrow().clone() else { continue };
                    if self.intersections.borrow().get(&ByAddress(y.clone())).is_none() {
                        continue;
                    }
                    let ky = addr(&y);
                    if signals.contains_key(&ky) || plain.contains_key(&ky) {
                        continue;
                    }
                    queue.entry(ky).or_insert(y);
                }
            } else {
                plain.entry(k).or_insert_with(|| x.clone());
            }
            queue.remove(&k);
        }
        if signals.is_empty() {
            return;
        }
        let (mut sum_a, mut sum_b) = (0i32, 0i32);
        for x in signals.values() {
            let ts = ctx().traffic_sim();
            let (mut cx, mut cz) = (0u32, 0u32);
            x.get_occupied_cell(&mut cx, &mut cz);
            let d = ts.get_traffic_edge_density_at(
                cx.trunc::<u16>(),
                cz.trunc::<u16>(),
                TrafficSimulator_TravelType(1),
                false,
            );
            let d = &d.grid;
            for (((g0, g1), g2), g3) in d[0].iter().zip(&d[1]).zip(&d[2]).zip(&d[3]) {
                sum_b = sum_b.wrapping_add(i32::from(*g0)).wrapping_add(i32::from(*g2));
                sum_a = sum_a.wrapping_add(i32::from(*g1)).wrapping_add(i32::from(*g3));
            }
        }
        let ratio = if sum_a > 0 && sum_b > 0 {
            let q = sum_a.to_f32_lossy() / sum_b.to_f32_lossy();
            let m = if 2.0f32 < q { 2.0f32 } else { q };
            if 0.5f32 > m { 0.5f32 } else { m }
        } else if sum_b > 0 {
            0.5f32
        } else if sum_a > 0 {
            2.0f32
        } else {
            1.0f32
        };
        let (base, road, avenue) =
            ::av_automata::automata::with_tuning_params(|t| (t.floats_120[2], t.floats_120[3], t.floats_120[4]));
        let cycle = if occ.is_of_type(NetworkManager_eNetworkType(0)) {
            road
        } else if occ.is_of_type(NetworkManager_eNetworkType(6)) {
            avenue
        } else {
            base
        };
        let total = cycle + cycle;
        let r1 = ratio + 1.0f32;
        let t1 = total / r1;
        let t0 = total - t1;
        // xmm2: `ratio + 1` up to the first intersection, then that one's f10[k].
        let mut remaining = r1;
        let mut first = false;
        let mut phase = 0u8;
        let mut m = self.intersections.borrow_mut();
        for x in signals.values() {
            let Some(ia) = m.get_mut(&ByAddress(x.clone())) else { continue };
            if !first {
                let Some(k) = (0..4).find(|&i| ia.info[i].edge_type == 2) else { return };
                remaining = ia.info[k].time_remaining;
                phase = u8::from((k | 2) == 2) ^ ia.info[k].green;
                first = true;
            }
            let al = phase & 1;
            let not_al = al ^ 1;
            let mut changed = false;
            for i in 0..4 {
                let e = &mut ia.info[i];
                if e.edge_type != 2 {
                    continue;
                }
                if i & 1 == 0 {
                    e.green_time = t1;
                    e.red_time = t0;
                    e.time_remaining = remaining;
                    if e.green == al {
                        e.green = not_al;
                        changed = true;
                    }
                } else {
                    e.green_time = t0;
                    e.red_time = t1;
                    e.time_remaining = remaining;
                    if e.green != al {
                        e.green = al;
                        changed = true;
                    }
                }
            }
            if changed {
                self.update_intersection_props(None, ia, false);
            }
        }
    }

    /// Ticks the street and avenue cycles (in seconds), the signals of the visible area, and retimes up to 4 cells with network (at most 64 cursor steps). The elapsed time is divided by 1000 before being passed to `tick_single_intersection`.
    /// Ticks the signals of every intersection whose tile lies in the visible rectangle, row by row (z), then
    /// cell by cell (x), each cell's tile chain in order: an occupant with several tiles in view is ticked once
    /// per tile.
    ///
    /// Only the cells listed in the intersection cells are walked: the other cells hold no intersection, so
    /// walking them ticks nothing. A row whose cells are not one run of the tile table (a rectangle reaching
    /// past the table) is walked cell by cell, as before.
    fn tick_visible_intersections(&self, elapsed: f32) {
        let (x1, z1, x2, z2) = {
            let st = self.st.borrow();
            (st.visible_x1, st.visible_z1, st.visible_x2, st.visible_z2)
        };
        if z1 > z2 || x1 > x2 {
            return;
        }
        let row_cells = (i64::from(x2) - i64::from(x1)).wrap::<usize>();
        let table = self.tiles.borrow().as_ref().map_or(0, Vec::len);
        for z in z1..=z2 {
            let (lo, hi) = (self.tile_index(x1, z), self.tile_index(x2, z));
            if hi.checked_sub(lo) != Some(row_cells) || hi >= table {
                for x in x1..=x2 {
                    self.tick_cell_intersections(self.tile_index(x, z), elapsed);
                }
                continue;
            }
            let mut from = lo;
            loop {
                let next = self.intersection_cells.borrow().next_cell(from, hi);
                let Some(idx) = next else { break };
                self.tick_cell_intersections(idx, elapsed);
                if idx == hi {
                    break;
                }
                from = idx + 1;
            }
        }
    }

    /// Ticks the intersections in the tile chain of cell `idx`, in chain order.
    fn tick_cell_intersections(&self, idx: usize, elapsed: f32) {
        #[cfg(test)]
        tests_intersection_walk::cell_visited();
        let mut cur = self.tiles.borrow().as_ref().expect("GetTileInfoAtCell: +0x28 null")[idx].clone();
        while let Some(ti) = cur {
            let occ = ti.occupant.borrow().clone();
            if let Some(occ) = occ {
                let mut m = self.intersections.borrow_mut();
                if let Some(ia) = m.get_mut(&ByAddress(occ.clone())) {
                    #[cfg(test)]
                    tests_intersection_walk::ticked(&occ);
                    self.tick_single_intersection(Some(&occ), ia, elapsed);
                }
            }
            cur = ti.next.borrow().clone();
        }
    }

    pub fn tick_intersections_impl(&self, dt: f32) {
        let elapsed = dt / 1000.0f32;
        let (road_cycle, avenue_cycle) =
            ::av_automata::automata::with_tuning_params(|t| (t.floats_120[3], t.floats_120[4]));
        let street_time = self.st.borrow().street_cycle_time + elapsed;
        self.st.borrow_mut().street_cycle_time = street_time;
        if street_time >= road_cycle {
            self.st.borrow_mut().street_cycle_time = 0.0;
            {
                let mut st = self.st.borrow_mut();
                st.street_phase = st.street_phase ^ 1;
            }
        }
        let avenue_time = self.st.borrow().avenue_cycle_time + elapsed;
        self.st.borrow_mut().avenue_cycle_time = avenue_time;
        if avenue_time >= avenue_cycle {
            self.st.borrow_mut().avenue_cycle_time = 0.0;
            {
                let mut st = self.st.borrow_mut();
                st.avenue_phase = st.avenue_phase ^ 1;
            }
        }
        if self.st.borrow().intersection_initialized {
            self.update_intersection_map();
            self.st.borrow_mut().intersection_initialized = false;
        }
        self.tick_visible_intersections(elapsed);
        let mut steps = 0;
        let mut cells = 0;
        loop {
            let mut cx = self.st.borrow().tick_cursor_x.wrapping_add(1);
            self.st.borrow_mut().tick_cursor_x = cx;
            let cz;
            if cx < self.st.borrow().cell_count_x {
                cz = self.st.borrow().tick_cursor_z.cast_signed();
            } else {
                self.st.borrow_mut().tick_cursor_x = 0;
                let n = (self.st.borrow().tick_cursor_z.cast_signed()).wrapping_add(1);
                cz = if n >= self.st.borrow().cell_count_z { 0 } else { n };
                self.st.borrow_mut().tick_cursor_z = cz.cast_unsigned();
                cx = 0;
            }
            let mut cur = self.get_tile_info_at_cell_rc(cx, cz);
            if cur.is_some() {
                while let Some(ti) = cur {
                    let occ = ti.occupant.borrow().clone();
                    if let Some(occ) = occ {
                        // The original passes the IntersectionArray it found, which UpdateIntersectionTiming does not read.
                        let found = self.intersections.borrow().get(&ByAddress(occ.clone())).is_some();
                        if found {
                            self.update_intersection_timing(&occ);
                        }
                    }
                    cur = ti.next.borrow().clone();
                }
                cells += 1;
            }
            if steps > 62 {
                return;
            }
            steps += 1;
            if cells >= 4 {
                break;
            }
        }
    }

    /// Rereads the intersection's props.
    pub fn update_intersection(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>) {
        let Some(occ) = occ else { return };
        let mut m = self.intersections.borrow_mut();
        if let Some(ia) = m.get_mut(&ByAddress(occ.clone())) {
            self.init_intersection_props(&**occ, ia);
        }
    }

    /// Asks the path info whether the occupant is an intersection, for edge 0.
    pub fn is_intersection(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        let Some(occ) = occ else { return false };
        let Some(pi) = occ.get_path_info() else { return false };
        pi.is_intersection(PathInfoPathType(0))
    }

    /// Checks the state of the entry edge `(edge + 2) & 3` of the neighbouring intersection, only inside the visible area. `dist` is set to `f32::MAX`, or to the time until the signal changes.
    pub fn check_intersection(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        automaton: Option<&Rc<dyn AutomatonInterface>>,
        key: u32,
        dist: &mut f32,
    ) -> i32 {
        let edge = key.trunc::<u8>();
        *dist = f32::MAX;
        let Some(occ) = occ else { return 0 };
        let (mut ux, mut uz) = (0u32, 0u32);
        occ.get_occupied_cell(&mut ux, &mut uz);
        let (x, z) = (ux.cast_signed(), uz.cast_signed());
        if !(self.st.borrow().visible_x1 <= x
            && self.st.borrow().visible_z1 <= z
            && self.st.borrow().visible_x2 >= x
            && self.st.borrow().visible_z2 >= z
            && edge <= 3)
        {
            return 0;
        }
        let Some(ti) = self.get_tile_info_at_neighbor_edge_rc(Some(occ), edge, false, 0) else { return 0 };
        let Some(next) = ti.occupant.borrow().clone() else { return 0 };
        let m = self.intersections.borrow();
        let Some(ia) = m.get(&ByAddress(next)) else { return 0 };
        let info = ia.info[(edge.wrapping_add(2) & 3) as usize];
        let t = info.edge_type;
        if t == 3 {
            let Some(first) = ia.automata.first() else { return 0 };
            let me = automaton_of(automaton);
            return if me.as_ref().is_some_and(|m| same_object(first, m)) { 0 } else { 3 };
        }
        if t == 0 {
            return 0;
        }
        let r = if info.green == 0 { t } else { 0 };
        if t != 2 {
            return r;
        }
        if info.green == 0 {
            *dist = info.red_time - info.time_remaining;
            return t;
        }
        *dist = info.green_time - info.time_remaining;
        0
    }

    /// The train enters the list of each intersection in the cell, at the front if the behaviour is 16 and otherwise at the end, taking a reference. It then closes the passages of all the edges.
    pub fn mark_train_in_cell(&self, automaton: Option<&Rc<dyn AutomatonInterface>>, x: i32, z: i32) {
        let a = automaton_of(automaton).expect("MarkTrainInCell: the original does not test null");
        let mut cur = self.safe_get_tile_info_at_cell_rc(x, z);
        while let Some(ti) = cur {
            let occ = ti.occupant.borrow().clone();
            if let Some(occ) = occ {
                let mut m = self.intersections.borrow_mut();
                if let Some(ia) = m.get_mut(&ByAddress(occ))
                    && !ia.automata.iter().any(|o| same_object(o, &a))
                {
                    let close = if a.get_behavior() == 16 {
                        ia.automata.insert(0, a.clone());
                        true
                    } else {
                        let was_empty = ia.automata.is_empty();
                        ia.automata.push(a.clone());
                        was_empty
                    };
                    if close {
                        for i in 0..4 {
                            if ia.info[i].green != 0 {
                                ia.dirty = 1;
                            }
                            ia.info[i].green = 0;
                        }
                        if ia.dirty != 0 {
                            self.update_intersection_props(None, ia, false);
                        }
                    }
                }
            }
            cur = ti.next.borrow().clone();
        }
    }

    /// Removes the train (releasing it). When the list is empty, it reopens the edges.
    pub fn unmark_train_in_cell(&self, automaton: Option<&Rc<dyn AutomatonInterface>>, x: i32, z: i32) {
        let a = automaton_of(automaton);
        let mut cur = self.safe_get_tile_info_at_cell_rc(x, z);
        while let Some(ti) = cur {
            let occ = ti.occupant.borrow().clone();
            if let Some(occ) = occ {
                let mut m = self.intersections.borrow_mut();
                if let Some(ia) = m.get_mut(&ByAddress(occ)) {
                    let pos = a.as_ref().and_then(|a| ia.automata.iter().position(|o| same_object(o, a)));
                    if let Some(pos) = pos {
                        drop(ia.automata.remove(pos));
                    }
                    if ia.automata.is_empty() {
                        for i in 0..4 {
                            if ia.info[i].green == 0 {
                                ia.dirty = 1;
                            }
                            ia.info[i].green = 1;
                        }
                        if ia.dirty != 0 {
                            self.update_intersection_props(None, ia, false);
                        }
                    }
                }
            }
            cur = ti.next.borrow().clone();
        }
    }

    /// Returns the edge's key in use, or 0.
    pub fn get_train_junction_path(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, edge: u8) -> i32 {
        let Some(occ) = occ else { return 0 };
        let m = self.train_junctions.borrow();
        let Some(arr) = m.get(&ByAddress(occ.clone())) else { return 0 };
        let e = &arr.edges[edge as usize];
        if e.keys.is_empty() {
            return 0;
        }
        e.keys[e.index as usize].cast_signed()
    }

    /// Copies the edge's keys and the index in use, and returns how many keys there are.
    pub fn get_train_junction_keys(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        edge: u8,
        keys: &mut Vec<u32>,
        index: &mut u16,
    ) -> usize {
        keys.clear();
        *index = 0;
        let Some(occ) = occ else { return 0 };
        let m = self.train_junctions.borrow();
        let Some(arr) = m.get(&ByAddress(occ.clone())) else { return 0 };
        let e = &arr.edges[edge as usize];
        if e.keys.is_empty() {
            return 0;
        }
        keys.extend_from_slice(&e.keys);
        *index = e.index;
        keys.len()
    }

    /// Advances the index of each edge that has keys.
    pub fn toggle_train_junction(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        let Some(occ) = occ else { return false };
        let mut m = self.train_junctions.borrow_mut();
        let Some(arr) = m.get_mut(&ByAddress(occ.clone())) else { return false };
        for e in &mut arr.edges {
            if !e.keys.is_empty() {
                e.index = ((u64::from(e.index) + 1) % e.keys.len() as u64).trunc::<u16>();
            }
        }
        true
    }

    /// Switches the signals (type 2) of the intersections in the prop's cell right away. The uncontrolled ones (type 3) stay open for 5 s.
    pub fn switch_stoplight_states(&self, prop: Option<&Rc<dyn PropOccupantInterface>>) {
        let Some(prop) = prop else { return };
        let mut p = [0f32; 3];
        prop.as_occupant().expect("AsOccupant").get_position(&mut p);
        let x_scaled = p[0] * 0.0625f32;
        let z_scaled = 0.0625f32 * p[2];
        let mut cur = self.safe_get_tile_info_at_cell_rc(cvtt(x_scaled), cvtt(z_scaled));
        while let Some(ti) = cur {
            let occ = ti.occupant.borrow().clone();
            if let Some(occ) = occ {
                let mut m = self.intersections.borrow_mut();
                if let Some(ia) = m.get_mut(&ByAddress(occ)) {
                    let mut changed = false;
                    for info in &mut ia.info {
                        if info.edge_type == 2 {
                            let old = info.green;
                            info.green = old ^ 1;
                            info.time_remaining = if old != 0 { info.red_time } else { info.green_time };
                            changed = true;
                        } else if info.edge_type == 3 {
                            info.green = 0;
                            info.time_remaining = 5.0f32;
                            changed = true;
                        }
                    }
                    if changed {
                        self.update_intersection_props(None, ia, false);
                    }
                }
            }
            cur = ti.next.borrow().clone();
        }
    }
}

impl MessageTarget2Interface for TrafficNetworkMap {
    // Default `as_unknown`: there is no self handle to hand out the unknown interface's `Rc` from `&self`.
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message2(msg)
    }
}

/// Reads the occupant from the unknown-interface slot of the message, where the sender places it. The occupant's address is in data 1.
fn msg_occupant(msg: &MessageRef) -> Option<Rc<dyn OccupantInterface>> {
    framework::message2::take_unknown::<dyn OccupantInterface>(&**msg)
}

/// Reads the position of an occupant into a three-element array, via `get_position`.
fn occupant_position(occ: &dyn OccupantInterface) -> [f32; 3] {
    let mut v = [0f32; 3];
    occ.get_position(&mut v);
    v
}

/// Constant tables for the occupancy check: one indexed by wealth (3 entries) and two indexed by purpose (8 entries each).
fn occupancy_tables() -> (&'static [u32; 3], &'static [u32; 8], &'static [u32; 8]) {
    const WEALTH: [u32; 3] = [1, 2, 4];
    const PURPOSE: [u32; 8] = [1, 2, 4, 8, 16, 32, 64, 128];
    const PURPOSE2: [u32; 8] = [1, 2, 2, 2, 4, 4, 4, 4];
    (&WEALTH, &PURPOSE, &PURPOSE2)
}

/// Step (dx, dz) for each edge, as i16 pairs: (-1,0), (0,-1), (1,0), (0,1).
fn edge_deltas() -> [(i16, i16); 4] {
    [(-1, 0), (0, -1), (1, 0), (0, 1)]
}

/// Looks up the step for an edge. Callers pass a path key's low byte. 0xff means no exit edge, as at the last cell of a path (e.g. a path end with a construction crew), and that entry reads as (11, 0). The port gives it the same value. Edges 4 to 254 are never passed, since a key's edge is 0..=3 or 0xff, and they stay a panic rather than reading unrelated data.
fn edge_delta(edge: u8) -> (i16, i16) {
    match edge {
        0..=3 => edge_deltas()[edge as usize],
        0xff => (11, 0),
        _ => panic!("GetTileInfoAtNeighborEdge: edge {edge} (the original reads past kEdgeDeltas)"),
    }
}

/// Squared scroll granularity for each zoom level 0..=8, stored as f32 bit patterns 0x48214a3d, 0x4738f5c3, 0x46670a3d, 0x4593eb86, 0x44c80000, followed by three zeros. Zoom levels outside 0..8 panic.
fn scroll_granularity_squared(zoom: i32) -> f32 {
    const TABLE: [u32; 8] = [0x4821_4a3d, 0x4738_f5c3, 0x4667_0a3d, 0x4593_eb86, 0x44c8_0000, 0, 0, 0];
    f32::from_bits(TABLE[zoom.wrap::<usize>()])
}

use crate::thread_state::THREAD_STATE;
use ::av_automata::traffic_automata::TrafficAutomatonClass;
use framework::cast::*;

/// Interface ID for the serializable interface.
const IID_TNM_SERIALIZABLE: u32 = 0xe4fd_a3d4;
/// Interface ID for the message-target interface.
const IID_TNM_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Interface ID for the unknown interface.
const GZIID_TNM_UNKNOWN: u32 = 1;
/// Save version written as a u16. Read refuses versions below 3.
pub const TNM_SAVE_VERSION: u16 = 7;
/// Minimum weight when choosing a weighted edge: 1e-5.
const CHOOSE_EDGE_EPSILON: f32 = 1e-5;
/// Clears byte 2 of the key (`a4 & 0xff00ffff`).
pub const AUTOMATA_COUNT_KEY_MASK: u32 = 0xff00_ffff;

/// Key layout of a `LaneTickEntry`: `path_type << 24 | a5 << 8 | a6`.
pub fn lane_key(path_type: u32, edge: u8, lane_index: u8) -> u32 {
    path_type << 24 | u32::from(edge) << 8 | u32::from(lane_index)
}

/// Shared loop for the lane tick, autos-per-second and automata count lookups: the layer `layer - 1` (outside 0..12, it is 0) indexes the layer vector, which grows (resize) up to it; there, the key's entry, or a new `{key, 0, 0, 0}` at the end. The pointer points into the vector and is valid until the next push on the same layer.
pub fn lane_entry(ti: &TileInfo, layer: u32, key: u32) -> *mut LaneTickEntry {
    with_lane_entry(ti, layer, key, |e| std::ptr::from_mut(e))
}

/// Runs `f` on the lane entry that [`lane_entry`] would find or create, without handing out a pointer.
pub fn with_lane_entry<R>(ti: &TileInfo, layer: u32, key: u32, f: impl FnOnce(&mut LaneTickEntry) -> R) -> R {
    let l = layer.wrapping_sub(1);
    let idx = (if l < 12 { l } else { 0 }) as usize;
    let mut lt = ti.lane_ticks.borrow_mut();
    if idx >= lt.len() {
        lt.resize_with(idx + 1, Vec::new);
    }
    let v = &mut lt[idx];
    let i = if let Some(i) = v.iter().position(|e| e.key == key) {
        i
    } else {
        v.push(LaneTickEntry { key, ..LaneTickEntry::default() });
        v.len() - 1
    };
    f(&mut v[i])
}

/// Shared loop for the per-type lookups: the type's `FrequencyEntry`, or a new `{pt, 0, 0}` at the end.
pub fn freq_entry(ti: &TileInfo, path_type: u32) -> *mut FrequencyEntry {
    with_freq_entry(ti, path_type, |e| std::ptr::from_mut(e))
}

/// Runs `f` on the frequency entry that [`freq_entry`] would find or create, without handing out a pointer.
pub fn with_freq_entry<R>(ti: &TileInfo, path_type: u32, f: impl FnOnce(&mut FrequencyEntry) -> R) -> R {
    let mut v = ti.freq.borrow_mut();
    let i = if let Some(i) = v.iter().position(|e| e.path_type == path_type) {
        i
    } else {
        v.push(FrequencyEntry { path_type, ..FrequencyEntry::default() });
        v.len() - 1
    };
    f(&mut v[i])
}

/// Moves a saturating automaton counter by one: up stops at `u16::MAX`, down stops at 0.
fn bump_count(count: &mut u16, up: bool) {
    if up {
        *count = count.saturating_add(1);
    } else {
        *count = count.saturating_sub(1);
    }
}

/// The traffic automaton behind the `AutomatonInterface` is reached directly through the pointer. Its interface query returns the object itself, seen as `TrafficAutomatonClass`.
fn traffic_class(a: &Rc<dyn AutomatonInterface>) -> Rc<dyn TrafficAutomatonClass> {
    ::av_automata::automata_leaves::AutomatonKinds::as_traffic_automaton(&*::av_automata::automata::automaton_class(a))
        .expect("cSC4TrafficAutomaton")
}

/// Reads an intersection's automaton from the stream as a traffic automaton, kept as its `AutomatonInterface`.
fn read_intersection_automaton(is: &dyn IStream) -> Option<Rc<dyn AutomatonInterface>> {
    // The face 0x8b99ee7c holds the `Rc<dyn TrafficAutomatonClass>`: read as that (an automaton
    // that is not a traffic automaton is dropped, as the original's interface lookup fails), then upcast.
    let a: Option<Rc<dyn TrafficAutomatonClass>> = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
    a.map(|a| a as Rc<dyn AutomatonInterface>)
}

/// operator>>(IStream&, bool&): `GetUint8`, stored as `!= 0` when the read succeeds.
fn tnm_read_bool(is: &dyn IStream, b: &mut u8) {
    let mut v = 0u8;
    if is.get_uint8(&mut v) {
        *b = u8::from(v != 0);
    }
}

/// operator<<(OStream&, bool): `SetUint8` of the stored byte.
fn tnm_write_bool(os: &dyn OStream, b: u8) {
    os.set_uint8(b);
}

/// Rounds a float to u16 with the 12582912 magic-number trick (`bits(v + 12582912.0f) - 0x4b400000`), saturating at 65535 via an unsigned comparison. The reader uses it for occupancies stored as floats.
fn round_u16_sat(v: f32) -> u16 {
    let r = magic_round(v);
    if r >= 65535 { 65535 } else { r.trunc::<u16>() }
}

/// The serialization class ID of the traffic network map (`0x6a0f82b2`).
pub const TNM_GZCLSID: u32 = 0x6a0f82b2;

impl TrafficNetworkMap {
    /// Releases a reference: if the count is 2 or more it goes down and returns. Otherwise it calls `Shutdown` and drops the last Rc, returning 0.
    pub fn release(&self) -> u32 {
        let n = self.st.borrow().ref_count;
        if n >= 2 {
            let v = n - 1;
            self.st.borrow_mut().ref_count = v;
            return v;
        }
        self.shutdown();
        0
    }

    /// The visible cell rectangle (x1, z1, x2, z2).
    pub fn get_visible_cell_rect(&self) -> GridRect<i32> {
        GridRect {
            x1: self.st.borrow().visible_x1,
            y1: self.st.borrow().visible_z1,
            x2: self.st.borrow().visible_x2,
            y2: self.st.borrow().visible_z2,
        }
    }

    /// Returns the intersection map.
    pub fn get_intersection_map(&self) -> &RefCell<UnorderedMap<OccupantKey, IntersectionArray, HashNetworkOccupant>> {
        &self.intersections
    }

    /// Returns the serialization class ID (`0x6a0f82b2`).
    pub fn get_gzclsid(&self) -> u32 {
        TNM_GZCLSID
    }
}

impl TrafficNetworkMap {
    /// Increments the reference count and returns the new value.
    pub fn add_ref(&self) -> u32 {
        let n = self.st.borrow().ref_count.wrapping_add(1);
        self.st.borrow_mut().ref_count = n;
        n
    }

    /// Answers the supported interface IDs: 0xe4fda3d4 (serializable), 0x452294aa (message target 2), 0xca0f81b9 (the map interface) and 1 (unknown). Each adds a reference and returns true; any other ID returns false. In this port the subobject is the Rc itself: the `Object` `query_rc` converts to each ID's trait, with the matching release.
    pub fn query_interface(&self, iid: u32) -> Option<Rc<TrafficNetworkMap>> {
        match iid {
            IID_TNM_SERIALIZABLE | IID_TNM_MESSAGE_TARGET2 | IID_TRAFFIC_NETWORK_MAP | GZIID_TNM_UNKNOWN => {}
            _ => return None,
        }
        self.add_ref();
        Some(self.me.borrow().upgrade().expect("cSC4TrafficNetworkMap vivo"))
    }

    /// Finds the occupant at a world position. A null pointer gives null. Otherwise the cell is `x/16`, `z/16` rounded down with the 12582912 trick (`bits(v + -0.5f + 12582912.0f)`, giving the upper neighbour when `v` is a tie), and the lookup is by cell.
    pub fn find_network_occupant_by_position(&self, p: Option<&Vector3>) -> Option<Rc<dyn NetworkOccupantInterface>> {
        let (x, z) = position_cell_floor(p?);
        self.find_network_occupant_at_cell(x, z)
    }

    /// Finds the occupant at a world position by cell, with the given type and flag. The cell is `x * 0.0625` and `0.0625 * z` truncated. There is no null test.
    pub fn find_network_occupant_by_position_of_type(
        &self,
        p: Option<&Vector3>,
        flags: u32,
        b: bool,
    ) -> Option<Rc<dyn NetworkOccupantInterface>> {
        let (x, z) = position_cell_trunc(p.expect("FindNetworkOccupant: the original does not test null"));
        self.find_network_occupant_of_type(x, z, flags, b)
    }

    /// Returns a pointer to the lane tick of the entry for this occupant, layer, path type and key bytes (via `lane_entry`). Without a `TileInfo`, a zeroed placeholder.
    pub fn get_lane_tick(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        layer: AutomataManager_PopulateLayer,
        pt: PathInfoPathType,
        edge: u8,
        lane_index: u8,
    ) -> *mut u32 {
        let Some(ti) = self.get_tile_info_by_network(occ) else {
            return THREAD_STATE.with(|tls| {
                let c = &tls.lane_tick_bad_result;
                c.set(0);
                c.as_ptr()
            });
        };
        let e = lane_entry(&ti, layer.0, lane_key(pt.0, edge, lane_index));
        // A pointer to the `tick` field of the entry, valid until the next push on its vector; no dereference happens here.
        e.wrapping_byte_add(std::mem::offset_of!(LaneTickEntry, tick)).cast::<u32>()
    }

    /// Returns a pointer to the autos-per-second value of the entry. Without a `TileInfo`, a bad-result float is returned, and it is not reset.
    pub fn get_autos_per_second(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        layer: AutomataManager_PopulateLayer,
        pt: PathInfoPathType,
        edge: u8,
        lane_index: u8,
    ) -> *mut f32 {
        let Some(ti) = self.get_tile_info_by_network(occ) else {
            return THREAD_STATE.with(|tls| std::cell::Cell::as_ptr(&tls.autos_per_second_bad_result));
        };
        let e = lane_entry(&ti, layer.0, lane_key(pt.0, edge, lane_index));
        e.wrapping_byte_add(std::mem::offset_of!(LaneTickEntry, autos_per_second)).cast::<f32>()
    }

    /// Automata count for this lane: builds the key `pt << 24 | a5 << 8 | a6` and looks it up.
    pub fn get_automata_count(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        layer: AutomataManager_PopulateLayer,
        pt: PathInfoPathType,
        edge: u8,
        lane_index: u8,
    ) -> *mut u32 {
        self.get_automata_count_by_key(occ, layer, lane_key(pt.0, edge, lane_index))
    }

    /// Returns a pointer to the count (u16) of the entry for the key with byte 2 cleared. Without a `TileInfo`, a zeroed placeholder.
    // Reinterprets the entry's 16-bit counter as the 32-bit slot the caller reads; the entry is the original's packed record.
    #[allow(clippy::cast_ptr_alignment)]
    pub fn get_automata_count_by_key(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        layer: AutomataManager_PopulateLayer,
        key: u32,
    ) -> *mut u32 {
        let Some(ti) = self.get_tile_info_by_network(occ) else {
            return THREAD_STATE.with(|tls| {
                let c = &tls.automata_count_bad_result;
                c.set(0);
                c.as_ptr()
            });
        };
        let e = lane_entry(&ti, layer.0, key & AUTOMATA_COUNT_KEY_MASK);
        // A pointer to the `count` field of the entry, valid until the next push on its vector; no dereference happens here.
        e.wrapping_byte_add(std::mem::offset_of!(LaneTickEntry, count)).cast::<u32>()
    }

    /// Counts the tile's automatons that have the given path key, leaving out those marked for removal. Without a `TileInfo`, 0.
    pub fn get_automata_count_for_lane(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32) -> i32 {
        let Some(ti) = self.get_tile_info_by_network(occ) else { return 0 };
        let list = ti.automata.borrow().clone();
        let mut n = 0u32;
        for a in &list {
            let tc = traffic_class(a);
            if !tc.get_marked_for_remove() {
                n = n.wrapping_add(u32::from(tc.get_path_key() == key));
            }
        }
        i32::from(n.trunc::<u16>())
    }

    /// Returns a pointer to the count (u16) of the path type's `FrequencyEntry`. Without a `TileInfo` this panics.
    // Reinterprets the entry's 16-bit counter as the 32-bit slot the caller reads; the entry is the original's packed record.
    #[allow(clippy::cast_ptr_alignment)]
    pub fn get_automata_count_for_path_type(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        pt: PathInfoPathType,
    ) -> *mut u32 {
        let ti =
            self.get_tile_info_by_network(occ).expect("GetAutomataCount: without a TileInfo the original reads 0x28");
        let e = freq_entry(&ti, pt.0);
        // A pointer to the `count` field of the entry, valid until the next push on its vector; no dereference happens here.
        e.wrapping_byte_add(std::mem::offset_of!(FrequencyEntry, count)).cast::<u32>()
    }

    /// Returns a pointer to the autos-per-second value of the path type's `FrequencyEntry`. Without a `TileInfo` this panics.
    pub fn get_autos_per_second_for_path_type(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        pt: PathInfoPathType,
    ) -> *mut f32 {
        let ti =
            self.get_tile_info_by_network(occ).expect("GetAutosPerSecond: without a TileInfo the original reads 0x28");
        let e = freq_entry(&ti, pt.0);
        e.wrapping_byte_add(std::mem::offset_of!(FrequencyEntry, autos_per_second)).cast::<f32>()
    }

    /// Sorts the 4 edges by weighted random draw into `out`. For each output position it walks the edges not yet chosen (weight >= 0), taking one with probability `weight / remainder` (or `1 / zeros` when the remainder is <= 1e-5) against a uniform random double from the random source. A chosen edge leaves the total (or the zeros) and is marked -1.0. A rejected edge leaves the remainder of this position (or its zeros). Rejection decrements the zero count when `!(weight > 1e-5)`. Returns how many weights are > 1e-5. The constants are 1e-5f and 1.0f.
    pub fn choose_weighted_edge(&self, weights: &[f32; 4], out: &mut [u8; 4]) -> i32 {
        let mut w = *weights;
        let mut sum = 0.0f32;
        let mut nonzero = 0u8;
        for &x in weights {
            sum += x;
            nonzero = nonzero.wrapping_add(u8::from(x > CHOOSE_EDGE_EPSILON));
        }
        let mut zeros = 4u8.wrapping_sub(nonzero);
        for slot in out.iter_mut() {
            let mut rem_total = sum;
            let mut rem_zeros = zeros;
            for (j, wj) in w.iter_mut().enumerate() {
                let x = *wj;
                if !(x >= 0.0) {
                    continue;
                }
                let p = if rem_total > CHOOSE_EDGE_EPSILON { x / rem_total } else { 1.0f32 / f32::from(rem_zeros) };
                let big = CHOOSE_EDGE_EPSILON < x;
                let r = self.random.borrow_mut().random_double_uniform();
                if f64::from(p) >= r {
                    if big {
                        sum -= x;
                    }
                    zeros = zeros.wrapping_add(if x > CHOOSE_EDGE_EPSILON { 0 } else { 255 });
                    *slot = j.trunc::<u8>();
                    *wj = -1.0;
                    break;
                }
                if big {
                    rem_total -= x;
                }
                rem_zeros = rem_zeros.wrapping_sub(u8::from(!(x > CHOOSE_EDGE_EPSILON)));
            }
        }
        i32::from(nonzero)
    }

    /// Collects the roads around a rectangle into `out`. The candidates are the occupants in the box of the rectangle grown by `max_d` cells (y from -`FLT_MAX` to `FLT_MAX`), fetched with the bounding-box filter and -1; if there are none, returns 0. `out` is emptied first. Each network occupant that, when `min_d > 0`, lies outside the rectangle grown by `min_d` (by its bounding city cells), has any of the given flags and has flag `0x1000_0000`, is added. The occupant list is released afterwards. The return value is `flags & 0xffffff00 | !out.empty()`: callers only look at the low byte.
    pub fn get_surrounding_roads_in_rect(
        &self,
        out: &mut Vec<Rc<dyn NetworkOccupantInterface>>,
        rect: &GridRect<i32>,
        max_d: i32,
        min_d: i32,
        flags: u32,
    ) -> i32 {
        let lo = [
            (rect.x1.wrapping_sub(max_d) << 4).to_f32_lossy(),
            f32::from_bits(0xff7f_ffff),
            (rect.y1.wrapping_sub(max_d) << 4).to_f32_lossy(),
        ];
        let hi = [
            (max_d.wrapping_add(rect.x2).wrapping_add(1) << 4).to_f32_lossy(),
            f32::from_bits(0x7f7f_ffff),
            (max_d.wrapping_add(1).wrapping_add(rect.y2) << 4).to_f32_lossy(),
        ];
        let mgr = self.occupant_manager.borrow().clone().expect("+0xa98 SL::spOccupantManager");
        let filter = self.network_filter.borrow().clone();
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if !mgr.get_occupants_by_b_box_filter(&mut list, Some(&lo), Some(&hi), filter.as_ref(), u32::MAX) {
            return 0;
        }
        out.clear();
        for o in &list {
            let Some(net) = o.as_network_occupant() else { continue };
            let pass = if min_d > 0 {
                let mut r = GridRect::<i32>::default();
                o.get_bounding_city_cells(&mut r);
                if r.x2 <= rect.x1.wrapping_sub(min_d)
                    || r.y2 <= rect.y1.wrapping_sub(min_d)
                    || r.x1 >= rect.x2.wrapping_add(min_d)
                    || r.y1 >= rect.y2.wrapping_add(min_d)
                {
                    net.has_any_network_flag(flags)
                } else {
                    false
                }
            } else {
                net.has_any_network_flag(flags)
            };
            if pass && net.has_network_flag(0x1000_0000) {
                out.push(net.clone());
            }
            // Release of the QI: the drop of `net`.
        }
        mgr.release_occupant_list(&mut list);
        ((flags & 0xffff_ff00) | u32::from(!out.is_empty())).cast_signed()
    }

    /// Collects the road-network occupants around an occupant. It uses the occupant's lot rectangle, or its bounding cells if it has no lot, and then calls the rectangle version. No local list is used.
    pub fn get_surrounding_roads(
        &self,
        out: &mut Vec<Rc<dyn NetworkOccupantInterface>>,
        occ: Option<&Rc<dyn OccupantInterface>>,
        max_d: i32,
        min_d: i32,
        flags: u32,
    ) -> i32 {
        let occ = occ.expect("GetSurroundingRoads: the original does not test null");
        let lm = Self::city().get_lot_manager().expect("GetLotManager");
        let mut r = GridRect::<i32>::default();
        match lm.get_occupant_lot(Some(occ)) {
            None => occ.get_bounding_city_cells(&mut r),
            Some(lot) => lot.get_bounding_rect(&mut r),
        }
        self.get_surrounding_roads_in_rect(out, &r, max_d, min_d, flags)
    }

    /// Enters the network. Returns false if the automaton or occupant is null, the occupant has no `TileInfo`, or the automaton is already in the list. Otherwise it is added at the front of the list, taking a reference. The counts for the key, in the layer and for the path type `key >> 24 & 0xf`, go up, saturating at 65535. Returns true.
    pub fn enter_network(
        &self,
        automaton: Option<&Rc<dyn AutomatonInterface>>,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> bool {
        let (Some(a), Some(occ)) = (automaton_of(automaton), occ) else { return false };
        let Some(ti) = self.get_tile_info_by_network(Some(occ)) else { return false };
        {
            let mut list = ti.automata.borrow_mut();
            if list.iter().any(|x| same_object(x, &a)) {
                return false;
            }
            list.insert(0, a.clone());
        }
        let tc = traffic_class(&a);
        let key = tc.get_path_key();
        let layer = tc.traffic().populate_layer.get();
        // The counters of the layer and of the path type, kept on the tile (the same entries the pointer getters hand out).
        with_lane_entry(&ti, layer, key & AUTOMATA_COUNT_KEY_MASK, |e| bump_count(&mut e.count, true));
        with_freq_entry(&ti, key >> 24 & 0xf, |e| bump_count(&mut e.count, true));
        true
    }

    /// Exits the network. Every occurrence of the automaton is removed from the tile's list, and the count of `key` in the layer and of the path type `key >> 24 & 0xf` is decremented without going below 0. A reference is released for each removal. Returns true if any was removed.
    pub fn exit_network(
        &self,
        automaton: Option<&Rc<dyn AutomatonInterface>>,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
    ) -> bool {
        let (Some(a), Some(occ)) = (automaton_of(automaton), occ) else { return false };
        let Some(ti) = self.get_tile_info_by_network(Some(occ)) else { return false };
        let mut found = false;
        let mut i = 0;
        loop {
            let removed = {
                let mut list = ti.automata.borrow_mut();
                if i >= list.len() {
                    break;
                }
                if same_object(&list[i], &a) {
                    Some(list.remove(i))
                } else {
                    i += 1;
                    None
                }
            };
            let Some(r) = removed else { continue };
            let layer = traffic_class(&a).traffic().populate_layer.get();
            with_lane_entry(&ti, layer, key & AUTOMATA_COUNT_KEY_MASK, |e| bump_count(&mut e.count, false));
            with_freq_entry(&ti, key >> 24 & 0xf, |e| bump_count(&mut e.count, false));
            drop(r); // Release (+0x10)
            found = true;
        }
        found
    }

    /// Writes the map in format version 7. It writes the cell count `x * z`, and if that is not zero, each tile info follows: cell, occupant, lane-tick layers (only key and tick), automatons, a false flag, three counters, per-edge occupancy as a float and density as a u16, a zero u16, and the frequency entry. Then it writes the intersections, the unusable occupants, the visible rectangle (four i32s), the cycles and the train junctions, in map iteration order. Returns whether there was no stream error.
    // Index loops over the serialised table: bounds are the stored counts, not slice lengths.
    pub fn write(&self, os: &dyn OStream) -> bool {
        os.set_uint16(TNM_SAVE_VERSION);
        let n =
            (self.st.borrow().cell_count_x.cast_unsigned()).wrapping_mul(self.st.borrow().cell_count_z.cast_unsigned());
        os.set_uint32(n);
        if n == 0 {
            os.set_uint32(0);
        } else {
            let tiles = self.tiles.borrow();
            let tiles = tiles.as_ref().expect("+0x28 without a table (the original reads null)");
            let mut count = 0u32;
            for slot in &tiles[..n as usize] {
                let mut cur = slot.clone();
                while let Some(t) = cur {
                    count = count.wrapping_add(1);
                    cur = t.next.borrow().clone();
                }
            }
            os.set_uint32(count);
            for (i, slot) in tiles[..n as usize].iter().enumerate() {
                let mut cur = slot.clone();
                while let Some(t) = cur {
                    os.set_uint32(i.trunc::<u32>());
                    let occ = t.occupant.borrow().clone();
                    ::av_lib::load_save::write_serializable_rc(os, occ.as_ref());
                    {
                        let lt = t.lane_ticks.borrow();
                        os.set_uint32(lt.len().trunc::<u32>());
                        for (j, layer) in lt.iter().enumerate() {
                            os.set_uint32(j.trunc::<u32>());
                            os.set_uint32(layer.len().trunc::<u32>());
                            for e in layer {
                                os.set_uint32(e.key);
                                os.set_float32(e.tick);
                            }
                        }
                    }
                    {
                        let au = t.automata.borrow();
                        os.set_uint32(au.len().trunc::<u32>());
                        for a in au.iter() {
                            ::av_lib::load_save::write_serializable_rc(os, Some(a));
                        }
                    }
                    tnm_write_bool(os, 0);
                    let td = *t.data.borrow();
                    os.set_uint32(td.purpose_mask_50);
                    os.set_uint32(td.wealth_mask);
                    os.set_uint32(td.purpose_mask_58);
                    for (a5c, row) in td.a5c.iter().zip(td.trip_edge_density.iter()) {
                        os.set_float32(f32::from(*a5c));
                        for &x in row {
                            os.set_uint16(x);
                        }
                    }
                    os.set_uint16(0);
                    {
                        let fq = t.freq.borrow();
                        os.set_uint32(fq.len().trunc::<u32>());
                        for e in fq.iter() {
                            os.set_sint32(e.path_type.cast_signed());
                            os.set_float32(e.autos_per_second);
                            os.set_uint16(e.count);
                        }
                    }
                    cur = t.next.borrow().clone();
                }
            }
        }
        {
            let m = self.intersections.borrow();
            os.set_uint32(m.len().trunc::<u32>());
            for (k, ia) in m.iter() {
                ::av_lib::load_save::write_serializable_rc(os, Some(&k.0));
                tnm_write_bool(os, ia.byte_50);
                os.set_uint32(ia.automata.len().trunc::<u32>());
                for a in &ia.automata {
                    ::av_lib::load_save::write_serializable_rc(os, Some(a));
                }
                for info in &ia.info {
                    os.set_uint32(info.edge_type.cast_unsigned());
                    tnm_write_bool(os, info.green);
                    os.set_float32(info.green_time);
                    os.set_float32(info.red_time);
                    os.set_float32(info.time_remaining);
                }
            }
        }
        {
            let m = self.unusable_roads.borrow();
            os.set_uint32(m.len().trunc::<u32>());
            for (k, v) in m.iter() {
                os.set_uint32(*k);
                os.set_uint32(v.len().trunc::<u32>());
                for o in v {
                    ::av_lib::load_save::write_serializable_rc(os, Some(o));
                }
            }
        }
        // operator<<(OStream&, GridRect<int> const&): the 4 fields (Read reads 4 x GetSint32).
        os.set_sint32(self.st.borrow().visible_x1);
        os.set_sint32(self.st.borrow().visible_z1);
        os.set_sint32(self.st.borrow().visible_x2);
        os.set_sint32(self.st.borrow().visible_z2);
        os.set_float32(self.st.borrow().street_cycle_time);
        tnm_write_bool(os, self.st.borrow().street_phase);
        os.set_float32(self.st.borrow().avenue_cycle_time);
        tnm_write_bool(os, self.st.borrow().avenue_phase);
        {
            let m = self.train_junctions.borrow();
            os.set_uint32(m.len().trunc::<u32>());
            for (k, arr) in m.iter() {
                ::av_lib::load_save::write_serializable_rc(os, Some(&k.0));
                for e in &arr.edges {
                    os.set_uint32(e.keys.len().trunc::<u32>());
                    for key in &e.keys {
                        os.set_uint32(*key);
                    }
                    os.set_uint16(e.index);
                }
            }
        }
        !os.get_error()
    }

    /// Appends the new tile info to the end of cell `idx`'s chain.
    fn append_tile(&self, idx: usize, ti: &Rc<TileInfo>) {
        let head = self.tiles.borrow().as_ref().expect("+0x28")[idx].clone();
        match head {
            None => self.tiles.borrow_mut().as_mut().expect("+0x28")[idx] = Some(ti.clone()),
            Some(mut cur) => {
                loop {
                    let next = cur.next.borrow().clone();
                    match next {
                        Some(n) => cur = n,
                        None => break,
                    }
                }
                *cur.next.borrow_mut() = Some(ti.clone());
            }
        }
    }

    /// For streams of version 1 or earlier, unusable occupants are inserted through the map's own insert handler, called directly since the class has no derived class. The occupant read is not released.
    fn read_legacy_unusable(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>) {
        self.handle_insert_network_occupant(occ);
    }

    /// Reads the map. It sets an internal flag to true and reads the version; a version below 3
    /// returns false. It builds a new table of `n` chains (the old one is not freed) and appends each
    /// tile info to its cell's chain: occupant, layers (the stored index is ignored; entries `{key, tick,
    /// 0, 0}`), automatons, a discarded bool, three counters, per-edge occupancy as a rounded and
    /// saturated float, and the density (a float up to version 3, a u16 after). It then reads a
    /// discarded value and, from version 5, the frequency entry. Then it reads the intersections (existing
    /// ones are reused; from version 7 a bool and the automatons list), the unusable occupants (up to
    /// version 1 via the legacy path), the visible rectangle, the cycles and, from version 6, the train
    /// junctions (only new ones enter). Returns whether there was no stream error. Values are read into
    /// locals first, so a failed read keeps the previous value. Unlike the original game, a null occupant
    /// or automaton does not enter a map or list, since no null pointer is stored, but the fields are still read.
    pub fn read(&self, is: &dyn IStream) -> bool {
        self.read_checked(is).is_ok()
    }

    /// The body of [`TrafficNetworkMap::read`]: the first corrupt count, bad version or stream failure is the error.
    pub fn read_checked(&self, is: &dyn IStream) -> Result<(), LoadError> {
        self.st.borrow_mut().tunnels_read = true;
        let mut version = 0u16;
        if !is.get_uint16(&mut version) || is.get_error() {
            return Err(LoadError::StreamError);
        }
        if version < 3 {
            return Err(LoadError::UnsupportedVersion { expected: 3, got: u32::from(version) });
        }
        let mut n_tiles = 0u32;
        is.get_uint32(&mut n_tiles);
        // A city is at most 4096 x 4096 cells of 16 m; anything above that is a corrupt count.
        if n_tiles > MAX_TILE_CELLS || is.get_error() {
            return Err(count_error(is, n_tiles, MAX_TILE_CELLS));
        }
        *self.tiles.borrow_mut() = Some(vec![None; n_tiles as usize]);
        self.intersection_cells.borrow_mut().tiles_cleared();
        let (mut count, mut idx, mut n, mut u, mut k, mut key) = (0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
        let (mut tick, mut f, mut f2) = (0f32, 0f32, 0f32);
        let (mut tmp_bool, mut tmp_u16, mut u2) = (0u8, 0u16, 0u32);
        is.get_uint32(&mut count);
        if count > MAX_TILE_RECORDS {
            return Err(count_error(is, count, MAX_TILE_RECORDS));
        }
        for _ in 0..count {
            is.get_uint32(&mut idx);
            if is.get_error() || idx as usize >= n_tiles as usize {
                return Err(if is.get_error() {
                    LoadError::StreamError
                } else {
                    LoadError::InvalidData("tile cell index outside the table")
                });
            }
            let ti = Rc::new(TileInfo::default());
            self.append_tile(idx as usize, &ti);
            let occ: Option<Rc<dyn NetworkOccupantInterface>> =
                ::av_lib::load_save::read_serializable(is, false).ok().flatten();
            if let Some(o) = &occ {
                self.note_tile_added(o, idx as usize);
            }
            *ti.occupant.borrow_mut() = occ;
            is.get_uint32(&mut n);
            if n > ::av_lib::load_save_help::MAX_VECTOR_COUNT || is.get_error() {
                return Err(count_error(is, n, ::av_lib::load_save_help::MAX_VECTOR_COUNT));
            }
            ti.lane_ticks.borrow_mut().resize_with(n as usize, Vec::new);
            for j in 0..n as usize {
                is.get_uint32(&mut u); // the layer index: Write stores it, Read ignores it.
                is.get_uint32(&mut k);
                if k > ::av_lib::load_save_help::MAX_VECTOR_COUNT || is.get_error() {
                    return Err(count_error(is, k, ::av_lib::load_save_help::MAX_VECTOR_COUNT));
                }
                for _ in 0..k {
                    is.get_uint32(&mut key);
                    is.get_float32(&mut tick);
                    ti.lane_ticks.borrow_mut()[j].push(LaneTickEntry { key, tick, autos_per_second: 0.0, count: 0 });
                }
            }
            is.get_uint32(&mut n);
            if n > ::av_lib::load_save_help::MAX_VECTOR_COUNT || is.get_error() {
                return Err(count_error(is, n, ::av_lib::load_save_help::MAX_VECTOR_COUNT));
            }
            for _ in 0..n {
                let a: Option<Rc<dyn AutomatonInterface>> =
                    ::av_lib::load_save::read_serializable(is, false).ok().flatten();
                if let Some(a) = a {
                    ti.automata.borrow_mut().push(a);
                }
            }
            tnm_read_bool(is, &mut tmp_bool);
            let mut td = *ti.data.borrow();
            for m in [&mut td.purpose_mask_50, &mut td.wealth_mask, &mut td.purpose_mask_58] {
                is.get_uint32(m);
            }
            let mut d = td.trip_edge_density;
            for (e, row) in d.iter_mut().enumerate() {
                is.get_float32(&mut f);
                td.a5c[e] = round_u16_sat(f);
                for cell in row.iter_mut() {
                    if version <= 3 {
                        is.get_float32(&mut f2);
                        *cell = round_u16_sat(f2);
                    } else {
                        is.get_uint16(cell);
                    }
                }
            }
            td.trip_edge_density = d;
            *ti.data.borrow_mut() = td;
            if version <= 3 {
                is.get_float32(&mut f2);
            } else {
                is.get_uint16(&mut tmp_u16);
            }
            if version >= 5 {
                is.get_uint32(&mut key);
                if key > ::av_lib::load_save_help::MAX_VECTOR_COUNT || is.get_error() {
                    return Err(count_error(is, key, ::av_lib::load_save_help::MAX_VECTOR_COUNT));
                }
                ti.freq.borrow_mut().reserve((key as usize).min(4096));
                for _ in 0..key {
                    let mut pt = k.cast_signed();
                    is.get_sint32(&mut pt);
                    k = pt.cast_unsigned();
                    let mut e = FrequencyEntry { path_type: k, autos_per_second: 0.0, count: 0 };
                    is.get_float32(&mut e.autos_per_second);
                    is.get_uint16(&mut e.count);
                    ti.freq.borrow_mut().push(e);
                }
            }
            *ti.next.borrow_mut() = None;
        }
        is.get_uint32(&mut count);
        if count > ::av_lib::load_save_help::MAX_VECTOR_COUNT {
            return Err(count_error(is, count, ::av_lib::load_save_help::MAX_VECTOR_COUNT));
        }
        for _ in 0..count {
            if is.get_error() {
                return Err(LoadError::StreamError);
            }
            let occ: Option<Rc<dyn NetworkOccupantInterface>> =
                ::av_lib::load_save::read_serializable(is, false).ok().flatten();
            let mut scratch = IntersectionArray::default();
            let mut map = self.intersections.borrow_mut();
            let ia: &mut IntersectionArray = match occ {
                Some(o) => {
                    if map.get(&ByAddress(o.clone())).is_none() {
                        self.intersection_cells.borrow_mut().intersection_added(occupant_address(&o));
                    }
                    map.get_or_insert_with(ByAddress(o), IntersectionArray::default)
                }
                None => &mut scratch,
            };
            if version > 6 {
                tnm_read_bool(is, &mut ia.byte_50);
                ia.dirty = 0;
                is.get_uint32(&mut n);
                if n > ::av_lib::load_save_help::MAX_VECTOR_COUNT || is.get_error() {
                    return Err(count_error(is, n, ::av_lib::load_save_help::MAX_VECTOR_COUNT));
                }
                for _ in 0..n {
                    if let Some(a) = read_intersection_automaton(is) {
                        ia.automata.push(a);
                    }
                }
            } else {
                ia.dirty = 0;
            }
            for e in &mut ia.info {
                is.get_uint32(&mut u);
                e.edge_type = u.cast_signed();
                tnm_read_bool(is, &mut e.green);
                is.get_float32(&mut e.green_time);
                is.get_float32(&mut e.red_time);
                is.get_float32(&mut e.time_remaining);
                e.yellow = 0;
            }
        }
        is.get_uint32(&mut count);
        if count > ::av_lib::load_save_help::MAX_VECTOR_COUNT || is.get_error() {
            return Err(count_error(is, count, ::av_lib::load_save_help::MAX_VECTOR_COUNT));
        }
        if version <= 1 {
            for _ in 0..count {
                let occ: Option<Rc<dyn NetworkOccupantInterface>> =
                    ::av_lib::load_save::read_serializable(is, false).ok().flatten();
                self.read_legacy_unusable(occ.as_ref());
            }
        } else {
            for _ in 0..count {
                is.get_uint32(&mut k);
                is.get_uint32(&mut n);
                if n > ::av_lib::load_save_help::MAX_VECTOR_COUNT || is.get_error() {
                    return Err(count_error(is, n, ::av_lib::load_save_help::MAX_VECTOR_COUNT));
                }
                let mut m = self.unusable_roads.borrow_mut();
                let v = m.get_or_insert_with(k, Vec::new);
                for _ in 0..n {
                    let occ: Option<Rc<dyn NetworkOccupantInterface>> =
                        ::av_lib::load_save::read_serializable(is, false).ok().flatten();
                    if let Some(o) = occ {
                        v.push(o);
                    }
                }
            }
        }
        {
            let mut vis = {
                let st = self.st.borrow();
                [st.visible_x1, st.visible_z1, st.visible_x2, st.visible_z2]
            };
            for v in &mut vis {
                is.get_sint32(v);
            }
            let mut st = self.st.borrow_mut();
            [st.visible_x1, st.visible_z1, st.visible_x2, st.visible_z2] = vis;
        }
        let mut fl = self.st.borrow().street_cycle_time;
        is.get_float32(&mut fl);
        self.st.borrow_mut().street_cycle_time = fl;
        let mut b = self.st.borrow().street_phase;
        tnm_read_bool(is, &mut b);
        self.st.borrow_mut().street_phase = b;
        let mut fl = self.st.borrow().avenue_cycle_time;
        is.get_float32(&mut fl);
        self.st.borrow_mut().avenue_cycle_time = fl;
        let mut b = self.st.borrow().avenue_phase;
        tnm_read_bool(is, &mut b);
        self.st.borrow_mut().avenue_phase = b;
        if version >= 6 {
            is.get_uint32(&mut count);
            if count > ::av_lib::load_save_help::MAX_VECTOR_COUNT || is.get_error() {
                return Err(count_error(is, count, ::av_lib::load_save_help::MAX_VECTOR_COUNT));
            }
            for _ in 0..count {
                let occ: Option<Rc<dyn NetworkOccupantInterface>> =
                    ::av_lib::load_save::read_serializable(is, false).ok().flatten();
                let mut arr = TrainJunctionArray::default();
                for e in &mut arr.edges {
                    is.get_uint32(&mut n);
                    if n > ::av_lib::load_save_help::MAX_VECTOR_COUNT || is.get_error() {
                        return Err(count_error(is, n, ::av_lib::load_save_help::MAX_VECTOR_COUNT));
                    }
                    for _ in 0..n {
                        is.get_uint32(&mut u2);
                        e.keys.push(u2);
                    }
                    is.get_uint16(&mut e.index);
                }
                if let Some(o) = occ {
                    self.train_junctions.borrow_mut().insert(ByAddress(o), arr);
                }
            }
        }
        if is.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }
}

/// Names why a count read from a save was refused: a stream failure, or a count above `max`.
fn count_error(is: &dyn IStream, count: u32, max: u32) -> LoadError {
    if is.get_error() { LoadError::StreamError } else { LoadError::CountExceedsLimit { count, max } }
}

/// Upper bound on the cell table length read from a save (a 2048 x 2048 grid); larger counts are corrupt.
const MAX_TILE_CELLS: u32 = 1 << 22;
/// Upper bound on the tile records read from a save; larger counts are corrupt.
const MAX_TILE_RECORDS: u32 = 1 << 24;

/// Computes the cell of a position: `x * 0.0625` and `0.0625 * z` rounded down with the magic-number trick (`magic_floor`).
fn position_cell_floor(p: &Vector3) -> (i32, i32) {
    (magic_floor(p.x * 0.0625), magic_floor(0.0625 * p.z))
}

/// Computes the cell of a position: `x * 0.0625` and `0.0625 * z` truncated toward zero.
fn position_cell_trunc(p: &Vector3) -> (i32, i32) {
    (cvtt(p.x * 0.0625), cvtt(0.0625 * p.z))
}

// --- COM: Object / TrafficNetworkMapInterface / Serializable ---

impl Object for TrafficNetworkMap {
    // Answers the query for the serializable (0xe4fda3d4), message target 2 (0x452294aa), the map interface (0xca0f81b9) and unknown (1) IDs; any other ID gives nothing. The Rc clone is the reference add. The map keeps its `Weak<Self>` in a cell as its self handle. `shutdown` and `init` are interface methods called through `&dyn` that hand the map to the message server. The inherent `query_interface` is the path that adds a reference. The count stays hand-written: its last Release runs Shutdown, and the class is not in `framework::refcount::COUNTED_CLASSES` (the framework is outside this crate).
    framework::interfaces! { TrafficNetworkMap {
        dyn Serializable,
        dyn MessageTarget2Interface,
        dyn TrafficNetworkMapInterface,
        dyn Object,
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => TrafficNetworkMap::add_ref(self),
            framework::refcount::Op::Release => TrafficNetworkMap::release(self),
            framework::refcount::Op::Get => self.st.borrow().ref_count,
        }
    }
}

impl Serializable for TrafficNetworkMap {
    /// Write, delegated to the serializable subobject.
    fn write(&self, ostream: &dyn OStream) -> bool {
        TrafficNetworkMap::write(self, ostream)
    }
    /// Read, delegated to the serializable subobject.
    fn read(&self, istream: &dyn IStream) -> bool {
        TrafficNetworkMap::read(self, istream)
    }
    framework::gzclsid! {
        /// Returns the TNM_GZCLSID class identifier.
        return TNM_GZCLSID
    }
}

impl TrafficTileInfo for TileInfo {
    fn network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.occupant.borrow().clone()
    }
    /// Each `TrafficAutomaton` in the list, read through the interface.
    fn automata(&self) -> Vec<Rc<TrafficAutomaton>> {
        self.automata
            .borrow()
            .iter()
            .map(|a| ::av_automata::traffic_automata::traffic_ops(a).expect("list<cSC4TrafficAutomaton*>"))
            .collect()
    }
    fn occupancy_masks(&self) -> (u32, u32, u32) {
        {
            let d = self.data.borrow();
            (d.purpose_mask_50, d.wealth_mask, d.purpose_mask_58)
        }
    }
    fn trip_edge_density(&self) -> [[u16; 4]; 4] {
        self.data.borrow().trip_edge_density
    }
    fn next(&self) -> Option<Rc<dyn TrafficTileInfo>> {
        self.next.borrow().clone().map(|t| t as Rc<dyn TrafficTileInfo>)
    }
}

/// Intersections are kept in an `unordered_map` field of the map.
impl TrafficIntersectionMap for TrafficNetworkMap {
    fn len(&self) -> usize {
        self.intersections.borrow().len()
    }
    fn contains(&self, occ: &Rc<dyn NetworkOccupantInterface>) -> bool {
        self.intersections.borrow().get(&ByAddress(occ.clone())).is_some()
    }
}

/// The port's `TileInfo` as the `TrafficTileInfo` face of av_iface (`Rc<TileInfo>`; av_automata reads it through the cast
/// installed with `set_traffic_tile_info_cast`).
fn tile_any(t: Option<Rc<TileInfo>>) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
    t.map(|t| t as Rc<dyn TrafficTileInfo>)
}

impl TrafficNetworkMapInterface for TrafficNetworkMap {
    fn init(&self) -> bool {
        TrafficNetworkMap::init(self)
    }
    fn shutdown(&self) -> bool {
        TrafficNetworkMap::shutdown(self)
    }
    fn handle_tuning_parameters_changed(&self) -> bool {
        TrafficNetworkMap::handle_tuning_parameters_changed(self)
    }
    fn choose_weighted_edge(&self, weights: &[f32; 4], out_values: &mut [u8; 4]) -> i32 {
        TrafficNetworkMap::choose_weighted_edge(self, weights, out_values)
    }
    fn find_network_occupant(&self, x: i32, z: i32) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.find_network_occupant_at_cell(x, z)
    }
    fn find_network_occupant_at(
        &self,
        x: i32,
        z: i32,
        pos_x: f32,
        pos_z: f32,
    ) -> Option<Rc<dyn NetworkOccupantInterface>> {
        TrafficNetworkMap::find_network_occupant_at(self, x, z, pos_x, pos_z)
    }
    fn find_network_occupant_by_position(&self, vector: Option<&Vector3>) -> Option<Rc<dyn NetworkOccupantInterface>> {
        TrafficNetworkMap::find_network_occupant_by_position(self, vector)
    }
    fn find_network_occupant_of_type(
        &self,
        x: i32,
        z: i32,
        occupant_type: u32,
        include_flag: bool,
    ) -> Option<Rc<dyn NetworkOccupantInterface>> {
        TrafficNetworkMap::find_network_occupant_of_type(self, x, z, occupant_type, include_flag)
    }
    fn find_network_occupant_by_position_of_type(
        &self,
        vector: Option<&Vector3>,
        occupant_type: u32,
        include_flag: bool,
    ) -> Option<Rc<dyn NetworkOccupantInterface>> {
        TrafficNetworkMap::find_network_occupant_by_position_of_type(self, vector, occupant_type, include_flag)
    }
    fn find_network_tile(&self, x: i32, z: i32, pos_x: f32, pos_z: f32) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        tile_any(self.find_network_tile_rc(x, z, pos_x, pos_z))
    }
    fn get_tile_info_at_cell(&self, x: i32, z: i32) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        tile_any(self.get_tile_info_at_cell_rc(x, z))
    }
    fn safe_get_tile_info_at_cell(&self, x: i32, z: i32) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        tile_any(self.safe_get_tile_info_at_cell_rc(x, z))
    }
    fn get_tile_info_at_neighbor_edge(
        &self,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        edge_index: u8,
        include_neighbor: bool,
        path_type: PathInfoPathType,
    ) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        tile_any(self.get_tile_info_at_neighbor_edge_rc(network_occupant, edge_index, include_neighbor, path_type.0))
    }
    fn get_tile_info_by_network(
        &self,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        tile_any(TrafficNetworkMap::get_tile_info_by_network(self, network_occupant))
    }
    fn get_visible_cell_rect(&self) -> GridRect<i32> {
        TrafficNetworkMap::get_visible_cell_rect(self)
    }
    fn get_road_altitude(&self, x: f32, z: f32) -> f32 {
        TrafficNetworkMap::get_road_altitude(self, x, z)
    }
    fn get_lane_tick(
        &self,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        populate_layer: AutomataManager_PopulateLayer,
        path_type: PathInfoPathType,
        lane_index: u8,
        lane_slot: u8,
    ) -> *mut u32 {
        TrafficNetworkMap::get_lane_tick(self, network_occupant, populate_layer, path_type, lane_index, lane_slot)
    }
    fn get_autos_per_second(
        &self,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        populate_layer: AutomataManager_PopulateLayer,
        path_type: PathInfoPathType,
        edge_index: u8,
        lane_index: u8,
    ) -> *mut f32 {
        TrafficNetworkMap::get_autos_per_second(
            self,
            network_occupant,
            populate_layer,
            path_type,
            edge_index,
            lane_index,
        )
    }
    fn get_autos_per_second_for_path_type(
        &self,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        path_type: PathInfoPathType,
    ) -> *mut f32 {
        TrafficNetworkMap::get_autos_per_second_for_path_type(self, network_occupant, path_type)
    }
    fn get_automata_count(
        &self,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        populate_layer: AutomataManager_PopulateLayer,
        path_type: PathInfoPathType,
        edge_index: u8,
        lane_index: u8,
    ) -> *mut u32 {
        TrafficNetworkMap::get_automata_count(self, network_occupant, populate_layer, path_type, edge_index, lane_index)
    }
    fn get_automata_count_by_key(
        &self,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        populate_layer: AutomataManager_PopulateLayer,
        lane_key: u32,
    ) -> *mut u32 {
        TrafficNetworkMap::get_automata_count_by_key(self, network_occupant, populate_layer, lane_key)
    }
    fn get_automata_count_for_path_type(
        &self,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        path_type: PathInfoPathType,
    ) -> *mut u32 {
        TrafficNetworkMap::get_automata_count_for_path_type(self, network_occupant, path_type)
    }
    fn get_surrounding_roads(
        &self,
        out_occupants: &mut Vec<Rc<dyn NetworkOccupantInterface>>,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        min_distance: i32,
        max_distance: i32,
        flags: u32,
    ) -> i32 {
        TrafficNetworkMap::get_surrounding_roads(self, out_occupants, occupant, min_distance, max_distance, flags)
    }
    fn get_surrounding_roads_in_rect(
        &self,
        out_occupants: &mut Vec<Rc<dyn NetworkOccupantInterface>>,
        rect: &GridRect<i32>,
        max_d: i32,
        min_d: i32,
        flags: u32,
    ) -> i32 {
        TrafficNetworkMap::get_surrounding_roads_in_rect(self, out_occupants, rect, max_d, min_d, flags)
    }
    fn get_automata_count_for_lane(
        &self,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        lane: u32,
    ) -> i32 {
        TrafficNetworkMap::get_automata_count_for_lane(self, network_occupant, lane)
    }
    fn connection_exists(&self, x: i32, z: i32, from_edge: u8, to_edge: u8, path_type: PathInfoPathType) -> bool {
        TrafficNetworkMap::connection_exists(self, x, z, from_edge, to_edge, path_type)
    }
    fn connection_exists_2(
        &self,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        from_edge: u8,
        to: u8,
        path_type: PathInfoPathType,
    ) -> bool {
        TrafficNetworkMap::connection_exists_2(self, network_occupant, from_edge, to, path_type)
    }
    fn enter_network(
        &self,
        traffic_automaton: &Rc<TrafficAutomaton>,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> bool {
        TrafficNetworkMap::enter_network(self, Some(&traffic_automaton.as_automaton()), network_occupant)
    }
    fn exit_network(
        &self,
        traffic_automaton: &Rc<TrafficAutomaton>,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        key: u32,
    ) -> bool {
        TrafficNetworkMap::exit_network(self, Some(&traffic_automaton.as_automaton()), network_occupant, key)
    }
    fn tick_intersections(&self, dt: f32) {
        self.tick_intersections_impl(dt);
    }
    fn check_intersection(
        &self,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        traffic_automaton: &Rc<TrafficAutomaton>,
        key: u32,
        out_distance: &mut f32,
    ) -> i32 {
        TrafficNetworkMap::check_intersection(
            self,
            network_occupant,
            Some(&traffic_automaton.as_automaton()),
            key,
            out_distance,
        )
    }
    fn is_intersection(&self, network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        TrafficNetworkMap::is_intersection(self, network_occupant)
    }
    /// Returns the map itself rather than a separate Rc: the map is a field of this struct, and its `TrafficIntersectionMap` implementation reads the `intersections` field.
    fn get_intersection_map(&self) -> Rc<TrafficNetworkMap_IntersectionMap> {
        self.me.borrow().upgrade().expect("cSC4TrafficNetworkMap vivo") as Rc<dyn TrafficIntersectionMap>
    }
    fn update_intersection(&self, network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>) {
        TrafficNetworkMap::update_intersection(self, network_occupant);
    }
    fn switch_stoplight_states(&self, prop_occupant: Option<&Rc<dyn PropOccupantInterface>>) {
        TrafficNetworkMap::switch_stoplight_states(self, prop_occupant);
    }
    fn mark_train_in_cell(&self, traffic_automaton: &Rc<TrafficAutomaton>, x: i32, z: i32) {
        TrafficNetworkMap::mark_train_in_cell(self, Some(&traffic_automaton.as_automaton()), x, z);
    }
    fn unmark_train_in_cell(&self, traffic_automaton: &Rc<TrafficAutomaton>, x: i32, z: i32) {
        TrafficNetworkMap::unmark_train_in_cell(self, Some(&traffic_automaton.as_automaton()), x, z);
    }
    fn get_train_junction_path(&self, network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>, edge: u8) -> i32 {
        TrafficNetworkMap::get_train_junction_path(self, network_occupant, edge)
    }
    fn get_train_junction_keys(
        &self,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        dir: u8,
        out_keys: &mut Vec<u32>,
        out_index: &mut u16,
    ) -> usize {
        TrafficNetworkMap::get_train_junction_keys(self, network_occupant, dir, out_keys, out_index)
    }
    fn toggle_train_junction(&self, network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        TrafficNetworkMap::toggle_train_junction(self, network_occupant)
    }
    fn constrain_point_to_network_tile(&self, out_point: &mut Vector3, flags: u32) -> bool {
        TrafficNetworkMap::constrain_point_to_network_tile(self, out_point, flags)
    }
    fn constrain_vector_to_network_tile(&self, vector: &Vector3, out_vector: &mut Vector3, flags: u32) -> bool {
        TrafficNetworkMap::constrain_vector_to_network_tile(self, vector, out_vector, flags)
    }
}

#[cfg(test)]
mod tests_decompiled_sequences;

#[cfg(test)]
mod tests_lane_and_freq_entries;

#[cfg(test)]
mod tests_b0041;

#[cfg(test)]
mod tests_corrupt_counts;

#[cfg(test)]
mod tests_r_o1_09d {
    use super::*;

    /// Tile lookup at a cell indexes `tiles[z * cell_count_x + x]`.
    /// Release decrements the reference counter while it is at least 2; otherwise it shuts the map down (returning true even without a prior Init) and returns 0.
    /// The class identifier is 0x6a0f82b2.
    /// The rect is held in its own field.
    #[test]
    fn small_members() {
        let m = TrafficNetworkMap::new();
        m.st.borrow_mut().cell_count_x = 4;
        let mut v: Vec<Option<Rc<TileInfo>>> = vec![None; 16];
        let t = Rc::new(TileInfo::default());
        v[(3 << 2) + 1] = Some(t.clone());
        *m.tiles.borrow_mut() = Some(v);
        assert!(Rc::ptr_eq(&m.get_tile_info_at_cell_rc(1, 3).unwrap(), &t));
        assert!(m.get_tile_info_at_cell_rc(3, 1).is_none());
        m.st.borrow_mut().ref_count = 3;
        assert_eq!(m.release(), 2);
        assert_eq!(m.release(), 1);
        assert_eq!(m.release(), 0);
        assert_eq!(m.get_gzclsid(), 0x6a0f82b2);
        m.st.borrow_mut().visible_x1 = 1;
        m.st.borrow_mut().visible_z2 = 4;
        assert_eq!(m.get_visible_cell_rect(), GridRect { x1: 1, y1: 0, x2: 0, y2: 4 });
    }
}

#[cfg(test)]
mod tests_c1_tile_masks {
    //! The three masks in the tile info are exposed through the interface, and the random exemplar
    //! selection reads these masks in that order.
    use super::*;

    #[test]
    fn occupancy_masks_are_f50_f54_f58() {
        let t = TileInfo::default();
        assert_eq!(TrafficTileInfo::occupancy_masks(&t), (0, 0, 0));
        {
            let mut d = t.data.borrow_mut();
            d.purpose_mask_50 = 0x11;
            d.wealth_mask = 0x2200;
            d.purpose_mask_58 = 0x33_0000;
        }
        let face: Rc<dyn TrafficTileInfo> = Rc::new(t);
        assert_eq!(face.occupancy_masks(), (0x11, 0x2200, 0x33_0000));
    }
}

#[cfg(test)]
mod tests_intersection_automata {
    use super::*;

    /// Reading restores each intersection's automaton queue, deserialising entries as the automaton class; a car (a `TrafficAutomaton`) saved in the queue comes back as the same automaton.
    #[test]
    fn a_saved_intersection_car_comes_back() {
        let car = ::av_automata::automata_leaves::SC4VehicleCom::new();
        let is = av_testkit::ObjectIStream::new(vec![car.clone() as Rc<dyn Serializable>]);
        let a = read_intersection_automaton(&*is as &dyn IStream);
        assert!(a.is_some_and(|a| std::ptr::addr_eq(Rc::as_ptr(&a), Rc::as_ptr(&car))));
    }
}

mod intersection_cells;
use intersection_cells::IntersectionCells;

/// The identity of a network occupant in the intersection cells: its address.
fn occupant_address(occ: &Rc<dyn NetworkOccupantInterface>) -> usize {
    Rc::as_ptr(occ).cast::<()>().addr()
}

#[cfg(test)]
mod tests_intersection_walk;

#[cfg(test)]
mod tests_plain_state;

#[cfg(test)]
mod tests_rectangular_tiles {
    use super::*;

    /// Behaviour: on a map 640 cells wide, the tile of cell (x, z) is entry `z * 640 + x`, so cells (5, 1), (1, 5) and
    /// (6, 0) each have their own tile. Why: 640 (like 384 or 768) is not a power of two, so indexing by a shift of the
    /// width fell back to `z + x` and cells on the same diagonal shared one tile.
    #[test]
    fn tiles_of_a_640_wide_map_are_indexed_by_row() {
        let m = TrafficNetworkMap::new();
        m.st.borrow_mut().cell_count_x = 640;
        m.st.borrow_mut().cell_count_z = 384;
        let mut v: Vec<Option<Rc<TileInfo>>> = vec![None; 640 * 384];
        let t = Rc::new(TileInfo::default());
        v[640 + 5] = Some(t.clone());
        *m.tiles.borrow_mut() = Some(v);
        assert!(m.get_tile_info_at_cell_rc(5, 1).is_some_and(|found| Rc::ptr_eq(&found, &t)));
        assert!(m.get_tile_info_at_cell_rc(1, 5).is_none());
        assert!(m.get_tile_info_at_cell_rc(6, 0).is_none());
    }
}
