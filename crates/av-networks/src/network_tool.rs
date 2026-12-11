//! This module holds the network tool struct, with only the members its helpers read, along with the trivial slots and the bridge, terrain and tile-rule helpers.
//! The struct is defined here rather than as a placeholder in `crates/av-iface/src/types.rs`.

use av_iface::msg::{self, MessageId, MessageServer2Ext};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;
use framework::libcxx::UnorderedSet;

use crate::network_occupant::K_FLAG_FOR_NETWORK_TYPE;
use crate::network_tool_read_data::{NetworkBridgeTypeInfo, NetworkTileConflictRule};
use crate::network_world_cache::{NetworkCellInfo, NetworkWorldCache};
use crate::vertex_ht_constraint_satisfier::VertexHtConstraintSatisfier;

/// The cells `[first, last]` that one step covers, and its kind (0 = regular step).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DraggedStep {
    pub first: u32,
    /// Read by `GetLastValidPoint` as a signed index.
    pub last: u32,
    pub kind: i32,
}

/// The record is defined in av_iface as `NetworkToolSolvedCell`; this crate re-exports it under its short name.
pub use av_iface::NetworkToolSolvedCell as SolvedCell;

/// The two ends of one cable stretch over the piece. The sag is scaled by the cable's slope and its flags.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BridgeCablePiece {
    pub start: [f32; 3],
    pub end: [f32; 3],
    pub sag: f32,
    pub flags: u32,
}

/// Zeroed and filled by the parametric and specialized bridge constructors, and read by bridge insertion and suspended-structure code.
/// The byte at offset 0x44 is padding.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BridgePiece {
    /// The piece kind (0 = end span from the bridge type's models, 1 = tower, 2 = deck of the
    /// bridge type); 1 picks the second support outline in `InsertBridgePiece`.
    pub kind: u32,
    pub x: u32,
    pub z: u32,
    /// The piece's exemplar / model id.
    pub model_id: u32,
    /// The rotation (0..3).
    pub rotation: u8,
    /// The four corner heights copied into the cell during bridge elevation constraint setup.
    pub corner_heights: [f32; 4],
    /// The deck altitude (the model's height offset).
    pub deck_altitude: f32,
    /// The support column height under the deck (< 0: no column).
    pub column_height: f32,
    pub cable: [f32; 4],
    /// The suspension height factor (taken from the bridge type).
    pub suspension_height_factor: f32,
    /// The suspension flags (bits 0-1 the side, 4 a pylon, 8 / 0x10 skip a side).
    pub suspension_flags: u8,
    /// A list of bridge cable pieces.
    pub cables: Vec<BridgeCablePiece>,
}

/// Plain-data scalars of the network tool: drag counters, cell and vertex counts, flags, costs and the
/// bridge/tunnel configuration. It holds no handles, so it is `Send + Sync`; the tool reads and writes it
/// only through the generated accessors, which never keep the borrow alive across a call.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct NetworkToolState {
    /// The flag used by `ForceReload`.
    pub force_reload_flag: u8,
    pub total_step_count: i32,
    pub straight_step_count: i32,
    pub valid_step_count: i32,
    /// The failure reason (0 = none).
    pub failure_reason: u32,
    /// Used by `EnablePreviewUpdate`.
    pub preview_update_enabled: u8,
    /// Cell counts (x, z).
    pub cell_count_x: u32,
    pub cell_count_z: u32,
    /// Vertex counts (x, z).
    pub vert_count_x: i32,
    pub vert_count_z: i32,
    /// Building (1) or previewing (0).
    pub building: u8,
    /// The second argument of `InsertOccupant`.
    pub insert_occupant_arg: u32,
    /// The base of `GetCostOfSolution`.
    pub cost_base: u32,
    /// The network type, fixed at construction. It is also passed to the UI tool's init.
    pub network_type: u32,
    /// Set once init has run. Shutdown returns immediately while it is zero.
    pub inited: u8,
    /// Get/SetPreferredBridge (R-O0-04b).
    pub preferred_bridge: i32,
    /// Get/SetBridgeAltitudeOverride (R-O0-04b).
    pub bridge_altitude_override: f32,
    /// The network type info, set in `Init`: the index into
    /// [`with_s_network_type_info`] (R-O0-04b).
    pub type_info: Option<usize>,
    /// The metres per cell (`AddSupportPylon` and `AddSupportStructures`; R-O0-04c).
    pub cell_width: f32,
    /// Vertex offsets of the cell corners, set at init from the grid width W: {W+1, W, W, 0, 0, 1, 1, W+1} for this field and {1, 1, W+1, W+1, W, W, 0, 0} for the second array. Cross-section lookups read entries 0..3.
    pub corner_vert_offsets_a: [i32; 8],
    pub corner_vert_offsets_b: [i32; 8],
    /// The drag direction (0..7; bit 1 = diagonal: `CheckBridgeStepEdgeTypes` tests `& 2`,
    /// `ConstructSpecializedBridge` takes `/ 2` as the rotation; R-O0-01d).
    pub drag_direction: i32,
    /// The rise between two steps' average altitudes that starts a tunnel
    /// (`IdentifyTunnelCells`; R-O0-01e).
    pub tunnel_rise_threshold: f32,
    /// When 0, `PlaceNetwork` returns false after a failed solve (R-O0-01f).
    pub fail_on_solve_failure: u8,
    /// A byte: the start edge of the drag (0: edges 0/2, else 1/3; `AddGroupingInfo`, R-O0-01f).
    pub drag_start_edge: u8,
    /// The drag direction past the straight steps (`AssignEdgeMajorTypes`, R-O0-01f).
    pub drag_direction_after_straight: i32,
    /// A byte: `PlaceNetwork` runs `IdentifyLandBridgeCells` when set (R-O0-01f).
    pub has_bridge_types: u8,
    /// The high half of the long long `ComputeDemolitionRegionForPlacementCells` writes to
    /// `cost_base` (`GetCostOfSolution` reads only the low half; R-O0-01g).
    pub cost_base_high: u32,
    /// The network flags of the tool (Init: kFlagForNetworkType entry, 8015 for the base
    /// class; `GetElevationForReferencePlaneVertex`, R-O0-01g).
    pub network_flags: u32,
    /// Offset added to the solved tile id before the preview texture is mapped.
    pub preview_tile_offset: u32,
    /// Flags excluded for this network type: the complement of the type's entry in `kFlagForNetworkType`, masked with 0x1f4f. Set by the constructor.
    pub excluded_flags: u32,
}

macro_rules! state_accessors {
    ($(($get:ident, $set:ident, $ty:ty)),* $(,)?) => {
        impl NetworkTool {
            $(
                #[inline]
                pub fn $get(&self) -> $ty { self.st.borrow().$get }
                #[inline]
                pub fn $set(&self, value: $ty) { self.st.borrow_mut().$get = value; }
            )*
        }
    };
}

state_accessors! {
    (force_reload_flag, store_force_reload_flag, u8),
    (total_step_count, store_total_step_count, i32),
    (straight_step_count, store_straight_step_count, i32),
    (valid_step_count, store_valid_step_count, i32),
    (failure_reason, store_failure_reason, u32),
    (preview_update_enabled, store_preview_update_enabled, u8),
    (cell_count_x, store_cell_count_x, u32),
    (cell_count_z, store_cell_count_z, u32),
    (vert_count_x, store_vert_count_x, i32),
    (vert_count_z, store_vert_count_z, i32),
    (building, store_building, u8),
    (insert_occupant_arg, store_insert_occupant_arg, u32),
    (cost_base, store_cost_base, u32),
    (network_type, store_network_type, u32),
    (inited, store_inited, u8),
    (preferred_bridge, store_preferred_bridge, i32),
    (bridge_altitude_override, store_bridge_altitude_override, f32),
    (type_info, store_type_info, Option<usize>),
    (cell_width, store_cell_width, f32),
    (corner_vert_offsets_a, store_corner_vert_offsets_a, [i32; 8]),
    (corner_vert_offsets_b, store_corner_vert_offsets_b, [i32; 8]),
    (drag_direction, store_drag_direction, i32),
    (tunnel_rise_threshold, store_tunnel_rise_threshold, f32),
    (fail_on_solve_failure, store_fail_on_solve_failure, u8),
    (drag_start_edge, store_drag_start_edge, u8),
    (drag_direction_after_straight, store_drag_direction_after_straight, i32),
    (has_bridge_types, store_has_bridge_types, u8),
    (cost_base_high, store_cost_base_high, u32),
    (network_flags, store_network_flags, u32),
    (preview_tile_offset, store_preview_tile_offset, u32),
    (excluded_flags, store_excluded_flags, u32),
}

/// The network tool. Only the members the ported functions touch; `Cell`/`RefCell` because the
/// tool's interface methods take `&self`.
pub struct NetworkTool {
    /// The network world cache.
    pub world_cache: RefCell<NetworkWorldCache>,
    /// The terrain, held as a shared pointer to the terrain interface.
    pub terrain: RefCell<Option<Rc<dyn TerrainInterface>>>,
    /// A list of `DraggedStep` values.
    pub dragged_steps: RefCell<Vec<DraggedStep>>,
    /// A list of `GridPoint<u32>` cell coordinates for the dragged cells.
    pub dragged_cells: RefCell<Vec<GridPoint<u32>>>,
    /// A list of `GridPoint<u32>` set by `SetAnchorPoints`.
    pub anchor_points: RefCell<Vec<GridPoint<u32>>>,
    /// A vertex height constraint satisfier (the network solver's).
    pub satisfier_228: RefCell<VertexHtConstraintSatisfier>,
    /// A vertex height constraint satisfier (the terrain solver's).
    pub satisfier_328: RefCell<VertexHtConstraintSatisfier>,
    /// The placement parameters.
    pub placement_params: RefCell<NetworkToolPlacementParams>,
    /// The occupant manager (set in `Init`).
    pub occupant_manager: RefCell<Option<Rc<dyn OccupantManagerInterface>>>,
    /// A list of `SolvedCell`.
    pub solved_cells: RefCell<Vec<SolvedCell>>,
    /// A list of `Intersection`.
    pub intersections: RefCell<Vec<Intersection>>,
    /// A list of `Bridge`.
    pub bridges: RefCell<Vec<Bridge>>,
    /// A list of `Tunnel`.
    pub tunnels: RefCell<Vec<Tunnel>>,
    /// The network preview (a shared pointer to `NetworkPreview`).
    pub preview: RefCell<Option<Rc<RefCell<crate::network_preview::NetworkPreview>>>>,
    /// The occupant filter, used by `ClearNetworkOccsFromCell`.
    pub occupant_filter: RefCell<Option<Rc<dyn OccupantFilterInterface>>>,
    /// The overrides of the virtual slots and of the unported callees ([`NetworkToolHooks`]).
    pub hooks: RefCell<Option<Rc<dyn NetworkToolHooks>>>,
    /// A list of `ReservedTileCheck` (x, z, ?, tipo, ?; `CheckForReservedTiles`).
    pub reserved_tile_checks: RefCell<Vec<ReservedTileCheck>>,
    /// A list of `NeighborConnection` (R-O0-04b: `GetPossibleNeighborConnection`).
    pub neighbor_connections: RefCell<Vec<NeighborConnection>>,
    /// The message-target subobject that message dispatch runs on, held as a weak reference.
    /// The tool is not built inside its COM object. Whoever places it in an `Rc` installs it with [`NetworkTool::set_message_target`]; derived tools supply their own.
    pub message_target_self: RefCell<Option<std::rc::Weak<dyn framework::message2::MessageTarget2Interface>>>,
    /// A list of integers: the possible bridge types (R-O0-04b: `GetPossibleBridges`).
    pub possible_bridges: RefCell<Vec<i32>>,
    /// A set of occupants, ordered by pointer address: the cell previews,
    /// keyed by address here (R-O0-04b: `ClearCellPreviews`).
    pub cell_previews: RefCell<std::collections::BTreeMap<usize, Rc<dyn OccupantInterface>>>,
    /// A set of unsigned integers: the cell ids `ComputeInitialSmoothingSet` picks
    /// (R-O0-04d).
    pub smoothing_cells: RefCell<UnorderedSet<u32>>,
    /// A set of unsigned integers: the terrain vertices on the border of that set
    /// (`GetVertIndex`, R-O0-04d).
    pub smoothing_verts: RefCell<UnorderedSet<u32>>,
    /// A set of unsigned integers: the cell ids (`x | z << 16`) to be solved again
    /// (`DestroyOccupantsAndResolve` fills it before `SolveNetwork` and walks it after; R-O0-01c).
    pub cells_to_solve: RefCell<UnorderedSet<u32>>,
    /// Bridge type ids that cross water. The land types are kept in a separate list.
    /// Filled when water and land bridge types are identified, and read by best-bridge-type selection.
    pub water_bridge_types: RefCell<Vec<i32>>,
    pub land_bridge_types: RefCell<Vec<i32>>,
    /// A list of potential intersections (`IdentifyHighwayIntersections`; R-O0-01f).
    pub potential_intersections: RefCell<Vec<PotentialIntersection>>,
    /// Neighbor edges that are OR-ed into cells when neighbor connections are marked. Each entry is 24 bytes.
    /// [`NeighborEdgeMark`] entries are cleared when the network is placed.
    pub neighbor_edge_marks: RefCell<Vec<NeighborEdgeMark>>,
    /// The city's lot manager (Init: city slot 33, `GetLotManager`; read by
    /// `GetElevationForReferencePlaneVertex`, R-O0-01g).
    pub lot_manager: RefCell<Option<Rc<dyn LotManager>>>,
    /// A cell region of ints: the demolition region of the highlighted occupants
    /// (`UpdateOccupantHighlights`; R-O0-01g).
    pub demolition_region: RefCell<Option<Box<CellRegion<i32>>>>,
    /// A set of occupant references, ordered by pointer address: the highlighted
    /// occupants (R-O0-01g).
    pub highlighted: RefCell<std::collections::BTreeSet<framework::libcxx::ByAddress<Rc<dyn OccupantInterface>>>>,
    /// The NetworkToolInterface* `this` of the whole object (the base's own Rc for a plain
    /// NetworkTool, [`NetworkTool::new_rc`]; the derived tool's for PowerLineTool,
    /// PipeTool and SubwayTool): what `GetUITool` hands to the UI and the interface lookup gives.
    pub com_this: RefCell<Option<std::rc::Weak<dyn NetworkToolInterface>>>,
    /// The most derived tool's concrete face ([`NetworkTool::set_com_identity`]).
    pub class_self: RefCell<Option<std::rc::Weak<dyn NetworkToolClass>>>,
    /// The plain-data scalars (counters, flags, costs, geometry); see [`NetworkToolState`].
    pub(crate) st: RefCell<NetworkToolState>,
}

/// A 20-byte entry walked by the reserved-tile check: x, z, and the network type passed to it.
/// The last four bytes have no known reader.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReservedTileCheck {
    pub x: i32,
    pub z: i32,
    pub edges: u32,
    pub network_type: u32,
    /// `DoAdditionalDraws` sets a flag word to (word & ~`one_way_mask`) + `one_way_value` when
    /// `one_way_mask` is not 0 (R-O0-01f).
    pub one_way_value: u8,
    pub one_way_mask: u8,
}

impl NetworkTool {
    /// All members are empty or zeroed. The constructor is separate.
    /// Wraps [`Self::blank`] in an `Rc` with its COM identity, since the COM interface faces need the `Rc`.
    pub fn blank_rc() -> Rc<Self> {
        let rc = Rc::new(Self::blank());
        rc.set_com_identity(&rc);
        rc
    }

    pub fn blank() -> Self {
        Self {
            world_cache: RefCell::new(NetworkWorldCache::new()),
            terrain: RefCell::new(None),
            dragged_steps: RefCell::new(Vec::new()),
            dragged_cells: RefCell::new(Vec::new()),
            anchor_points: RefCell::new(Vec::new()),
            satisfier_228: RefCell::new(VertexHtConstraintSatisfier::new()),
            satisfier_328: RefCell::new(VertexHtConstraintSatisfier::new()),
            placement_params: RefCell::new(NetworkToolPlacementParams::default()),
            occupant_manager: RefCell::new(None),
            solved_cells: RefCell::new(Vec::new()),
            intersections: RefCell::new(Vec::new()),
            bridges: RefCell::new(Vec::new()),
            tunnels: RefCell::new(Vec::new()),
            preview: RefCell::new(None),
            occupant_filter: RefCell::new(None),
            hooks: RefCell::new(None),
            reserved_tile_checks: RefCell::new(Vec::new()),
            neighbor_connections: RefCell::new(Vec::new()),
            message_target_self: RefCell::new(None),
            possible_bridges: RefCell::new(Vec::new()),
            cell_previews: RefCell::new(std::collections::BTreeMap::new()),
            smoothing_cells: RefCell::new(UnorderedSet::new()),
            smoothing_verts: RefCell::new(UnorderedSet::new()),
            cells_to_solve: RefCell::new(UnorderedSet::new()),
            water_bridge_types: RefCell::new(Vec::new()),
            land_bridge_types: RefCell::new(Vec::new()),
            potential_intersections: RefCell::new(Vec::new()),
            neighbor_edge_marks: RefCell::new(Vec::new()),
            lot_manager: RefCell::new(None),
            demolition_region: RefCell::new(None),
            highlighted: RefCell::new(std::collections::BTreeSet::new()),
            st: RefCell::new(NetworkToolState::default()),
            com_this: RefCell::new(None),
            class_self: RefCell::new(None),
        }
    }

    /// Starts from [`NetworkTool::blank`], which zeroes every member and empties the collections. The unordered sets use a max load factor of 1.0.
    /// Then sets the byte at offset 0x9a to 1 (the u16 store also clears the next byte), the excluded flags to the complement of the type's `kFlagForNetworkType` entry masked with 0x1f4f, two fields to -1 and -1.0 (as the single u64 store 0xbf800000ffffffff), the fields at 0x458 and 0x4a0 to 1, and the network type.
    /// The type indexes `kFlagForNetworkType` without a bounds check. Callers pass only 0..=12.
    pub fn new(network_type: u32) -> Self {
        let t = Self::blank();
        t.store_fail_on_solve_failure(1);
        t.store_force_reload_flag(0);
        t.store_excluded_flags(!K_FLAG_FOR_NETWORK_TYPE[network_type as usize] & 0x1f4f);
        t.store_preferred_bridge(-1);
        t.store_bridge_altitude_override(f32::from_bits(0xbf80_0000));
        t.store_insert_occupant_arg(1);
        t.store_preview_update_enabled(1);
        t.store_network_type(network_type);
        t
    }

    /// Constructs the tool for types that have no derived tool, in an `Rc` that is its own COM identity ([`Self::com_this`]).
    pub fn new_rc(network_type: u32) -> Rc<Self> {
        let rc = Rc::new(Self::new(network_type));
        rc.set_com_identity(&rc);
        rc
    }

    /// The NetworkToolInterface* `this` ([`Self::com_this`]), when the tool lives in an Rc.
    pub fn com_this(&self) -> Option<Rc<dyn NetworkToolInterface>> {
        self.com_this.borrow().as_ref().and_then(std::rc::Weak::upgrade)
    }

    fn terrain(&self) -> Rc<dyn TerrainInterface> {
        self.terrain.borrow().clone().expect("cSC4NetworkTool+0x80 (terrain)")
    }

    // ---- triviais ----

    /// No-op.
    pub fn update_on_zone_change(&self, _rect: GridRect<i32>, _flags: u32) {}

    /// No-op.
    pub fn set_trace_final(&self, _b: bool) {}

    /// Returns the stored valid step count.
    pub fn get_valid_step_count(&self) -> i32 {
        self.valid_step_count()
    }

    /// Returns the stored total step count.
    pub fn get_total_step_count(&self) -> i32 {
        self.total_step_count()
    }

    // ---- R7-O0-15c ----

    /// Always true: bridges are allowed.
    pub fn allow_bridges(&self) -> bool {
        true
    }

    /// Always true: tunnels are allowed.
    pub fn allow_tunnels(&self) -> bool {
        true
    }

    /// Always true: the tool is stopped by water.
    pub fn is_stopped_by_water(&self) -> bool {
        true
    }

    /// Always false: no auto-connect.
    pub fn should_auto_connect(&self) -> bool {
        false
    }

    /// No-op.
    pub fn start_placing(&self) {}

    /// No-op.
    pub fn propagate_solved_cells_for_smoothing(&self) {}

    /// Copies the placement parameters into `out`, including their vectors.
    /// The vectors are copied by value. A Rust `&mut` cannot alias the source, so no self-assignment check is needed.
    pub fn get_placement_params(&self, out: &mut NetworkToolPlacementParams) {
        out.clone_from(&self.placement_params.borrow());
    }

    /// Whether only straight drags are allowed: byte 0x25 of the placement parameters, set for
    /// Street. A drag is then straightened along its longer axis instead of snapped to a diagonal.
    ///
    /// A published `straight_only_networks` rule decides by network type instead of the placement byte
    /// ([`straight_only_by`]).
    pub fn straight_only(&self) -> bool {
        straight_only_by(self.placement_params.borrow().head[0x25] != 0, self.type_info())
    }

    /// Returns the argument unchanged.
    pub fn get_network_height_for_terrain_height(&self, h: f32) -> f32 {
        h
    }

    /// No-op.
    pub fn reload_network_specific_info(&self, _t: u32) {}

    /// Sets the force-reload flag.
    pub fn force_reload(&self) {
        self.store_force_reload_flag(1);
    }

    /// Sets the preview-update enable flag to `b`.
    pub fn enable_preview_update(&self, b: bool) {
        self.store_preview_update_enabled(u8::from(b));
    }

    /// Returns the stored straight step count.
    pub fn get_straight_step_count(&self) -> i32 {
        self.straight_step_count()
    }

    /// Always returns false.
    pub fn do_network_specific_placement(&self, _a: bool, _b: bool) -> bool {
        false
    }

    /// No-op.
    pub fn insert_network_specific_constraints_for_cell(&self, _cell: u32) {}

    /// Resets the failure reason code to 0.
    pub fn clear_failure_reason(&self) {
        self.store_failure_reason(0);
    }

    /// Always returns true.
    pub fn stop_pick_at_water(&self) -> bool {
        true
    }

    // ---- accessors ----

    /// Returns the first type in 0..=11 whose entry in the flag table has the lowest set bit of `flags`. Returns 12 when none match.
    /// The table's 13th entry is never checked.
    pub fn get_first_network_type_from_flags(flags: u32) -> u32 {
        let low = flags.isolate_lowest_one();
        for (i, f) in K_FLAG_FOR_NETWORK_TYPE.iter().take(12).enumerate() {
            if f & low != 0 {
                return i.trunc::<u32>();
            }
        }
        12
    }

    /// Returns the dragged cell `last` of step `validStepCount - 1`. With no valid step there is no such index, so this panics.
    pub fn get_last_valid_point(&self, p: &mut GridPoint<u32>) {
        let n = self.valid_step_count();
        let step = self.dragged_steps.borrow()[(n as isize - 1).cast_unsigned()];
        let cell = self.dragged_cells.borrow()[(step.last.cast_signed() as isize).cast_unsigned()];
        p.x = cell.x;
        p.y = cell.y;
    }

    /// Replaces the contents of `out` with the dragged cells. No self-assignment check is needed because `out` can't alias the tool's own state.
    pub fn get_dragged_cells(&self, out: &mut Vec<GridPoint<u32>>) {
        out.clear();
        out.extend(self.dragged_cells.borrow().iter().map(|c| GridPoint { x: c.x, y: c.y }));
    }

    /// Returns whether step `i` (sign-extended) has kind 0.
    pub fn is_regular_step(&self, i: i32) -> bool {
        self.dragged_steps.borrow()[(i as isize).cast_unsigned()].kind == 0
    }

    /// Reports whether the failure flag is set.
    pub fn get_failure_state(&self) -> bool {
        self.failure_reason() != 0
    }

    /// Replaces the anchor points with a copy of `points`.
    pub fn set_anchor_points(&self, points: &[GridPoint<u32>]) {
        let mut a = self.anchor_points.borrow_mut();
        a.clear();
        a.extend(points.iter().map(|c| GridPoint { x: c.x, y: c.y }));
    }

    // ---- solver ----

    /// Does nothing unless the three vertices are distinct and none is negative. Otherwise the constraint is passed to the satisfier with the given tolerance.
    pub fn insert_smoothness_constraint(&self, a: i32, b: i32, c: i32, tolerance: f32) {
        if c == a || b == c || a == b || (b | a | c) < 0 {
            return;
        }
        self.satisfier_228.borrow_mut().insert_smoothness_constraint(a, b, c, tolerance);
    }

    /// Returns the satisfier's height for the vertex when it has one. Otherwise returns the terrain altitude at the vertex.
    pub fn get_network_vertex_ht(&self, vert: i32) -> f32 {
        if let Some(h) = self.satisfier_228.borrow().height(vert) {
            return h;
        }
        self.terrain().get_altitude_by_index(vert)
    }

    /// Every vertex the height solver solved whose height differs from the terrain's by more than 0.001 gets its altitude set and is added to `changed`. Then the bounding rectangle of those vertices (x = v % `size_x`, z = v / `size_z`, both unsigned), grown by one cell inside the city, is redisplayed as a rect with (1, 1, rect, 4).
    pub fn update_terrain_heights(&self, changed: &mut Vec<u32>) {
        let city = ctx().city();
        let terrain = self.terrain();
        self.update_terrain_heights_with(
            changed,
            &mut |v| terrain.get_altitude_by_index(v),
            &mut |v, h| terrain.set_altitude_by_index(v, h),
            &mut || (city.cell_count_x(), city.cell_count_z()),
            &mut |r| {
                terrain.begin_long_terrain_operation();
                terrain.redisplay_terrain_rect(true, true, r, 4);
                terrain.end_long_terrain_operation();
            },
        );
    }

    /// `update_terrain_heights` with the terrain and city calls passed as closures. The city counts are read after the loop, x then z.
    pub fn update_terrain_heights_with(
        &self,
        changed: &mut Vec<u32>,
        get_alt: &mut dyn FnMut(i32) -> f32,
        set_alt: &mut dyn FnMut(i32, f32),
        city_counts: &mut dyn FnMut() -> (i32, i32),
        redisplay: &mut dyn FnMut(&GridRect<i32>),
    ) {
        let (vx, vz) = (self.vert_count_x(), self.vert_count_z());
        let (mut x0, mut z0) = (vx, vz);
        let (mut x1, mut z1) = (-1i32, -1i32);
        changed.clear();
        let mut sat = self.satisfier_328.borrow_mut();
        sat.rewind_solved_vertex_list();
        while let Some((v, h)) = sat.next_solved_vertex_and_its_height() {
            let t = get_alt(v);
            let d = (h - t).abs();
            if d > 0.001f32 {
                set_alt(v, h);
                changed.push(v.cast_unsigned());
                let x = ((v.cast_unsigned()) % (vx.cast_unsigned())).cast_signed();
                let z = ((v.cast_unsigned()) / (vx.cast_unsigned())).cast_signed();
                if x < x0 {
                    x0 = x;
                }
                if x > x1 {
                    x1 = x;
                }
                if z < z0 {
                    z0 = z;
                }
                if z > z1 {
                    z1 = z;
                }
            }
        }
        drop(sat);
        if z0 != 0 {
            z0 -= 1;
        }
        if x0 != 0 {
            x0 -= 1;
        }
        let (cx, cz) = city_counts();
        if x1 < cx {
            x1 += 1;
        }
        if z1 < cz {
            z1 += 1;
        }
        if x1 < x0 || z1 < z0 {
            return;
        }
        redisplay(&GridRect { x1: x0, y1: z0, x2: x1, y2: z1 });
    }

    // ---- network rules ----

    /// Static: inserts every element of `src` into `dst`, in `src`'s list order.
    pub fn add_to_set(dst: &mut UnorderedSet<u32>, src: &UnorderedSet<u32>) {
        for v in src.iter() {
            dst.insert(*v);
        }
    }

    /// `range` is the `equal_range` of the tile conflict rules multimap, in order. The first rule whose key line matches the pair (rotations brought to direction `dir`, or their `^ 0x82` mirror) is applied: 0 means no rule, 2 means the rule's replacement id is 0 so nothing changes, and 1 means the pair is patched with rotations turned back from `dir`.
    /// This is a linear first-match scan. `AdjustTileSubsets` goes through [`Self::patch_tile_pair_with`] and a [`TilePairIndex`] (B0415), which gives the same rule.
    pub fn patch_tile_pair(range: &[NetworkTileConflictRule], a: &mut SolvedCell, b: &mut SolvedCell, dir: i32) -> i32 {
        Self::patch_tile_pair_with(range, None, a, b, dir)
    }

    /// [`Self::patch_tile_pair`] with the first-match lookup through `index` when there is one
    /// (B0415: built over the same `range`).
    pub fn patch_tile_pair_with(
        range: &[NetworkTileConflictRule],
        index: Option<&TilePairIndex>,
        a: &mut SolvedCell,
        b: &mut SolvedCell,
        dir: i32,
    ) -> i32 {
        let Some((r, sign)) = Self::tile_pair_rule(range, index, a.rotation, b.id, b.rotation, dir) else { return 0 };
        if r.second.id == 0 {
            return 2;
        }
        let step = (dir.trunc::<u8>()).wrapping_add(2);
        a.id = r.second.id;
        b.id = r.second.value.cast_unsigned();
        a.rotation = r.second.a;
        b.rotation = r.second.b;
        if sign < 0 {
            a.rotation ^= 0x82;
            b.rotation ^= 0x82;
        }
        let a_rot = a.rotation.cast_signed();
        let mut flip = 8u8.wrapping_sub(step);
        let turn = if a_rot < 0 { flip } else { step };
        a.rotation = (a_rot.cast_unsigned()).wrapping_add(turn) & 0x83;
        if (b.rotation.cast_signed()) >= 0 {
            flip = step;
        }
        b.rotation = b.rotation.wrapping_add(flip) & 0x83;
        1
    }

    /// `patch_tile_pair` with both references on the same tSolvedCell. `AdjustTileSubsets` can reach this case through a stale entry an erase left behind.
    /// Loads a's rotation and b's id and rotation before any store, then stores a.id, b.id, a.rot, b.rot, the two `^= 0x82` flips and the two rotations turned back from `dir`, in that order. The cell therefore ends with the replacement's second id and its second rotation turned back twice.
    fn patch_tile_pair_same(
        range: &[NetworkTileConflictRule],
        index: Option<&TilePairIndex>,
        c: &mut SolvedCell,
        dir: i32,
    ) -> i32 {
        let Some((r, sign)) = Self::tile_pair_rule(range, index, c.rotation, c.id, c.rotation, dir) else { return 0 };
        if r.second.id == 0 {
            return 2;
        }
        let step = (dir.trunc::<u8>()).wrapping_add(2);
        c.id = r.second.id;
        c.id = r.second.value.cast_unsigned();
        c.rotation = r.second.a;
        c.rotation = r.second.b;
        if sign < 0 {
            c.rotation ^= 0x82;
            c.rotation ^= 0x82;
        }
        for _ in 0..2 {
            let x = c.rotation;
            let adj = if (x.cast_signed()) < 0 { 8u8.wrapping_sub(step) } else { step };
            c.rotation = x.wrapping_add(adj) & 0x83;
        }
        1
    }

    /// Finds the first rule of `range` whose key line matches the pair, using the sign byte (rule rotation ^ a's rotation at `dir`).
    /// With `index` (B0415), the same first rule comes from [`TilePairIndex::first_match`].
    fn tile_pair_rule(
        range: &[NetworkTileConflictRule],
        index: Option<&TilePairIndex>,
        ar: u8,
        bid: u32,
        br: u8,
        dir: i32,
    ) -> Option<(NetworkTileConflictRule, i8)> {
        let ar = ar.cast_signed();
        let br = br.cast_signed();
        let base = 6u8.wrapping_sub(dir.trunc::<u8>());
        let mut b_turn = 8u8.wrapping_sub(base);
        let a_turn = if ar < 0 { b_turn } else { base };
        if br >= 0 {
            b_turn = base;
        }
        let a_sum = (ar.cast_unsigned()).wrapping_add(a_turn);
        let a_key = a_sum & 0x83;
        let b_key = (br.cast_unsigned()).wrapping_add(b_turn) & 0x83;
        let a_flip = a_key ^ 0x82;
        let b_flip = b_key ^ 0x82;
        if let Some(index) = index {
            let r = range[index.first_match(bid, (a_key, b_key), (a_flip, b_flip))?];
            return Some((r, (r.first.a ^ a_sum).cast_signed()));
        }
        for r in range {
            if bid == r.first.value.cast_unsigned() {
                let sign = (r.first.a ^ a_sum).cast_signed();
                let (key_a, key_b) = if sign < 0 { (a_flip, b_flip) } else { (a_key, b_key) };
                if key_a == r.first.a && (bid == 0 || key_b == r.first.b) {
                    return Some((*r, sign));
                }
            }
        }
        None
    }

    // ---- bridges ----

    /// Static: clears both lists. The index of every type with the water flag set goes into `water`, and the index of every type with the land flag set goes into `land`.
    pub fn identify_water_and_land_bridge_types(
        types: Option<&[NetworkBridgeTypeInfo]>,
        water: &mut Vec<i32>,
        land: &mut Vec<i32>,
    ) {
        let flags: Option<Vec<(bool, bool)>> = types.map(|t| t.iter().map(|b| (b.flag_100, b.flag_101)).collect());
        Self::identify_water_and_land_bridge_types_by(flags.as_deref(), water, land);
    }

    /// Computes the same split using the (land, water) flags of each type.
    pub fn identify_water_and_land_bridge_types_by(
        flags: Option<&[(bool, bool)]>,
        water: &mut Vec<i32>,
        land: &mut Vec<i32>,
    ) {
        water.clear();
        land.clear();
        let Some(flags) = flags else { return };
        // `(end - begin) >> 9` as int.
        let n = flags.len().trunc::<i32>();
        let mut i = 0i32;
        while i < n {
            let (f100, f101) = flags[i.wrap::<usize>()];
            if f100 {
                land.push(i);
            }
            if f101 {
                water.push(i);
            }
            i += 1;
        }
    }

    /// Static: for each of the `rows * cols` pieces and each corner (see `K_DELTA_FOR_POS`), takes the minimum of the piece's cable height and a catenary value `(cosh-like (e^t + e^-t - 2) / 1.0861612696304876) * (1 - sag) + sag`. The span runs from the first piece to the last (`pieces[cols * (rows - 1)]`), and `t` is the position along the span.
    pub fn plot_bridge_suspension_wires(pieces: &mut [BridgePiece], rows: i32, cols: i32, sag: f32, mode: i32) {
        // Corner offsets (x, z) of the four corners of a cell, in order.
        const K_DELTA_FOR_POS: [[f32; 2]; 4] = [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]];
        // Normalising divisor of the catenary sag curve.
        const DIV: f64 = 1.0861612696304876;
        let x0 = pieces[0].x;
        let z0 = pieces[0].z;
        let x1 = pieces[(cols as isize).cast_unsigned()].x;
        let dz = (pieces[(cols as isize).cast_unsigned()].z.cast_signed()).wrapping_sub(z0.cast_signed());
        let dx = x1.wrapping_sub(x0);
        let last = &pieces[(cols.wrapping_mul(rows.wrapping_sub(1)) as isize).cast_unsigned()];
        let (last_x, last_z) = (last.x, last.z);
        let mut fx0 = x0.to_f32_lossy();
        let mut fx1 = last_x.to_f32_lossy();
        if (x1.cast_signed()) > (x0.cast_signed()) {
            fx1 += 1.0;
        } else if x1 != x0 {
            fx0 += 1.0;
        }
        let mut fz0 = z0.to_f32_lossy();
        let mut fz1 = last_z.to_f32_lossy();
        if dz > 0 {
            fz1 += 1.0;
        } else if dz != 0 {
            fz0 += 1.0;
        }
        let ux = dx.cast_signed().to_f32_lossy();
        let uz = dz.to_f32_lossy();
        match mode {
            0 => {
                fz0 = fz0 * uz + fx0 * ux;
                fz1 = (fx1 * ux + fz1 * uz) + -0.5;
            }
            2 => {
                let proj_last = fx1 * ux + fz1 * uz;
                fz1 = fx0 * ux + fz0 * uz + 0.5;
                fz0 = proj_last;
            }
            1 => {
                let mid = (fx0 + fx1) * ux + (fz0 + fz1) * uz;
                fz0 = mid * 0.5;
                fz1 = (fx1 * ux + fz1 * uz) + -0.5;
            }
            _ => {}
        }
        let n = cols.wrapping_mul(rows);
        if n <= 0 {
            return;
        }
        let span = fz1 - fz0;
        let inv_sag = 1.0f32 - sag;
        for p in pieces.iter_mut().take(n.cast_unsigned() as usize) {
            let px = p.x.to_f32_lossy();
            let pz = p.z.to_f32_lossy();
            for (k, d) in K_DELTA_FOR_POS.iter().enumerate() {
                let sx = d[0] + px;
                let sz = d[1] + pz;
                let t = (sx * ux + sz * uz - fz0) / span;
                let e_pos = expf(t);
                let e_neg = expf(-t);
                let cosh_val = (((f64::from(e_neg + e_pos)) + -2.0) / DIV).to_f32_lossy() * inv_sag;
                let catenary = cosh_val + sag;
                if p.cable[k] > catenary {
                    p.cable[k] = catenary;
                }
            }
        }
    }
}

/// Whether a drag is straight-only: with a published `straight_only_networks` rule (a mask of network types) and a
/// known `network_type`, whether the type is in the mask; else the placement data's byte (`placement_says`), as in
/// the original.
#[must_use]
pub fn straight_only_by(placement_says: bool, network_type: Option<usize>) -> bool {
    let rule = framework::extension::rules::with_current(|r| r.straight_only_networks);
    match (rule, network_type) {
        (Some(mask), Some(ty)) => {
            u32::try_from(ty).ok().and_then(|ty| mask.checked_shr(ty)).is_some_and(|m| m & 1 != 0)
        }
        _ => placement_says,
    }
}

/// The occupant query margin beside a bridge step, in cells: the published `bridge_step_lateral_padding` rule (the
/// original's 1 by default).
#[must_use]
pub fn bridge_step_lateral_padding() -> i32 {
    i32::from(framework::extension::rules::with_current(|r| r.bridge_step_lateral_padding))
}

/// Whether a bridge piece whose exemplar has (`has_property`) the 'Bridge Obstruction' property with `value` gets
/// no passage ceiling. The game's answer: the property's presence. It is folded through the [`framework::extension::decide::Site::BridgeObstruction`] decision with
/// `(has_property, value, 0, 0)`.
#[must_use]
pub fn bridge_piece_obstructs(has_property: bool, value: bool) -> bool {
    use framework::extension::decide::{Site, decide_bool};
    decide_bool(Site::BridgeObstruction, [i64::from(has_property), i64::from(value), 0, 0], has_property)
}

/// `expf` as provided by the `x86_64` libm. It is emulated bit for bit in `framework::x86_libm` and checked by the static-helper tests.
use framework::x86_libm::expf;

/// True when the occupant query over the cells from (x0, z0) to (x1, z1), grown by one cell (only in the drag's direction when the padding rule is set), fails or finds nothing. The occupant list is released afterwards.
pub fn is_step_good_for_bridge(
    om: &dyn OccupantManagerInterface,
    filter: Option<&Rc<dyn OccupantFilterInterface>>,
    x0: i32,
    z0: i32,
    x1: i32,
    z1: i32,
) -> bool {
    let mut lo = [(if x1 < x0 { x1 } else { x0 }) - 1, (if z1 < z0 { z1 } else { z0 }) - 1];
    let mut hi = [(if x0 < x1 { x1 } else { x0 }) + 1, (if z0 < z1 { z1 } else { z0 }) + 1];
    let padding = bridge_step_lateral_padding();
    if padding != 1 {
        // The padding rule: the margin beside the step is the padding, while the
        // one in front and behind stays one cell.
        let side = usize::from(!step_bound_pen_dir_is_x());
        lo[side] += 1 - padding;
        hi[side] -= 1 - padding;
    }
    let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
    if !om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&lo), Some(&hi), filter, 0xffff_ffff) {
        return true;
    }
    let empty = list.is_empty();
    om.release_occupant_list(&mut list);
    empty
}

/// Cuts the quad given by `pos` and `uv` (the y of the four vertices, and the v of uv corners 2 and 3) into pieces of at most `len` along the two heights. Each piece is added as four triangles (tri1, tri2, tri1back, tri2back) via `add_part`: the first piece uses `part0`, the rest use `part1`.
#[allow(clippy::too_many_arguments)]
pub fn add_suspended_tile_structures(
    occ: &dyn NetworkOccupantInterface,
    pos: &mut [[f32; 3]; 4],
    uv: &mut [[f32; 2]; 4],
    len: f32,
    base0: f32,
    h0: f32,
    base1: f32,
    h1: f32,
    part0: u32,
    part1: u32,
) {
    add_suspended_tile_structures_with(
        &mut |p, u, t, a| occ.add_part(p, u, t, a),
        pos,
        uv,
        len,
        base0,
        h0,
        base1,
        h1,
        part0,
        part1,
    );
}

/// The part-adding step: positions, UVs, the index triple and the flags.
type SuspendedPartFn<'a> = dyn FnMut(&[[f32; 3]], &[[f32; 2]], &[u32; 3], u32) + 'a;

/// A footprint cell of an intersection rule: x, y and the tile's cell offset and rotation, when it has one.
type IntRuleCell = (i32, i32, Option<(u32, u8)>);

/// The part-adding step is passed in as a closure.
#[allow(clippy::too_many_arguments)]
pub fn add_suspended_tile_structures_with(
    add_part: &mut SuspendedPartFn<'_>,
    pos: &mut [[f32; 3]; 4],
    uv: &mut [[f32; 2]; 4],
    x1: f32,
    x2: f32,
    x3: f32,
    x4: f32,
    x5: f32,
    straight_part: u32,
    diagonal_part: u32,
) {
    // tri1, tri2, tri1back, tri2back (function statics), read from the binary.
    const TRIS: [[u32; 3]; 4] = [[0, 1, 2], [2, 1, 3], [0, 2, 1], [2, 3, 1]];
    let mut quad = |pos: &[[f32; 3]; 4], uv: &[[f32; 2]; 4], part: u32| {
        for t in &TRIS {
            add_part(&pos[..], &uv[..], t, part);
        }
    };
    if x1 > x3 && x1 > x5 {
        uv[2][1] = x3 / x1;
        uv[3][1] = x5 / x1;
        let mid_y = x2 + x3;
        pos[0][1] = mid_y;
        let right_y = x4 + x5;
        pos[1][1] = right_y;
        pos[2][1] = mid_y - x3;
        pos[3][1] = right_y - x5;
        quad(pos, uv, straight_part);
        return;
    }
    let min_xz = if x5 < x3 { x5 } else { x3 };
    let min_x = if min_xz < x1 { min_xz } else { x1 };
    let ratio = min_x / x1;
    uv[2][1] = ratio;
    uv[3][1] = ratio;
    let top_y = x2 + x3;
    pos[0][1] = top_y;
    let bot_y = x4 + x5;
    pos[1][1] = bot_y;
    pos[2][1] = top_y - min_x;
    pos[3][1] = bot_y - min_x;
    quad(pos, uv, straight_part);
    let mut rem_a = x3 - min_x;
    let mut rem_b = x5 - min_x;
    if !(rem_b > 0.0) && !(rem_a > 0.0) {
        return;
    }
    loop {
        let step_a = if rem_a < x1 { rem_a } else { x1 };
        let step_b = if rem_b < x1 { rem_b } else { x1 };
        uv[2][1] = step_a / x1;
        uv[3][1] = step_b / x1;
        let top_d = rem_a + x2;
        pos[0][1] = top_d;
        let bot_d = rem_b + x4;
        pos[1][1] = bot_d;
        pos[2][1] = top_d - step_a;
        pos[3][1] = bot_d - step_b;
        quad(pos, uv, diagonal_part);
        rem_a -= step_a;
        rem_b -= step_b;
        if !(rem_b > 0.0) && !(rem_a > 0.0) {
            return;
        }
    }
}

/// Appends the network's name to `s`. Nothing is appended for types past 12.
pub fn append_network_name(s: &mut EngineString, t: i32) {
    let name = match t {
        0 => "Road",
        1 => "Rail",
        2 => "Highway",
        3 => "Street",
        4 => "Pipe",
        5 => "PowerLine",
        6 => "Avenue",
        7 => "Subway",
        8 => "LightRail",
        9 => "Monorail",
        10 => "OneWayRoad",
        11 => "DirtRoad",
        12 => "GroundHighway",
        _ => return,
    };
    s.append(name);
}

// ---------------------------------------------------------------------------------------------
// R9-O0-22a: cell info, cost of the solution, highway intersections and tunnels.
// ---------------------------------------------------------------------------------------------

/// Height offset of the untextured preview cells, indexed by network type.
pub const K_ALTITUDE_FOR_NETWORK_TYPE: [f32; 13] = [0.0, 0.0, 15.5, 0.0, 0.0, 0.0, 0.0, 0.0, 15.5, 15.5, 0.0, 0.0, 0.0];

/// Class id for highway intersection pieces, which are created as prebuilt-model network occupants.
pub const CLSID_HIGHWAY_INTERSECTION_PIECE: u32 = 0x49c1_a034;
/// Class id of the tunnel pieces (the network tunnel occupant). It is also the interface id queried when tunnel pieces are inserted.
pub const CLSID_TUNNEL_PIECE: u32 = crate::network_tunnel_occupant::CLSID_TUNNEL_OCCUPANT;
/// Flags passed as the last argument when setting the exemplar for highway intersection occupants.
pub const HIGHWAY_INTERSECTION_EXEMPLAR_FLAGS: u32 = 0xa843_4037;
/// Colour of the untextured tunnel preview cells.
pub const TUNNEL_PREVIEW_COLOR: u32 = 0x8000_ff00;

/// A tunnel (16 bytes, held in a vector on the tool): the heights of its two mouths and the dragged steps where they are.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tunnel {
    /// The height at the first step.
    pub elevation0: f32,
    /// The height at the last step.
    pub elevation1: f32,
    /// The first step.
    pub first_step: i32,
    /// The last step.
    pub last_step: i32,
}

/// An immovable portion (16 bytes). One is pushed per tunnel when tunnel elevation constraints are copied into cell info.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImmovablePortion {
    pub first_step: i32,
    pub last_step: i32,
    pub elevation0: f32,
    pub elevation1: f32,
}

/// A bridge (56 bytes, held in a vector on the tool). It holds only the members the solution cost calculation reads, and the pieces (R-O0-01d).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bridge {
    /// The network type.
    pub network_type: u32,
    /// The first step.
    pub first_step: u32,
    /// The last step.
    pub last_step: u32,
    /// The bridge type (an index into the network type info table).
    pub bridge_type: i32,
    /// Altitude of the major bridge.
    pub altitude: f32,
    /// Reference altitude of the major bridge.
    pub reference_altitude: f32,
    /// Byte flag: set when the major bridge is a land bridge.
    pub land_bridge: u8,
    /// A list of bridge pieces (`RemoveBridgePiecesFromSetOfCellsToBeSolved`
    /// reads two fields of each (R-O0-01d).
    pub pieces: Vec<BridgePiece>,
}

/// B0415 (community fix, owner decision): a hash index over one `equal_range` of the tile conflict rules. It answers the linear first-match scan in `patch_tile_pair` in constant time. The linear scan walks the whole range on every patch, so with NAM-scale RUL2 files (thousands of overrides per piece id) `AdjustTileSubsets` spends its whole budget scanning.
/// Exact by construction: a rule `r` (with `r.first.value == b.id`) matches iff `(r.first.a, r.first.b)` is `(v14, v15)` or `(v16, v17)`, and the b side is not compared when `b.id == 0`. The scan picks `(v16, v17)` when the high bits of `r.first.a` and `v13` differ, otherwise `(v14, v15)`. `v14` keeps `v13`'s high bit and `v16 = v14 ^ 0x82` flips it, so the other pair can never match. Keeping the earliest position of each key, and taking the lower of the two keys, gives the rule the scan finds first.
#[derive(Debug, Default)]
pub struct TilePairIndex {
    /// (first.value, first.a, first.b) -> position of the first such rule in the range.
    full: std::collections::HashMap<(u32, u8, u8), usize>,
    /// first.a -> position of the first rule with first.value == 0 (b.id == 0 skips the b side).
    any_b: std::collections::HashMap<u8, usize>,
}

impl TilePairIndex {
    /// Ranges at most this long keep the linear scan (indexing them costs more than it saves).
    pub const MIN_RANGE: usize = 16;

    /// The index of `range`, in its order.
    pub fn build(range: &[NetworkTileConflictRule]) -> Self {
        let mut idx = Self::default();
        for (i, r) in range.iter().enumerate() {
            let value = r.first.value.cast_unsigned();
            idx.full.entry((value, r.first.a, r.first.b)).or_insert(i);
            if value == 0 {
                idx.any_b.entry(r.first.a).or_insert(i);
            }
        }
        idx
    }

    /// The position of the first rule of the range matching neighbor id `bid` with either rotation
    /// pair (`(v14, v15)` or `(v16, v17)` of `PatchTilePair`).
    pub fn first_match(&self, bid: u32, p: (u8, u8), q: (u8, u8)) -> Option<usize> {
        let get = |(a, b): (u8, u8)| {
            if bid == 0 { self.any_b.get(&a).copied() } else { self.full.get(&(bid, a, b)).copied() }
        };
        match (get(p), get(q)) {
            (Some(x), Some(y)) => Some(x.min(y)),
            (x, y) => x.or(y),
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Test-only: how many times `AdjustTileSubsets` skipped a cycle (B0415), so the tests can
    /// show the skip ran.
    pub(crate) static B0415_CYCLE_SKIPS: Cell<u32> = const { Cell::new(0) };
}

thread_local! {
    /// This exists only in Avenue: on while a giant city's first-open replay drags its networks again
    /// ([`with_giant_replay_skip_smooth`]).
    static PORT_GIANT_REPLAY_SKIP_SMOOTH: Cell<bool> = const { Cell::new(false) };
}

/// This exists only in Avenue: runs `f` as a giant city's first-open replay, whose drags lay their pieces on the
/// terrain as it is instead of solving it smooth again ([`NetworkTool::smoothen_network`]). The giant city's terrain
/// is a copy of its source cities' terrain, already graded under every network they had, and the solve took most
/// of the time a converted city spent opening. The switch goes back to what it was when `f` returns or unwinds.
pub fn with_giant_replay_skip_smooth<R>(f: impl FnOnce() -> R) -> R {
    /// Puts the switch back on drop, so a panicking replay never leaves it on for the city played next.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            PORT_GIANT_REPLAY_SKIP_SMOOTH.with(|on| on.set(self.0));
        }
    }
    let _restore = Restore(PORT_GIANT_REPLAY_SKIP_SMOOTH.with(|on| on.replace(true)));
    f()
}

/// This exists only in Avenue: whether drags skip the terrain smoothing solve: inside
/// [`with_giant_replay_skip_smooth`], and never in deterministic runs.
pub fn giant_replay_skip_smooth() -> bool {
    !framework::clock::deterministic() && PORT_GIANT_REPLAY_SKIP_SMOOTH.with(Cell::get)
}

/// A highway intersection (56 bytes): the rule id, the origin cell (x and z), and the dragged step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Intersection {
    /// The key of the intersection rule.
    pub rule: u32,
    /// The origin x.
    pub x: i32,
    /// The origin z.
    pub z: i32,
    /// The dragged step `IdentifyHighwayIntersections` found it at (R-O0-01f).
    pub first_step: i32,
    /// That step + 0x20 from the rule (R-O0-01f).
    pub step_plus_rule_offset: i32,
    /// The dragged step the intersection is at.
    pub step: i32,
    /// The cell ids of the rule's footprint at the origin. They are pushed when highway intersection pieces are removed from the cells still to be solved (R-O0-01d).
    pub cells: Vec<u32>,
}

thread_local! {
    /// The per-type network info table: 13 entries of 384 bytes each.
    static NETWORK_TYPE_INFO: RefCell<Vec<crate::network_tool_read_data::NetworkTypeInfo>> =
        RefCell::new((0..13).map(|_| crate::network_tool_read_data::NetworkTypeInfo::new()).collect());
}

/// Gives access to the network type info table. The table is thread-local (one per thread, used by the game).
pub fn with_s_network_type_info<R>(f: impl FnOnce(&mut [crate::network_tool_read_data::NetworkTypeInfo]) -> R) -> R {
    NETWORK_TYPE_INFO.with(|v| f(&mut v.borrow_mut()))
}

/// Access to the per-thread intersection rule table.
pub fn with_s_intersection_rules<R>(
    f: impl FnOnce(&mut framework::libcxx::UnorderedMap<u32, crate::network_intersections::IntRule>) -> R,
) -> R {
    THREAD_STATE.with(|tls| f(&mut tls.s_intersection_rules.borrow_mut()))
}

/// Cost added per intersection when scoring a solution.
pub fn int_rule_cost(rule: &crate::network_intersections::IntRule) -> u32 {
    rule.cost
}

/// Base piece id that highway intersection insertion adds to the tile's id.
/// Populated when intersection entries are read.
pub fn int_rule_base_piece(rule: &crate::network_intersections::IntRule) -> u32 {
    rule.auto_tile_base
}

/// The members of the cell info struct that the tool reads from the cache's struct (whose trailing
/// block is raw bytes): x, z, the network types, a byte flag, some bytes, the four corner heights,
/// four (min, max) height ranges, and the four vertex indices.
pub trait CellInfoFields {
    fn x(&self) -> u32;
    fn z(&self) -> u32;
    fn network_types(&self) -> u32;
    fn byte18(&self) -> u8;
    /// A byte of the raw-byte block.
    fn byte_at(&self, off: usize) -> u8;
    fn set_byte_at(&mut self, off: usize, v: u8);
    /// A 4-byte word of the raw-byte block (little-endian, as the original's memory).
    fn word_at(&self, off: usize) -> u32;
    fn set_word_at(&mut self, off: usize, v: u32);
    /// 0x60 + 4k
    fn height(&self, k: usize) -> f32 {
        f32::from_bits(self.word_at(0x60 + 4 * k))
    }
    fn set_height(&mut self, k: usize, h: f32) {
        self.set_word_at(0x60 + 4 * k, h.to_bits());
    }
    /// 0xb0 + 4k
    fn vertex(&self, k: usize) -> i32 {
        self.word_at(0xb0 + 4 * k).cast_signed()
    }
}

impl CellInfoFields for NetworkCellInfo {
    fn x(&self) -> u32 {
        self.words_00[0]
    }
    fn z(&self) -> u32 {
        self.words_00[1]
    }
    fn network_types(&self) -> u32 {
        self.words_00[2]
    }
    fn byte18(&self) -> u8 {
        self.words_18[0].trunc::<u8>()
    }
    fn byte_at(&self, off: usize) -> u8 {
        self.bytes_59[off - 0x59]
    }
    fn set_byte_at(&mut self, off: usize, v: u8) {
        self.bytes_59[off - 0x59] = v;
    }
    fn word_at(&self, off: usize) -> u32 {
        let i = off - 0x59;
        u32::from_le_bytes([self.bytes_59[i], self.bytes_59[i + 1], self.bytes_59[i + 2], self.bytes_59[i + 3]])
    }
    fn set_word_at(&mut self, off: usize, v: u32) {
        let i = off - 0x59;
        self.bytes_59[i..i + 4].copy_from_slice(&v.to_le_bytes());
    }
}

/// What the NetworkTool bodies of this file call through `this` (virtual slots a derived tool
/// overrides) or in code another sheet ports; the defaults are the base class's (or that sheet's
/// signature). A derived tool, or a test, installs its own with [`NetworkTool::set_hooks`].
pub trait NetworkToolHooks {
    /// Creates a network occupant for a cell, taking the cell info, an output for the occupant,
    /// a pointer to a three-float array, and an unsigned int.
    fn create_network_occupant(
        &self,
        tool: &NetworkTool,
        cell: &mut NetworkCellInfo,
        out: &mut Option<Rc<dyn NetworkOccupantInterface>>,
        corners: &mut [[f32; 3]; 4],
        clsid: u32,
    ) -> bool {
        tool.create_network_occupant(cell, out, corners, clsid)
    }
    /// SetExemplarForOccupant(NetworkOccupantInterface*, unsigned int, float const*, unsigned char,
    /// unsigned int).
    fn set_exemplar_for_occupant(
        &self,
        tool: &NetworkTool,
        occ: &Rc<dyn NetworkOccupantInterface>,
        exemplar: u32,
        offset: &[f32; 4],
        rotation: u8,
        flags: u32,
    ) {
        tool.set_exemplar_for_occupant(occ, exemplar, offset, rotation, flags);
    }
    /// ClearNetworkOccsFromCell(unsigned int, unsigned int, OccupantFilterInterface*).
    fn clear_network_occs_from_cell(
        &self,
        tool: &NetworkTool,
        x: u32,
        z: u32,
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) {
        tool.clear_network_occs_from_cell(x, z, filter);
    }
    /// Virtual hook that reloads network-specific info for the given id.
    /// Called from init through the vtable.
    fn reload_network_specific_info(&self, tool: &NetworkTool, id: u32) {
        tool.reload_network_specific_info(id);
    }
    /// Creates the occupant type matching the class id: 0 gives a plain network occupant,
    /// 0x49c1a034 a pre-built-model occupant, 0x8a4bd52b a tunnel occupant, and 0x49cc1bcd a bridge occupant.
    fn new_network_occupant(&self, _tool: &NetworkTool, clsid: u32) -> Rc<dyn NetworkOccupantInterface> {
        use crate::network_occupant_prebuilt_com::NetworkOccupantWithPreBuiltModelCom as Pb;
        match clsid {
            0x49c1_a034 => Pb::new_pre_built(),
            0x8a4b_d52b => Pb::new_tunnel(),
            0x49cc_1bcd => Pb::new_bridge(),
            _ => crate::network_occupant_com::NetworkOccupantCom::new(),
        }
    }
    /// Adds a model to the occupant, which is queried for the pre-built-model interface
    /// and returns an `Rc<dyn PreBuiltModelOccupant>`. Reads three floats of `offset`.
    fn add_model(
        &self,
        _tool: &NetworkTool,
        occ: &Rc<dyn NetworkOccupantInterface>,
        exemplar: &Rc<dyn ResExemplarInterface>,
        offset: &[f32; 4],
        rotation: u8,
    ) {
        let pb = qi_pre_built_model_occupant(occ)
            .expect("QI(0x49c1a034) answered without an Rc<dyn PreBuiltModelOccupant> (SetExemplarForOccupant)");
        pb.add_model(Some(exemplar), &[offset[0], offset[1], offset[2]], rotation);
    }
    /// The preview object, handed to the renderer as a 3D view object during init.
    fn preview_view_object(
        &self,
        _tool: &NetworkTool,
        preview: &Rc<RefCell<crate::network_preview::NetworkPreview>>,
    ) -> Option<Rc<dyn ViewObject3DInterface>> {
        Some(crate::network_preview::preview_view_object(preview))
    }
    /// Reads the u32 at byte offset 0x14 of the renderer's draw context, which init stores for later use.
    /// The draw context keeps its fields as f4 values from 0x04 to 0x24; index 4 is the zoom.
    fn draw_context_f14(&self, _tool: &NetworkTool, ctx: &Rc<DrawContext>) -> u32 {
        ctx.view_params.get()[4]
    }
    /// Creates a network occupant during init, then on its occupant interface adds a reference,
    /// calls the init and shutdown hooks, and releases it.
    fn touch_network_occupant(&self, _tool: &NetworkTool) {
        let o: Rc<dyn OccupantInterface> = crate::network_occupant_com::NetworkOccupantCom::new();
        o.init();
        o.shutdown();
    }
    /// The message target that init registers with the message service for notifications.
    fn message_target(&self, tool: &NetworkTool) -> framework::message2::TargetRef {
        tool.message_target_self
            .borrow()
            .as_ref()
            .and_then(std::rc::Weak::upgrade)
            .expect("cSC4NetworkTool+0x8: no cIGZMessageTarget2 installed (SC4NetworkTool::set_message_target)")
    }
    /// Computes and stores the cell info for `id`: stores the cell in `world_cache` (true) or gives
    /// none.
    fn compute_and_store_cell_info(&self, tool: &NetworkTool, id: u32) -> bool {
        tool.compute_and_store_cell_info(id)
    }
    /// Recomputes the shear transform on the newly created occupant.
    fn recompute_shear_transform(&self, _tool: &NetworkTool, occ: &Rc<dyn NetworkOccupantInterface>) {
        let pb = qi_pre_built_model_occupant(occ)
            .expect("QI(0x49c1a034) answered without an Rc<dyn PreBuiltModelOccupant> (CreateNetworkOccupant)");
        pb.recompute_shear_transform();
    }
    /// Erases the given position from the network preview.
    fn preview_erase(&self, tool: &NetworkTool, pos: &GridPoint<i32>) {
        if let Some(p) = tool.preview.borrow().as_ref() {
            p.borrow_mut().erase(pos);
        }
    }
    /// Adds an untextured selection at the given position to the network preview.
    fn preview_add_untextured_selection(
        &self,
        tool: &NetworkTool,
        pos: &GridPoint<i32>,
        color: u32,
        heights: Option<&[f32; 4]>,
        offset: f32,
        flat: bool,
    ) {
        if let Some(p) = tool.preview.borrow().as_ref() {
            p.borrow_mut().add_untextured_selection(pos, color, heights, offset, flat);
        }
    }
    /// Virtual hook that adds a preview for a cell and its solved state.
    /// Called through the vtable by `insert_occupants_for_solved_cells`.
    fn add_cell_preview(&self, tool: &NetworkTool, cell: &NetworkCellInfo, solved: &SolvedCell) {
        tool.add_cell_preview(cell, solved);
    }
    /// Inserts the network occupant for a cell, taking the cell info, the solved cell, and an
    /// output list of occupants.
    fn insert_network_occupant(
        &self,
        tool: &NetworkTool,
        cell: &mut NetworkCellInfo,
        solved: &SolvedCell,
        list: Option<&mut Vec<Rc<dyn NetworkOccupantInterface>>>,
    ) {
        tool.insert_network_occupant(cell, solved, list);
    }
    /// Returns the network height for a given terrain height.
    fn get_network_height_for_terrain_height(&self, tool: &NetworkTool, h: f32) -> f32 {
        tool.get_network_height_for_terrain_height(h)
    }
    /// Returns the network vertex height for a vertex index (R-O0-04d).
    fn get_network_vertex_ht(&self, tool: &NetworkTool, vert: i32) -> f32 {
        tool.get_network_vertex_ht(vert)
    }
    /// Non-virtual lookup of an existing occupant by position and filter.
    /// The mark-existing-occupants-as-newly-solved functions go through it so tests can substitute an occupant.
    /// Virtual: inserts occupants for the solved cells into the list, optionally destroying existing ones.
    /// Called through the vtable by the destroy-and-resolve path.
    fn insert_occupants_for_solved_cells(
        &self,
        tool: &NetworkTool,
        cells: &mut Vec<SolvedCell>,
        list: Option<&mut Vec<Rc<dyn NetworkOccupantInterface>>>,
        preview_only: bool,
    ) {
        tool.insert_occupants_for_solved_cells(cells, list, preview_only);
    }
    fn get_network_occupant(
        &self,
        tool: &NetworkTool,
        x: u32,
        z: u32,
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
        out: &mut Option<Rc<dyn NetworkOccupantInterface>>,
    ) -> bool {
        tool.get_network_occupant(x, z, filter, out)
    }
    /// Returns whether bridges are allowed (R-O0-01e).
    /// Used when finding bridge cells and land bridge cells.
    fn allow_bridges(&self, tool: &NetworkTool) -> bool {
        tool.allow_bridges()
    }
    /// Returns whether tunnels are allowed (R-O0-01e).
    /// Used when finding tunnel cells.
    fn allow_tunnels(&self, tool: &NetworkTool) -> bool {
        tool.allow_tunnels()
    }
    /// Builds a parametric bridge.
    /// Not virtual: land-bridge creation and bridge-cell identification call it through this seam so tests can substitute it.
    fn construct_parametric_bridge(&self, tool: &NetworkTool, bridge: &mut Bridge) {
        tool.construct_parametric_bridge(bridge);
    }
    /// Builds a specialized bridge from the given specialization.
    /// Not virtual: the same substitution seam as the parametric bridge constructor.
    fn construct_specialized_bridge(
        &self,
        tool: &NetworkTool,
        bridge: &mut Bridge,
        spec: &crate::network_tool_read_data::NetworkBridgeSpecialization,
    ) {
        tool.construct_specialized_bridge(bridge, spec);
    }
    /// Runs the network-specific placement for the two flags (R-O0-01f).
    fn do_network_specific_placement(&self, tool: &NetworkTool, a: bool, b: bool) -> bool {
        tool.do_network_specific_placement(a, b)
    }
    /// Virtual check of whether tiles of the given network type can be supported on the terrain.
    fn can_tiles_be_supported_on_terrain(&self, tool: &NetworkTool, network_type: u32) -> bool {
        tool.can_tiles_be_supported_on_terrain(network_type)
    }
    /// Updates the terrain heights and records the changed cells in the given list (R-O0-01f).
    fn update_terrain_heights(&self, tool: &NetworkTool, changed: &mut Vec<u32>) {
        tool.update_terrain_heights(changed);
    }
    /// Checks for reserved tiles for the given network type, writing the count into `count`
    /// (R-O0-01f).
    fn check_for_reserved_tiles(&self, tool: &NetworkTool, count: &mut i32, network_type: u32, skip_steps: bool) {
        tool.check_for_reserved_tiles(count, network_type, skip_steps);
    }
    /// Virtual check for good terrain, updating the count through the reference.
    fn check_for_good_terrain(&self, tool: &NetworkTool, count: &mut i32) {
        tool.check_for_good_terrain(count);
    }
    /// Virtual: creates cell infos for the tiles currently being placed, for the given network type.
    fn create_cell_infos_for_current_placement_tiles(&self, tool: &NetworkTool, network_type: u32) {
        tool.create_cell_infos_for_current_placement_tiles(network_type);
    }
    // Direct callee of place_network; the default is the real call, so tests can intercept and log it.
    // Pushes the world cache.
    fn world_cache_push(&self, tool: &NetworkTool) {
        tool.world_cache.borrow_mut().push();
    }
    /// Direct callee of `place_network`; the default is the real call, so tests can intercept and log it.
    /// Pops the world cache.
    fn world_cache_pop(&self, tool: &NetworkTool) {
        tool.world_cache.borrow_mut().pop();
    }
    /// Direct callee of `place_network`; the default is the real call, so tests can intercept and log it.
    /// Resets the solved cell ids in the world cache.
    fn reset_solved_cell_ids(&self, tool: &NetworkTool) {
        tool.world_cache.borrow_mut().reset_solved_cell_ids();
    }
    /// Identifies tunnel cells, updating the count through the reference.
    fn identify_tunnel_cells(&self, tool: &NetworkTool, count: &mut i32) {
        tool.identify_tunnel_cells(count);
    }
    /// Identifies bridge cells for the network type, updating the count through the reference.
    fn identify_bridge_cells(&self, tool: &NetworkTool, count: &mut i32, network_type: u32) {
        tool.identify_bridge_cells(count, network_type);
    }
    /// Identifies land-bridge cells for the given count and network type.
    fn identify_land_bridge_cells(&self, tool: &NetworkTool, count: i32, network_type: u32) {
        tool.identify_land_bridge_cells(count, network_type);
    }
    /// Debug helper that dumps edge types under the given name.
    fn debug_dump_edge_types(&self, tool: &NetworkTool, name: &str) {
        tool.debug_dump_edge_types(name);
    }
    /// Builds the set of cells that need solving.
    fn build_set_of_cells_to_be_solved(&self, tool: &NetworkTool) {
        tool.build_set_of_cells_to_be_solved();
    }
    /// Virtual start-of-placement hook, called by `place_network` through the vtable.
    fn start_placing(&self, tool: &NetworkTool) {
        tool.start_placing();
    }
    /// Marks position-changed existing occupants as newly solved.
    fn mark_position_changed_existing_occupants_as_newly_solved(&self, tool: &NetworkTool) {
        tool.mark_position_changed_existing_occupants_as_newly_solved();
    }
    /// Marks occupants whose terrain changed, for the given vertices, as newly solved.
    fn mark_terrain_changed_existing_occupants_as_newly_solved(&self, tool: &NetworkTool, verts: &[u32]) {
        tool.mark_terrain_changed_existing_occupants_as_newly_solved(verts);
    }
    /// Updates the position-changed previews for previous segments.
    fn update_position_changed_previews_for_previous_segments(&self, tool: &NetworkTool) {
        tool.update_position_changed_previews_for_previous_segments();
    }
    /// Inserts bridge pieces into the optional occupant list.
    fn insert_bridge_pieces(&self, tool: &NetworkTool, list: Option<&mut Vec<Rc<dyn NetworkOccupantInterface>>>) {
        tool.insert_bridge_pieces(list);
    }
    /// Inserts tunnel pieces for the given network type.
    fn insert_tunnel_pieces(&self, tool: &NetworkTool, network_type: u32) {
        tool.insert_tunnel_pieces(network_type);
    }
    /// Inserts highway intersection pieces into the occupant list.
    fn insert_highway_intersection_pieces(
        &self,
        tool: &NetworkTool,
        list: Option<&mut Vec<Rc<dyn NetworkOccupantInterface>>>,
    ) {
        tool.insert_highway_intersection_pieces(list);
    }
    /// Sets the terrain highlight from the given value.
    fn set_terrain_hilight(&self, tool: &NetworkTool, from: i32) {
        tool.set_terrain_hilight(from);
    }
    /// Adds a network segment to the occupant list, recording the dragged steps and points.
    fn crew_add_network_segment(
        &self,
        _tool: &NetworkTool,
        crew: &crate::network_construction_crew::NetworkConstructionCrew,
        crew_hooks: &dyn crate::network_construction_crew::CrewHooks,
        list: &mut Vec<Rc<dyn NetworkOccupantInterface>>,
        steps: &mut [DraggedStep],
        cells: &[GridPoint<u32>],
    ) {
        crew.add_network_segment(crew_hooks, list, steps, cells);
    }
    /// Static helper that marks each occupant in the list as usable or not.
    fn mark_occupants_usable(
        &self,
        _tool: &NetworkTool,
        list: &mut Vec<Rc<dyn NetworkOccupantInterface>>,
        usable: bool,
    ) {
        crate::network_construction_crew::mark_occupants_usable(Some(list), usable);
    }
    /// Marks highway intersection pieces with the flag.
    /// Used by `place_network`'s neighbour retry.
    fn mark_highway_intersection_pieces(&self, tool: &NetworkTool, highway_marked: bool) {
        tool.mark_highway_intersection_pieces(highway_marked);
    }
    /// Tests the intersection rule at the given index at position (x, z).
    /// `identify_highway_intersections` calls it through this seam.
    fn int_rule_test(&self, tool: &NetworkTool, rule: u32, x: i32, z: i32) -> i32 {
        with_s_intersection_rules(|m| {
            m.get_or_insert_with(rule, crate::network_intersections::IntRule::default).test(x, z, tool)
        })
    }
    // Non-virtual callees of PlaceNetwork that are still to be ported; each is a todo! until then.
    // IdentifyStartingConditions(int&).
    fn identify_starting_conditions(&self, tool: &NetworkTool, count: &mut i32) {
        tool.identify_starting_conditions(count);
    }
    /// Virtual `ClearCellPreviews()`, called by `PlaceAllSegments`.
    fn clear_cell_previews(&self, tool: &NetworkTool) {
        tool.clear_cell_previews();
    }
    /// Virtual `ClearOccupantHighlights()`, reached through the vtable from Shutdown, Reset, `UpdateOccupantHighlights` and `DestroyHilightedOccupants`.
    fn clear_occupant_highlights(&self, tool: &NetworkTool) {
        tool.clear_occupant_highlights();
    }
    /// Virtual `SetQuadTrianglesToDraw(NetworkOccupantInterface*, TileNeighborhoodCompact const&)`, called through the vtable by `InsertNetworkOccupant`.
    fn set_quad_triangles_to_draw(
        &self,
        tool: &NetworkTool,
        occ: &Rc<dyn NetworkOccupantInterface>,
        nb: &TileNeighborhoodCompact,
    ) {
        tool.set_quad_triangles_to_draw(&**occ, nb);
    }
    /// Virtual `IsStoppedByWater()`, used by `IdentifyStartingConditions` and `CheckForGoodTerrain`.
    fn is_stopped_by_water(&self, tool: &NetworkTool) -> bool {
        tool.is_stopped_by_water()
    }
    /// Virtual `ShouldAutoConnect()`, used by `ComputeDraggedCells`.
    fn should_auto_connect(&self, tool: &NetworkTool) -> bool {
        tool.should_auto_connect()
    }
    /// Virtual `TestForAutoConnectOccupant(int, int)`, used by `ComputeDraggedCells`.
    fn test_for_auto_connect_occupant(&self, tool: &NetworkTool, x: i32, z: i32) -> bool {
        tool.test_for_auto_connect_occupant(x, z)
    }
    /// The `CrewHooks` of the NetworkConstructionCrew `PlaceAllSegments` makes (the port's crew
    /// takes its SL services through them; R-O0-01h).
    fn construction_crew_hooks(&self, _tool: &NetworkTool) -> Rc<dyn crate::network_construction_crew::CrewHooks> {
        Rc::new(crate::network_construction_crew::BaseCrewHooks)
    }
    fn update_occupant_highlights(&self, tool: &NetworkTool, count: i32) -> i32 {
        tool.update_occupant_highlights(count)
    }
    fn destroy_hilighted_occupants(&self, tool: &NetworkTool) {
        tool.destroy_hilighted_occupants();
    }
    fn mark_neighbor_connections(&self, tool: &NetworkTool) {
        tool.mark_neighbor_connections();
    }
    /// Forwards to the network preview's `AddTexturedSelection`, used by `AddCellPreview`.
    #[allow(clippy::too_many_arguments)]
    fn preview_add_textured_selection(
        &self,
        tool: &NetworkTool,
        pos: &GridPoint<i32>,
        color: u32,
        heights: &[f32; 4],
        key: &PersistResourceKey,
        rotation: i32,
        flip: bool,
        flat: bool,
        altitude: f32,
    ) {
        if let Some(p) = tool.preview.borrow().as_ref() {
            p.borrow_mut().add_textured_selection(pos, color, Some(heights), key, rotation, flip, altitude, flat);
        }
    }
    fn smoothen_network(&self, tool: &NetworkTool, pass: i32) -> bool {
        tool.smoothen_network(pass)
    }
    /// Virtual `PropagateSolvedCellsForSmoothing()`, used by `SmoothenNetwork`.
    fn propagate_solved_cells_for_smoothing(&self, tool: &NetworkTool) {
        tool.propagate_solved_cells_for_smoothing();
    }
    /// Virtual `ApplyPlaneConstraintToRegularCells(Vec<ImmovablePortion>&)`, used by `SmoothenNetwork`.
    fn apply_plane_constraint_to_regular_cells(&self, tool: &NetworkTool, portions: &mut Vec<ImmovablePortion>) {
        tool.apply_plane_constraint_to_regular_cells(portions);
    }
    fn attempt_neighbor_connections(&self, tool: &NetworkTool, connect: bool, network_type: u32) -> bool {
        tool.attempt_neighbor_connections(connect, network_type)
    }
    fn place_neighbor_connections(&self, tool: &NetworkTool) {
        tool.place_neighbor_connections();
    }
    /// Clears the failure reason (R-O0-01g).
    fn clear_failure_reason(&self, tool: &NetworkTool) {
        tool.clear_failure_reason();
    }
    /// Virtual `DrawNetworkLine(...)`, used by `PlaceNetworkOccupants`. Still a todo! until it is ported; once it is, replace this with `tool.draw_network_line(..)`.
    fn draw_network_line(
        &self,
        tool: &NetworkTool,
        p0: &mut GridPoint<u32>,
        p1: &mut GridPoint<u32>,
        b: bool,
        network_type: u32,
    ) -> bool {
        tool.draw_network_line(p0, p1, b, network_type)
    }
    /// Virtual `InsertRangeConstraintsForCell(unsigned int)`, used by `InsertConstraintsForCellsToBeSmoothed`.
    fn insert_range_constraints_for_cell(&self, tool: &NetworkTool, cell: u32) {
        tool.insert_range_constraints_for_cell(cell);
    }
    /// Virtual `InsertNetworkSpecificConstraintsForCell(unsigned int)`, used by `InsertConstraintsForCellsToBeSmoothed`.
    fn insert_network_specific_constraints_for_cell(&self, tool: &NetworkTool, cell: u32) {
        tool.insert_network_specific_constraints_for_cell(cell);
    }
    /// Not virtual. `DestroyOccupantsAndResolve` calls it through this seam, so tests can stop at the solver.
    fn solve_network(&self, tool: &NetworkTool, preferred: i32, retry_subsets: bool) -> i32 {
        tool.solve_network(preferred, retry_subsets)
    }
    /// Non-virtual; forwards to the preview's `AdjustCellHeights`, used by `UpdatePositionChangedPreviewsForPreviousSegments`. The preview pointer is not null-checked.
    fn preview_adjust_cell_heights(&self, tool: &NetworkTool, pos: &GridPoint<i32>, heights: &[f32; 4], flat: bool) {
        let p = tool.preview.borrow().clone().expect("cSC4NetworkTool+0x430 (preview)");
        p.borrow_mut().adjust_cell_heights(pos, Some(heights), flat);
    }
}

/// The base class's [`NetworkToolHooks`].
pub struct BaseNetworkToolHooks;
impl NetworkToolHooks for BaseNetworkToolHooks {}

impl NetworkTool {
    /// Creates a new UI tool, calls its Init with the tool's interface handle `this` (supplied by the caller), and returns it. It never fails.
    /// The constructor is `new_rc` in `network_tool_ui.rs`; the reference count increment is the `Rc` itself.
    pub fn get_ui_tool(&self, this: Option<Rc<dyn NetworkToolInterface>>) -> Rc<crate::network_tool_ui::NetworkToolUI> {
        let ui = crate::network_tool_ui::NetworkToolUI::new_rc();
        ui.init(this, self.network_type());
        ui
    }
}

impl NetworkTool {
    /// Installs the overrides of a derived tool (or a test's fakes).
    pub fn set_hooks(&self, hooks: Rc<dyn NetworkToolHooks>) {
        *self.hooks.borrow_mut() = Some(hooks);
    }

    pub(crate) fn hooks(&self) -> Rc<dyn NetworkToolHooks> {
        self.hooks.borrow().clone().unwrap_or_else(|| Rc::new(BaseNetworkToolHooks))
    }

    // Signatures of other fichas' functions (their todo! stays here until they port them).

    /// Initialises the tool, reloading network-specific info through the hooks ([`NetworkToolHooks::reload_network_specific_info`]).
    pub fn init(&self) -> bool {
        let hooks = self.hooks();
        self.init_by(&|id| hooks.reload_network_specific_info(self, id))
    }

    /// Initialises the tool, with `reload` as the virtual `ReloadNetworkSpecificInfo` (a derived tool passes its override).
    /// On the first call: stores the network type info, runs static init if not yet done, and calls reload with the placement exemplar ID for the type.
    /// Creates a new network preview (releasing the old one), initialises it, and adds it as a view object to the renderer at layer 5 with priority 1000 (no null test).
    /// Sets the flag mask to 0x1f4f when bit `type` of 0x1f4f is set, otherwise the per-type flag, and builds an OR filter with that mask.
    /// Copies the type's placement parameters, identifies water and land bridge types, and marks the tool as bridged when the type has bridge types.
    /// Reads the cell and vertex counts from the city and sets the corner offsets.
    /// Caches terrain, the occupant manager and the lot manager. Computes the tangent of the stored angle times the cell width, and reads a draw-context field from the renderer (0 without a renderer or context).
    /// Creates a temporary network occupant. If a message service is present, adds a notification with a fixed ID.
    pub fn init_by(&self, reload: &dyn Fn(u32)) -> bool {
        if self.inited() != 0 {
            return true;
        }
        let t = self.network_type();
        self.store_type_info(Some(t as usize));
        if !sb_inited() {
            Self::static_init();
        }
        reload(K_NETWORK_PLACEMENT_EXEMPLAR_IDS[t as usize]);
        let hooks = self.hooks();
        let preview = Rc::new(RefCell::new(crate::network_preview::NetworkPreview::new()));
        *self.preview.borrow_mut() = Some(preview.clone());
        preview.borrow_mut().init();
        let renderer = sl_renderer().expect("SL::spRenderer null (the original does not test it)");
        let view_object = hooks.preview_view_object(self, &preview);
        renderer.add_view_object(view_object.as_ref(), 5, 1000);
        self.store_network_flags(0x1f4f);
        if (0x1f4f_u64 >> (t & 63)) & 1 == 0 {
            self.store_network_flags(K_FLAG_FOR_NETWORK_TYPE[t as usize]);
        }
        let filter: Rc<dyn OccupantFilterInterface> =
            crate::network_placement_utils::NetworkORFilter::with_flags(self.network_flags());
        *self.occupant_filter.borrow_mut() = Some(filter);
        let has_bridges = with_s_network_type_info(|infos| {
            let ti = &infos[t as usize];
            *self.placement_params.borrow_mut() = placement_params_of(ti);
            Self::identify_water_and_land_bridge_types(
                Some(&ti.bridge_types),
                &mut self.water_bridge_types.borrow_mut(),
                &mut self.land_bridge_types.borrow_mut(),
            );
            !ti.bridge_types.is_empty()
        });
        self.store_has_bridge_types(u8::from(has_bridges));
        let city = ctx().city();
        let cx = city.cell_count_x();
        self.store_cell_count_x(cx.cast_unsigned());
        self.store_vert_count_x(cx.wrapping_add(1));
        let cz = city.cell_count_z();
        self.store_cell_count_z(cz.cast_unsigned());
        self.store_vert_count_z(cz.wrapping_add(1));
        let w = self.vert_count_x();
        let w1 = w.wrapping_add(1);
        self.store_corner_vert_offsets_a([w1, w, w, 0, 0, 1, 1, w1]);
        self.store_corner_vert_offsets_b([1, 1, w1, w1, w, w, 0, 0]);
        let terrain = ctx().try_terrain();
        *self.terrain.borrow_mut() = terrain.clone();
        if let Some(terrain) = &terrain {
            self.store_cell_width(terrain.cell_width());
        }
        *self.occupant_manager.borrow_mut() = ctx().try_occupant_manager();
        *self.lot_manager.borrow_mut() = city.get_lot_manager();
        let m = self.cell_width();
        let slope = self.placement_head_f32(0x18);
        self.store_tunnel_rise_threshold(framework::x86_libm::tanf(slope) * m);
        let f1d8 = match sl_renderer() {
            None => 0,
            Some(r) => match r.get_draw_context() {
                None => 0,
                Some(ctx) => hooks.draw_context_f14(self, &ctx),
            },
        };
        self.store_preview_tile_offset(f1d8);
        hooks.touch_network_occupant(self);
        if let Some(ms2) = sl_ms2() {
            ms2.subscribe::<msg::ViewChanged>(&hooks.message_target(self));
        }
        self.store_inited(1);
        true
    }

    /// The f32 at 0x500 + `off`, in the head of the placement params.
    fn placement_head_f32(&self, off: usize) -> f32 {
        let p = self.placement_params.borrow();
        f32::from_le_bytes([p.head[off], p.head[off + 1], p.head[off + 2], p.head[off + 3]])
    }

    /// Creates a network occupant for a cell and stores it in `out`, `AddRef`'d. Corners come from the cell: (x, h0, z), (x, h1, z+w), (x+w, h2, z+w), (x+w, h3, z). x and z are scaled by `CellWidth`, and the heights are copied raw.
    /// The occupant class is chosen by clsid (0, 0x49c1a034, 0x8a4bd52b, 0x49cc1bcd). Any other clsid leaves it null, and later use of it crashes.
    /// Sequence: if the cell has a building, the cell keeps it and `SetNetworkFlag(cell flags)` runs; otherwise `SetNetworkFlag(flags & 0xc0000)`. Then `Init(corners)`. With a building, `ClearNetworkFlag(0x80000000)`; otherwise `SetNetworkFlag`.
    /// If the occupant supports QI 0x49c1a034, `RecomputeShearTransform` runs. A tunnel gets `SetNetworkFlag(0x1000_0000)` and `ClearNetworkFlag(0x4000)`; otherwise `SetNetworkFlag(0x4000)`.
    /// With a building, `SetEdgeTypesFlag(i, cell edge[i])` is called for each network type in the cell flags, followed by `SetOneWayDirections`. Then `SetCostOfDemolition` (zero-extended) and the Release of the QI.
    /// Always returns true; callers ignore the result.
    pub fn create_network_occupant(
        &self,
        cell: &mut NetworkCellInfo,
        out: &mut Option<Rc<dyn NetworkOccupantInterface>>,
        corners: &mut [[f32; 3]; 4],
        clsid: u32,
    ) -> bool {
        let w = self.terrain().cell_width();
        let x = cell.x().to_f32_lossy() * w;
        let z = cell.z().to_f32_lossy() * w;
        let x1 = x + w;
        let z1 = w + z;
        *corners = [[x, cell.height(0), z], [x, cell.height(1), z1], [x1, cell.height(2), z1], [x1, cell.height(3), z]];
        let hooks = self.hooks();
        let occ = match clsid {
            0
            | CLSID_NETWORK_OCCUPANT_WITH_PRE_BUILT_MODEL
            | CLSID_NETWORK_TUNNEL_OCCUPANT
            | CLSID_NETWORK_BRIDGE_OCCUPANT => hooks.new_network_occupant(self, clsid),
            _ => panic!(
                "CreateNetworkOccupant: clsid {clsid:#x} leaves the occupant null and the original dereferences it"
            ),
        };
        *out = Some(occ.clone());
        let building = self.building() != 0;
        if building {
            let same = cell.occupant.as_ref().is_some_and(|o| std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(&occ)));
            if !same {
                cell.occupant = Some(occ.clone());
            }
            occ.set_network_flag(cell.network_types());
        } else {
            occ.set_network_flag(cell.network_types() & 0xc0000);
        }
        occ.init(corners);
        if building {
            occ.clear_network_flag(0x8000_0000);
        } else {
            occ.set_network_flag(0x8000_0000);
        }
        // QI(0x49c1a034) AddRefs on a hit (released below), as the original.
        let pre_built = qi_pre_built_model_occupant(&occ).is_some();
        if pre_built {
            hooks.recompute_shear_transform(self, &occ);
        }
        if clsid == CLSID_NETWORK_TUNNEL_OCCUPANT {
            occ.set_network_flag(0x1000_0000);
            occ.clear_network_flag(0x4000);
        } else {
            occ.set_network_flag(0x4000);
        }
        if building {
            let types = cell.network_types();
            for (i, flag) in K_FLAG_FOR_NETWORK_TYPE.iter().enumerate() {
                if flag & types != 0 {
                    occ.set_edge_types_flag(
                        NetworkManager_eNetworkType(i.trunc::<u32>()),
                        cell.neighborhoods[i].0.cast_unsigned(),
                    );
                }
            }
            occ.set_one_way_directions(cell.byte_58);
        }
        let cost = {
            let p = self.placement_params.borrow();
            u32::from_le_bytes([p.mida8[0x24], p.mida8[0x25], p.mida8[0x26], p.mida8[0x27]])
        };
        occ.set_cost_of_demolition(i64::from(cost));

        true
    }

    /// If the occupant supports the shear-capable interface, takes the exemplar from `GetOccupantExemplar(exemplar, flags)`, adds it as a model at the offset and rotation, and releases it. Then releases the interface. Does nothing without the interface.
    pub fn set_exemplar_for_occupant(
        &self,
        occ: &Rc<dyn NetworkOccupantInterface>,
        exemplar: u32,
        offset: &[f32; 4],
        rotation: u8,
        flags: u32,
    ) {
        if qi_pre_built_model_occupant(occ).is_none() {
            return;
        }
        if let Some(ex) = self.get_occupant_exemplar(exemplar, flags) {
            self.hooks().add_model(self, occ, &ex, offset, rotation);
        }
    }

    /// Does nothing without a filter. Otherwise lists the cell's occupants with no filter or mask; if that fails, only clears the list.
    /// Occupants matching the filter are removed. For the others, unless the tool type is 4, 5 or 7, power poles (type 0x2890d4de, flag 1 set) on this cell are demolished with flags 0x2001.
    /// Then releases the list and clears it.
    pub fn clear_network_occs_from_cell(&self, x: u32, z: u32, filter: Option<&Rc<dyn OccupantFilterInterface>>) {
        let Some(filter) = filter else {
            return;
        };
        let om = self.occupant_manager.borrow().clone().expect("cSC4NetworkTool+0x88 (occupant manager)");
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let c = [x.cast_signed(), z.cast_signed()];
        if !om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&c), Some(&c), None, 0xffff_ffff) {
            list.clear();
            return;
        }
        for occ in &list.clone() {
            if filter.is_occupant_included(Some(occ)) {
                om.remove_occupant(Some(occ), true, 0);
                continue;
            }
            let t = self.network_type();
            if t <= 7 && (0xb0_u32 >> t) & 1 != 0 {
                continue;
            }
            if occ.get_type() != OCCUPANT_TYPE_POWER_POLE || !occ.is_flag_set(1) {
                continue;
            }
            if let Some(pole) = occ.as_power_pole_occupant() {
                let (mut px, mut pz) = (0i32, 0i32);
                pole.get_cell(&mut px, &mut pz);
                if px.cast_unsigned() == x && pz.cast_unsigned() == z {
                    let demolition = ctx().demolition();
                    demolition.demolish_occupant(
                        true,
                        Some(occ),
                        Demolition_PrivilegeType(1),
                        0x2001,
                        None,
                        false,
                        None,
                    );
                }
            }
        }
        om.release_occupant_list(&mut list);
        list.clear();
    }

    /// Builds a default cell info for `id`: x is the low 16 bits, z the high 16 bits, and the four vertex indices are v, v+W, v+W+1, v+1 with v = W*z+x and W the vertex row width.
    /// If there is no network occupant at the cell, nothing is stored and it returns false.
    /// Otherwise fills the cell from the occupant: edge types for each type 0..=12 it is of, one-way directions, the occupant itself, network flags masked to 0x1fff, the bridge and immovable flags, and the 0x200000 flag, vertex heights, and fixed defaults (0 or -1) for the remaining fields.
    /// Height ranges are set to (-`FLT_MAX`, `FLT_MAX`). Recomputes edges from all types, then stores the cell at `id` in the cache.
    pub fn compute_and_store_cell_info(&self, id: u32) -> bool {
        let mut c = NetworkCellInfo::default();
        let x = id & 0xffff;
        let z = id >> 16;
        c.words_00[0] = x;
        c.words_00[1] = z;
        let w = self.vert_count_x();
        let v = w.wrapping_mul(z.cast_signed()).wrapping_add(x.cast_signed());
        c.set_word_at(0xb0, v.cast_unsigned());
        c.set_word_at(0xb4, v.wrapping_add(w).cast_unsigned());
        c.set_word_at(0xb8, w.wrapping_add(v).wrapping_add(1).cast_unsigned());
        c.set_word_at(0xbc, v.wrapping_add(1).cast_unsigned());
        let filter = self.occupant_filter.borrow().clone();
        let mut occ: Option<Rc<dyn NetworkOccupantInterface>> = None;
        self.hooks().get_network_occupant(self, x, z, filter.as_ref(), &mut occ);
        let Some(o) = occ else { return false };
        for t in 0..=12u32 {
            if o.is_of_type(NetworkManager_eNetworkType(t)) {
                c.neighborhoods[t as usize] =
                    TileNeighborhoodCompact(o.get_edge_types_flag(NetworkManager_eNetworkType(t)));
            }
        }
        c.byte_58 = o.get_one_way_directions().trunc::<u8>();
        c.occupant = Some(o.clone());
        c.words_00[2] = o.get_network_flag() & 0x1fff;
        c.words_18[0] = 0;
        c.words_18[1] = u32::MAX;
        c.set_byte_at(0x59, 1);
        c.set_byte_at(0x5a, u8::from(o.has_network_flag(0x10_0000)));
        c.set_byte_at(0x5b, u8::from(o.is_immovable()));
        c.set_byte_at(0x5c, 0);
        c.set_byte_at(0x5d, 0);
        c.set_byte_at(0x5e, u8::from(o.has_network_flag(0x200000)));
        c.set_byte_at(0x5f, 0);
        c.solved_cell_id = -1;
        let mut h = [0f32; 4];
        o.get_vertex_heights(&mut h);
        for (k, hk) in h.iter().enumerate() {
            c.set_height(k, *hk);
        }
        for k in 0..8 {
            c.set_word_at(0x70 + 4 * (2 * k), 0xff7f_ffff);
            c.set_word_at(0x70 + 4 * (2 * k + 1), 0x7f7f_ffff);
        }
        recompute_edges_01f(&mut c);
        *self.world_cache.borrow_mut().create_cell(id) = c;
        true
    }

    /// Does nothing without a cell.
    /// For a cell without the lot-bound flag: if the immovable flag is set, inserts fixed vertices at their heights. Otherwise, per vertex, one vertex from the fixed set is fixed and the others are added to the solve with range and preferred range constraints, plus a preferred value constraint when flag 0x59 is set.
    /// For a lot-bound cell (flag 0x5e): looks up the lot at (x, z) and its bounding rect (nothing if there is no lot). ORs the 13 per-type edges, clearing bits for neighbours inside the rect; bit k is set when byte k & 7 is nonzero.
    /// Then for each vertex, vertex + 100000 is added and fixed at its height, and the vertex itself is also fixed when the mask meets its per-vertex mask (3, 9, 12, 6).
    pub fn insert_range_constraints_for_cell(&self, id: u32) {
        const K_NEXT_X: [i32; 4] = [-1, 0, 1, 0];
        const K_NEXT_Z: [i32; 4] = [0, -1, 0, 1];
        const K_EDGES_TO_FIX_VERTEX: [u32; 4] = [3, 9, 12, 6];
        let Some(c) = self.copy_cell_info(id) else { return };
        let mut sat = self.satisfier_228.borrow_mut();
        if c.byte_at(0x5e) == 0 {
            if c.byte_at(0x5b) != 0 {
                for k in 0..4 {
                    sat.insert_fixed_vertex(c.vertex(k), c.height(k));
                }
                return;
            }
            for k in 0..4 {
                let v = c.vertex(k);
                if self.smoothing_verts.borrow().contains(&(v.cast_unsigned())) {
                    sat.insert_fixed_vertex(v, c.height(k));
                } else {
                    sat.add_vertex_to_solve(v, c.height(k));
                    let r = |off: usize| f32::from_bits(c.word_at(off + 8 * k));
                    sat.insert_range_constraint(v, r(0x70), r(0x74));
                    sat.insert_preferred_range_constraint(v, r(0x90), r(0x94));
                    if c.byte_at(0x59) != 0 {
                        sat.insert_preferred_value_constraint(v, c.height(k));
                    }
                }
            }
            return;
        }
        let lm = ctx().lot_manager();
        let Some(lot) = lm.get_lot(c.x().cast_signed(), c.z().cast_signed(), false) else { return };
        let mut rect = GridRect::<i32>::default();
        lot.get_bounding_rect(&mut rect);
        let mut edges = 0u32;
        for n in &c.neighborhoods {
            edges |= n.0.cast_unsigned();
        }
        for k in 0..4 {
            let nx = (c.x().cast_signed()).wrapping_add(K_NEXT_X[k]);
            let nz = (c.z().cast_signed()).wrapping_add(K_NEXT_Z[k]);
            let outside = rect.x1 > nx || rect.y1 > nz || nx > rect.x2 || nz > rect.y2;
            if !outside {
                edges &= !(0xffu32 << (8 * k));
            }
        }
        let mask = ((edges & 0x0707_0707).wrapping_add(0x0707_0707) & 0x0808_0808).wrapping_mul(0x0102_0408) >> 27;
        for (k, &edge_bits) in K_EDGES_TO_FIX_VERTEX.iter().enumerate() {
            let v = c.vertex(k);
            sat.add_vertex_to_solve(v.wrapping_add(100000), c.height(k));
            sat.insert_fixed_vertex(v.wrapping_add(100000), c.height(k));
            if mask & edge_bits != 0 {
                sat.add_vertex_to_solve(v, c.height(k));
                sat.insert_fixed_vertex(v, c.height(k));
            }
        }
    }

    /// Passes the closure a mutable reference to the cached cell for `id`, computing and storing it first on a miss, and returns the closure's result. Returns None when there is no cell.
    pub fn get_cell_info<R>(&self, id: u32, f: impl FnOnce(&mut NetworkCellInfo) -> R) -> Option<R> {
        let hit = self.world_cache.borrow_mut().get_cell(id).is_some();
        if !hit && !self.hooks().compute_and_store_cell_info(self, id) {
            return None;
        }
        let mut wc = self.world_cache.borrow_mut();
        wc.get_cell(id).map(f)
    }

    /// Returns a copy of the cell from `get_cell_info`, for bodies that pass it into calls that may reach the cache. [`Self::store_cell_info`] writes it back.
    pub fn copy_cell_info(&self, id: u32) -> Option<NetworkCellInfo> {
        self.get_cell_info(id, |c| c.clone())
    }

    /// Writes a cell taken with [`Self::copy_cell_info`] back into the cache.
    pub fn store_cell_info(&self, id: u32, cell: NetworkCellInfo) {
        *self.world_cache.borrow_mut().create_cell(id) = cell;
    }

    /// The cell id `x | z << 16` of dragged cell `i` (`dragged_cells`), as the original indexes it
    /// (64-bit sign-extended int).
    fn dragged_cell_id(&self, i: i64) -> u32 {
        let c = self.dragged_cells.borrow()[i.wrap::<usize>()];
        c.x.wrapping_add(c.y << 16)
    }

    /// For each tunnel up to the first whose last step is invalid (signed compare against the valid step count), appends an `ImmovablePortion` (steps, heights) to `out`.
    /// Cells of the first step get the first height and cells of the last step get the second, applied to the corner heights and both ends of the four ranges. Cell ranges compare unsigned; a missing cell panics.
    pub fn copy_tunnel_elevation_constraints_into_cell_info(&self, out: &mut Vec<ImmovablePortion>) {
        let n = self.tunnels.borrow().len();
        for ti in 0..n {
            let t = self.tunnels.borrow()[ti];
            if t.last_step >= self.valid_step_count() {
                return;
            }
            out.push(ImmovablePortion {
                first_step: t.first_step,
                last_step: t.last_step,
                elevation0: t.elevation0,
                elevation1: t.elevation1,
            });
            for (step, h) in [(t.first_step, t.elevation0), (t.last_step, t.elevation1)] {
                let s = self.dragged_steps.borrow()[step.wrap::<usize>()];
                let mut i = i64::from(s.first.cast_signed());
                if (s.first) <= s.last {
                    loop {
                        let id = self.dragged_cell_id(i);
                        self.get_cell_info(id, |c| {
                            for k in 0..4 {
                                c.set_word_at(0x74 + 8 * k, h.to_bits());
                                c.set_word_at(0x70 + 8 * k, h.to_bits());
                                c.set_word_at(0x60 + 4 * k, h.to_bits());
                            }
                        })
                        .expect("GetCellInfo (the original writes through the null)");
                        i += 1;
                        if (i.trunc::<u32>()) > self.dragged_steps.borrow()[step.wrap::<usize>()].last {
                            break;
                        }
                    }
                }
            }
        }
    }

    /// Totals the solution cost. For each solved cell with a cell info, adds the highest cost among its network types (unsigned max) when its flag is set and its 0x5a flag is clear, plus the absolute difference between terrain altitude and each corner height.
    /// Then adds each bridge's base cost plus its per-step cost (including the tool's extra per-step cost) times its steps, each tunnel's steps times its per-step cost, and each intersection's rule cost (a rule missing from the table makes the solution unaffordable).
    /// The height sum is scaled and rounded to an integer, then added to the stored cost, saturating at the `u32` range.
    pub fn get_cost_of_solution(&self) -> u32 {
        let mut cost = 0u32;
        let mut diff = 0f32;
        let solved: Vec<u32> = self.solved_cells.borrow().iter().map(|s| s.cell).collect();
        let terrain = self.terrain.borrow().clone();
        for id in solved {
            let Some(cell) = self.copy_cell_info(id) else { continue };
            if cell.byte18() != 0 && cell.byte_at(0x5a) == 0 {
                let types = cell.network_types();
                let mut max = 0u32;
                with_s_network_type_info(|info| {
                    for (i, f) in K_FLAG_FOR_NETWORK_TYPE.iter().enumerate() {
                        if types & f != 0 && max < info[i].value_13c {
                            max = info[i].value_13c;
                        }
                    }
                });
                cost = cost.saturating_add(max);
            }
            for k in 0..4 {
                let alt =
                    terrain.as_ref().expect("cSC4NetworkTool+0x80 (terrain)").get_altitude_by_index(cell.vertex(k));
                let h = cell.height(k);
                let d = if h < alt { alt - h } else { h - alt };
                diff += d;
            }
        }
        let (f5c0, f5c4, f5c8) = {
            let p = self.placement_params.borrow();
            let w = |o: usize| u32::from_le_bytes([p.mida8[o], p.mida8[o + 1], p.mida8[o + 2], p.mida8[o + 3]]);
            (w(0x18), w(0x1c), f32::from_bits(w(0x20)))
        };
        for b in self.bridges.borrow().iter() {
            let (base, per_step) = with_s_network_type_info(|info| {
                let t = &info[b.network_type as usize].bridge_types[b.bridge_type.wrap::<usize>()];
                (t.pair_1b8[0], t.pair_1b8[1])
            });
            let steps = b.last_step.wrapping_sub(b.first_step);
            cost = per_step.saturating_add(f5c0).saturating_mul(steps).saturating_add(cost.saturating_add(base));
        }
        for t in self.tunnels.borrow().iter() {
            cost = cost.saturating_add((t.last_step.wrapping_sub(t.first_step).cast_unsigned()).saturating_mul(f5c4));
        }
        for ix in self.intersections.borrow().iter() {
            // A rule missing from the table (custom rule sets) cannot be priced: the solution becomes unaffordable.
            let c = with_s_intersection_rules(|m| m.get(&ix.rule).map(int_rule_cost)).unwrap_or(u32::MAX);
            cost = cost.saturating_add(c);
        }
        let r = (diff * f5c8 + 12582912.0f32).to_bits();
        let heights = r.wrapping_sub(0x4b40_0000).cast_signed();
        // The stored cost is a signed 64-bit value split in two halves; sum it whole and clamp to the result's range.
        let base = (u64::from(self.cost_base_high()) << 32 | u64::from(self.cost_base())).cast_signed();
        let total = base.saturating_add(i64::from(cost)).saturating_add(i64::from(heights));
        u32::try_from(total.max(0)).unwrap_or(u32::MAX)
    }

    /// Inserts a highway intersection piece. Steps: `CreateNetworkOccupant` (CLSID 0x49c1a034); `GetPosition` (result unused); SetExemplarForOccupant(piece, zero offset, rotation, 0xa8434037); SetQuadDraw(piece, rotation).
    /// Flags: clear 0x2000000 and 0x4000000, set 0x8000000, and set `0x100_0000` when h0 + h2 > h1 + h3. Then `RecomputeShearTransform`, and `SetPathIDOverride` when `path` != 0.
    /// Then ClearNetworkOccsFromCell(x, z), and `InsertOccupant` into the cell, storing the result in it. With `flag`: set `0x1000_0000`, clear 0x4000, set 0x500000. Then SetComplexPieceOrigin(ox, oz). With a list, the piece is pushed to it (`AddRef` through `AsOccupant`).
    /// Panics if `CreateNetworkOccupant` leaves the occupant null.
    #[allow(clippy::too_many_arguments)]
    pub fn insert_highway_intersection_piece(
        &self,
        cell: &mut NetworkCellInfo,
        list: Option<&mut Vec<Rc<dyn NetworkOccupantInterface>>>,
        is_flagged: bool,
        piece: u32,
        rotation: u32,
        ox: i32,
        oz: i32,
        path: u32,
    ) {
        let hooks = self.hooks();
        let mut occ = None;
        let mut corners = [[0f32; 3]; 4];
        hooks.create_network_occupant(self, cell, &mut occ, &mut corners, CLSID_HIGHWAY_INTERSECTION_PIECE);
        let occ = occ.expect("CreateNetworkOccupant (the original calls through the null)");
        let mut pos = [0f32; 3];
        occ.as_occupant().expect("AsOccupant").get_position(&mut pos);
        hooks.set_exemplar_for_occupant(
            self,
            &occ,
            piece,
            &[0.0; 4],
            rotation.trunc::<u8>(),
            HIGHWAY_INTERSECTION_EXEMPLAR_FLAGS,
        );
        occ.set_quad_draw(piece, rotation.trunc::<u8>());
        occ.clear_network_flag(0x0200_0000);
        occ.clear_network_flag(0x0400_0000);
        occ.set_network_flag(0x0800_0000);
        let sum_odd = cell.height(3) + cell.height(1);
        let sum_even = cell.height(2) + cell.height(0);
        if sum_even > sum_odd {
            occ.set_network_flag(0x0100_0000);
        }
        hooks.recompute_shear_transform(self, &occ);
        if path != 0 {
            occ.set_path_id_override(path);
        }
        let filter = self.occupant_filter.borrow().clone();
        hooks.clear_network_occs_from_cell(self, cell.x(), cell.z(), filter.as_ref());
        let om = self.occupant_manager.borrow().clone();
        if let Some(om) = om {
            let r = om.insert_occupant(occ.as_occupant().as_ref(), self.insert_occupant_arg());
            cell.set_byte_at(0x5c, u8::from(r));
        }
        if is_flagged {
            occ.set_network_flag(0x1000_0000);
            occ.clear_network_flag(0x4000);
        }
        occ.set_network_flag(0x0050_0000);
        occ.set_complex_piece_origin(ox, oz);
        if let Some(list) = list {
            // The AddRef through AsOccupant is the clone the list keeps.
            occ.as_occupant().expect("AsOccupant");
            list.push(occ.clone());
        }
    }

    /// Looks up the rule for `id`, inserting an empty rule if missing.
    /// When `build` is set (kept in a field for the duration), every footprint cell with a cell info and a tile gets a highway intersection piece. The piece and rotation come from the rule and tile, with origin (x, z), and the path is none unless the rule's path flag is set, in which case it is the tile's path offset.
    pub fn insert_highway_intersection(
        &self,
        x: i32,
        z: i32,
        rule_id: u32,
        mut list: Option<&mut Vec<Rc<dyn NetworkOccupantInterface>>>,
        build: bool,
        mark_flag: bool,
    ) {
        // Footprint and tiles first (GetTileInfo is pure), so the static is not borrowed while the
        // virtual calls run.
        let (cells, base, f150) = with_s_intersection_rules(|m| {
            let rule = m.get_or_insert_with(rule_id, crate::network_intersections::IntRule::default);
            let cells: Vec<IntRuleCell> = rule
                .footprint
                .iter()
                .map(|p| {
                    (p.x, p.y, rule.get_tile_info(p.x, p.y).map(|t| (t.cell_offset.cast_unsigned(), t.rotation_4)))
                })
                .collect();
            let base =
                if build && cells.iter().any(|c| c.2.is_some()) { Some(int_rule_base_piece(rule)) } else { None };
            (cells, base, rule.value_150)
        });
        let saved = self.building();
        self.store_building(u8::from(build));
        if build {
            for (px, py, tile) in cells {
                let id = (x.wrapping_add(px).cast_unsigned()).wrapping_add((py.wrapping_add(z).cast_unsigned()) << 16);
                let Some(mut cell) = self.copy_cell_info(id) else { continue };
                let Some((t0, t4)) = tile else { continue };
                let piece = base.unwrap_or(0).wrapping_add(t0);
                let path = if f150 == 0 { 0 } else { t0.wrapping_add(f150) };
                self.insert_highway_intersection_piece(
                    &mut cell,
                    list.as_deref_mut(),
                    mark_flag,
                    piece,
                    u32::from(t4),
                    x,
                    z,
                    path,
                );
                self.store_cell_info(id, cell);
            }
        }
        self.store_building(saved);
    }

    /// True when the cell to the left (if x is nonzero) or to the right (if x is not the last column) has a network type outside `types` (low 13 bits).
    pub fn adjacent_horizontally_to_multitype(&self, x: u32, z: u32, types: u32) -> bool {
        let id = x.wrapping_add(z << 16);
        let other = |c: &mut NetworkCellInfo| ((!types & c.network_types()).trunc::<u16>()) & 0x1fff != 0;
        if x != 0 && self.get_cell_info(id.wrapping_sub(1), other) == Some(true) {
            return true;
        }
        if self.cell_count_x().wrapping_sub(1) > x && self.get_cell_info(id.wrapping_add(1), other) == Some(true) {
            return true;
        }
        false
    }

    /// True when the cell above (if z is nonzero) or below (if z is not the last row) has a network type outside `types` (low 13 bits).
    pub fn adjacent_vertically_to_multitype(&self, x: u32, z: u32, types: u32) -> bool {
        let id = x.wrapping_add(z << 16);
        let other = |c: &mut NetworkCellInfo| ((!types & c.network_types()).trunc::<u16>()) & 0x1fff != 0;
        if z != 0 && self.get_cell_info(id.wrapping_sub(0x1_0000), other) == Some(true) {
            return true;
        }
        if self.cell_count_z().wrapping_sub(1) > z && self.get_cell_info(id.wrapping_add(0x1_0000), other) == Some(true)
        {
            return true;
        }
        false
    }

    /// Does nothing without tunnel pieces. Otherwise creates a tunnel occupant, sets its flags, and sets its exemplar for the piece with the rotation from direction plus the piece's rotation. Clears occupants from the cell and inserts the occupant into the occupant manager.
    /// Lowers the two mouth corners by the piece's depth, sets the four corners' heights as terrain altitudes, and raises vertices beyond the mouth to the corner when they are lower.
    /// Redisplays the rect of touched vertices. Returns the occupant, with the reference passed to the caller.
    pub fn insert_tunnel_piece(
        &self,
        dir: u8,
        piece: u8,
        cell: &mut NetworkCellInfo,
    ) -> Option<Rc<dyn NetworkOccupantInterface>> {
        if self.placement_params.borrow().v60.is_empty() {
            return None;
        }
        let hooks = self.hooks();
        let mut occ = None;
        let mut corners = [[0f32; 3]; 4];
        hooks.create_network_occupant(self, cell, &mut occ, &mut corners, CLSID_TUNNEL_PIECE);
        let occ = occ.expect("CreateNetworkOccupant (the original calls through the null)");
        occ.clear_network_flag(0x0200_0000);
        occ.clear_network_flag(0x0400_0000);
        occ.clear_network_flag(0x4000);
        occ.set_network_flag(0x1000_0000);
        let (exemplar, rot, depth) = {
            let p = self.placement_params.borrow();
            let i = piece as usize;
            (p.v60[i], p.v78[i], p.v90[i])
        };
        hooks.set_exemplar_for_occupant(self, &occ, exemplar, &[0.0; 4], dir.wrapping_add(rot.trunc::<u8>()) & 3, 0);
        let filter = self.occupant_filter.borrow().clone();
        hooks.clear_network_occs_from_cell(self, cell.x(), cell.z(), filter.as_ref());
        let om = self.occupant_manager.borrow().clone();
        if let Some(om) = om {
            let r = om.insert_occupant(occ.as_occupant().as_ref(), self.insert_occupant_arg());
            cell.set_byte_at(0x5c, u8::from(r));
        }
        let inv_dir = 3u8.wrapping_sub(dir);
        let c1 = (inv_dir & 3) as usize;
        let c2 = (4u8.wrapping_sub(dir) & 3) as usize;
        let h1 = cell.height(c1) + depth;
        cell.set_height(c1, h1);
        cell.set_height(c2, depth + cell.height(c2));
        // A vertex index is `z * vertices_x + x`: its row is the index divided by the vertex count along x.
        let vx = self.vert_count_x().cast_unsigned();
        let a = cell.vertex(c1).cast_unsigned();
        let b = cell.vertex(c2).cast_unsigned();
        let (xa, xb) = ((a % vx).cast_signed(), (b % vx).cast_signed());
        let (mut x0, mut x1) = (if xb < xa { xb } else { xa }, if xa < xb { xb } else { xa });
        let (za, zb) = ((a / vx).cast_signed(), (b / vx).cast_signed());
        let (mut z0, mut z1) = (if zb < za { zb } else { za }, if za < zb { zb } else { za });
        let terrain = self.terrain();
        for k in 0..4 {
            terrain.set_altitude_by_index(cell.vertex(k), cell.height(k));
        }
        let far_a = (cell.vertex(c1) << 1).wrapping_sub(cell.vertex((inv_dir.wrapping_add(3) & 3) as usize));
        let far_b = (cell.vertex(c2) << 1).wrapping_sub(cell.vertex((inv_dir.wrapping_add(2) & 3) as usize));
        for (v, c) in [(far_a, c1), (far_b, c2)] {
            let alt = terrain.get_altitude_by_index(v);
            let h = cell.height(c);
            if h > alt {
                terrain.set_altitude_by_index(v, h);
                let x = ((v.cast_unsigned()) % (self.vert_count_x().cast_unsigned())).cast_signed();
                if x < x0 {
                    x0 = x;
                }
                if x1 < x {
                    x1 = x;
                }
                let z = ((v.cast_unsigned()) / (self.vert_count_x().cast_unsigned())).cast_signed();
                if z < z0 {
                    z0 = z;
                }
                if z1 < z {
                    z1 = z;
                }
            }
        }
        terrain.begin_long_terrain_operation();
        terrain.redisplay_terrain_rect(true, true, &GridRect { x1: x0, y1: z0, x2: x1, y2: z1 }, 6);
        terrain.end_long_terrain_operation();
        Some(occ)
    }

    /// For each tunnel up to the first whose last step is invalid.
    /// While previewing, every cell of the tunnel's steps is erased from the preview and added untextured with the type's altitude.
    /// When building, the two mouths must share a row (direction 1 or 3) or a column (0 or 2), otherwise it returns. Cells of the first step are marked and get a tunnel piece pushed onto a list. Cells of the last step pair with the list's last entry (popped): each occupant is set as the other's end, and each path info makes tunnel paths between the two ends.
    pub fn insert_tunnel_pieces(&self, network_type: u32) {
        let hooks = self.hooks();
        let n = self.tunnels.borrow().len();
        for ti in 0..n {
            let t = self.tunnels.borrow()[ti];
            if t.last_step >= self.valid_step_count() {
                return;
            }
            let step = |i: i64| self.dragged_steps.borrow()[i.wrap::<usize>()];
            let cell_at = |i: i64| self.dragged_cells.borrow()[i.wrap::<usize>()];
            if self.building() == 0 {
                let mut s = i64::from(t.first_step);
                if t.first_step <= t.last_step {
                    loop {
                        let mut i = step(s).first;
                        if i <= step(s).last {
                            loop {
                                let c = cell_at(i64::from(i.cast_signed()));
                                let pt = GridPoint { x: c.x.cast_signed(), y: c.y.cast_signed() };
                                hooks.preview_erase(self, &pt);
                                hooks.preview_add_untextured_selection(
                                    self,
                                    &pt,
                                    TUNNEL_PREVIEW_COLOR,
                                    None,
                                    K_ALTITUDE_FOR_NETWORK_TYPE[network_type as usize],
                                    false,
                                );
                                i = i.wrapping_add(1);
                                if step(s).last < i {
                                    break;
                                }
                            }
                        }
                        let more = s < i64::from(t.last_step);
                        s += 1;
                        if !more {
                            break;
                        }
                    }
                }
                continue;
            }
            let first = step(i64::from(t.first_step));
            let last = step(i64::from(t.last_step));
            let a = cell_at(i64::from(first.first));
            let b = cell_at(i64::from(last.first));
            let (x18, z19, x20) = (a.x.cast_signed(), a.y.cast_signed(), b.x.cast_signed());
            let mut dir: u8;
            let reversed: bool;
            if z19 == b.y.cast_signed() {
                dir = if x20 <= x18 { 3 } else { 1 };
                reversed = x20 < x18;
            } else {
                if x18 != x20 {
                    return;
                }
                reversed = (b.y.cast_signed()) > z19;
                dir = (u8::from(reversed)) << 1;
            }
            let mut list: Vec<Rc<dyn NetworkOccupantInterface>> = Vec::new();
            let mark = |i: i64| -> NetworkCellInfo {
                let id = self.dragged_cell_id(i);
                let mut cell = self.copy_cell_info(id).expect("GetCellInfo (the original writes through the null)");
                cell.set_byte_at(0x59, 1);
                cell
            };
            // First mouth.
            let s = step(i64::from(t.first_step));
            let rev = ((s.first.cast_signed()) < (s.last.cast_signed())) & reversed;
            let (span, span_end) = if rev {
                (s.last.cast_signed(), s.first.cast_signed())
            } else {
                (s.first.cast_signed(), s.last.cast_signed())
            };
            let lane: i32 = if rev { -1 } else { 1 };
            if span != span_end.wrapping_add(lane) {
                let mut idx = i64::from(span);
                let mut left = span.wrapping_sub(span_end);
                let mut counter: u32 = 0;
                loop {
                    let id = self.dragged_cell_id(idx);
                    let mut cell = mark(idx);
                    if self.building() != 0 {
                        let occ = self.insert_tunnel_piece(dir, counter.trunc::<u8>(), &mut cell);
                        counter += 1;
                        list.push(occ.expect("InsertTunnelPiece (the list keeps the null)"));
                    }
                    self.store_cell_info(id, cell);
                    if left == 0 {
                        break;
                    }
                    idx += i64::from(lane);
                    left = left.wrapping_add(lane);
                }
            }
            // Second mouth.
            let s = step(i64::from(t.last_step));
            let (slot, pos) = (s.first.cast_signed(), s.last.cast_signed());
            let rev = (slot < pos) && !reversed;
            let (anchor, other) = if rev { (pos, slot) } else { (slot, pos) };
            let cursor: i32 = if rev { -1 } else { 1 };
            if anchor != other.wrapping_add(cursor) {
                dir = dir.wrapping_add(2) & 3;
                let mut idx = i64::from(anchor);
                let mut left = anchor.wrapping_sub(other).wrapping_sub(cursor);
                let mut counter: u32 = 0;
                loop {
                    let id = self.dragged_cell_id(idx);
                    let mut cell = mark(idx);
                    if self.building() != 0 {
                        let occ2 = self.insert_tunnel_piece(dir, counter.trunc::<u8>(), &mut cell);
                        self.store_cell_info(id, cell.clone());
                        let occ1 = list.pop().expect("pop_back of an empty list (undefined in the original)");
                        let occ2 = occ2.expect("InsertTunnelPiece (the original QIs the null)");
                        let t1 = occ1.as_tunnel_occupant();
                        if let Some(t1) = t1 {
                            let t2 = occ2.as_tunnel_occupant();
                            if let Some(t2) = t2 {
                                t1.set_other_end_occupant(Some(&occ2));
                                t2.set_other_end_occupant(Some(&occ1));
                                if let Some(pi) = occ1.get_path_info() {
                                    pi.make_tunnel_paths(Some(&occ1), Some(&occ2));
                                }
                                if let Some(pi) = occ2.get_path_info() {
                                    pi.make_tunnel_paths(Some(&occ2), Some(&occ1));
                                }
                            }
                        }
                        counter += 1;
                    } else {
                        self.store_cell_info(id, cell);
                    }
                    idx += i64::from(cursor);
                    left = left.wrapping_add(cursor);
                    if left == 0 {
                        break;
                    }
                }
            }
            list.clear();
        }
    }
}

// ---- T-Networks-01: Init / CreateNetworkOccupant / SetExemplarForOccupant /
// ClearNetworkOccsFromCell ----

/// Placement exemplar IDs by network type. Init passes these to `ReloadNetworkSpecificInfo`.
pub const K_NETWORK_PLACEMENT_EXEMPLAR_IDS: [u32; 13] = [
    0x0781_214f,
    0x0814_e612,
    0xa843_3f6b,
    0x492a_03a3,
    0x0951_17db,
    0x0,
    0x2b73_0a17,
    0x0a36_7ca7,
    0xcb79_e089,
    0xebe0_8882,
    0x8bda_0c2b,
    0xebe0_8cda,
    0x0be0_8c87,
];
/// Class ids that `CreateNetworkOccupant` handles, and the interface query for the occupant with a pre-built model.
pub const CLSID_NETWORK_OCCUPANT_WITH_PRE_BUILT_MODEL: u32 = 0x49c1_a034;
pub const CLSID_NETWORK_TUNNEL_OCCUPANT: u32 = 0x8a4b_d52b;
pub const CLSID_NETWORK_BRIDGE_OCCUPANT: u32 = 0x49cc_1bcd;
/// Occupant type of power poles, which `ClearNetworkOccsFromCell` checks for.
pub const OCCUPANT_TYPE_POWER_POLE: u32 = 0x2890_d4de;
/// Interface id of the power pole occupant.
pub const IID_POWER_POLE_OCCUPANT: u32 = 0xa8c8_6142;

/// Placement parameters copied from the network type info at offsets 0x80 to 0x168: the 38 bytes at 0x80 (a 32-byte copy plus the u64 at 0x9e), the vector at 0xa8, the 32 bytes at 0xc0, the vectors at 0xe0, 0xf8 and 0x110, the 40 bytes at 0x128 and the vector at 0x150.
/// The three padding bytes after the bool at 0xd0 are always zero here, not copied from the type info.
fn placement_params_of(ti: &crate::network_tool_read_data::NetworkTypeInfo) -> NetworkToolPlacementParams {
    fn put(dst: &mut [u8], off: usize, bits: u32) {
        dst[off..off + 4].copy_from_slice(&bits.to_le_bytes());
    }
    let mut p = NetworkToolPlacementParams::default();
    for (i, v) in [
        ti.angles_80[0],
        ti.angles_80[1],
        ti.angles_80[2],
        ti.float_8c,
        ti.float_90,
        ti.float_94,
        ti.angle_98,
        ti.angle_9c,
        ti.float_a0,
    ]
    .iter()
    .enumerate()
    {
        put(&mut p.head, 4 * i, v.to_bits());
    }
    p.head[0x24] = u8::from(ti.flag_a4);
    p.head[0x25] = ti.byte_a5;
    p.v28 = ti.vector_a8.clone();
    for (i, v) in [ti.float_c0, ti.float_c4, ti.float_c8, ti.float_cc].iter().enumerate() {
        put(&mut p.mid40, 4 * i, v.to_bits());
    }
    p.mid40[0x10] = u8::from(ti.flag_d0);
    put(&mut p.mid40, 0x14, ti.value_d4);
    put(&mut p.mid40, 0x18, ti.value_d8);
    put(&mut p.mid40, 0x1c, ti.value_dc);
    p.v60 = ti.vector_e0.clone();
    p.v78 = ti.vector_f8.clone();
    p.v90 = ti.vector_110.clone();
    let words = [
        ti.float_128.to_bits(),
        ti.float_12c.to_bits(),
        ti.value_130,
        ti.value_134,
        ti.value_138,
        ti.value_13c,
        ti.value_140,
        ti.value_144,
        ti.float_148.to_bits(),
        ti.value_14c,
    ];
    for (i, v) in words.iter().enumerate() {
        put(&mut p.mida8, 4 * i, *v);
    }
    p.vd0 = ti.vector_150.clone();
    p
}

/// `SL::spRenderer` as Render3DInterface (the slot is `dyn Any` in av_iface and holds an
/// `Rc<dyn Render3DInterface>`, as in `network_preview.rs`).
fn sl_renderer() -> Option<Rc<dyn Render3DInterface>> {
    let any = ctx().try_renderer()?;
    Some(any.clone())
}

/// `SL::spMS2` (as `network_lot.rs` reads it).
fn sl_ms2() -> Option<Rc<dyn framework::message2::MessageServer2Interface>> {
    ctx().try_ms2()
}

/// Maps each network type to its neighbor connection type (13 entries).
pub const K_NETWORK_TYPE_TO_NEIGHBOR_CONNECTION_TYPE: [u32; 13] = [2, 1, 3, 0, 5, 4, 8, 6, 7, 11, 0, 10, 12];

/// Message target interface of the tool; its `DoMessage` handler is below.
impl framework::message2::MessageTarget2Interface for NetworkTool {
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        self.do_message_2(msg)
    }
}

/// The interface lookup (0x49c1a034) of a network occupant: the concrete
/// NetworkOccupantWithPreBuiltModel face.
fn qi_pre_built_model_occupant(
    occ: &Rc<dyn NetworkOccupantInterface>,
) -> Option<Rc<dyn crate::network_manager::PreBuiltModelOccupant>> {
    framework::concrete_slot::role_of::<dyn crate::network_manager::PreBuiltModelOccupant, _>(occ)
}

// ---------------------------------------------------------------------------------------------
// R8-O0-22a / R8-O0-22b: SetValidStepCount, PlotBridgeCables, BreakIntoStraightAndDiagSegments,
// CheckForReservedTiles (as duas), DebugDumpEdgeTypes.
// ---------------------------------------------------------------------------------------------

/// `mulss` do x86: 0 * inf dá a NaN default 0xffc00000 (o arm64 daria 0x7fc00000).
fn mulss(a: f32, b: f32) -> f32 {
    let r = a * b;
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}

/// `addss` do x86: inf + -inf dá a NaN default 0xffc00000.
fn addss(a: f32, b: f32) -> f32 {
    let r = a + b;
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}

/// `subss` do x86 (inf - inf: NaN default 0xffc00000).
fn subss(a: f32, b: f32) -> f32 {
    let r = a - b;
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc0_0000) } else { r }
}

/// O resultado de `BreakIntoStraightAndDiagSegments` (os seis `int&` de saída, na ordem p4..p9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StraightDiagSegments {
    /// p4: o maior lado + 1.
    pub length: i32,
    /// p5: o tamanho do trecho reto (ou da diagonal pura).
    pub straight: i32,
    /// p6, p7: the directions (0..7) of the first and the second segment.
    pub dir_a: i32,
    pub dir_b: i32,
    /// p8: |dx| <= |dz|; p9: |dx| > |dz|.
    pub z_major: i32,
    pub x_major: i32,
}

impl NetworkTool {
    /// The argument is not read. The highlight is driven by the valid step count at 0xdc.
    /// While the step index is below 0xd4, the first step from 0xdc is skipped unless it is step 0 or the last one.
    /// For each remaining step, from first to last, every dragged cell (at 0xb8) is erased from the preview without a null check, then re-added as an untextured selection with colour 0x80ff0000, height 15.5 for type 2 and 0.0 otherwise, and the flag false.
    pub fn set_terrain_hilight(&self, _n: i32) {
        let mut step = self.valid_step_count();
        let total = self.total_step_count();
        if step >= total {
            return;
        }
        let mut skip = step != 0 && step != total.wrapping_sub(1);
        loop {
            if skip {
                skip = false;
            } else {
                let (first, last) = {
                    let st = self.dragged_steps.borrow();
                    (st[step.wrap::<usize>()].first, st[step.wrap::<usize>()].last)
                };
                if first <= last {
                    let mut i = first;
                    let mut idx = i64::from(first.cast_signed());
                    loop {
                        let pt = {
                            let c = self.dragged_cells.borrow();
                            let p = c[idx.wrap::<usize>()];
                            GridPoint { x: p.x.cast_signed(), y: p.y.cast_signed() }
                        };
                        let preview = self.preview.borrow().clone().expect("cSC4NetworkTool+0x430 (preview)");
                        preview.borrow_mut().erase(&pt);
                        let h = if self.network_type() == 2 { 15.5 } else { 0.0 };
                        preview.borrow_mut().add_untextured_selection(&pt, 0x80ff_0000, None, h, false);
                        idx += 1;
                        i = i.wrapping_add(1);
                        if self.dragged_steps.borrow()[step.wrap::<usize>()].last < i {
                            break;
                        }
                    }
                }
            }
            step += 1;
            if step >= self.total_step_count() {
                break;
            }
        }
    }

    /// Lays out the dragged line from p0 to p1. The dragged steps and cells are cleared, and the drag is split into a straight part and a diagonal part, with the z-major/x-major flag stored at 0xd0.
    /// If the 0x525 flag is set and there is a diagonal part, returns false.
    /// Otherwise computes the dragged cells. When the type's grouping values (0x1c > 1 or 0x20 >= 2) apply, any dragged cell with x >= 0x4ac or z >= 0x4b0 (unsigned) clears the steps and cells, sets the step count to 0 and returns false.
    pub fn draw_network_line(
        &self,
        p0: &mut GridPoint<u32>,
        p1: &mut GridPoint<u32>,
        snap: bool,
        network_type: u32,
    ) -> bool {
        self.dragged_steps.borrow_mut().clear();
        self.store_total_step_count(0);
        self.dragged_cells.borrow_mut().clear();
        let (g1c, g20) = type_info_grouping(network_type);
        let r = self.break_into_straight_and_diag_segments(p0, p1, snap, g1c.cast_signed(), g20.cast_signed());
        self.store_total_step_count(r.length);
        self.store_straight_step_count(r.straight);
        self.store_drag_direction(r.dir_a);
        self.store_drag_direction_after_straight(r.dir_b);
        self.store_drag_start_edge(u8::from(r.x_major != 0));
        if self.straight_only() && self.total_step_count() != self.straight_step_count() {
            return false;
        }
        self.compute_dragged_cells(p0, p1, r.z_major, r.x_major, network_type);
        let (g1c, g20) = type_info_grouping(network_type);
        if g1c > 1 || g20 >= 2 {
            let mut step = 0i32;
            while step < self.total_step_count() {
                let (first, _) = {
                    let st = self.dragged_steps.borrow();
                    (st[step.wrap::<usize>()].first, st[step.wrap::<usize>()].last)
                };
                if first <= self.dragged_steps.borrow()[step.wrap::<usize>()].last {
                    let (w, h) = (self.cell_count_x(), self.cell_count_z());
                    let mut i = first;
                    let mut idx = i64::from(first.cast_signed());
                    loop {
                        let c = self.dragged_cells.borrow()[idx.wrap::<usize>()];
                        if w <= c.x || h <= c.y {
                            self.store_total_step_count(0);
                            self.dragged_steps.borrow_mut().clear();
                            self.dragged_cells.borrow_mut().clear();
                            return false;
                        }
                        idx += 1;
                        i = i.wrapping_add(1);
                        if self.dragged_steps.borrow()[step.wrap::<usize>()].last < i {
                            break;
                        }
                    }
                }
                step += 1;
            }
        }
        true
    }

    /// Smooths the network, given n = the count of solved cells: inserts intersection cells into the solved set, propagates solved cells for smoothing, computes the initial smoothing set for the pass, and resizes the solved cells back to n.
    /// Collects bridge and tunnel elevation constraints and plane constraints into a local list.
    /// Then resets the height solver, initialises it with range 0.0 to the terrain's max height + 20.0, adds constraints for the cells to be smoothed and the intersection constraints, and returns the solve result.
    pub fn smoothen_network(&self, pass: i32) -> bool {
        let hooks = self.hooks();
        let n = self.solved_cells.borrow().len();
        self.insert_intersection_cells_into_solved_set();
        hooks.propagate_solved_cells_for_smoothing(self);
        self.compute_initial_smoothing_set(pass);
        self.solved_cells.borrow_mut().resize(n, SolvedCell::default());
        let mut portions: Vec<ImmovablePortion> = Vec::new();
        self.copy_bridge_elevation_constraints_into_cell_info(&mut portions);
        self.copy_tunnel_elevation_constraints_into_cell_info(&mut portions);
        hooks.apply_plane_constraint_to_regular_cells(self, &mut portions);
        self.satisfier_228.borrow_mut().shutdown();
        let max = self.terrain().max_allowed_height() + 20.0;
        self.satisfier_228.borrow_mut().init(0.0, max);
        // A giant city's first-open replay lays networks on ground its source cities already graded for them: the
        // drag keeps the terrain as it is (the reset solver holds no heights), unless a bridge or a tunnel needs
        // its deck or portal heights solved.
        if giant_replay_skip_smooth() && self.bridges.borrow().is_empty() && self.tunnels.borrow().is_empty() {
            return true;
        }
        {
            let cells = self.smoothing_cells.borrow();
            self.insert_constraints_for_cells_to_be_smoothed(&cells);
        }
        self.insert_intersection_constraints(&mut self.satisfier_228.borrow_mut());
        self.satisfier_228.borrow_mut().solve()
    }

    /// Tries to connect the last two anchor points of the drag to a neighbouring city. The line is redrawn from those points, and the result is false if they end up equal.
    /// The direction comes from the end step. The cell past the drag end must be outside the city bounds (unsigned compare), or the result is false.
    /// A bent drag needs type info 0x20 == 1 and checks edge masks. A straight drag checks edge bits; for 0x20 >= 2, any set edge bit gives false.
    /// Grouped types (0x1c > 1, or >= 2 for straight) need a city across the border at both ends of the last step.
    /// Without the neighbours simulation the result is false. Types 3 and 10 are false. For types 2, 6 and 12 the one-way side follows the language's road driving side.
    /// Every cell of the last step must carry the tool's type flag and matching edge conditions, unless the override matrix allows a higher-priority type. An existing connection on the border makes it false.
    /// Otherwise it records neighbour connections for the clamped border cell (flag 0), or for each cell of the last step with flag (k != 0) XOR side. Returns true.
    pub fn attempt_neighbor_connections(&self, connect: bool, network_type: u32) -> bool {
        let (grouping, f20) = type_info_grouping(network_type);
        let ns_top = ctx().try_neighbors_sim();
        let (mut p0, mut p1) = {
            let a = self.anchor_points.borrow();
            let n = a.len();
            if n < 2 {
                return false;
            }
            (a[n - 2], a[n - 1])
        };
        let hooks = self.hooks();
        hooks.draw_network_line(self, &mut p0, &mut p1, connect, network_type);
        if p0.x == p1.x && p0.y == p1.y {
            return false;
        }
        // A drag whose first cell is blocked has no steps: nothing to connect.
        if self.dragged_steps.borrow().is_empty() {
            return false;
        }
        let last_step =
            || -> DraggedStep { *self.dragged_steps.borrow().last().expect("dragged_steps checked non-empty above") };
        let cell = |i: u32| -> GridPoint<u32> { self.dragged_cells.borrow()[i as usize] };
        let city = |x: u32, z: u32| {
            ns_top
                .as_ref()
                .expect("SL::spNeighborsSim null (the original calls it without a test)")
                .find_city_on_other_side_of_connection(x.cast_signed(), z.cast_signed())
        };
        let same_city =
            |a: &Option<Rc<dyn RegionalCityInterface>>, b: &Option<Rc<dyn RegionalCityInterface>>| match (a, b) {
                (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
                (None, None) => true,
                _ => false,
            };
        let fe0 = self.drag_direction();
        let mut dir = fe0 >> 1;
        let (w, h) = (self.cell_count_x(), self.cell_count_z());
        let (next_x, next_z, shift, mask);
        if self.straight_step_count() < self.total_step_count() {
            if f20 != 1 {
                return false;
            }
            let st = last_step();
            if st.last.wrapping_add(1).wrapping_sub(st.first) <= 1 {
                dir = (dir.wrapping_sub(fe0).wrapping_add(self.drag_direction_after_straight())) & 3;
            }
            next_x = p1.x.wrapping_add(K_NEXT_X_01G[dir.wrap::<usize>()].cast_unsigned());
            next_z = p1.y.wrapping_add(K_NEXT_Z_01G[dir.wrap::<usize>()].cast_unsigned());
            if w > next_x && h > next_z {
                return false;
            }
            let k: u32 =
                if (self.drag_direction_after_straight().wrapping_sub(dir << 1).cast_unsigned()) < 5 { 3 } else { 1 };
            shift = k << ((dir.cast_unsigned() & 0xff).wrapping_mul(8) & 31);
            if grouping.cast_signed() > 1 {
                let st = last_step();
                let a = city(cell(st.first).x, next_z);
                let b = city(cell(st.last).x, next_z);
                if !same_city(&a, &b) {
                    return false;
                }
            }
            mask = shift & 0x0101_0101 != 0;
        } else {
            next_x = p1.x.wrapping_add(K_NEXT_X_01G[dir.wrap::<usize>()].cast_unsigned());
            next_z = p1.y.wrapping_add(K_NEXT_Z_01G[dir.wrap::<usize>()].cast_unsigned());
            if w > next_x && h > next_z {
                return false;
            }
            shift = 2u32 << ((dir.cast_unsigned() & 0xff).wrapping_mul(8) & 31);
            if grouping.cast_signed() >= 2 {
                let st = last_step();
                let (a, b) = if dir & 1 == 0 {
                    (city(next_x, cell(st.first).y), city(next_x, cell(st.last).y))
                } else {
                    (city(cell(st.first).x, next_z), city(cell(st.last).x, next_z))
                };
                if !same_city(&a, &b) {
                    return false;
                }
            }
            mask = shift & 0x0101_0101 != 0;
            if f20.cast_signed() >= 2 && mask {
                return false;
            }
        }
        let Some(ns) = ctx().try_neighbors_sim() else { return false };
        let t = self.network_type();
        let side: bool = if t <= 12 && (0x1044u32 >> t) & 1 != 0 {
            let lu = av_win::controls::value_support::language_utility()
                .expect("GetLanguageUtility(0) null: the original crashes");
            let off_x = next_x != w;
            let on_z = next_z != u32::MAX;
            if lu.get_language_road_driving_side() { !on_z || !off_x } else { on_z & off_x }
        } else if t <= 12 && (0x408u32 >> t) & 1 != 0 {
            return false;
        } else {
            false
        };
        let ctype = K_NETWORK_TYPE_TO_NEIGHBOR_CONNECTION_TYPE[t as usize];
        let st = last_step();
        let edge_byte = (shift >> ((dir.cast_unsigned() & 0xff).wrapping_mul(8) & 31)).trunc::<u8>();
        let flag = K_FLAG_FOR_NETWORK_TYPE[t as usize];
        let prio = K_NETWORK_MULTITYPE_PRIORITY;
        let override_mask = with_s_override_matrix(|m| m[t as usize]);
        if st.first <= st.last {
            let mut i = st.first;
            loop {
                let c = cell(i);
                let ok = self.get_cell_info(c.x.wrapping_add(c.y << 16), |ci| {
                    if ci.words_00[2] & flag == 0 {
                        return false;
                    }
                    if ci.neighborhood_54.get_edge_condition(dir) != 0 {
                        for k in 0..=12usize {
                            let e = ci.neighborhoods[k].get_edge_condition(dir).trunc::<u8>();
                            if e != 0
                                && (e != edge_byte
                                    || (k.trunc::<u32>() != t
                                        && prio[t as usize] < prio[k]
                                        && (override_mask >> k) & 1 == 0))
                            {
                                return false;
                            }
                        }
                    }
                    true
                });
                if ok == Some(false) {
                    return false;
                }
                let hit = if next_x == u32::MAX || next_x == w {
                    ns.find_connection(
                        NeighborsSimulator_ConnectionType(ctype),
                        next_x.cast_signed(),
                        c.y.cast_signed(),
                    )
                } else if next_z == u32::MAX || next_z == h {
                    ns.find_connection(
                        NeighborsSimulator_ConnectionType(ctype),
                        c.x.cast_signed(),
                        next_z.cast_signed(),
                    )
                } else {
                    None
                };
                if hit.is_some() {
                    return false;
                }
                i = i.wrapping_add(1);
                if i > last_step().last {
                    break;
                }
            }
        }
        let push = |c: NeighborConnection| {
            self.neighbor_edge_marks.borrow_mut().push(NeighborEdgeMark {
                cell: c.cell_id,
                edges: c.edge_mask,
                connection_rest: [c.x, c.z, c.connection_type, u32::from(c.side_flag)],
            });
            self.neighbor_connections.borrow_mut().push(c);
        };
        if mask {
            if f20 != 1 {
                return false;
            }
            let x = if (next_x.cast_signed()) < 0 {
                0
            } else if next_x != w {
                next_x
            } else {
                w.wrapping_sub(1)
            };
            let z = if (next_z.cast_signed()) < 0 {
                0
            } else {
                (if next_z == h { h.wrapping_add(0xffff) } else { next_z }) << 16
            };
            push(NeighborConnection {
                cell_id: z.wrapping_add(x),
                edge_mask: shift,
                x: next_x,
                z: next_z,
                connection_type: ctype,
                side_flag: 0,
            });
            return true;
        }
        let st = last_step();
        if (st.first.cast_signed()) > (st.last.cast_signed()) {
            return true;
        }
        let mut k = 0i32;
        let mut i = i64::from(st.first.cast_signed());
        let end = i64::from(st.last.cast_signed());
        loop {
            let c = cell(i.trunc::<u32>());
            let (x, z) = if next_x == u32::MAX || next_x == w {
                (next_x, c.y)
            } else if next_z == u32::MAX || next_z == h {
                (c.x, next_z)
            } else {
                (next_x, next_z)
            };
            push(NeighborConnection {
                cell_id: c.x.wrapping_add(c.y << 16),
                edge_mask: shift,
                x,
                z,
                connection_type: ctype,
                side_flag: u8::from((k != 0) ^ side),
            });
            i += 1;
            k = k.wrapping_sub(1);
            if i > end {
                break;
            }
        }
        true
    }

    /// For each stored neighbour connection, deletes the existing connections of every other network type (0..13) whose type flag overlaps the tool's mask, skipping the tool's own type and types 3 and 10.
    /// Then creates the connection with the stored parameters and the stored byte. The neighbours simulation is read once, without a null check.
    pub fn place_neighbor_connections(&self) {
        if self.neighbor_connections.borrow().is_empty() {
            return;
        }
        let ns = ctx().neighbors_sim();
        let mut i = 0;
        while i < self.neighbor_connections.borrow().len() {
            let c = self.neighbor_connections.borrow()[i];
            for t in 0..13u32 {
                if t != self.network_type()
                    && K_FLAG_FOR_NETWORK_TYPE[t as usize] & self.network_flags() != 0
                    && t != 3
                    && t != 10
                {
                    ns.delete_connection(
                        NeighborsSimulator_ConnectionType(K_NETWORK_TYPE_TO_NEIGHBOR_CONNECTION_TYPE[t as usize]),
                        c.x.cast_signed(),
                        c.z.cast_signed(),
                    );
                }
            }
            ns.create_connection(
                NeighborsSimulator_ConnectionType(c.connection_type),
                c.x.cast_signed(),
                c.z.cast_signed(),
                c.side_flag != 0,
            );
            i += 1;
        }
    }

    /// Message 0xa6b79602 stores the message's void value as an int in the tool's field at 0x1d8. Always returns true.
    pub fn do_message_2(&self, msg: &framework::message2::MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::ViewChanged(m) => {
                // SAFETY: the senders of this message put a pointer to a live int in the view slot
                // (the original dereferences it without a check).
                let v = unsafe { *(m.view_ptr.wrap::<usize>() as *const u32) };
                self.store_preview_tile_offset(v);
            }
            _ => {}
        });
        true
    }

    /// Installs the message target of this tool: the `Rc` that holds it
    /// (or a derived tool's object).
    pub fn set_message_target(&self, w: std::rc::Weak<dyn framework::message2::MessageTarget2Interface>) {
        *self.message_target_self.borrow_mut() = Some(w);
    }

    /// Draws a bridge cable between two points given in the bridge's local frame. Does nothing when the ends are within 0.01 in x and z.
    /// The frame starts at piece 0's cell corner, offset 16 m towards the bridge's direction, and its axes follow piece `cols` minus piece 0.
    /// The cable is cut at every 16 m grid line it crosses, first in x and then in z, and the cut parameters are sorted with 0 and 1.
    /// The sag is scaled by len3d / len2d, capped at 4 when len3d > 4 * len2d, and only when len2d > 0.01.
    /// Each stretch goes to the first of the rows * cols pieces whose cell holds its midpoint. Stretches with no piece are dropped.
    /// Arithmetic is done in f32 in a fixed order.
    pub fn plot_bridge_cable(
        pieces: &mut [BridgePiece],
        rows: i32,
        cols: i32,
        a: &Vector3,
        b: &Vector3,
        flags: u32,
        sag: f32,
    ) {
        if 0.01f32 > (a.x - b.x).abs() && 0.01f32 > (a.z - b.z).abs() {
            return;
        }
        let (x1, z1) = {
            let p = &pieces[(cols as isize).cast_unsigned()];
            (p.x, p.z)
        };
        let (x0, z0) = (pieces[0].x, pieces[0].z);
        let fx0 = (x0 << 4).to_f32_lossy();
        let dz = z1.wrapping_sub(z0).cast_signed();
        let dx = x1.wrapping_sub(x0).cast_signed();
        // `jg` on `z1 - z0` (signed z1 > z0), `js` on `x1 - x0`, `jns` on `dz | dx`.
        let bx = if dx < 0 || (z1.cast_signed()) > (z0.cast_signed()) { fx0 + 16.0 } else { fx0 };
        let fz0 = (z0 << 4).to_f32_lossy();
        let bz = if (dz | dx) < 0 { fz0 + 16.0 } else { fz0 };
        let (fdx, fdz) = (dx.to_f32_lossy(), dz.to_f32_lossy());
        let p0x = (bx + a.x * fdx) - a.z * fdz;
        let p1x = (bx + b.x * fdx) - b.z * fdz;
        let p0z = a.z * fdx + (bz + a.x * fdz);
        let p1z = b.z * fdx + (bz + b.x * fdz);
        let (ya, yb) = (a.y, b.y);
        let dxw = p1x - p0x;
        let mut ts: Vec<f32> = vec![0.0, 1.0];
        let (lo_x, hi_x) = if p0x > p1x { (p1x, p0x) } else { (p0x, p1x) };
        let (lo_z, hi_z) = if p0z > p1z { (p1z, p0z) } else { (p0z, p1z) };
        // The first 16 m grid line at or above `v`, using the 1.5 * 2^23 rounding constant.
        let grid_up = |v: f32| -> f32 {
            let t = v * 0.0625f32;
            let m = ((0.5f32 + t) + 12_582_912.0f32).to_bits();
            let up = m.wrapping_sub(0x4b40_0000).cast_signed();
            let exact = m.wrapping_sub(0x4b40_0001).cast_signed();
            let k = if t == exact.to_f32_lossy() { exact } else { up };
            (k << 4).to_f32_lossy()
        };
        let mut g = grid_up(lo_x);
        while hi_x > g {
            ts.push((g - p0x) / dxw);
            g += 16.0;
        }
        let dzw = p1z - p0z;
        let mut g = grid_up(lo_z);
        while hi_z > g {
            ts.push((g - p0z) / dzw);
            g += 16.0;
        }
        framework::libcxx::sort(&mut ts, |p, q| p < q);
        let dy = yb - ya;
        let mut piece_sag = sag;
        let len = (0.0f32 + dxw * dxw + dzw * dzw).sqrt();
        if len > 0.01f32 {
            let len3 = (dzw * dzw + (dy * dy + dxw * dxw)).sqrt();
            let ratio = if f64::from(len3) > f64::from(len) * 4.0 { 4.0f32 } else { len3 / len };
            piece_sag = ratio * sag;
        }
        let n = ((ts.len() as u64).wrapping_add(0xffff_ffff).trunc::<u32>()).cast_signed();
        if n <= 0 {
            return;
        }
        // The cell containing `v`: floor via the 1.5 * 2^23 rounding constant, computed as v / 16 - 0.5.
        let grid_down = |v: f32| -> i32 {
            let m = ((v + -0.5f32) + 12_582_912.0f32).to_bits();
            let down = m.wrapping_sub(0x4b40_0000).cast_signed();
            let exact = m.wrapping_add(0xb4c0_0001).cast_signed();
            if v == exact.to_f32_lossy() { exact } else { down }
        };
        let count = cols.wrapping_mul(rows);
        let t0 = ts[0];
        let mut prev = [t0 * dxw + p0x, dy * t0 + ya, dzw * t0 + p0z];
        for k in 0..n.wrap::<usize>() {
            let t = ts[k + 1];
            let cx = dxw * t + p0x;
            let cz = dzw * t + p0z;
            let ix = grid_down((prev[0] + cx) * 0.5f32 * 0.0625f32);
            let iz = grid_down((prev[2] + cz) * 0.5f32 * 0.0625f32);
            let cy = t * dy + ya;
            let mut j = 0i64;
            while j < i64::from(count) {
                let p = &mut pieces[j.wrap::<usize>()];
                if p.x == ix.cast_unsigned() && p.z == iz.cast_unsigned() {
                    p.cables.push(BridgeCablePiece { start: prev, end: [cx, cy, cz], sag: piece_sag, flags });
                    break;
                }
                j += 1;
            }
            prev = [cx, cy, cz];
        }
    }

    /// Stores the valid step count at 0xdc and refreshes the terrain highlight with it.
    pub fn set_valid_step_count(&self, n: i32) {
        self.store_valid_step_count(n);
        self.set_terrain_hilight(n);
    }

    /// Does nothing; the debug dump is not implemented.
    pub fn debug_dump_edge_types(&self, _name: &str) {}

    /// Plots `count` cables (nothing when count <= 0). The i-th runs from `a + (b - a) * i / (count - 1)` to `c + (d - c) * i / (count - 1)`, via `plot_bridge_cable`.
    /// With count = 1 the step is 1/0, and the arithmetic follows x86 IEEE rules (0 * inf = NaN).
    #[allow(clippy::too_many_arguments)]
    pub fn plot_bridge_cables(
        pieces: &mut [BridgePiece],
        rows: i32,
        cols: i32,
        a: &Vector3,
        b: &Vector3,
        c: &Vector3,
        d: &Vector3,
        count: i32,
        flags: u32,
        sag: f32,
        mut plot: impl FnMut(&mut [BridgePiece], i32, i32, &Vector3, &Vector3, u32, f32),
    ) {
        if count <= 0 {
            return;
        }
        let dx_ab = subss(b.x, a.x);
        let dy_ab = subss(b.y, a.y);
        let dz_ab = subss(b.z, a.z);
        let span_steps = count - 1;
        let inv_step = 1.0f32 / span_steps.to_f32_lossy();
        let (step_x, step_y, step_z) = (mulss(dx_ab, inv_step), mulss(dy_ab, inv_step), mulss(dz_ab, inv_step));
        let dx_cd = subss(d.x, c.x);
        let dy_cd = subss(d.y, c.y);
        let dz_cd = subss(d.z, c.z);
        let (step2_x, step2_y, step2_z) = (mulss(dx_cd, inv_step), mulss(dy_cd, inv_step), mulss(dz_cd, inv_step));
        let mut i = 0i32;
        loop {
            let t = i.to_f32_lossy();
            let p = Vector3 {
                x: addss(mulss(step_x, t), a.x),
                y: addss(mulss(step_y, t), a.y),
                z: addss(mulss(step_z, t), a.z),
            };
            let q = Vector3 {
                x: addss(mulss(step2_x, t), c.x),
                y: addss(mulss(step2_y, t), c.y),
                z: addss(mulss(t, step2_z), c.z),
            };
            plot(pieces, rows, cols, &p, &q, flags, sag);
            if span_steps == i {
                return;
            }
            i += 1;
        }
    }

    /// Adjusts end point `b` so the drag from `a` fits one straight and one diagonal segment. A step of 1 becomes straight, a difference of 2 shortens it, with the 0x525 flag only straight, and with `snap` a 45-degree diagonal or straight.
    /// Returns the segment lengths and directions. Coordinates are compared signed; the lengths are unsigned.
    pub fn break_into_straight_and_diag_segments(
        &self,
        a: &GridPoint<u32>,
        b: &mut GridPoint<u32>,
        snap: bool,
        snap_mode: i32,
        snap_flag: i32,
    ) -> StraightDiagSegments {
        let (a_x, a_y) = (a.x.cast_signed(), a.y.cast_signed());
        let (b_x, b_y) = (b.x.cast_signed(), b.y.cast_signed());
        let dx = (b_x.cast_unsigned()).wrapping_sub(a_x.cast_unsigned());
        let mut abs_dx = if (dx.cast_signed()) > 0 { dx } else { dx.wrapping_neg() };
        let dy = (b_y.cast_unsigned()).wrapping_sub(a_y.cast_unsigned());
        let mut abs_dy = if (dy.cast_signed()) > 0 { dy } else { dy.wrapping_neg() };
        if abs_dx == 1 && abs_dy >= 3 {
            b.x = a_x.cast_unsigned();
            abs_dx = 0;
        } else if abs_dx >= 3 && abs_dy == 1 {
            b.y = a_y.cast_unsigned();
            abs_dy = 0;
        } else if dy != 0 && abs_dx == abs_dy.wrapping_add(2) {
            b.x = (if b_x > a_x { -1i32 } else { 1 }).wrapping_add(b_x).cast_unsigned();
            abs_dx = abs_dy.wrapping_add(1);
        } else if dx != 0 && abs_dy == abs_dx.wrapping_add(2) {
            b.y = (if b_y > a_y { -1i32 } else { 1 }).wrapping_add(b_y).cast_unsigned();
            abs_dy = abs_dx.wrapping_add(1);
        }
        if !self.straight_only() {
            if snap {
                if abs_dx > abs_dy << 1 {
                    b.y = a.y;
                    abs_dy = 0;
                } else if abs_dy <= abs_dx << 1 {
                    if snap_mode == 1 && abs_dx > abs_dy {
                        abs_dx = abs_dy.wrapping_add(1);
                    } else {
                        let extra_step = u32::from(snap_mode == 1 && abs_dy > abs_dx);
                        if abs_dx > abs_dy {
                            abs_dx = abs_dy;
                        }
                        abs_dy = extra_step.wrapping_add(abs_dx);
                    }
                    b.x = (if b_x < a_x { -1i32 } else { 1 })
                        .wrapping_mul(abs_dx.cast_signed())
                        .wrapping_add(a.x.cast_signed())
                        .cast_unsigned();
                    b.y = (if b_y < a_y { -1i32 } else { 1 })
                        .wrapping_mul(abs_dy.cast_signed())
                        .wrapping_add(a.y.cast_signed())
                        .cast_unsigned();
                } else {
                    b.x = a.x;
                    abs_dx = 0;
                }
            }
        } else if abs_dx <= abs_dy {
            b.x = a.x;
            abs_dx = 0;
        } else {
            b.y = a.y;
            abs_dy = 0;
        }
        let dy_positive = b_y > a_y;
        let diag_dir = if dy_positive { 7 } else { 1 };
        let (dir_a, dir_b) = if b_x <= a_x { (diag_dir, 0) } else { (if dy_positive { 5 } else { 3 }, 4) };
        let diff = (abs_dx.cast_signed()).wrapping_sub(abs_dy.cast_signed());
        let x_major = abs_dx > abs_dy;
        let mut out = StraightDiagSegments {
            length: (if x_major { abs_dx } else { abs_dy }).wrapping_add(1).cast_signed(),
            straight: 0,
            dir_a: if x_major {
                dir_b
            } else if dy_positive {
                6
            } else {
                2
            },
            dir_b: dir_a,
            z_major: i32::from(!x_major),
            x_major: i32::from(x_major),
        };
        if abs_dx == 0 {
            out.straight = abs_dy.wrapping_add(1).cast_signed();
        } else if abs_dy == 0 {
            out.straight = abs_dx.wrapping_add(1).cast_signed();
        } else {
            let result = if diff > 0 { diff } else { diff.wrapping_neg() };
            out.straight = result;
            if snap_flag == 1 && result == 1 && result < out.length {
                out.straight = 0;
            }
        }
        out
    }

    /// Reserved if any occupant of the cell is of type 0x6a11bd2b, or is an immovable network occupant without flag 0x200000, or belongs to another network type. All occupants are checked, with no filter.
    pub fn check_for_reserved_tiles_at(&self, x: i32, z: i32, network_type: u32) -> bool {
        let om = self.occupant_manager.borrow().clone().expect("+0x88 cISC4OccupantManager");
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        let p = [x, z];
        om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&p), Some(&p), None, u32::MAX);
        let mut reserved = false;
        for occ in &list {
            let t = occ.get_type();
            if t == 0x6a11_bd2b {
                reserved = true;
            } else if t == 0xc772_bf98
                && let Some(n) = occ.as_network_occupant()
                && n.is_immovable()
                && (!n.has_network_flag(0x20_0000) || !n.is_of_type(NetworkManager_eNetworkType(network_type)))
            {
                reserved = true;
            }
        }
        reserved
    }

    /// Without `skip_steps`, finds the first dragged step (0 to `count` - 1, ignoring steps of type 3) with a reserved cell and sets `count` to that index. Then any reserved cell in the reserved list sets `count` to 0.
    /// Calls the base version directly, so subclass overrides are not used.
    pub fn check_for_reserved_tiles(&self, count: &mut i32, network_type: u32, skip_steps: bool) {
        if *count > 0 && !skip_steps {
            let mut i = 0i32;
            loop {
                let step = self.dragged_steps.borrow()[i.wrap::<usize>()];
                if step.kind != 3 {
                    let mut c = step.first;
                    while c <= step.last {
                        let p = self.dragged_cells.borrow()[c as usize];
                        if self.check_for_reserved_tiles_at(p.x.cast_signed(), p.y.cast_signed(), network_type) {
                            *count = i;
                            return;
                        }
                        c += 1;
                    }
                }
                i += 1;
                if i >= *count {
                    break;
                }
            }
        }
        let checks = self.reserved_tile_checks.borrow().clone();
        for t in &checks {
            if self.check_for_reserved_tiles_at(t.x, t.z, t.network_type) {
                *count = 0;
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests_intx_off_map;

// ---------------------------------------------------------------------------------------------
// R-O0-04a: the destructor, StaticShutdown, ReloadNetworkTypeInfo, NetworkTileNeighborhood
// and (anonymous namespace)::ReadIntersectionOrderingEntries.

impl NetworkTool {
    /// Returns true at once when not initialised. Otherwise removes the message notification if the message service exists, clears the occupant highlights, the lists and the cell previews, and releases the cached data in order.
    /// If there is a preview, removes it from the renderer, shuts it down and releases it. Then marks the tool as not initialised.
    /// Unlike the original game, when no renderer exists the removal from it is skipped. The app tears the renderer down first on some quits.
    pub fn shutdown(&self) -> bool {
        if self.inited() == 0 {
            return true;
        }
        let hooks = self.hooks();
        // From ~NetworkTool (Drop) the tool's own Weak no longer upgrades. The MS2 keeps a
        // strong TargetRef, so a tool that reaches its Drop is not registered there: nothing to
        // remove (the original's RemoveNotification(this) of an absent target is a no-op).
        let alive = self.message_target_self.borrow().as_ref().is_some_and(|w| w.upgrade().is_some());
        if let (Some(ms2), true) = (sl_ms2(), alive) {
            ms2.unsubscribe::<msg::ViewChanged>(&hooks.message_target(self));
        }
        self.possible_bridges.borrow_mut().clear();
        hooks.clear_occupant_highlights(self);
        self.anchor_points.borrow_mut().clear();
        self.dragged_cells.borrow_mut().clear();
        hooks.clear_cell_previews(self);
        drop(self.lot_manager.borrow_mut().take());
        drop(self.occupant_manager.borrow_mut().take());
        drop(self.terrain.borrow_mut().take());
        drop(self.occupant_filter.borrow_mut().take());
        let preview = self.preview.borrow().clone();
        if let Some(p) = preview {
            if let Some(r) = sl_renderer() {
                let vo = hooks.preview_view_object(self, &p);
                r.remove_view_object(vo.as_ref());
            }
            p.borrow_mut().shutdown();
            *self.preview.borrow_mut() = None;
        }
        self.store_inited(0);
        true
    }

    /// Clears the static initialised flag and returns true. The argument is unused.
    pub fn static_shutdown() -> bool {
        if sb_inited() {
            set_sb_inited(false);
        }
        true
    }

    /// Reloads each network type's settings from the INI file, in this order: road, one-way road, dirt road, rail, light rail, monorail, street, highway, ground highway, avenue, pipe, subway, power line.
    /// For each type: clears it, sets the constant block and grouping fields, loads the complex and simple rules, bridge types, supports for road-like types, and placement params. The street also sets a flag at 0xa5 to 1. Then marks it complete.
    /// The power line only gets the block and completion. Finally loads the tile pattern verifiers from the `TileVerifiers` section.
    pub fn reload_network_type_info(ini: &framework::ini::IniFile) {
        for e in &RELOAD_TABLE {
            with_s_network_type_info(|infos| {
                let info = &mut infos[e.index];
                info.clear();
                with_s_network_type_ids(|ids| ids[e.index] = e.ids);
                info.value_0 = e.kind;
                if let Some((complex, simple)) = e.evaluators {
                    info.load_evaluator(&network_rules_key(complex), false, "");
                    info.load_evaluator(&network_rules_key(simple), false, "");
                }
                if let Some((section, instance, pieces)) = e.bridges {
                    info.load_bridge_types(ini, section, instance, pieces);
                }
                if e.supports {
                    info.load_supports(0x8974_f80f);
                }
                if let Some(instance) = e.placement {
                    info.load_placement_params(instance);
                }
                if e.index == 3 {
                    info.byte_a5 = 1;
                }
                info.load_complete();
            });
        }
        crate::network_tool_read_data::NetworkTypeInfo::load_tile_pattern_verifiers(ini, "TileVerifiers");
    }
}

impl Drop for NetworkTool {
    /// Runs shutdown, then the fields are dropped in turn: vectors, sets, hash sets, the preview, the constraint satisfiers and the world cache.
    fn drop(&mut self) {
        self.shutdown();
    }
}

thread_local! {
    /// Whether the tool's static data has been initialised. Set by static init, cleared by static shutdown.
    static INITED: Cell<bool> = const { Cell::new(false) };
}

/// Returns whether the tool's static data has been initialised.
pub fn sb_inited() -> bool {
    INITED.with(std::cell::Cell::get)
}

/// Sets the static initialised flag.
pub fn set_sb_inited(v: bool) {
    INITED.with(|b| b.set(v));
}

/// Access to the network type info blocks (one per thread: the game's).
pub fn with_s_network_type_ids<R>(f: impl FnOnce(&mut [NetworkTypeIds; 13]) -> R) -> R {
    THREAD_STATE.with(|tls| f(&mut tls.s_network_type_ids.borrow_mut()))
}

/// Returns the two grouping values (type info offsets 0x1c and 0x20) for a network type. Grouping applies only when the first is at least 2.
/// A segment with straight steps goes to the crew when the first is 1 and the second is 1. They are kept in the per-type table, since the struct has no fields for them.
pub fn type_info_grouping(network_type: u32) -> (u32, u32) {
    with_s_network_type_ids(|ids| {
        let i = &ids[network_type as usize];
        (i.pen_width, i.pen_height)
    })
}

/// Identifier block of a network type info: a constant, a wider value and a narrower value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetworkTypeIds {
    pub view_input_control_id: u32,
    pub exemplar_group: u32,
    pub tool_view_id: u32,
    pub cursor_id: u32,
    pub directional_cursor_base: u32,
    pub pen_width: u32,
    pub pen_height: u32,
}

impl NetworkTypeIds {
    pub(crate) const ZERO: Self = Self {
        view_input_control_id: 0,
        exemplar_group: 0,
        tool_view_id: 0,
        cursor_id: 0,
        directional_cursor_base: 0,
        pen_width: 0,
        pen_height: 0,
    };
}

/// Resource key for a network rules entry: fixed type and group ids with the given instance id.
fn network_rules_key(instance: u32) -> PersistResourceKey {
    PersistResourceKey { type_id: 0x0a5b_cf4b, group_id: 0xaa5b_cf57, instance_id: instance }
}

/// One network type of `ReloadNetworkTypeInfo`.
struct ReloadEntry {
    /// eNetworkType (offset in sNetworkTypeInfo / 0x180).
    index: usize,
    ids: NetworkTypeIds,
    kind: u32,
    /// (complex, simple) instances of the rules keys.
    evaluators: Option<(u32, u32)>,
    /// `LoadBridgeTypes` (section, instance, pieces per height).
    bridges: Option<(&'static str, u32, i32)>,
    supports: bool,
    placement: Option<u32>,
}

const fn ids(a: [u32; 4], f18: u32, f1c: u32, f20: u32) -> NetworkTypeIds {
    NetworkTypeIds {
        view_input_control_id: a[0],
        exemplar_group: a[1],
        tool_view_id: a[2],
        cursor_id: a[3],
        directional_cursor_base: f18,
        pen_width: f1c,
        pen_height: f20,
    }
}

/// Reload table: the 13 network type entries in reload order. Each has an identifier block and a value that are fixed constants per type, for example road and power line.
const RELOAD_TABLE: [ReloadEntry; 13] = [
    ReloadEntry {
        index: 0,
        ids: ids([0xa766c101, 0x2821ed93, 0, 0xe17bb266], 0x49e13260, 1, 1),
        kind: 1,
        evaluators: Some((8, 7)),
        bridges: Some(("RoadBridgeExemplars", 0x1000, 1)),
        supports: true,
        placement: Some(0x0781214f),
    },
    ReloadEntry {
        index: 10,
        ids: ids([0x2be08438, 0xcbe084cb, 0, 0xabe091a8], 0, 1, 1),
        kind: 1,
        evaluators: Some((18, 17)),
        bridges: Some(("OneWayRoadBridgeExemplars", 4106, 1)),
        supports: true,
        placement: Some(0x8bda0c2b),
    },
    ReloadEntry {
        index: 11,
        ids: ids([0x4be08afb, 0x6be08658, 0, 0x4be091b2], 0, 1, 1),
        kind: 1,
        evaluators: Some((20, 19)),
        bridges: Some(("DirtRoadBridgeExemplars", 4107, 1)),
        supports: true,
        placement: Some(0xebe08cda),
    },
    ReloadEntry {
        index: 1,
        ids: ids([0xc8433ecb, 0xe8347989, 0, 0x217bb308], 0, 1, 1),
        kind: 2,
        evaluators: Some((6, 5)),
        bridges: Some(("RailBridgeExemplars", 4097, 1)),
        supports: true,
        placement: Some(0x0814e612),
    },
    ReloadEntry {
        index: 8,
        ids: ids([0x0b79e2e1, 0x2b79dffb, 0, 0xab79e761], 0, 1, 1),
        kind: 2,
        evaluators: Some((16, 15)),
        bridges: Some(("LightRailBridgeExemplars", 4104, 1)),
        supports: true,
        placement: Some(0xcb79e089),
    },
    ReloadEntry {
        index: 9,
        ids: ids([0xabe08433, 0xebe084c2, 0, 0xebe091b6], 0, 1, 1),
        kind: 2,
        evaluators: Some((22, 21)),
        bridges: Some(("MonorailBridgeExemplars", 4105, 1)),
        supports: true,
        placement: Some(0xebe08882),
    },
    ReloadEntry {
        index: 3,
        ids: ids([0x092a047d, 0xa92a02ea, 0, 0x2a920bf9], 0, 1, 1),
        kind: 1,
        evaluators: Some((10, 9)),
        bridges: Some(("StreetBridgeExemplars", 4099, 1)),
        supports: true,
        placement: Some(0x492a03a3),
    },
    ReloadEntry {
        index: 2,
        ids: ids([0x08433f47, 0xa8434037, 0, 0x8bf30a8b], 0, 2, 2),
        kind: 0,
        evaluators: Some((2, 1)),
        bridges: Some(("HighwayBridgeExemplars", 4098, 2)),
        supports: false,
        placement: Some(0xa8433f6b),
    },
    ReloadEntry {
        index: 12,
        ids: ids([0x6be0843b, 0xebe084d1, 0, 0x6be091b4], 0, 2, 2),
        kind: 0,
        evaluators: Some((24, 23)),
        bridges: Some(("GroundHighwayBridgeExemplars", 4108, 2)),
        supports: false,
        placement: Some(0x0be08c87),
    },
    ReloadEntry {
        index: 6,
        ids: ids([0x0b730a26, 0xcb730fac, 0, 0x6b730b83], 0, 2, 2),
        kind: 0,
        evaluators: Some((14, 13)),
        bridges: Some(("AvenueBridgeExemplars", 4102, 2)),
        supports: false,
        placement: Some(0x2b730a17),
    },
    ReloadEntry {
        index: 4,
        ids: ids([0x09511847, 0xa951171c, 0xf0, 0x82c2ff49], 0, 1, 1),
        kind: 1,
        evaluators: Some((4, 3)),
        bridges: Some(("PipeBridgeExemplars", 4100, 1)),
        supports: false,
        placement: Some(0x095117db),
    },
    ReloadEntry {
        index: 7,
        ids: ids([0x8a15ee13, 0x8a15f3f2, 0xf1, 0xc17bb329], 0, 1, 1),
        kind: 1,
        evaluators: Some((12, 11)),
        bridges: Some(("SubwayBridgeExemplars", 4103, 1)),
        supports: false,
        placement: Some(0x0a367ca7),
    },
    ReloadEntry {
        index: 5,
        ids: ids([0xa88e1592, 0x088e1962, 0, 0xa16f1463], 0x69e13770, 1, 2),
        kind: 0,
        evaluators: None,
        bridges: None,
        supports: false,
        placement: None,
    },
];

/// NetworkTileNeighborhood (sizeof 0x40): the TileNeighborhoodBase of one cell of the tool's
/// cell cache, for one network type.
pub struct NetworkTileNeighborhood<'a> {
    /// The compact form of the cell, and a cache of that compact representation.
    pub base: crate::network_rules::TileNeighborhoodBase,
    pub x: i32,
    pub z: i32,
    pub tool: &'a NetworkTool,
    /// Network type id at offset 0x38.
    pub network_type: u32,
    /// The network flags that make a neighbor position invalid.
    pub excluded_types: u32,
}

impl<'a> NetworkTileNeighborhood<'a> {
    /// Creates a neighbourhood view for the cell at (x, z). The flag mask is the type's flag XOR 0x1fff, or 0 when `any_type` is set.
    /// The neighbourhood is the cell's entry for this type, or empty when there is no cell. Cell ids are (z << 16) + x in 32 bits.
    pub fn new(x: i32, z: i32, tool: &'a NetworkTool, network_type: u32, any_type: bool) -> Self {
        let excluded_types = if any_type { 0 } else { K_FLAG_FOR_NETWORK_TYPE[network_type as usize] ^ 0x1fff };
        let mut nb = Self {
            base: crate::network_rules::TileNeighborhoodBase::default(),
            x,
            z,
            tool,
            network_type,
            excluded_types,
        };
        nb.base.compact = TileNeighborhoodCompact(0);
        let id = ((z.cast_unsigned()) << 16).wrapping_add(x.cast_unsigned());
        if let Some(c) = tool.get_cell_info(id, |c| c.neighborhoods[network_type as usize]) {
            nb.base.compact = c;
        }
        nb
    }

    /// Cell id of the position `meta` relative to the stored origin. Offsets are sign-extended, and the id is (z << 16) + x in 32 bits.
    fn cell_id(&self, meta: u8) -> u32 {
        let (mut dx, mut dz) = (0i8, 0i8);
        crate::network_rules::TileInfo::convert_meta_to_relative_pos(meta, &mut dx, &mut dz);
        let x = (i32::from(dx)).wrapping_add(self.x);
        let z = (i32::from(dz)).wrapping_add(self.z);
        ((z.cast_unsigned()) << 16).wrapping_add(x.cast_unsigned())
    }
}

impl crate::network_rules::TileNeighborhood for NetworkTileNeighborhood<'_> {
    fn base(&mut self) -> &mut crate::network_rules::TileNeighborhoodBase {
        &mut self.base
    }

    /// Returns true when there is no cell. Otherwise returns true only when the cell has none of the network flag bits in the mask.
    fn is_valid_solution_pos(&mut self, meta: u8) -> bool {
        let id = self.cell_id(meta);
        let mask = self.excluded_types;
        self.tool.get_cell_info(id, |c| c.words_00[2] & mask == 0).unwrap_or(true)
    }

    /// Clears `out`, then fills it with the neighbourhood for the type of the cell at `meta`, if there is one.
    fn compute_compact_representation(&mut self, meta: u8, out: &mut TileNeighborhoodCompact) {
        let id = self.cell_id(meta);
        *out = TileNeighborhoodCompact(0);
        let t = self.network_type as usize;
        if let Some(c) = self.tool.get_cell_info(id, |c| c.neighborhoods[t]) {
            *out = c;
        }
    }
}

/// The fields of an intersection rule that the ordering reader reads and writes: the id, the links in the rotation ring (previous and next), and the links to the matching rule of the previous ring.
/// Generic so tests can run it on a rule with all four fields.
pub trait IntRuleLinks: Default {
    fn rule_id(&self) -> u32;
    fn f18c(&self) -> u32;
    fn f194(&self) -> u32;
    fn set_f188(&mut self, v: u32);
    fn set_f18c(&mut self, v: u32);
    fn set_f190(&mut self, v: u32);
    fn set_f194(&mut self, v: u32);
}

impl IntRuleLinks for crate::network_intersections::IntRule {
    fn rule_id(&self) -> u32 {
        self.id
    }
    /// Reads the next link in the rotation ring, at offset 0x18c.
    fn f18c(&self) -> u32 {
        self.ring_next
    }
    /// Reads `prev_ring_back_link`.
    fn f194(&self) -> u32 {
        self.prev_ring_back_link
    }
    fn set_f188(&mut self, v: u32) {
        self.ring_prev = v;
    }
    /// Writes `ring_next`.
    fn set_f18c(&mut self, v: u32) {
        self.ring_next = v;
    }
    fn set_f190(&mut self, v: u32) {
        self.prev_ring_link = v;
    }
    /// Writes `prev_ring_back_link`.
    fn set_f194(&mut self, v: u32) {
        self.prev_ring_back_link = v;
    }
}

/// Links `rule` after `prev` in the ring that starts at `first`:
/// rule's previous link = prev.id, rule's next link = first.id,
/// prev's next link = rule.id, first's previous link = rule.id,
/// in that order (the keys may be the same rule).
fn link_into_ring<R: IntRuleLinks>(
    rules: &mut framework::libcxx::UnorderedMap<u32, R>,
    rule: u32,
    prev: u32,
    first: u32,
) {
    let v = rules.get(&prev).unwrap().rule_id();
    rules.get_mut(&rule).unwrap().set_f188(v);
    let v = rules.get(&first).unwrap().rule_id();
    rules.get_mut(&rule).unwrap().set_f18c(v);
    let v = rules.get(&rule).unwrap().rule_id();
    rules.get_mut(&prev).unwrap().set_f18c(v);
    let v = rules.get(&rule).unwrap().rule_id();
    rules.get_mut(&first).unwrap().set_f188(v);
}

/// The context holds the rules map (`rules`) and the first rule of the last ring (`ring_start`).
/// The key is compared case-insensitively with `RotationRing`, then `AddTypes`; anything else is ignored.
/// The value is split at ',' (at least one token), and each token is parsed as a hex u32.
/// - `RotationRing`: `ring_start` = -1, then the first token's id (found or not).
///   Each rule found is linked into a ring (previous, next) with the ones found before it.
/// - `AddTypes`: the same ring for the new rules (`ring_start` = the first token's id until a rule is found).
///   Each rule found is tied to the rule `e` of the previous ring.
///   `e` starts at the old `ring_start` and follows that ring's next link: rule's first link = e.id,
///   rule's second link = x.id, e's second link = rule.id, x's first link = rule.id,
///   where x = rules[e's second link]. A missing x is inserted with the default value.
pub fn read_intersection_ordering_entries<R: IntRuleLinks>(
    key: &str,
    value: &str,
    rules: &mut framework::libcxx::UnorderedMap<u32, R>,
    ring_start: &mut i32,
) {
    use av_win::controls::grid::script::ato_uint32_hex_a;
    use sound::radio::rzfs::split_token_delimited;
    let mut rest = value.to_string();
    let mut token = String::new();
    let (mut prev, mut first): (Option<u32>, Option<u32>) = (None, None);
    if key.eq_ignore_ascii_case("RotationRing") {
        *ring_start = -1;
        loop {
            let more = split_token_delimited(&mut rest, ',', &mut token);
            let id = ato_uint32_hex_a(token.as_bytes());
            if *ring_start < 0 {
                *ring_start = id.cast_signed();
            }
            if rules.contains(&id) {
                if let Some(p) = prev {
                    link_into_ring(rules, id, p, first.unwrap_or(id));
                }
                first.get_or_insert(id);
                prev = Some(id);
            }
            if !more {
                break;
            }
        }
    } else if key.eq_ignore_ascii_case("AddTypes") {
        let mut e = (*ring_start).cast_unsigned();
        loop {
            let more = split_token_delimited(&mut rest, ',', &mut token);
            let id = ato_uint32_hex_a(token.as_bytes());
            if first.is_none() {
                *ring_start = id.cast_signed();
            }
            if rules.contains(&id) {
                if let Some(p) = prev {
                    link_into_ring(rules, id, p, first.unwrap_or(id));
                }
                first.get_or_insert(id);
                if rules.contains(&e) {
                    let xk = rules.get(&e).unwrap().f194();
                    rules.get_or_insert_with(xk, R::default);
                    let v = rules.get(&e).unwrap().rule_id();
                    rules.get_mut(&id).unwrap().set_f190(v);
                    let v = rules.get(&xk).unwrap().rule_id();
                    rules.get_mut(&id).unwrap().set_f194(v);
                    let v = rules.get(&id).unwrap().rule_id();
                    rules.get_mut(&e).unwrap().set_f194(v);
                    let v = rules.get(&id).unwrap().rule_id();
                    rules.get_mut(&xk).unwrap().set_f190(v);
                    e = rules.get(&e).unwrap().f18c();
                }
                prev = Some(id);
            }
            if !more {
                break;
            }
        }
    }
}

// StaticInit / ReloadRules, the rules readers (highway intersections, multi-type intersection solutions, override matrix), the bridge getters and ClearCellPreviews.

/// Neighbour connection record: the edge cell id and the edge mask.
/// The fields are written when connections are attempted and read by the possible-neighbour-connection lookup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NeighborConnection {
    pub cell_id: u32,
    pub edge_mask: u32,
    pub x: u32,
    pub z: u32,
    pub connection_type: u32,
    /// One byte is copied.
    pub side_flag: u8,
}

/// The network rules ini (resource key 0x00000000, 0x8a5971c5, 0x8a5993b9), the key built when rules are reloaded.
pub const NETWORK_RULES_RES_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0, group_id: 0x8a59_71c5, instance_id: 0x8a59_93b9 };
/// Resource key of the intersection rules.
pub const INTERSECTION_RULES_RES_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x0a5b_cf4b, group_id: 0xaa5b_cf57, instance_id: 0x1000_0000 };
/// Resource key of the multi-type intersection rules.
pub const MULTITYPE_RULES_RES_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x0a5b_cf4b, group_id: 0xaa5b_cf57, instance_id: 0x1000_0001 };
/// Resource key of the override rules.
pub const OVERRIDE_RULES_RES_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x0a5b_cf4b, group_id: 0xaa5b_cf57, instance_id: 0x1000_0002 };

/// Network type names, indexed by eNetworkType.
pub const NETWORK_TYPE_NAMES: [&str; 13] = [
    "Road",
    "Rail",
    "Highway",
    "Street",
    "Pipe",
    "PowerLine",
    "Avenue",
    "Subway",
    "LightRail",
    "Monorail",
    "OneWayRoad",
    "DirtRoad",
    "GroundHighway",
];

impl NetworkTool {
    /// Intentionally empty; does nothing.
    pub fn reload_check(&self) {}

    /// Returns the preferred bridge, stored in `preferred_bridge`.
    pub fn get_preferred_bridge(&self) -> i32 {
        self.preferred_bridge()
    }

    /// Sets the preferred bridge (`preferred_bridge`) to n.
    pub fn set_preferred_bridge(&self, n: i32) {
        self.store_preferred_bridge(n);
    }

    /// Returns the bridge altitude override, stored in `bridge_altitude_override`.
    pub fn get_bridge_altitude_override(&self) -> f32 {
        self.bridge_altitude_override()
    }

    /// Sets the bridge altitude override (`bridge_altitude_override`) to h.
    pub fn set_bridge_altitude_override(&self, h: f32) {
        self.store_bridge_altitude_override(h);
    }

    /// Returns false and leaves `out` untouched while the possible bridges list (`possible_bridges`) is empty.
    /// Otherwise it assigns the list to `out` and returns true. No self-assignment can occur.
    pub fn get_possible_bridges(&self, out: &mut Vec<i32>) -> bool {
        let v = self.possible_bridges.borrow();
        if v.is_empty() {
            return false;
        }
        out.clone_from(&v);
        true
    }

    /// The network type info for `type_info`, an index into the network type info table.
    fn type_info_index(&self) -> usize {
        self.type_info().expect("cSC4NetworkTool+0x620 (cSC4NetworkTypeInfo*, set by Init)")
    }

    /// Writes the name (`reserved_tile_checks`) of bridge type `i` (from the `type_info` table's list) into `out`,
    /// copying up to the first NUL. There is no bounds check on `i`, so an out-of-range index panics.
    pub fn get_bridge_name(&self, out: &mut EngineString, i: i32) {
        let t = self.type_info_index();
        let name = with_s_network_type_info(|infos| {
            infos[t].bridge_types[i64::from(i).wrap::<usize>()].name.as_str().to_string()
        });
        *out = EngineString::from_str(name.split('\0').next().unwrap_or(""));
    }

    /// Returns the bridge type of the last bridge, or -1 when there are no bridges.
    pub fn get_major_bridge(&self) -> i32 {
        self.bridges.borrow().last().map_or(-1, |b| b.bridge_type)
    }

    /// Writes the reference altitude of the last bridge to `out`. Returns false when there are no
    /// bridges.
    pub fn get_major_bridge_reference_altitude(&self, out: &mut f32) -> bool {
        match self.bridges.borrow().last() {
            Some(b) => {
                *out = b.reference_altitude;
                true
            }
            None => false,
        }
    }

    /// Writes the altitude of the last bridge to `out`. Returns false when there are no bridges.
    pub fn get_major_bridge_altitude(&self, out: &mut f32) -> bool {
        match self.bridges.borrow().last() {
            Some(b) => {
                *out = b.altitude;
                true
            }
            None => false,
        }
    }

    /// Returns whether the land bridge flag of the last bridge is nonzero. Returns false when there are no
    /// bridges.
    pub fn is_major_bridge_land_bridge(&self) -> bool {
        self.bridges.borrow().last().is_some_and(|b| b.land_bridge != 0)
    }

    /// Writes the two values of bridge type `i` (from `type_info`) to `a` and `b`.
    /// Returns false, leaving the outputs untouched, when either value is 0.
    pub fn get_bridge_bitmap_key(&self, i: i32, a: &mut u32, b: &mut u32) -> bool {
        let t = self.type_info_index();
        let [x, y] = with_s_network_type_info(|infos| infos[t].bridge_types[i64::from(i).wrap::<usize>()].pair_1b0);
        if x == 0 || y == 0 {
            return false;
        }
        *a = x;
        *b = y;
        true
    }

    /// Fills `out` from the first element of the `neighbor_connections` list: three values copied across,
    /// and the side flag stored into the low byte of the second value. Returns false when the list is empty.
    pub fn get_possible_neighbor_connection(&self, out: &mut NetworkTool_NeighborConnectionInfo) -> bool {
        let v = self.neighbor_connections.borrow();
        let Some(c) = v.first() else { return false };
        out.x = c.x;
        out.z = c.z;
        out.solver_value = c.connection_type;
        out.reserved_fc = (out.reserved_fc & !0xff) | u32::from(c.side_flag);
        true
    }

    /// Clears the preview. Then, for each occupant in the occupant set in address order, removes it from the `occupant_manager` (with `true, 0`)
    /// and releases the extra reference taken when the preview was added. Finally empties the set.
    pub fn clear_cell_previews(&self) {
        let preview = self.preview.borrow().clone().expect("cSC4NetworkTool+0x430 (preview, set by Init)");
        preview.borrow_mut().clear();
        let set = std::mem::take(&mut *self.cell_previews.borrow_mut());
        // SL::spOccupantManager is read inside the loop, as in the original: an empty set (the
        // city's shutdown, after SL cleared the slot) does not touch it.
        for occ in set.values() {
            let om = ctx().occupant_manager();
            om.remove_occupant(Some(occ), true, 0);
        }
    }

    /// Runs once (guarded by a flag): registers the shutdown callback with the game service and reloads the rules. Always returns true.
    pub fn static_init() -> bool {
        if sb_inited() {
            return true;
        }
        set_sb_inited(true);
        ctx().sc4().register_shutdown_callback_function(Some(network_tool_static_shutdown_cb), std::ptr::null_mut());
        Self::reload_rules();
        true
    }

    /// Reloads the rule tables from resources, each read into one shared ini:
    /// - network rules (0, 0x8a5971c5, 0x8a5993b9): reload network type info;
    /// - multi-type rules: read all multi-type intersection solutions, then the override matrix (built from 13 zeroed words) is copied into each network type's table.
    /// - override rules: empty the tile conflict rules, then load them from the `RuleOverrides` section;
    /// - intersection rules: read the highway intersection rules into the intersection rules table.
    ///   Returns the result of the last resource read. The same file handle is reused for all four reads and is released once at the end; Rc drops each one.
    pub fn reload_rules() -> bool {
        use ::av_lib::utility::get_resource_file;
        if let Some(file) = get_resource_file(&NETWORK_RULES_RES_KEY, false) {
            let ini = ini_from_file(&file);
            Self::reload_network_type_info(&ini);
        }
        if let Some(file) = get_resource_file(&MULTITYPE_RULES_RES_KEY, false) {
            let ini = ini_from_file(&file);
            read_all_multi_type_intersection_solutions(&ini);
            let mut matrix = [0u32; 13];
            network_load_override_matrix(&ini, &mut matrix);
            with_s_override_matrix(|m| *m = matrix);
        }
        if let Some(file) = get_resource_file(&OVERRIDE_RULES_RES_KEY, false) {
            let ini = ini_from_file(&file);
            crate::network_tool_read_data::TILE_CONFLICT_RULES
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clear();
            crate::extension_hooks::notify_rul2(crate::extension_hooks::Rul2Event::Cleared);
            crate::network_tool_read_data::NetworkTypeInfo::load_tile_conflict_rules(&ini, "RuleOverrides");
        }
        let file = get_resource_file(&INTERSECTION_RULES_RES_KEY, false);
        if let Some(file) = &file {
            let ini = ini_from_file(file);
            with_s_intersection_rules(|rules| read_highway_intersection_rules(&ini, rules));
        }
        file.is_some()
    }
}

/// Shutdown callback that static init registers.
fn network_tool_static_shutdown_cb(_data: *mut std::ffi::c_void) -> bool {
    NetworkTool::static_shutdown()
}

/// Builds the ini from the file returned by the resource lookup (typed as an file).
fn ini_from_file(file: &Rc<dyn framework::file::FileInterface>) -> framework::ini::IniFile {
    framework::ini::IniFile::from_gz_file(file)
}

thread_local! {
    /// All mixed-type intersection solutions, keyed by network type pair, then by cell point.
    static ALL_MIXED_TYPE_SOLUTIONS: RefCell<std::collections::BTreeMap<(u32, u32), MixedTypeIntxSolutions>> =
        const { RefCell::new(std::collections::BTreeMap::new()) };
}

/// Access to the override matrix words of each network type info entry (one set per thread: the
/// game's).
pub fn with_s_override_matrix<R>(f: impl FnOnce(&mut [u32; 13]) -> R) -> R {
    THREAD_STATE.with(|tls| f(&mut tls.s_override_matrix.borrow_mut()))
}

/// Runs a closure with access to the shared mixed-type solutions; there is one instance per thread.
pub fn with_s_all_mixed_type_solutions<R>(
    f: impl FnOnce(&mut std::collections::BTreeMap<(u32, u32), MixedTypeIntxSolutions>) -> R,
) -> R {
    ALL_MIXED_TYPE_SOLUTIONS.with(|m| f(&mut m.borrow_mut()))
}

/// The two ini file methods the rules readers call: enumerating the entries of a section and
/// enumerating the sections.
pub trait RulesIni {
    /// Calls `f(key, value)` for each entry in the section.
    fn enum_entries(&self, section: &str, f: &mut dyn FnMut(&str, &str)) -> bool;
    /// Calls `f(section)` for each section.
    fn enum_sections(&self, f: &mut dyn FnMut(&str));
}

impl RulesIni for framework::ini::IniFile {
    fn enum_entries(&self, section: &str, f: &mut dyn FnMut(&str, &str)) -> bool {
        framework::ini::IniFile::enum_entries(self, section, |k, v| f(k, v))
    }
    /// Passes each section name to `f`; no second value is passed.
    fn enum_sections(&self, f: &mut dyn FnMut(&str)) {
        framework::ini::IniFile::enum_sections(self, |s, _| f(s));
    }
}

/// The text of an EngineString as a C string sees it (up to the first NUL).
fn c_str(s: &[u8]) -> &[u8] {
    &s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]
}

/// Converts the bytes to an unsigned pointer-sized integer.
fn convert_to_uint(s: &[u8]) -> u64 {
    av_win::controls::grid::script::convert_to_uint_ptr_a(c_str(s))
}

/// libc `sscanf` (macOS) for the formats of this file: white space in the format skips any input
/// white space, other bytes must match; `%d` (base 10), `%i` (base 0: `0x` hex, `0` octal) and
/// `%x` (an optional `0x`) skip white space and take an optional sign. Values are what
/// strtoimax (`%d`, `%i`, clamped to i64) or strtoumax (`%x`, clamped to u64) give; the caller
/// keeps the low 32 bits (`int*`). Returns the conversions done, -1 when the input ends before
/// the first one.
fn scan_c(input: &[u8], fmt: &[u8], out: &mut [i64]) -> i32 {
    let input = c_str(input);
    let space = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r');
    let (mut i, mut f, mut n) = (0usize, 0usize, 0usize);
    let eof = |n: usize| if n == 0 { -1 } else { n.trunc::<i32>() };
    while f < fmt.len() {
        let c = fmt[f];
        if space(c) {
            while i < input.len() && space(input[i]) {
                i += 1;
            }
            f += 1;
            continue;
        }
        if c != b'%' {
            if i >= input.len() {
                return eof(n);
            }
            if input[i] != c {
                return n.trunc::<i32>();
            }
            i += 1;
            f += 1;
            continue;
        }
        let conv = fmt[f + 1];
        f += 2;
        while i < input.len() && space(input[i]) {
            i += 1;
        }
        if i >= input.len() {
            return eof(n);
        }
        let (mut base, signed) = match conv {
            b'd' => (10u32, true),
            b'i' => (0, true),
            _ => (16, false),
        };
        let neg = input[i] == b'-';
        let mut j = i;
        if matches!(input[j], b'+' | b'-') {
            j += 1;
        }
        let at = |k: usize| input.get(k).copied().unwrap_or(0);
        if (base == 0 || base == 16) && at(j) == b'0' && (at(j + 1) | 0x20) == b'x' && at(j + 2).is_ascii_hexdigit() {
            j += 2;
            base = 16;
        } else if base == 0 {
            base = if at(j) == b'0' { 8 } else { 10 };
        }
        let digits = j;
        let mut acc: u64 = 0;
        let mut overflow = false;
        while let Some(d) = (at(j) as char).to_digit(base) {
            match acc.checked_mul(u64::from(base)).and_then(|a| a.checked_add(u64::from(d))) {
                Some(a) => acc = a,
                None => overflow = true,
            }
            j += 1;
        }
        if j == digits {
            return n.trunc::<i32>();
        }
        out[n] = if signed {
            if neg {
                if overflow || acc > 1 << 63 { i64::MIN } else { (acc.cast_signed()).wrapping_neg() }
            } else if overflow || acc > i64::MAX as u64 {
                i64::MAX
            } else {
                acc.cast_signed()
            }
        } else if overflow {
            -1
        } else if neg {
            acc.wrapping_neg().cast_signed()
        } else {
            acc.cast_signed()
        };
        n += 1;
        i = j;
    }
    n.trunc::<i32>()
}

/// Returns the first eNetworkType whose name in the names table equals `name`, ignoring ASCII case. Returns -1 if none match.
pub fn network_name_to_id(name: &[u8]) -> i32 {
    NETWORK_TYPE_NAMES
        .iter()
        .position(|n| name.eq_ignore_ascii_case(n.as_bytes()))
        .map_or(-1, framework::cast::IntCast::trunc::<i32>)
}

/// Trims tabs and spaces from both ends.
fn trim_blanks(s: &[u8]) -> &[u8] {
    let b = |c: &u8| *c == b' ' || *c == b'\t';
    let start = s.iter().position(|c| !b(c)).unwrap_or(s.len());
    let end = s.iter().rposition(|c| !b(c)).map_or(start, |e| e + 1);
    &s[start..end]
}

/// Handles one `AllowedOverrides` entry. The key is ignored. The value is split at the first ','; the parts before and after are trimmed and looked up by name as network types. With no ',', the second part is empty. When both are valid, each type's word gets the other's bit: m[rest] |= 1 << token, then m[token] |= 1 << rest.
pub fn load_override_callback(_key: &[u8], value: &[u8], m: &mut [u32; 13]) {
    let (token, rest) = match value.iter().position(|&c| c == b',') {
        Some(p) => (&value[..p], &value[p + 1..]),
        None => (value, &value[..0]),
    };
    let a = network_name_to_id(trim_blanks(rest));
    let b = network_name_to_id(trim_blanks(token));
    if (a | b) >= 0 {
        m[a.wrap::<usize>()] |= 1 << b;
        m[b.wrap::<usize>()] |= 1 << a;
    }
}

/// Fills the override matrix from the `AllowedOverrides` section of the ini, one entry per callback.
pub fn network_load_override_matrix(ini: &dyn RulesIni, m: &mut [u32; 13]) {
    ini.enum_entries("AllowedOverrides", &mut |k, v| load_override_callback(k.as_bytes(), v.as_bytes(), m));
}

/// The solution (8 bytes): a 4-byte solution, then a byte whose bit 7 holds the flip flag set by the fifth field. Three padding bytes follow to align the struct.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MixedTypeIntxSolution {
    pub solution: u32,
    pub rotation_flags: u8,
}

/// Hash is `y + 2 * x`, computed in 32 bits.
pub struct MixedTypeIntxSolutionHash;

impl framework::libcxx::LibcxxHash<GridPoint<u32>> for MixedTypeIntxSolutionHash {
    fn hash(p: &GridPoint<u32>) -> usize {
        p.y.wrapping_add(p.x.wrapping_mul(2)) as usize
    }
}

/// `unordered_map`<`GridPoint`<unsigned int>, tMixedTypeIntxSolution, `MixedTypeIntxSolutionHash`>.
pub type MixedTypeIntxSolutions =
    framework::libcxx::UnorderedMap<GridPoint<u32>, MixedTypeIntxSolution, MixedTypeIntxSolutionHash>;

/// Parses one entry of an intersection-solutions section. The value is split on ',' and must have exactly five fields; the entry keyed by (field 0, field 1) gets field 2 as its solution, the low byte of field 3 as its second byte, and bit 7 set when field 4 (64-bit) is nonzero. Values with other field counts are skipped.
pub fn add_multi_type_intersection_solution(_key: &[u8], value: &[u8], map: &mut MixedTypeIntxSolutions) {
    let tokens = av_win::controls::grid::script::parse_delimited_text(value, b',', 5);
    if tokens.len() != 5 {
        return;
    }
    let key =
        GridPoint { x: convert_to_uint(&tokens[0]).trunc::<u32>(), y: convert_to_uint(&tokens[1]).trunc::<u32>() };
    let f0 = convert_to_uint(&tokens[2]).trunc::<u32>();
    let mut f4 = convert_to_uint(&tokens[3]).trunc::<u8>();
    let flag = convert_to_uint(&tokens[4]);
    let e = map.get_or_insert_with(key, MixedTypeIntxSolution::default);
    if flag != 0 {
        f4 |= 0x80;
    }
    e.solution = f0;
    e.rotation_flags = f4;
}

/// Reads the solutions section for a pair of network types. The section name is the lower type's name, then the higher's name, then `IntersectionSolutions`, with the types ordered by signed comparison. Each entry is added through the entry parser.
pub fn read_multi_type_intersection_solutions(ini: &dyn RulesIni, a: i32, b: i32, map: &mut MixedTypeIntxSolutions) {
    let mut name = EngineString::from_str("");
    append_network_name(&mut name, if a < b { a } else { b });
    append_network_name(&mut name, if a < b { b } else { a });
    let section = format!("{}IntersectionSolutions", name.as_str());
    ini.enum_entries(&section, &mut |k, v| add_multi_type_intersection_solution(k.as_bytes(), v.as_bytes(), map));
}

/// Clears the all-types solutions map, then for every pair i < j of the 13 network types, in order, inserts an empty map at (i, j) and fills it from that pair's section.
pub fn read_all_multi_type_intersection_solutions(ini: &dyn RulesIni) {
    with_s_all_mixed_type_solutions(|all| {
        all.clear();
        for i in 0..13u32 {
            for j in i + 1..13 {
                let map = all.entry((i, j)).or_default();
                read_multi_type_intersection_solutions(ini, i.cast_signed(), j.cast_signed(), map);
            }
        }
    });
}

/// The intersection rule type the readers fill: the rule struct plus the fields it lacks at 0x12c and 0x14c. The highway readers are generic over it so tests can run them on a rule with all of these fields.
pub trait IntRuleRecord: IntRuleLinks {
    fn rule(&self) -> &crate::network_intersections::IntRule;
    fn rule_mut(&mut self) -> &mut crate::network_intersections::IntRule;
    /// Field for the Costs entry.
    fn set_f12c(&mut self, v: u32);
    /// Field for the `AutoTileBase` entry.
    fn set_f14c(&mut self, v: u32);
    /// Assigns every field from another rule.
    fn assign_from(&mut self, other: &Self);
}

impl IntRuleRecord for crate::network_intersections::IntRule {
    fn rule(&self) -> &crate::network_intersections::IntRule {
        self
    }
    fn rule_mut(&mut self) -> &mut crate::network_intersections::IntRule {
        self
    }
    /// Sets the costs field (0x12c), which the intersection entry reader fills.
    fn set_f12c(&mut self, v: u32) {
        self.cost = v;
    }
    /// Sets the auto-tile base field (0x14c), which the intersection entry reader writes.
    fn set_f14c(&mut self, v: u32) {
        self.auto_tile_base = v;
    }
    fn assign_from(&mut self, other: &Self) {
        self.assign(other);
    }
}

/// The context the intersection readers share (the callbacks' opaque pointer, built by the
/// highway intersection rules reader). The ini file is passed apart here. A third list of strings
/// is in the original but nobody fills it.
pub struct IntersectionReadContext<'a, R> {
    /// The map of rules by key.
    pub rules: &'a mut framework::libcxx::UnorderedMap<u32, R>,
    /// The rule being read, identified by its key; the original keeps a pointer to the rule.
    pub current: u32,
    /// A list of strings: the `CellLayout` lines.
    pub cell_layout: Vec<Vec<u8>>,
    /// A list of strings: the `ConsLayout` lines.
    pub constraint_layout: Vec<Vec<u8>>,
    /// The ring start used by the intersection ordering reader (-1 at first).
    pub ring_start: i32,
}

impl<'a, R> IntersectionReadContext<'a, R> {
    pub fn new(rules: &'a mut framework::libcxx::UnorderedMap<u32, R>) -> Self {
        Self { rules, current: 0, cell_layout: Vec::new(), constraint_layout: Vec::new(), ring_start: -1 }
    }
}

/// Reads the highway intersection rules: clears the map, then enumerates the sections with a fresh context whose ring start is -1.
pub fn read_highway_intersection_rules<R: IntRuleRecord>(
    ini: &dyn RulesIni,
    rules: &mut framework::libcxx::UnorderedMap<u32, R>,
) {
    rules.clear();
    let mut ctx = IntersectionReadContext::new(rules);
    ini.enum_sections(&mut |section| read_intersection_rule(ini, section, &mut ctx));
}

/// Handles one section. A name starting with "Ordering" goes to the ordering parser. A name starting with "`HighwayIntersectionInfo`_" takes its rule id from the text after the prefix; that rule (created if missing) becomes the current rule, with the id stored at offset 0 and at 0x188..0x194, its two layout lists emptied, its entries read, and then the cell and constraint ASCII art parsed into any list that is not empty. Other names are ignored.
pub fn read_intersection_rule<R: IntRuleRecord>(
    ini: &dyn RulesIni,
    section: &str,
    ctx: &mut IntersectionReadContext<'_, R>,
) {
    let s = section.as_bytes();
    if s.starts_with(b"Ordering") {
        ini.enum_entries(section, &mut |k, v| {
            read_intersection_ordering_entries(k, v, &mut *ctx.rules, &mut ctx.ring_start);
        });
        return;
    }
    if !s.starts_with(b"HighwayIntersectionInfo_") {
        return;
    }
    let id = convert_to_uint(&s[24..]).trunc::<u32>();
    let rule = ctx.rules.get_or_insert_with(id, R::default);
    rule.rule_mut().id = id;
    rule.set_f188(id);
    rule.set_f18c(id);
    rule.set_f190(id);
    rule.set_f194(id);
    ctx.current = id;
    ctx.cell_layout.clear();
    ctx.constraint_layout.clear();
    ini.enum_entries(section, &mut |k, v| read_intersection_entries(k.as_bytes(), v.as_bytes(), ctx));
    if !ctx.cell_layout.is_empty() {
        let lines = std::mem::take(&mut ctx.cell_layout);
        ctx.rules.get_mut(&id).unwrap().rule_mut().parse_cells_from_ascii_art(&lines);
        ctx.cell_layout = lines;
    }
    if !ctx.constraint_layout.is_empty() {
        let lines = std::mem::take(&mut ctx.constraint_layout);
        ctx.rules.get_mut(&id).unwrap().rule_mut().parse_constraints_from_ascii_art(&lines);
        ctx.constraint_layout = lines;
    }
}

/// The `CheckType` statement of `ReadIntersectionEntries` (its local `CheckTypeParser`, a parser
/// whose error is empty): `<char> - [check | multiok | optional | <network> : <int> [, <int>]]*`.
/// Types start at -1. The multiok flag starts at 0, the check flag at 1 and the optional flag at 0.
/// "check" clears the check flag; "multiok" sets the multiok flag; "optional" clears the check flag
/// and sets the optional flag (exact, case-sensitive). At most two network names (case-insensitive
/// comparison with `kNetworkTypeNames`), each with its value and mask (-1 without the second
/// number). Only a statement that reaches its end (token 0) is stored: `check_types[char]` = the 24
/// bytes, and the rule's flags get the flag for network type of each type. Unlike the original
/// game, the edges of a slot without a type are 0 here rather than uninitialized stack
/// (Test/DoAutoComplete only read the slots with a type).
fn read_check_type<R: IntRuleRecord>(value: &[u8], rule: &mut R) {
    use crate::network_intersections::{CheckEdges, CheckType, K_FLAG_FOR_NETWORK_TYPE_INT};
    use crate::parser::{CParser, TOKEN_END, TOKEN_IDENT, TOKEN_INT};
    let mut p = CParser::new(value);
    let mut ct = CheckType {
        network_type: [-1, -1],
        edges: [CheckEdges::default(); 2],
        skip_extra_flags_check: 0,
        in_footprint: 1,
        skip_test: 0,
    };
    if p.next_token() != TOKEN_IDENT {
        return;
    }
    if p.next_token() != i32::from(b'-') {
        return; // Error("Bad check type") is empty.
    }
    if p.ident.len() != 1 {
        return;
    }
    let ch = p.ident[0];
    let mut count = 0usize;
    loop {
        let t = p.next_token();
        if t == TOKEN_END {
            let r = rule.rule_mut();
            *r.check_types.get_or_insert_with(ch, CheckType::default) = ct;
            for ty in ct.network_type {
                if ty >= 0 {
                    r.network_flags |= K_FLAG_FOR_NETWORK_TYPE_INT[ty.wrap::<usize>()];
                }
            }
            return;
        }
        if t != TOKEN_IDENT {
            return;
        }
        match p.ident.as_slice() {
            b"check" => {
                ct.in_footprint = 0;
                continue;
            }
            b"multiok" => {
                ct.skip_extra_flags_check = 1;
                continue;
            }
            b"optional" => {
                ct.in_footprint = 0;
                ct.skip_test = 1;
                continue;
            }
            _ => {}
        }
        if count >= 2 {
            return; // Error("Too many network checks in one rule") is empty.
        }
        let Some(n) = NETWORK_TYPE_NAMES.iter().position(|n| p.ident.eq_ignore_ascii_case(n.as_bytes())) else {
            return; // Error(...) is empty.
        };
        ct.network_type[count] = n.trunc::<i8>();
        if p.next_token() != i32::from(b':') || p.next_token() != TOKEN_INT {
            return;
        }
        ct.edges[count] = CheckEdges { value: p.uint_value, mask: u32::MAX };
        let t = p.next_token();
        if t == i32::from(b',') {
            if p.next_token() != TOKEN_INT {
                return;
            }
            ct.edges[count].mask = p.uint_value;
        } else {
            p.pushed = t;
        }
        count += 1;
    }
}

/// Handles one entry of a rule section. Keys are matched case-insensitively against the known tags; `PieceType` and `ResetPieces` are accepted but ignored. Applies to the current rule:
/// - Piece `x, y, a, b, 0xid`: the value and the text after the first ',' are parsed as floats for x and y, then three integers after the second ',' give a piece {id, a as u8, b as u8, x, y} that is appended to the pieces.
/// - `StepOffsets`: two integers into the step offsets; `HandleOffset`: two integers into the handle offset.
/// - `CellLayout` / `ConsLayout`: the value is appended to the cell or constraint layout list.
/// - `AutoTileBase`, `AutoPathBase`, `ConvertQueryID`, `PlaceQueryID`: the value parsed as unsigned into fields 0x14c, 0x150, 0xd0, 0xd4.
/// - `CheckType`: handled by [`read_check_type`].
/// - `CopyFrom`: when the rules map has the named rule, the current rule becomes a copy of it, then its id is restored to the old id at offset 0 and at 0x188..0x194.
/// - Transpose and Rotate: parsed as unsigned. Translate: two integers, 0 for any missing.
/// - `ReplacementIntersection`: two integers (0 for missing) into 0x68 and 0x70; 0x70 is then set to 1.
/// - `PreviewEffect`: the string at 0xe0 is set to the value. Costs: an integer into 0x12c, only when read. `AutoPlace`: byte 0x185 = 1. `OneWayDir`: byte 0x184 = the value's integer parse, low byte.
pub fn read_intersection_entries<R: IntRuleRecord>(key: &[u8], value: &[u8], ctx: &mut IntersectionReadContext<'_, R>) {
    let is = |tag: &str| key.eq_ignore_ascii_case(tag.as_bytes());
    let cur = ctx.current;
    let pair = |v: &[u8]| {
        let mut o = [0i64; 2];
        let n = scan_c(v, b" %d , %d", &mut o);
        (n, GridPoint { x: o[0].trunc::<i32>(), y: o[1].trunc::<i32>() })
    };
    if is("Piece") {
        let text = c_str(value);
        let x = framework::xglobal::parse_float_english(text).to_f32_lossy();
        let Some(c1) = text.iter().position(|&c| c == b',') else { return };
        let rest = &text[c1 + 1..];
        let y = framework::xglobal::parse_float_english(rest).to_f32_lossy();
        let Some(c2) = rest.iter().position(|&c| c == b',') else { return };
        let mut o = [0i64; 3];
        if scan_c(&rest[c2..], b", %i , %i , 0x%x", &mut o) != 3 {
            return;
        }
        let piece = crate::network_intersections::IntPiece {
            piece_id: o[2].trunc::<u32>(),
            rotation: o[0].trunc::<u8>(),
            flipped: o[1].trunc::<u8>(),
            offset_x: x,
            offset_y: y,
        };
        ctx.rules.get_mut(&cur).unwrap().rule_mut().pieces.push(piece);
    } else if is("StepOffsets") {
        let (n, p) = pair(value);
        if n == 2 {
            ctx.rules.get_mut(&cur).unwrap().rule_mut().point_20 = p;
        }
    } else if is("CellLayout") {
        ctx.cell_layout.push(value.to_vec());
    } else if is("ConsLayout") {
        ctx.constraint_layout.push(value.to_vec());
    } else if is("AutoTileBase") {
        ctx.rules.get_mut(&cur).unwrap().set_f14c(convert_to_uint(value).trunc::<u32>());
    } else if is("AutoPathBase") {
        ctx.rules.get_mut(&cur).unwrap().rule_mut().value_150 = convert_to_uint(value).trunc::<u32>();
    } else if is("CheckType") {
        read_check_type(value, ctx.rules.get_mut(&cur).unwrap());
    } else if is("CopyFrom") {
        let src = convert_to_uint(value).trunc::<u32>();
        if !ctx.rules.contains(&src) {
            return;
        }
        // Assigns the rule straight from the source, with no temporary copy, since a temporary would reorder the unordered maps a second time. The destination is taken out of its slot while the source is read, and the map's layout does not change. Self-assignment does nothing.
        let mut r = std::mem::take(ctx.rules.get_mut(&cur).unwrap());
        let id = r.rule_id();
        if src != cur {
            r.assign_from(ctx.rules.get(&src).unwrap());
        }
        let slot = ctx.rules.get_mut(&cur).unwrap();
        *slot = r;
        let r = slot;
        r.rule_mut().id = id;
        r.set_f188(id);
        r.set_f18c(id);
        r.set_f190(id);
        r.set_f194(id);
    } else if is("Transpose") {
        ctx.rules.get_mut(&cur).unwrap().rule_mut().transpose();
    } else if is("Rotate") {
        let n = convert_to_uint(value).trunc::<i32>();
        ctx.rules.get_mut(&cur).unwrap().rule_mut().rotate(n);
    } else if is("Translate") {
        let (_, p) = pair(value);
        ctx.rules.get_mut(&cur).unwrap().rule_mut().translate(p.x, p.y);
    } else if is("ReplacementIntersection") {
        let (_, p) = pair(value);
        let r = ctx.rules.get_mut(&cur).unwrap().rule_mut();
        r.has_complex_origin = 1;
        r.complex_origin = p;
    } else if is("ConvertQueryID") {
        ctx.rules.get_mut(&cur).unwrap().rule_mut().value_d0 = convert_to_uint(value).trunc::<u32>();
    } else if is("PlaceQueryID") {
        ctx.rules.get_mut(&cur).unwrap().rule_mut().value_d4 = convert_to_uint(value).trunc::<u32>();
    } else if is("HandleOffset") {
        let (n, p) = pair(value);
        if n == 2 {
            ctx.rules.get_mut(&cur).unwrap().rule_mut().point_100 = p;
        }
    } else if is("PreviewEffect") {
        ctx.rules.get_mut(&cur).unwrap().rule_mut().name_bytes = value.to_vec();
    } else if is("Costs") {
        let mut o = [0i64; 1];
        if scan_c(value, b" %d ", &mut o) == 1 {
            ctx.rules.get_mut(&cur).unwrap().set_f12c(o[0].trunc::<u32>());
        }
    } else if is("AutoPlace") {
        ctx.rules.get_mut(&cur).unwrap().rule_mut().has_one_way_direction = 1;
    } else if is("OneWayDir") {
        let mut o = [0i64; 1];
        let v = if scan_c(value, b"%d", &mut o) == 1 { o[0] } else { 0 };
        ctx.rules.get_mut(&cur).unwrap().rule_mut().one_way_direction = v.trunc::<u8>();
    }
}

// Support structures, cell and occupant helpers, and placing one occupant by id.

/// The IID `GetNetworkOccupant` asks the cell's occupant for (0xa821ef94, a NetworkOccupantInterface;
/// the av_iface constant 0x49c05b9f is another one, as in `network_lot.rs`).
#[cfg(test)]
const IID_NETWORK_OCCUPANT_A821: u32 = 0xa821_ef94;

/// Triangle order for the four quad triangles used by side lips and retaining walls, over the four quad vertices.
pub const K_SUPPORT_QUAD_TRI_INDICES: [[u32; 3]; 4] = [[0, 2, 1], [1, 2, 3], [0, 1, 2], [1, 3, 2]];
/// Triangle indices for a support column's sides. The opposite-facing column uses flipped indices.
pub const K_COLUMN_TRI_INDICES: [u32; 3] = [0, 1, 2];
pub const K_OPP_COLUMN_TRI_INDICES: [u32; 3] = [0, 2, 1];
/// Per rotation, maps each support point id to a cell corner (4 is the centre). A mirrored network uses a second table.
pub const K_QUAD_VERT_MAP: [[i32; 5]; 4] = [[0, 1, 2, 3, 4], [3, 0, 1, 2, 4], [2, 3, 0, 1, 4], [1, 2, 3, 0, 4]];
pub const K_FLIPPED_QUAD_VERT_MAP: [[i32; 5]; 4] = [[3, 2, 1, 0, 4], [0, 3, 2, 1, 4], [1, 0, 3, 2, 4], [2, 1, 0, 3, 4]];

/// Part flags for the side lip, the retaining wall, and the column's sides and caps.
pub const SIDE_LIP_PART_FLAGS: u32 = 0x00bb_0200;
pub const RETAINING_WALL_PART_FLAGS: u32 = 0x00bb_0000;
pub const COLUMN_SIDE_PART_FLAGS: u32 = 0x0808_0000;
pub const COLUMN_CAP_PART_FLAGS: u32 = 0x0912_220e;

/// Per-instance support state: the support info; the cell corner of each of the two support points (4 is the centre); the terrain altitude under each; and whether the network is more than 0.01 above the terrain at each.
#[derive(Clone, Copy, Debug)]
pub struct SupportInstance<'a> {
    pub info: &'a crate::network_tool_read_data::NetworkSupportStructInfo,
    pub corner0: i32,
    pub corner1: i32,
    pub altitude0: f32,
    pub altitude1: f32,
    pub above0: bool,
    pub above1: bool,
}

impl NetworkTool {
    /// Two floats in the placement parameters' `mid40` bytes, kept as raw bytes in the placement
    /// parameters.
    fn placement_f32(&self, off: usize) -> f32 {
        let p = self.placement_params.borrow();
        f32::from_le_bytes([p.mid40[off], p.mid40[off + 1], p.mid40[off + 2], p.mid40[off + 3]])
    }

    /// Exemplar group used when creating and looking up occupants of this type. The type info's 0x08..0x24 block is stored by [`with_s_network_type_ids`] when type info is reloaded.
    fn type_info_exemplar_group(&self) -> u32 {
        let t = self.type_info().expect("cSC4NetworkTool+0x620 (cSC4NetworkTypeInfo*, set by Init)");
        with_s_network_type_ids(|ids| ids[t].exemplar_group)
    }

    /// Chooses a support type for a cell. Over the four corners, takes the network height minus the terrain height at each vertex. Above 0.01, the result is 1 when the cell's value at 0x544 is greater, else 2. The largest result wins, and 0 is returned when no corner is above 0.01.
    pub fn determine_support_type(&self, cell: &NetworkCellInfo) -> i32 {
        let terrain = self.terrain();
        let mut kind = 0;
        for k in 0..4 {
            let h = cell.height(k);
            let d = h - terrain.get_altitude_by_index(cell.vertex(k));
            if d > 0.01f32 {
                let v = if self.placement_f32(4) > d { 1 } else { 2 };
                if v > kind {
                    kind = v;
                }
            }
        }
        kind
    }

    /// Looks up the exemplar of type 0x6534284a with instance `id`, under `group` (or the type info's group when `group` is 0). Returns none when the resource manager cannot find it.
    pub fn get_occupant_exemplar(&self, id: u32, group: u32) -> Option<Rc<dyn ResExemplarInterface>> {
        let group = if group == 0 { self.type_info_exemplar_group() } else { group };
        let key = PersistResourceKey { type_id: 0x6534_284a, group_id: group, instance_id: id };
        av_iface::sl::rm_get::<dyn ResExemplarInterface>(&*ctx().rm(), &key)
    }

    /// Returns the cell grown by `pad` in each direction, clamped to 0 and to the grid's cell counts minus one.
    pub fn get_padded_rect_around_cell(&self, x: u32, z: u32, rect: &mut GridRect<u32>, pad: u32) {
        rect.x1 = if x <= pad { 0 } else { x.wrapping_sub(pad) };
        let x2 = pad.wrapping_add(x);
        rect.x2 = x2;
        if x2 >= self.cell_count_x() {
            rect.x2 = self.cell_count_x().wrapping_sub(1);
        }
        rect.y1 = if z > pad { z.wrapping_sub(pad) } else { 0 };
        let z2 = pad.wrapping_add(z);
        rect.y2 = z2;
        if z2 < self.cell_count_z() {
            return;
        }
        rect.y2 = self.cell_count_z().wrapping_sub(1);
    }

    /// Outside the city, returns false. Otherwise asks the first occupant of the cell that passes `filter` for the network occupant interface. If that query fails, `out` is left unchanged.
    pub fn get_network_occupant(
        &self,
        x: u32,
        z: u32,
        filter: Option<&Rc<dyn OccupantFilterInterface>>,
        out: &mut Option<Rc<dyn NetworkOccupantInterface>>,
    ) -> bool {
        if self.cell_count_x() <= x || self.cell_count_z() <= z {
            return false;
        }
        let om = self.occupant_manager.borrow().clone().expect("cSC4NetworkTool+0x88 (occupant manager)");
        let mut first: Option<Rc<dyn OccupantInterface>> = None;
        if !om.get_first_occupant_by_standard_city_cell_filter(&mut first, x.cast_signed(), z.cast_signed(), filter) {
            return false;
        }
        let first = first.expect("GetFirstOccupantByStandardCityCell true with a null occupant (the original crashes)");
        match first.as_network_occupant() {
            Some(n) => {
                *out = Some(n);
                true
            }
            None => false,
        }
    }

    /// Returns a copy of support info entry `id` from the type info's support map, not a reference into the map.
    pub fn get_support_structure_info(
        &self,
        id: u32,
    ) -> Option<crate::network_tool_read_data::NetworkSupportStructInfo> {
        let t = self.type_info_index();
        with_s_network_type_info(|v| v[t].supports.get(&id).cloned())
    }

    /// For each highway intersection, calls the highway intersection inserter for (x, z, rule, list, false), stopping after the first whose step reaches 0xdc.
    pub fn insert_highway_intersection_pieces(&self, mut list: Option<&mut Vec<Rc<dyn NetworkOccupantInterface>>>) {
        let intersections = self.intersections.borrow().clone();
        for it in &intersections {
            if it.step >= self.valid_step_count() {
                return;
            }
            self.insert_highway_intersection(it.x, it.z, it.rule, list.as_deref_mut(), self.building() != 0, false);
        }
    }

    /// True when the type's neighborhood has no straight edge and one or two diagonal edges.
    pub fn is_simple_diagonal_network(cell: &NetworkCellInfo, network_type: u32) -> bool {
        let mut straight = [0i32; 4];
        let mut diagonal = [0i32; 4];
        let (mut ns, mut nd) = (0i32, 0i32);
        cell.neighborhoods[network_type as usize].get_straight_and_diagonal_edges(
            &mut straight,
            &mut diagonal,
            &mut ns,
            &mut nd,
        );
        if ns != 0 {
            return false;
        }
        (nd.cast_unsigned()).wrapping_sub(1) < 2
    }

    /// Each tile evaluator for the type, in order and stopping at the first missing one, checks the cell's neighborhood (any type). The first solved tile that lands on the cell gives the id, the rotation (low 7 bits), and the flip (bit 7).
    pub fn solve_multi_type_separation(
        &self,
        pos: &GridPoint<i32>,
        network_type: u32,
        id: &mut u32,
        rotation: &mut u8,
        flip: &mut bool,
    ) -> bool {
        with_s_network_type_info(|infos| {
            let evaluators = &infos[network_type as usize].evaluators;
            if evaluators.is_empty() {
                return false;
            }
            for ev in evaluators {
                let mut nb = NetworkTileNeighborhood::new(pos.x, pos.y, self, network_type, true);
                if let Some(out) = ev.lookup(&mut nb) {
                    for tile in out {
                        let (mut cx, mut cz) = (0u32, 0u32);
                        tile.get_cell(pos.x.cast_unsigned(), pos.y.cast_unsigned(), &mut cx, &mut cz);
                        if pos.x.cast_unsigned() == cx && pos.y.cast_unsigned() == cz {
                            *id = tile.id;
                            *rotation = tile.rotation & 0x7f;
                            *flip = tile.rotation >> 7 != 0;
                            return true;
                        }
                    }
                }
            }
            false
        })
    }

    /// Adds a side lip: a quad from `a` to `b`, spanning 1.5 above to 3 below them. u = z (or x when the two x values differ) / 16; v = 0 on top and 1 at the bottom. Four parts are added with the side lip triangles.
    pub fn add_network_side_lip(occ: &dyn NetworkOccupantInterface, a: &[f32; 3], b: &[f32; 3]) {
        let pos = [
            [a[0], a[1] + 1.5f32, a[2]],
            [b[0], 1.5f32 + b[1], b[2]],
            [a[0], a[1] + -3.0f32, a[2]],
            [b[0], b[1] + -3.0f32, b[2]],
        ];
        let along_z = a[0] == b[0];
        let v = [0.0f32, 0.0, 1.0, 1.0];
        let mut uv = [[0f32; 2]; 4];
        for k in 0..4 {
            uv[k] = [if along_z { pos[k][2] } else { pos[k][0] } * 0.0625f32, v[k]];
        }
        for tri in &K_SUPPORT_QUAD_TRI_INDICES {
            occ.add_part(&pos, &uv, tri, SIDE_LIP_PART_FLAGS);
        }
    }

    /// Adds a retaining wall: the quad from `a` and `b`, lowered by `depth` to the instance's altitudes, with uv = (z or x, y) / 16. Four parts are added with the wall triangles. The receiver is not used.
    pub fn add_retaining_wall(
        &self,
        occ: &dyn NetworkOccupantInterface,
        inst: &SupportInstance,
        a: &[f32; 3],
        b: &[f32; 3],
        depth: f32,
    ) {
        let pos = [
            [a[0], a[1] - depth, a[2]],
            [b[0], b[1] - depth, b[2]],
            [a[0], inst.altitude0, a[2]],
            [b[0], inst.altitude1, b[2]],
        ];
        let along_z = a[0] == b[0];
        let uv = pos.map(|p| [if along_z { p[2] } else { p[0] } * 0.0625f32, p[1] * 0.0625f32]);
        for tri in &K_SUPPORT_QUAD_TRI_INDICES {
            occ.add_part(&pos, &uv, tri, RETAINING_WALL_PART_FLAGS);
        }
    }

    /// Adds a support column: two triangles per side between `top` and `bottom` (u 0 or 1, v = y / 16), then the top cap. All use the column triangle indices, or the opposite indices when flipped.
    pub fn add_support_column_to_occupant(
        occ: &dyn NetworkOccupantInterface,
        top: &[[f32; 3]; 4],
        bottom: &[[f32; 3]; 4],
        flip: bool,
    ) {
        let tri = if flip { &K_OPP_COLUMN_TRI_INDICES } else { &K_COLUMN_TRI_INDICES };
        for n in 1..5usize {
            let (i, j) = (n - 1, n & 3);
            let vt = top[i][1] * 0.0625f32;
            let vb = bottom[i][1] * 0.0625f32;
            let vbj = bottom[j][1] * 0.0625f32;
            let vtj = top[j][1] * 0.0625f32;
            occ.add_part(
                &[top[i], bottom[i], bottom[j]],
                &[[0.0, vt], [0.0, vb], [1.0, vbj]],
                tri,
                COLUMN_SIDE_PART_FLAGS,
            );
            occ.add_part(
                &[top[i], bottom[j], top[j]],
                &[[0.0, vt], [1.0, vbj], [1.0, vtj]],
                tri,
                COLUMN_SIDE_PART_FLAGS,
            );
        }
        occ.add_part(&[top[0], top[1], top[2]], &[[0.0, 0.0], [0.0, 1.0], [1.0, 1.0]], tri, COLUMN_CAP_PART_FLAGS);
        occ.add_part(&[top[0], top[2], top[3]], &[[0.0, 0.0], [1.0, 1.0], [1.0, 0.0]], tri, COLUMN_CAP_PART_FLAGS);
    }

    /// Adds a support pylon. The four points of the rotation's block from the support info (x negated when flipped) sit around the cell centre, scaled by the cell size in metres. They form a column from 1.3 below the occupant's altitude down to the cell's lowest terrain vertex.
    pub fn add_support_pylon(
        &self,
        occ: &dyn NetworkOccupantInterface,
        inst: &SupportInstance,
        cell: &NetworkCellInfo,
    ) {
        let flip = occ.get_flip();
        let fx = cell.x().to_f32_lossy();
        let cs = self.cell_width();
        let fz = cell.z().to_f32_lossy() + 0.5f32;
        let rot = occ.get_rotation().trunc::<u8>() as usize;
        let terrain = self.terrain();
        let mut low = f32::MAX;
        for k in 0..4 {
            let a = terrain.get_altitude_by_index(cell.vertex(k));
            low = if a < low { a } else { low };
        }
        let cx = (fx + 0.5f32) * cs;
        let cz = fz * cs;
        let points = &inst.info.points;
        let mut top = [[0f32; 3]; 4];
        let mut bottom = [[0f32; 3]; 4];
        for k in 0..4 {
            let mut px = points[rot * 8 + 2 * k];
            if flip {
                px = -px;
            }
            let x = px + cx;
            let z = points[rot * 8 + 2 * k + 1] + cz;
            let y = occ.get_altitude(x, z);
            top[k] = [x, y + -1.3f32, z];
            bottom[k] = [x, low, z];
        }
        Self::add_support_column_to_occupant(occ, &top, &bottom, flip);
    }

    /// Adds support structures for pairs of support ids; an odd count panics. Each id becomes a cell corner of the rotation's vertex map (pairs reversed when flipped), with the terrain altitude and network height there; the centre averages the four. When either is more than 0.01 above the terrain, the pair gets a side lip, unless the two corners are neighbours and the type's neighborhood connects on the edge between them, in which case the depth is 0.01 instead of 3. `mode` 1 adds the retaining wall; `mode` 2 adds the pylon at the end.
    pub fn add_support_structures(
        &self,
        occ: &dyn NetworkOccupantInterface,
        cell: &NetworkCellInfo,
        info: &crate::network_tool_read_data::NetworkSupportStructInfo,
        mode: i32,
    ) {
        let rot = occ.get_rotation().trunc::<u8>() as usize;
        let flip = occ.get_flip();
        let mut inst = SupportInstance {
            info,
            corner0: 0,
            corner1: 0,
            altitude0: 0.0,
            altitude1: 0.0,
            above0: false,
            above1: false,
        };
        let count = info.ids.len().trunc::<i32>();
        if count > 0 {
            let map = if flip { &K_FLIPPED_QUAD_VERT_MAP } else { &K_QUAD_VERT_MAP };
            let terrain = self.terrain();
            let centre_altitude = || {
                let s = terrain.get_altitude_by_index(cell.vertex(0));
                let s = terrain.get_altitude_by_index(cell.vertex(1)) + s;
                let s = terrain.get_altitude_by_index(cell.vertex(2)) + s;
                (terrain.get_altitude_by_index(cell.vertex(3)) + s) * 0.25f32
            };
            let centre_height = || (cell.height(0) + cell.height(1) + cell.height(2) + cell.height(3)) * 0.25f32;
            let corner_position = |c: i32| -> [f32; 3] {
                let n = self.vert_count_x().cast_unsigned();
                let cs = self.cell_width();
                if c == 4 {
                    let (corner_a, corner_c) = (cell.vertex(0).cast_unsigned(), cell.vertex(2).cast_unsigned());
                    let x0 = (corner_a % n).to_f32_lossy() * cs;
                    let z0 = (corner_a / n).to_f32_lossy() * cs;
                    let x = (corner_c % n).to_f32_lossy() * cs + x0;
                    let z = (corner_c / n).to_f32_lossy() * cs + z0;
                    [x * 0.5f32, centre_height(), z * 0.5f32]
                } else {
                    let v = cell.vertex(c.wrap::<usize>()).cast_unsigned();
                    [(v % n).to_f32_lossy() * cs, cell.height(c.wrap::<usize>()), (v / n).to_f32_lossy() * cs]
                }
            };
            let mut i = 2i32;
            loop {
                let (first, second) = if flip { (i - 1, i - 2) } else { (i - 2, i - 1) };
                let c0 = map[rot][info.ids[first.wrap::<usize>()] as usize];
                inst.corner0 = c0;
                let (alt0, h0) = if c0 == 4 {
                    (centre_altitude(), centre_height())
                } else {
                    (terrain.get_altitude_by_index(cell.vertex(c0.wrap::<usize>())), cell.height(c0.wrap::<usize>()))
                };
                inst.altitude0 = alt0;
                let d0 = h0 - alt0;
                inst.above0 = d0 > 0.01f32;
                let c1 = map[rot][info.ids[second.wrap::<usize>()] as usize];
                inst.corner1 = c1;
                let (alt1, h1) = if c1 == 4 {
                    (centre_altitude(), centre_height())
                } else {
                    (terrain.get_altitude_by_index(cell.vertex(c1.wrap::<usize>())), cell.height(c1.wrap::<usize>()))
                };
                inst.altitude1 = alt1;
                let d1 = h1 - alt1;
                inst.above1 = d1 > 0.01f32;
                if d0 > 0.01f32 || d1 > 0.01f32 {
                    let a = corner_position(c0);
                    let b = corner_position(c1);
                    // Neighbouring corners: the edge between them (`-corner & 3` of the later one).
                    let shared_edge = if c0 == 4 || c1 == 4 {
                        None
                    } else if c0 == (c1 + 1) & 3 {
                        Some(c1)
                    } else if c1 == (c0 + 1) & 3 {
                        Some(c0)
                    } else {
                        None
                    };
                    let connected = shared_edge.is_some_and(|e| {
                        let t = Self::get_first_network_type_from_flags(cell.network_types());
                        cell.neighborhoods[t as usize].has_connection_on_edge(-e & 3)
                    });
                    let depth = if connected {
                        0.01f32
                    } else {
                        Self::add_network_side_lip(occ, &a, &b);
                        3.0f32
                    };
                    if mode == 1 {
                        self.add_retaining_wall(occ, &inst, &a, &b, depth);
                    }
                }
                if i >= count {
                    break;
                }
                i += 2;
            }
        }
        if mode != 2 {
            return;
        }
        self.add_support_pylon(occ, &inst, cell);
    }

    /// Creates a fresh cell info for (x, z) with the type's flag and four corners (x, z), (x, z + 1), (x + 1, z + 1), (x + 1, z) on the height grid. Each corner takes the network height for the terrain altitude, with the height range around it. Then inserts tile `id` with rotation 2 as a building. When `usable`, each occupant made is marked usable and flag 0x4000 is cleared.
    pub fn place_network_occupant_by_id(&self, x: i32, z: i32, id: u32, usable: bool, network_type: u32) {
        let hooks = self.hooks();
        let mut cell = NetworkCellInfo {
            words_00: [x.cast_unsigned(), z.cast_unsigned(), K_FLAG_FOR_NETWORK_TYPE[network_type as usize]],
            ..Default::default()
        };
        cell.words_18[0] = 0;
        let w = self.vert_count_x();
        let base = (z.wrapping_mul(w)).wrapping_add(x);
        let verts = [
            base,
            base.wrapping_add(w),
            w.wrapping_add(base).wrapping_add(1),
            z.wrapping_mul(w).wrapping_add(x).wrapping_add(1),
        ];
        for (k, v) in verts.iter().enumerate() {
            cell.set_word_at(0xb0 + 4 * k, (*v).cast_unsigned());
        }
        for k in 0..4 {
            cell.set_height(k, 0.0);
        }
        let terrain = self.terrain();
        for (k, v) in verts.iter().enumerate() {
            let h = hooks.get_network_height_for_terrain_height(self, terrain.get_altitude_by_index(*v));
            cell.set_height(k, h);
            let r = self.placement_f32(0);
            cell.set_word_at(0x70 + 8 * k, (h - r).to_bits());
            cell.set_word_at(0x74 + 8 * k, (r + cell.height(k)).to_bits());
        }
        let solved = SolvedCell { id, rotation: 2, cell: 0 };
        let saved = self.building();
        self.store_building(1);
        let mut list: Vec<Rc<dyn NetworkOccupantInterface>> = Vec::new();
        hooks.insert_network_occupant(self, &mut cell, &solved, Some(&mut list));
        for occ in &list {
            if usable {
                occ.set_usable(true);
                occ.clear_network_flag(0x4000);
            }
        }
        self.store_building(saved);
        drop(list);
        drop(cell);
    }

    /// Inserts the network occupants for a solved cell. First the tile's support info is looked up by `solved.id`.
    /// For each network type of the cell (in type order) the exemplar for `solved.id` is requested from the resource manager and released at once. The first hit builds a pre-built piece ([`Self::insert_pre_built_piece`]). With no hit, a plain occupant is created (`CreateNetworkOccupant` clsid 0, SetQuadDraw(id, rotation)).
    /// Then: with a support info and `DetermineSupportType` != 0, `AddSupportStructures` runs and flags 0x40000000 and 0x8000000 are set. A plain occupant gets `SetQuadTrianglesToDraw`. Flag 0x400000 is cleared. ClearNetworkOccsFromCell(x, z) runs.
    /// With a tile grid, the `InsertOccupant` result is stored in the cell. Flag 0x4000 is cleared when the flags have `0x1000_0000`, else set. With a list, the occupant is pushed to it (`AddRef`). Finally Release. Returns 0.
    pub fn insert_network_occupant(
        &self,
        cell: &mut NetworkCellInfo,
        solved: &SolvedCell,
        list: Option<&mut Vec<Rc<dyn NetworkOccupantInterface>>>,
    ) {
        let support = self.get_support_structure_info(solved.id);
        let key = PersistResourceKey {
            type_id: 0x6534_284a,
            group_id: self.type_info_exemplar_group(),
            instance_id: solved.id,
        };
        let rm = ::av_res::exemplar_cache::sp_rm_slots();
        let hooks = self.hooks();
        let mut occ: Option<Rc<dyn NetworkOccupantInterface>> = None;
        let mut pre_built = false;
        for (i, flag) in K_FLAG_FOR_NETWORK_TYPE.iter().enumerate() {
            if cell.network_types() & flag == 0 {
                continue;
            }
            let exemplar_flags = with_s_network_type_ids(|ids| ids[i].exemplar_group);
            let res = rm
                .as_ref()
                .expect("SL::spRM null (the original does not test)")
                .get_resource(&key, IID_ISC_RES_EXEMPLAR);
            if res.is_none() {
                continue;
            }
            // The exemplar is released at once: only its existence counts.
            drop(res);
            occ = Some(self.insert_pre_built_piece(cell, solved, exemplar_flags));
            pre_built = true;
            break;
        }
        let occ = if let Some(o) = occ {
            o
        } else {
            let mut out = None;
            let mut corners = [[0f32; 3]; 4];
            hooks.create_network_occupant(self, cell, &mut out, &mut corners, 0);
            let o = out.expect("CreateNetworkOccupant (the original calls through the null)");
            o.set_quad_draw(solved.id, solved.rotation);
            o
        };
        if let Some(info) = support.as_ref() {
            let kind = self.determine_support_type(cell);
            if kind != 0 {
                self.add_support_structures(&*occ, cell, info, kind);
                occ.set_network_flag(0x4000_0000);
                occ.set_network_flag(0x0800_0000);
            }
        }
        if !pre_built {
            // The underground network tool overrides this method.
            let nb = cell.neighborhoods[self.network_type() as usize];
            hooks.set_quad_triangles_to_draw(self, &occ, &nb);
        }
        occ.clear_network_flag(0x0040_0000);
        let filter = self.occupant_filter.borrow().clone();
        hooks.clear_network_occs_from_cell(self, cell.x(), cell.z(), filter.as_ref());
        let om = self.occupant_manager.borrow().clone();
        if let Some(om) = om {
            let r = om.insert_occupant(occ.as_occupant().as_ref(), self.insert_occupant_arg());
            cell.set_byte_at(0x5c, u8::from(r));
        }
        if occ.get_network_flag() & 0x1000_0000 == 0 {
            occ.set_network_flag(0x4000);
        } else {
            occ.clear_network_flag(0x4000);
        }
        if let Some(list) = list {
            // The AddRef is the clone the list keeps (push_back: a node before the sentinel).
            list.push(occ.clone());
        }
    }

    /// The pre-built branch of `InsertNetworkOccupant`: `CreateNetworkOccupant` (clsid 0x49c1a034), SetQuadDraw(id, rotation), flags clear 0x2000000 and 0x4000000 and set 0x8000000, then QI(0x49c1a034) and its `GetPosition`.
    /// When the occupant's network flags hold at most one type (`(f + 0x1fff) & (f & 0x1fff)` is 0), the piece's neighborhood picks flag `0x100_0000` and `RecomputeShearTransform` runs. Then a support model is added ([`Self::add_pre_built_support_model`]).
    /// Last come SetExemplarForOccupant(occ, id, zero offset, rotation, exemplar of the network type) and the Release of the QI.
    fn insert_pre_built_piece(
        &self,
        cell: &mut NetworkCellInfo,
        solved: &SolvedCell,
        exemplar_flags: u32,
    ) -> Rc<dyn NetworkOccupantInterface> {
        let hooks = self.hooks();
        let mut out = None;
        let mut corners = [[0f32; 3]; 4];
        hooks.create_network_occupant(self, cell, &mut out, &mut corners, CLSID_NETWORK_OCCUPANT_WITH_PRE_BUILT_MODEL);
        let occ = out.expect("CreateNetworkOccupant (the original calls through the null)");
        occ.set_quad_draw(solved.id, solved.rotation);
        occ.clear_network_flag(0x0200_0000);
        occ.clear_network_flag(0x0400_0000);
        occ.set_network_flag(0x0800_0000);
        let offset = [0f32; 4];
        let pb = qi_pre_built_model_occupant(&occ)
            .expect("QI(0x49c1a034) of a pre-built piece (the original calls through the null)");
        let mut pos = [0f32; 3];
        pb.get_position(&mut pos);
        let flags = occ.get_network_flag();
        let types = flags & 0x1fff;
        if flags.wrapping_add(0x1fff) & types == 0 {
            // The first type of the flags; none (13) reads the cell's 14th neighborhood.
            let idx = K_FLAG_FOR_NETWORK_TYPE.iter().position(|f| f & types != 0).unwrap_or(13);
            let nb = if idx < 13 {
                cell.neighborhoods[idx].0.cast_unsigned()
            } else {
                cell.neighborhood_54.0.cast_unsigned()
            };
            let nb_word_masked = ((nb & 0x0707_0707).wrapping_add(0x0707_0707)) & 0x0808_0808;
            let edge_bits_spread = nb_word_masked.wrapping_mul(0x0101_0101);
            let edges = edge_bits_spread >> 27;
            let mask = nb_word_masked.wrapping_mul(0x0102_0408) >> 27;
            match edges as u8 {
                2 => {
                    let pick =
                        if matches!(nb, 0x103 | 0x1_0300 | 0x103_0000 | 0x300_0001) { [3u32, 12] } else { [9, 6] };
                    if pick.contains(&(mask & 0x1f)) {
                        occ.set_network_flag(0x0100_0000);
                    }
                }
                1 => {
                    if matches!(nb & 0x0303_0303, 3 | 0x100 | 0x3_0000 | 0x100_0000) {
                        occ.set_network_flag(0x0100_0000);
                    }
                }
                _ => {
                    if nb == 0x103_0103 && edges == 4 {
                        occ.set_network_flag(0x0100_0000);
                    }
                }
            }
            hooks.recompute_shear_transform(self, &occ);
            // The support model ids of network type `idx`. Unlike the original game, index 13 (no
            // type in the flags) reads past the 13 entries there; here it takes no ids.
            let ids: Vec<u32> =
                if idx < 13 { with_s_network_type_info(|v| v[idx].vector_150.clone()) } else { Vec::new() };
            if !ids.is_empty() {
                let k = i64::from(self.preview_tile_offset().cast_signed()).cast_unsigned();
                let id = ids[if (ids.len() as u64) > k { k.wrap::<usize>() } else { 0 }];
                self.add_pre_built_support_model(
                    &*occ,
                    &*pb,
                    cell,
                    solved,
                    &corners,
                    &pos,
                    types,
                    nb,
                    edges,
                    edge_bits_spread,
                    mask,
                    id,
                );
            }
        }
        hooks.set_exemplar_for_occupant(self, &occ, solved.id, &offset, solved.rotation, exemplar_flags);
        drop(pb);
        occ
    }

    /// Adds the support model of a single-type pre-built piece.
    /// Highways and avenues (types 0x4 and 0x40) place it by the neighborhood word. Straight and diagonal words use 45 degrees and offset `(0, (h1 + h3) / 2 - y, 0)`. The T words 0x40200/0x2040000 (and 0x2040200 on an odd z or next to a multi-type cell) use `(8, h, 0)`. The words 0x4000002/0x4020000 (and 0x4020002 on an odd x or horizontally next to a multi-type cell) use `(0, h, 8)`.
    /// Every other type gets an offset `(dx, dz)` and an angle from the word:
    /// - A one-edge end: the edge's side 0.65 * +-4 + -+4, at 45 degrees. The words 0x301/0x30100 give -45 degrees at (-4, -4)/(4, -4).
    /// - A two-edge corner (mask 3/6/9/12) with diagonal bits: the edge pair rotated to the front (`solved.rotation`, mirrored when negative) gives the angle in pi/16 steps, and the corner gives the offset.
    /// - A straight/sharp word: no offset, angle 0 unless the half-cell rule of 0x20002/0x2000200 skips it.
    ///   The height is `GetAltitude(pos + offset) - y - 0.65 * max(slope)`. The slopes are `(|nx| + |nz|) / |ny|` of `GetNormal` at corners 0 and 2 (flag `0x100_0000`) or 1 and 3.
    ///   The arithmetic is f32 in a fixed order, and the angle and offset constants (0.7853975, 0.19634955, 0.65, 4.0, 8.0) must be kept exactly.
    #[allow(clippy::too_many_arguments)]
    fn add_pre_built_support_model(
        &self,
        occ: &dyn NetworkOccupantInterface,
        pb: &dyn crate::network_manager::PreBuiltModelOccupant,
        cell: &NetworkCellInfo,
        solved: &SolvedCell,
        corners: &[[f32; 3]; 4],
        pos: &[f32; 3],
        types: u32,
        nb: u32,
        edges: u32,
        edge_bits_spread: u32,
        mask: u32,
        id: u32,
    ) {
        const QUARTER_PI: f32 = f32::from_bits(0x3f49_0fd0);
        const SIXTEENTH_PI: f32 = f32::from_bits(0x3e49_0fdb);
        const K065: f32 = f32::from_bits(0x3f26_6666);
        let half_h = || (cell.height(1) + cell.height(3)) * 0.5f32 - pos[1];
        if types == 4 || types.trunc::<u16>() == 0x40 {
            // Matches the neighborhood word to the 45-degree case (no offset), the x = 8 case, or the z = 8 case.
            let (off_x, off_z, angle) = match nb {
                0x103 | 0x1_0300 | 0x103_0000 | 0x103_0103 | 0x300_0001 | 0x301_0301 => (0.0f32, 0.0f32, QUARTER_PI),
                0x4_0200 | 0x204_0000 => (8.0, 0.0, 0.0),
                0x204_0200
                    if cell.z() & 1 != 0
                        || self.adjacent_vertically_to_multitype(cell.x(), cell.z(), cell.network_types()) =>
                {
                    (8.0, 0.0, 0.0)
                }
                0x400_0002 | 0x402_0000 => (0.0, 8.0, 0.0),
                0x402_0002
                    if cell.x() & 1 != 0
                        || self.adjacent_horizontally_to_multitype(cell.x(), cell.z(), cell.network_types()) =>
                {
                    (0.0, 8.0, 0.0)
                }
                _ => return,
            };
            pb.add_support_model(id, angle, [off_x, half_h(), off_z]);
            return;
        }
        // Zero constant (0.0).
        let nb_twos = nb & 0x0202_0202;
        let (off_z_one_edge, off_x_one_edge, angle): (f32, f32, f32);
        if nb & 0x0101_0101 != 0 && edges == 1 {
            let sx = if nb & 0xff_ff00 == 0 { -4.0f32 } else { 4.0 };
            let sz = if nb > 0xffff { 4.0f32 } else { -4.0 };
            let neg_sx = -sx;
            let (ea, eb) = if nb_twos == 0 { (neg_sx, sz) } else { (sz, sx) };
            let (fa, fb) = if nb_twos == 0 { (sz, sx) } else { (neg_sx, sz) };
            off_z_one_edge = eb * K065 + fb;
            off_x_one_edge = ea * K065 + fa;
            angle = QUARTER_PI;
        } else if nb == 0x301 {
            (off_z_one_edge, off_x_one_edge, angle) = (-4.0, -4.0, -QUARTER_PI);
        } else if nb == 0x3_0100 {
            (off_z_one_edge, off_x_one_edge, angle) = (4.0, -4.0, -QUARTER_PI);
        } else {
            let inv_bits = !(nb << 1) & nb_twos;
            let high_bits = nb & 0xf8f8_f8f8;
            let corner = edges == 2 && (inv_bits | high_bits) != 0 && (1u32 << (mask & 31)) & 0x1248 != 0;
            if corner {
                let mut v = nb;
                if (solved.rotation.cast_signed()) < 0 {
                    let mut m = TileNeighborhoodCompact(0);
                    TileNeighborhoodCompact(nb.cast_signed()).get_mirror_image_equivalent(&mut m);
                    v = m.0.cast_unsigned();
                }
                let r = solved.rotation & 3;
                if r != 0 {
                    let sh = (u32::from(r)) << 3;
                    v = (v >> sh).wrapping_add(v << (32 - sh));
                }
                let mut rot_word = 0i32;
                while !(v.trunc::<u8>() != 0 && v & 0xff00 != 0) {
                    rot_word -= 4;
                    v = v.rotate_right(8);
                }
                let b0 = v.trunc::<u8>();
                let b1 = (v >> 8).trunc::<u8>();
                let rot_r = (v & 3).cast_signed();
                let sh_amt = ((v >> 8) & 3).cast_signed();
                let mut rot_tmp = (rot_word + 4 - 2 * rot_r) & 0xe;
                let rot_lo = rot_word + 8 - 2 * sh_amt;
                if b0 & 0xf8 != 0 {
                    if rot_r == 2 {
                        if b0 & 0x10 == 0 { rot_tmp |= 1 } else { rot_tmp -= 1 }
                    } else {
                        rot_tmp = rot_r + rot_tmp - 2;
                    }
                }
                let mut half_span = rot_lo & 0xe;
                if b1 & 0xf8 != 0 {
                    if sh_amt == 2 {
                        if b1 & 0x10 == 0 { half_span |= 1 } else { half_span -= 1 }
                    } else {
                        half_span = sh_amt + half_span - 2;
                    }
                }
                let (mirror_v, mirror_m) =
                    if rot_tmp > half_span { (rot_tmp, half_span) } else { (half_span, rot_tmp) };
                let lo = if mirror_v - mirror_m > 8 { mirror_m + 16 } else { mirror_m };
                angle = (mirror_v + lo + 8).to_f32_lossy() * SIXTEENTH_PI;
                (off_z_one_edge, off_x_one_edge) = match mask & 0x1f {
                    6 => (4.0, -4.0),
                    3 => (-4.0, -4.0),
                    9 => (-4.0, 4.0),
                    12 => (4.0, 4.0),
                    _ => (0.0, 0.0),
                };
            } else {
                let one_edge_side = edges == 1 && inv_bits != 0;
                let flat = if edges == 2 { high_bits != 0 } else { edge_bits_spread > 0x17ff_ffff };
                if !flat && !one_edge_side {
                    let skip = match nb {
                        0x2_0002 => {
                            cell.x() & 1 == 0
                                && !self.adjacent_horizontally_to_multitype(cell.x(), cell.z(), cell.network_types())
                        }
                        0x200_0200 => {
                            cell.z() & 1 == 0
                                && !self.adjacent_vertically_to_multitype(cell.x(), cell.z(), cell.network_types())
                        }
                        _ => true,
                    };
                    if skip {
                        return;
                    }
                }
                (off_z_one_edge, off_x_one_edge, angle) = (0.0, 0.0, 0.0);
            }
        }
        // L100189efc.
        // HasNetworkFlag (slot 8) and GetNormal (slot 57) of the QI'd object: the occupant's slots.
        let (a, b) = if occ.has_network_flag(0x0100_0000) { (0usize, 2usize) } else { (1, 3) };
        let n1 = occ.get_normal(corners[a][0], corners[a][2]);
        let n2 = occ.get_normal(corners[b][0], corners[b][2]);
        let alt = occ.get_altitude(off_z_one_edge + pos[0], off_x_one_edge + pos[2]);
        let r1 = (n1.z.abs() + n1.x.abs()) / n1.y.abs();
        let r2 = (n2.z.abs() + n2.x.abs()) / n2.y.abs();
        let m = if r2 > r1 { r2 } else { r1 };
        let h = m * -K065 + (alt - pos[1]);
        pb.add_support_model(id, angle, [off_z_one_edge, h, off_x_one_edge]);
    }

    /// Inserts the solved cells' occupants into the network, or only previews them when building is off or `preview_only` is set.
    /// When building and not previewing: each solved cell with a cell info is marked as solved. A cell without an occupant, or whose occupant is neither `0x200000` nor `0x400000`, goes to `InsertNetworkOccupant`. An immovable (`0x400000`) occupant on a type-10 cell whose one-way directions differ gets the solved ones and is made unusable, then usable again.
    /// A `0x200000` occupant is refreshed: edge types are set per cell type, the exemplar for each type is looked up, and its quad draw is set from the solved rotation (or the connection-path rotation when overridden) with flags `0x8000000` set and `0x2000000` and `0x4000000` cleared. Without an override the path ID override is the exemplar id or 0. The occupant is then removed from the occupant manager, made unusable, reinserted, and made usable again if its connection node edge types match the last type's edges.
    /// When previewing: each solved cell with a cell info gets its four corner heights from the network vertex heights (plus 100000 at network height), is marked solved unless `preview_only`, and is added as a cell preview. Each intersection does the same for its footprint cells and, for a cell with a rule tile whose flag is set, adds a preview per network type: textured when the multi-type tile texture exists, otherwise untextured at that type's altitude.
    /// Cell info is copied and written back around calls that may reach the cache; the contents are unchanged.
    pub fn insert_occupants_for_solved_cells(
        &self,
        cells: &mut [SolvedCell],
        mut list: Option<&mut Vec<Rc<dyn NetworkOccupantInterface>>>,
        preview_only: bool,
    ) {
        let hooks = self.hooks();
        if self.building() != 0 && !preview_only {
            for solved in cells.iter() {
                let Some((occ, flags, f58)) = self.get_cell_info(solved.cell, |c| {
                    c.set_byte_at(0x59, 1);
                    (c.occupant.clone(), c.network_types(), c.byte_58)
                }) else {
                    continue;
                };
                let occ = match occ {
                    Some(o) if o.has_network_flag(0x0020_0000) => o,
                    Some(o) if o.has_network_flag(0x0040_0000) => {
                        if flags & 0x400 != 0 && o.get_one_way_directions().trunc::<u8>() != f58 {
                            o.set_one_way_directions(f58);
                            o.set_usable(false);
                            o.set_usable(true);
                        }
                        continue;
                    }
                    _ => {
                        let mut cell = self.copy_cell_info(solved.cell).expect("GetCellInfo of a solved cell");
                        hooks.insert_network_occupant(self, &mut cell, solved, list.as_deref_mut());
                        self.store_cell_info(solved.cell, cell);
                        continue;
                    }
                };
                self.refresh_solved_occupant(&*occ, solved);
            }
            return;
        }
        for solved in cells.iter() {
            let Some(cell) = self.solved_cell_heights(solved.cell, preview_only) else {
                continue;
            };
            hooks.add_cell_preview(self, &cell, solved);
        }
        let intersections = self.intersections.borrow().clone();
        let nm = ::av_lib::sl_accessor::network_manager();
        for it in &intersections {
            // 0x7ab50e44 / 0x1abe787d: the preview textures (AddCellPreview's key).
            let mut key = PersistResourceKey { type_id: 0x7ab5_0e44, group_id: 0x1abe_787d, instance_id: 0 };
            for &id in &it.cells {
                let Some(cell) = self.solved_cell_heights(id, preview_only) else {
                    continue;
                };
                let tile = with_s_intersection_rules(|m| {
                    let rule = m.get(&it.rule)?;
                    let dx = (cell.x().cast_signed()).wrapping_sub(it.x);
                    let dz = (cell.z().cast_signed()).wrapping_sub(it.z);
                    rule.get_tile_info(dx, dz).copied()
                });
                let Some(tile) = tile else {
                    continue;
                };
                if cell.neighborhood_54.0 == 0 {
                    continue;
                }
                let heights = [cell.height(0), cell.height(1), cell.height(2), cell.height(3)];
                let pos = GridPoint { x: cell.x().cast_signed(), y: cell.z().cast_signed() };
                for (t, &altitude) in K_ALTITUDE_FOR_NETWORK_TYPE[..13].iter().enumerate() {
                    if cell.neighborhoods[t].0 == 0 {
                        continue;
                    }
                    let mut rotation = tile.rotation_4 & 3;
                    let mut flip = (tile.rotation_4 >> 7) != 0;
                    let mut piece = 0u32;
                    if self.solve_multi_type_separation(&pos, t.trunc::<u32>(), &mut piece, &mut rotation, &mut flip) {
                        let nm = nm.as_ref().expect("SL::NetworkManager() null (the original does not test)");
                        key.instance_id =
                            nm.map_preview_texture(piece.wrapping_add(self.preview_tile_offset()), &mut rotation);
                        hooks.preview_add_textured_selection(
                            self,
                            &pos,
                            0xff00_00ff,
                            &heights,
                            &key,
                            i32::from(rotation),
                            flip,
                            false,
                            altitude,
                        );
                    } else {
                        hooks.preview_add_untextured_selection(
                            self,
                            &pos,
                            0xff80_80ff,
                            Some(&heights),
                            altitude,
                            false,
                        );
                    }
                }
            }
        }
    }

    /// Reads a cell's info for the preview step and sets its four corner heights from the network vertex heights (plus 100000 when the cell is at network height).
    /// Marks the cell as solved unless `preview_only`. Returns the cell, or none if there is none.
    fn solved_cell_heights(&self, id: u32, preview_only: bool) -> Option<NetworkCellInfo> {
        let mut cell = self.copy_cell_info(id)?;
        let base = if cell.byte_at(0x5e) == 0 { 0 } else { 100_000 };
        let hooks = self.hooks();
        for k in 0..4 {
            let h = hooks.get_network_vertex_ht(self, cell.vertex(k).wrapping_add(base));
            cell.set_height(k, h);
        }
        if !preview_only {
            cell.set_byte_at(0x59, 1);
        }
        self.store_cell_info(id, cell.clone());
        Some(cell)
    }

    /// Refreshes the occupant of a `0x200000` cell. The cell is read again from the cache, since nothing earlier writes it.
    fn refresh_solved_occupant(&self, occ: &dyn NetworkOccupantInterface, solved: &SolvedCell) {
        let (flags, edges) = self
            .get_cell_info(solved.cell, |c| (c.network_types(), c.neighborhoods.map(|n| n.0.cast_unsigned())))
            .expect("GetCellInfo of a solved cell");
        // No null test of SL::spRM in the original.
        let rm = ::av_res::exemplar_cache::sp_rm_slots();
        let mut last_edges = 0u32;
        let mut found = false;
        for (t, flag) in K_FLAG_FOR_NETWORK_TYPE.iter().enumerate() {
            if flags & flag == 0 {
                continue;
            }
            last_edges = edges[t];
            occ.set_edge_types_flag(NetworkManager_eNetworkType(t.trunc::<u32>()), last_edges);
            let group = with_s_network_type_ids(|ids| ids[t].exemplar_group);
            let key = PersistResourceKey { type_id: 0x6534_284a, group_id: group, instance_id: solved.id };
            if rm
                .as_ref()
                .expect("SL::spRM null (the original does not test)")
                .get_resource(&key, IID_ISC_RES_EXEMPLAR)
                .is_some()
            {
                // Released at once: only its existence counts.
                found = true;
            }
        }
        // GetConnectionNodeEdgeTypes's second out is compared even when it fails (then the
        // result is false anyway).
        let (mut e0, mut e1) = (0u32, 0u32);
        let ok = occ.get_connection_node_edge_types(&mut e0, &mut e1);
        let usable = ok && last_edges == e1;
        let rotation = if occ.get_connection_path_id_override() == 0 {
            solved.rotation
        } else {
            occ.get_rotation_and_flip().trunc::<u8>()
        };
        occ.set_quad_draw(solved.id, rotation);
        occ.set_network_flag(0x0800_0000);
        occ.clear_network_flag(0x0200_0000);
        occ.clear_network_flag(0x0400_0000);
        if occ.get_connection_path_id_override() == 0 {
            occ.set_path_id_override(if found { solved.id } else { 0 });
        }
        let om = ctx().occupant_manager();
        om.remove_occupant(occ.as_occupant().as_ref(), false, 0);
        occ.set_usable(false);
        om.insert_occupant(occ.as_occupant().as_ref(), 0);
        occ.set_usable(usable);
    }
}

// ---- R-O0-04d: smoothing set, cross sections, placeholder cells, re-solved occupants ----

/// Cell x offset to the neighbour across each edge 0..3.
pub const K_NEXT_X_EDGE: [i32; 4] = [-1, 0, 1, 0];
pub const K_NEXT_Z_EDGE: [i32; 4] = [0, -1, 0, 1];

/// Two vertex ids for a cross-section. An id offset by 100000 is the vertex at network height; 0xffffffff means none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrossSection {
    pub a: u32,
    pub b: u32,
}

/// The vertex offset added when the cell sits at network height (its flag set): 0x186a0.
const NETWORK_VERTEX_OFFSET: u32 = 100_000;

thread_local! {
    /// Per vertex row, the minimum and maximum x as two shorts, used as scratch space when computing the initial
    /// smoothing set. It holds at least the 257 vertex rows of the original's largest city and grows to the vertex
    /// rows of a deeper (giant) city.
    static SCANS: RefCell<Vec<[i16; 2]>> = RefCell::new(vec![[0; 2]; 257]);
}

impl NetworkTool {
    /// The cell's network height flag as the vertex offset (0 or 100000).
    fn network_vertex_offset(cell: &NetworkCellInfo) -> u32 {
        if cell.byte_at(0x5e) == 0 { 0 } else { NETWORK_VERTEX_OFFSET }
    }

    /// The four vertex ids of the cell.
    fn cell_vertices(cell: &NetworkCellInfo) -> [u32; 4] {
        [
            cell.vertex(0).cast_unsigned(),
            cell.vertex(1).cast_unsigned(),
            cell.vertex(2).cast_unsigned(),
            cell.vertex(3).cast_unsigned(),
        ]
    }

    /// For every cell in the position-changed list, refreshes its four corner heights from the network vertex heights (plus 100000 at network height).
    /// A cell whose height changed, that is not yet solved, and that has an occupant is pushed as a newly solved cell using that occupant's piece ID and rotation, and its index is recorded.
    /// Cell info and occupant are not null-checked, so a missing one panics.
    pub fn mark_position_changed_existing_occupants_as_newly_solved(&self) {
        let hooks = self.hooks();
        let ids: Vec<u32> = self.smoothing_cells.borrow().iter().copied().collect();
        for id in ids {
            let (verts, off) = self
                .get_cell_info(id, |c| (Self::cell_vertices(c), Self::network_vertex_offset(c)))
                .expect("GetCellInfo null in MarkPositionChanged (the original crashes)");
            let mut changed = false;
            for (k, &v) in verts.iter().enumerate() {
                let h = hooks.get_network_vertex_ht(self, v.wrapping_add(off).cast_signed());
                let mut wc = self.world_cache.borrow_mut();
                let c = wc.get_cell(id).expect("cell");
                if !(h == c.height(k)) {
                    changed = true;
                }
                c.set_height(k, h);
            }
            if changed {
                self.re_solve_cell(&*hooks, id, None);
            }
        }
    }

    /// The common tail of the two Mark* bodies: when the cell's `solved_cell_id` is below 0 and its
    /// flag byte is set, the network occupant lookup at the cell (`at`, else the cell's own x/z)
    /// through `occupant_filter`, then `solved_cell_id` = the solved-cell count, the heights
    /// refreshed from `satisfier_228` (`MarkTerrainChanged` only, `at` given) and a solved-cell
    /// record of `PieceId`, the rotation and flip as a byte, and id pushed; the occupant released.
    fn re_solve_cell(&self, hooks: &dyn NetworkToolHooks, id: u32, at: Option<(u32, u32)>) {
        let state =
            self.world_cache.borrow_mut().get_cell(id).map(|c| (c.solved_cell_id, c.byte_at(0x59), c.x(), c.z()));
        let Some((solved, f59, cx, cz)) = state else { return };
        if solved >= 0 || f59 == 0 {
            return;
        }
        let (x, z) = at.unwrap_or((cx, cz));
        let filter = self.occupant_filter.borrow().clone();
        let mut occ: Option<Rc<dyn NetworkOccupantInterface>> = None;
        hooks.get_network_occupant(self, x, z, filter.as_ref(), &mut occ);
        let occ = occ.expect("GetNetworkOccupant left the occupant null (the original crashes)");
        let piece = occ.piece_id().cast_unsigned();
        let rotation = occ.get_rotation_and_flip().trunc::<u8>();
        let n = self.solved_cells.borrow().len().trunc::<u32>();
        {
            let mut wc = self.world_cache.borrow_mut();
            let c = wc.get_cell(id).expect("cell");
            c.solved_cell_id = n.cast_signed();
            if at.is_some() {
                let sat = self.satisfier_228.borrow();
                for k in 0..4 {
                    let h = sat.height(c.vertex(k)).unwrap_or_else(|| c.height(k));
                    c.set_height(k, h);
                }
            }
        }
        self.solved_cells.borrow_mut().push(SolvedCell { id: piece, rotation, cell: id });
    }

    /// For each changed vertex, checks the cells touching it (up to one step back in x and z, clipped to the city).
    /// Each unsolved cell with an occupant gets that occupant looked up, its solved index set to the current count, its four corner heights taken from the satisfier's height, and is pushed as solved.
    pub fn mark_terrain_changed_existing_occupants_as_newly_solved(&self, verts: &[u32]) {
        let hooks = self.hooks();
        for &v in verts {
            let w = self.vert_count_x().cast_unsigned();
            let (z, x) = (v / w, v % w);
            let x0 = if (x.cast_signed()) <= 0 { 0 } else { (x.cast_signed()).wrapping_sub(1) };
            let z0 = if (z.cast_signed()) <= 0 { 0 } else { (z.cast_signed()).wrapping_sub(1) };
            let (cx, cz) = (self.cell_count_x(), self.cell_count_z());
            let x1 = if cx > x { x.cast_signed() } else { cx.wrapping_sub(1).cast_signed() };
            let z1 = if cz > z { z.cast_signed() } else { cz.wrapping_sub(1).cast_signed() };
            let mut zz = z0;
            while zz <= z1 {
                let mut xx = x0;
                while xx <= x1 {
                    let id = ((zz.cast_unsigned()) << 16).wrapping_add(xx.cast_unsigned());
                    if self.get_cell_info(id, |_| ()).is_some() {
                        self.re_solve_cell(&*hooks, id, Some((xx.cast_unsigned(), zz.cast_unsigned())));
                    }
                    xx += 1;
                }
                zz += 1;
            }
        }
    }

    /// Returns the ID of the placeholder cell at x and z. If the cache has a cell there, that one is used.
    /// Otherwise a new cell info is created with the position, the flag for the network type, the byte flag set, cleared fields, solved index -1, and the cell's four vertices. Per corner it stores the terrain altitude and the height range (h - t, t + h), where t is the type's threshold. It is then registered with the cache. Bytes that are otherwise left uninitialized are zeroed.
    pub fn create_placeholder_cell_info(&self, x: u32, z: u32, network_type: u32) -> u32 {
        let id = (z << 16).wrapping_add(x);
        if self.world_cache.borrow_mut().get_cell(id).is_some() {
            return id;
        }
        let mut c = NetworkCellInfo::default();
        c.words_00[0] = x;
        c.words_00[1] = z;
        c.words_00[2] = K_FLAG_FOR_NETWORK_TYPE[network_type as usize];
        c.words_18[0] = (c.words_18[0] & !0xff) | 1;
        c.words_18[1] = 0;
        c.set_word_at(0x59, 0);
        c.set_byte_at(0x5f, 0);
        c.set_byte_at(0x5d, 0);
        c.set_byte_at(0x5e, 0);
        c.solved_cell_id = -1;
        let w = self.vert_count_x().cast_unsigned();
        let row = z.wrapping_mul(w);
        let cell_vert_base = row.wrapping_add(x);
        c.set_word_at(0xb0, cell_vert_base);
        c.set_word_at(0xb4, cell_vert_base.wrapping_add(w));
        c.set_word_at(0xb8, w.wrapping_add(cell_vert_base).wrapping_add(1));
        c.set_word_at(0xbc, row.wrapping_add(x).wrapping_add(1));
        let ter = self.terrain();
        for k in 0..4 {
            let h = ter.get_altitude_by_index(c.vertex(k));
            c.set_height(k, h);
            let t = with_s_network_type_info(|ti| ti[network_type as usize].float_c0);
            c.set_word_at(0x70 + 8 * k, (h - t).to_bits());
            c.set_word_at(0x74 + 8 * k, (t + c.height(k)).to_bits());
        }
        *self.world_cache.borrow_mut().create_cell(id) = c;
        id
    }

    /// Adds a solved cell for each footprint cell of every intersection with a known rule.
    /// The origin cell is fetched first, which fills the cache. Each footprint cell gets a placeholder with the intersection's type, a flag set, and the network flag from the rule when the tile flag is set. Its rotation and flip come from the first piece.
    pub fn insert_intersection_cells_into_solved_set(&self) {
        let inters = self.intersections.borrow().clone();
        for it in &inters {
            let rule = with_s_intersection_rules(|m| {
                m.get(&it.rule).map(|r| {
                    let cells: Vec<(i32, i32, bool)> = r
                        .footprint
                        .iter()
                        .map(|p| {
                            (
                                p.x,
                                p.y,
                                r.get_tile_info(p.x, p.y)
                                    .expect("cIntRule::GetTileInfo null (the original crashes)")
                                    .no_check_cell
                                    != 0,
                            )
                        })
                        .collect();
                    let rotation = match r.pieces.first() {
                        Some(p) if !cells.is_empty() => ((u8::from(p.flipped != 0)) << 7).wrapping_add(p.rotation),
                        _ => 0,
                    };
                    (cells, r.network_flags, rotation)
                })
            });
            let Some((cells, flags, rotation)) = rule else { continue };
            self.get_cell_info(((it.z.cast_unsigned()) << 16).wrapping_add(it.x.cast_unsigned()), |_| ());
            for (dx, dz, flagged) in cells {
                let id = self.create_placeholder_cell_info(
                    (dx.cast_unsigned()).wrapping_add(it.x.cast_unsigned()),
                    (dz.cast_unsigned()).wrapping_add(it.z.cast_unsigned()),
                    self.network_type(),
                );
                let cell = {
                    let mut wc = self.world_cache.borrow_mut();
                    let c = wc.get_cell(id).expect("placeholder cell");
                    c.set_byte_at(0x5a, 1);
                    if flagged {
                        c.words_00[2] = flags;
                    }
                    c.x().wrapping_add(c.z() << 16)
                };
                self.solved_cells.borrow_mut().push(SolvedCell { id: 0, rotation, cell });
            }
        }
    }

    /// The cell info for id is present with its flag clear: the test both branches of
    /// `ComputeInitialSmoothingSet` use before inserting a cell into `smoothing_cells`.
    fn smoothing_cell_candidate(&self, id: u32) {
        if self.get_cell_info(id, |c| c.byte_at(0x5d) == 0) == Some(true) {
            self.smoothing_cells.borrow_mut().insert(id);
        }
    }

    /// The vertex index of (x, z) from the terrain, inserted into `smoothing_verts`.
    fn smoothing_vertex(&self, ter: &dyn TerrainInterface, x: i32, z: i32) {
        let v = ter.get_vert_index(x, z).cast_unsigned();
        self.smoothing_verts.borrow_mut().insert(v);
    }

    /// Rebuilds the smoothing set: clears the cell set and the outline vertex set, then:
    /// - For a straight drag, takes the box of the dragged cells grown by border (the far side by border + 1, clipped to the grid). Adds every cell in the box without the flag 0x5d set, and the box-border vertices that lie off the map edge.
    /// - Otherwise, for each vertex row, finds the x range covered by solved cells grown by border. Adds the cells in those rows, and the outline vertices: the first and last rows (when not at the grid edge), plus for each row in between its ends and any stretches the adjacent rows do not cover.
    ///   If no solved cell is in the cache, the row minimum stays 10000 and this panics.
    pub fn compute_initial_smoothing_set(&self, border: i32) {
        self.smoothing_cells.borrow_mut().clear();
        self.smoothing_verts.borrow_mut().clear();
        let total = self.total_step_count();
        let solved = self.solved_cells.borrow().len().wrap::<i64>();
        if total == self.straight_step_count() && solved == i64::from(total) {
            self.smoothing_set_straight(border);
        } else {
            self.smoothing_set_scans(border);
        }
    }

    /// Initial smoothing set for a straight drag.
    fn smoothing_set_straight(&self, border: i32) {
        let (mut min_x, mut max_x, mut min_z, mut max_z) = (10000i32, -1i32, 10000i32, -1i32);
        {
            let steps = self.dragged_steps.borrow();
            let cells = self.dragged_cells.borrow();
            for s in 0..self.valid_step_count().max(0).wrap::<usize>() {
                let st = steps[s];
                if st.first > st.last {
                    continue;
                }
                let mut i = st.first;
                let mut p = i64::from(st.first.cast_signed()).wrap::<usize>();
                loop {
                    let (x, z) = (cells[p].x.cast_signed(), cells[p].y.cast_signed());
                    if x <= min_x {
                        min_x = x;
                    }
                    if x >= max_x {
                        max_x = x;
                    }
                    if z <= min_z {
                        min_z = z;
                    }
                    if z >= max_z {
                        max_z = z;
                    }
                    i = i.wrapping_add(1);
                    p += 1;
                    if st.last < i {
                        break;
                    }
                }
            }
        }
        let mut x1 = border.wrapping_add(max_x).wrapping_add(1);
        let mut z1 = border.wrapping_add(max_z).wrapping_add(1);
        let x0 = min_x.wrapping_sub(border).max(0);
        let z0 = min_z.wrapping_sub(border).max(0);
        if x1.cast_unsigned() > self.cell_count_x() {
            x1 = self.vert_count_x().wrapping_sub(1);
        }
        if z1.cast_unsigned() > self.cell_count_z() {
            z1 = self.vert_count_z().wrapping_sub(1);
        }
        let ter = self.terrain();
        let mut z = z0;
        while z <= z1 {
            let mut x = x0;
            while x <= x1 {
                self.smoothing_cell_candidate(((z.cast_unsigned()) << 16).wrapping_add(x.cast_unsigned()));
                let edge = z == z0 || x == x0 || x == x1 || z == z1;
                if edge
                    && x != 0
                    && z != 0
                    && x.cast_unsigned() != self.vert_count_x().wrapping_sub(1).cast_unsigned()
                    && z != self.vert_count_z().wrapping_sub(1)
                {
                    self.smoothing_vertex(&*ter, x, z);
                }
                x += 1;
            }
            z += 1;
        }
    }

    /// Initial smoothing set for a non-straight drag.
    fn smoothing_set_scans(&self, border: i32) {
        let ids: Vec<u32> = self.solved_cells.borrow().iter().map(|s| s.cell).collect();
        if ids.is_empty() {
            return;
        }
        SCANS.with(|s| {
            let mut s = s.borrow_mut();
            let rows = self.vert_count_z().cast_unsigned() as usize;
            if s.len() < rows {
                s.resize(rows, [0; 2]);
            }
            for r in 0..rows {
                s[r] = [10000, -1];
            }
        });
        let b1 = border.wrapping_add(1);
        let (mut zmin, mut zmax) = (10000i32, -1i32);
        for id in ids {
            let Some((x, z)) = self.get_cell_info(id, |c| (c.x().cast_signed(), c.z().cast_signed())) else { continue };
            let (w, h) = (self.vert_count_x().cast_unsigned(), self.vert_count_z().cast_unsigned());
            let z_lo = z.wrapping_sub(border).max(0);
            let z_raw = b1.wrapping_add(z);
            let z_hi = if (z_raw.cast_unsigned()) < h { z_raw } else { h.wrapping_sub(1).cast_signed() };
            if zmin > z_lo {
                zmin = z_lo;
            }
            if zmax < z_hi {
                zmax = z_hi;
            }
            let x_lo = x.wrapping_sub(border).max(0);
            let x_raw = b1.wrapping_add(x);
            let x_hi = if (x_raw.cast_unsigned()) < w { x_raw } else { w.wrapping_sub(1).cast_signed() };
            if z_lo <= z_hi {
                SCANS.with(|s| {
                    let mut s = s.borrow_mut();
                    for r in z_lo..=z_hi {
                        let row = &mut s[r.wrap::<usize>()];
                        if x_lo < i32::from(row[0]) {
                            row[0] = x_lo.trunc::<i16>();
                        }
                        if x_hi > i32::from(row[1]) {
                            row[1] = x_hi.trunc::<i16>();
                        }
                    }
                });
            }
        }
        let scan = |r: i32| SCANS.with(|s| s.borrow()[r.wrap::<usize>()]);
        let mut z = zmin;
        while z < zmax {
            let [mn, mx] = scan(z);
            let mut x = i32::from(mn);
            while x < i32::from(mx) {
                self.smoothing_cell_candidate((x.cast_unsigned()).wrapping_add((z.cast_unsigned()) << 16));
                x += 1;
            }
            z += 1;
        }
        let ter = self.terrain();
        let last_x = self.vert_count_x().wrapping_sub(1);
        let whole_row = |row: i32| {
            let [mn, mx] = scan(row);
            let mut x = i32::from(mn);
            while x <= i32::from(mx) {
                if x != 0 && x != last_x {
                    self.smoothing_vertex(&*ter, x, row);
                }
                x += 1;
            }
        };
        if zmin != 0 {
            whole_row(zmin);
        }
        if zmax != self.vert_count_z().wrapping_sub(1) {
            whole_row(zmax);
        }
        let mut zc = zmin;
        while zc < zmax.wrapping_sub(1) {
            let r = zc + 1;
            zc += 1;
            let [prev_min, prev_max] = scan(r - 1);
            let [min_next, max_next] = scan(r);
            let [next2_min, next2_max] = scan(r + 1);
            let (min_next, max_next) = (i32::from(min_next), i32::from(max_next));
            if max_next < 0 {
                continue;
            }
            if ((prev_max.cast_unsigned() | next2_max.cast_unsigned()).cast_signed()) < 0 {
                let mut x = if min_next == 0 { 1 } else { min_next };
                while x <= max_next && (x.cast_unsigned()) < last_x.cast_unsigned() {
                    self.smoothing_vertex(&*ter, x, r);
                    x += 1;
                }
                continue;
            }
            if min_next != 0 {
                self.smoothing_vertex(&*ter, min_next, r);
            }
            if last_x != max_next {
                self.smoothing_vertex(&*ter, max_next, r);
            }
            let ends = [i32::from(prev_min), i32::from(prev_max), i32::from(next2_min), i32::from(next2_max)];
            let mut i = 0usize;
            let mut v = ends[0];
            loop {
                if v > min_next && v < max_next {
                    if i & 1 == 0 {
                        let mut x = min_next;
                        loop {
                            x += 1;
                            self.smoothing_vertex(&*ter, x, r);
                            if x >= v {
                                break;
                            }
                        }
                    } else {
                        loop {
                            self.smoothing_vertex(&*ter, v, r);
                            v += 1;
                            if v >= max_next {
                                break;
                            }
                        }
                    }
                }
                if i > 2 {
                    break;
                }
                v = ends[i + 1];
                i += 1;
            }
        }
    }

    /// Returns false if the cell has no connection bits on edge `dir` for this network type.
    /// Otherwise computes three cross-sections. A comes from the cell's corner vertices, rotated by the connection and flip and offset to network height. C comes from the cell across `dir`, offset to network height when that cell is in the city and at network height. B comes from the cell across `dir` plus the connection bits.
    /// C and B are clipped to the cell's own vertices: one shared vertex makes both that vertex, none gives 0xffffffff. C is skipped when its cell is in the smoothing set; B returns early when its edge leads into one.
    /// The cell is passed as a copy because the cache lookup may write to it.
    #[allow(clippy::too_many_arguments)]
    pub fn get_cross_sections(
        &self,
        cell: &NetworkCellInfo,
        network_type: u32,
        dir: i32,
        a: &mut CrossSection,
        b: &mut CrossSection,
        c: &mut CrossSection,
        flip: &mut bool,
    ) -> bool {
        let nb = cell.neighborhoods[network_type as usize];
        let bits = (nb.0.cast_unsigned()) >> ((u32::from((dir.trunc::<u8>()).wrapping_shl(3))) & 31);
        let low = (bits.trunc::<u8>()) & 3;
        if low == 0 {
            return false;
        }
        let rot = (u32::from(low + 2)).wrapping_add((dir.cast_unsigned()).wrapping_mul(2));
        let r = (rot & 3) as usize;
        *flip = rot & 1 != 0;
        let w = self.vert_count_x().cast_unsigned();
        let (x, z) = (cell.x(), cell.z());
        let base = w.wrapping_mul(z).wrapping_add(x);
        let off = Self::network_vertex_offset(cell);
        let (ea, eb) = (self.corner_vert_offsets_a(), self.corner_vert_offsets_b());
        a.a = base.wrapping_add(ea[r].cast_unsigned()).wrapping_add(off);
        a.b = off.wrapping_add(base).wrapping_add(eb[r].cast_unsigned());
        let verts = Self::cell_vertices(cell);
        let clip = |s: &mut CrossSection| {
            let (in_a, in_b) = (verts.contains(&s.a), verts.contains(&s.b));
            if in_a {
                if !in_b {
                    s.b = s.a;
                }
            } else {
                if !in_b {
                    s.b = u32::MAX;
                }
                s.a = s.b;
            }
        };
        let nx = x.wrapping_add(K_NEXT_X_EDGE[dir.wrap::<usize>()].cast_unsigned());
        let nz = z.wrapping_add(K_NEXT_Z_EDGE[dir.wrap::<usize>()].cast_unsigned());
        let v = w.wrapping_mul(nz).wrapping_add(nx);
        c.a = (ea[r].cast_unsigned()).wrapping_add(v);
        c.b = v.wrapping_add(eb[r].cast_unsigned());
        if self.cell_count_x() > nx
            && self.cell_count_z() > nz
            && self.get_cell_info((nz << 16).wrapping_add(nx), |n| n.byte_at(0x5e) != 0) == Some(true)
        {
            c.a = c.a.wrapping_add(NETWORK_VERTEX_OFFSET);
            c.b = c.b.wrapping_add(NETWORK_VERTEX_OFFSET);
        }
        if !self.smoothing_cells.borrow().contains(&(nz << 16).wrapping_add(nx)) {
            clip(c);
        }
        let turn = match low {
            1 => dir.wrapping_add(1),
            3 => dir.wrapping_add(3),
            2 => dir.wrapping_add(2),
            _ => 0,
        };
        let e = (turn & 3).wrap::<usize>();
        let mx = x.wrapping_add(K_NEXT_X_EDGE[e].cast_unsigned());
        let mz = z.wrapping_add(K_NEXT_Z_EDGE[e].cast_unsigned());
        let v = w.wrapping_mul(mz).wrapping_add(mx);
        b.a = (ea[r].cast_unsigned()).wrapping_add(v);
        b.b = v.wrapping_add(eb[r].cast_unsigned());
        if nb.get_edge_condition(e.trunc::<i32>()) != 0 && self.cell_count_x() > mx && self.cell_count_z() > mz {
            let id = (mz << 16).wrapping_add(mx);
            if self.smoothing_cells.borrow().contains(&id) {
                if self.get_cell_info(id, |n| n.byte_at(0x5e) != 0) == Some(true) {
                    b.a = b.a.wrapping_add(NETWORK_VERTEX_OFFSET);
                    b.b = b.b.wrapping_add(NETWORK_VERTEX_OFFSET);
                }
                return true;
            }
        }
        b.a = b.a.wrapping_add(off);
        b.b = off.wrapping_add(b.b);
        clip(b);
        true
    }
}

// ---- R-O0-01c: DestroyOccupantsAndResolve, UpdatePositionChangedPreviewsForPreviousSegments ----

/// Active-edge masks that pin each corner of a cell flagged `0x200000`.
pub const K_EDGES_TO_FIX_VERTEX: [u8; 4] = [0x03, 0x09, 0x0c, 0x06];

/// Message ID sent to each network occupant as it is destroyed.
pub const MSG_DESTROYED_NETWORK_OCCUPANT: u32 = <msg::NetworkOccupantDestroyed as MessageId>::ID;

/// Query-interface for the tunnel occupant type.///
/// `std::set`<NetworkOccupantInterface*> (`std::less` of the pointer): the key is the object's address.
fn occupant_key(o: &Rc<dyn NetworkOccupantInterface>) -> usize {
    Rc::as_ptr(o).cast::<()>() as usize
}

/// `SL::spMS2` as the message server (no null check in the original).
fn sl_ms2_01c() -> Rc<dyn framework::message2::MessageServer2Interface> {
    ctx().ms2()
}

/// Returns the index of the first network type whose flag meets `flag`, or 12 if none does.
fn network_type_index_01c(network_flags: u32) -> u32 {
    K_FLAG_FOR_NETWORK_TYPE
        .iter()
        .take(12)
        .position(|f| f & network_flags != 0)
        .map_or(12, framework::cast::IntCast::trunc::<u32>)
}

/// Counts how many of the four edge bytes have any of the low three bits set.
fn edge_count_01c(e: u32) -> u32 {
    ((e & 0x0707_0707).wrapping_add(0x0707_0707) & 0x0808_0808).wrapping_mul(0x0101_0101) >> 27
}

/// More than one network type in the low 13 bits (`((f + 0x1fff) & f) & 0x1fff != 0`).
fn has_several_types_01c(f: u32) -> bool {
    (f.wrapping_add(0x1fff) & f) & 0x1fff != 0
}

impl NetworkTool {
    /// Solves the network for the padded set of cells (each padded by 2).
    /// Assigns edge subtypes (failures stay in the set), solves multi-type intersections with the preferred type (solved cells leave the set), runs every network-type evaluator, and returns failed edge assignments to the set.
    /// Unless `retry_subsets` is false and cells remain, adjusts and then verifies tile subsets. If either fails, the result is one less than the valid step count.
    /// The result starts at the valid step count. For each remaining cell: if it has cell info with its flag set, the count drops to that cell's step index. A cell without info, or with its flag clear, takes one off while the count is still at the valid count.
    /// Cells are walked over a copy of the set's order, since cache lookups may call hooks. Evaluators run over the full list.
    pub fn solve_network(&self, preferred: i32, retry_subsets: bool) -> i32 {
        self.solve_network_with(preferred, retry_subsets, None, None)
    }

    /// [`Self::solve_network`] with the two rule tables given (None: the statics
    /// sTileConflictRules / sTilePatternVerifyRules), so a test does not race other tests on them.
    fn solve_network_with(
        &self,
        preferred: i32,
        retry_subsets: bool,
        conflict: Option<&crate::network_tool_read_data::TileConflictRules>,
        verify: Option<&crate::network_tool_read_data::TilePatternVerifyRules>,
    ) -> i32 {
        let mut padded: UnorderedSet<u32> = UnorderedSet::new();
        let mut failed: UnorderedSet<u32> = UnorderedSet::new();
        let mut multi: Vec<u32> = Vec::new();
        self.build_padded_network_set(&self.cells_to_solve.borrow(), &mut padded, 2);
        self.assign_edge_subtypes(&mut padded, &mut failed, true);
        {
            let mut cts = self.cells_to_solve.borrow_mut();
            for v in failed.iter() {
                cts.remove(v);
            }
        }
        self.solve_multi_type_intersections(&self.cells_to_solve.borrow(), &mut multi, preferred);
        if !multi.is_empty() {
            let mut cts = self.cells_to_solve.borrow_mut();
            for v in &multi {
                cts.remove(v);
            }
            for v in &multi {
                padded.remove(v);
            }
            multi.clear();
        }
        let occupant_manager = self.occupant_manager.borrow().clone();
        for t in 0..13usize {
            let evaluators = with_s_network_type_info(|infos| std::mem::take(&mut infos[t].evaluators));
            for ev in &evaluators {
                self.solve_using_evaluator(
                    &mut padded,
                    &mut self.cells_to_solve.borrow_mut(),
                    ev,
                    occupant_manager.as_ref(),
                    t.trunc::<u32>(),
                );
            }
            with_s_network_type_info(|infos| infos[t].evaluators = evaluators);
        }
        Self::add_to_set(&mut self.cells_to_solve.borrow_mut(), &failed);
        if !retry_subsets && !self.cells_to_solve.borrow().is_empty() {
            return self.lowest_unsolved_step();
        }
        let ok = {
            let mut cells = self.solved_cells.borrow_mut();
            let mut len = cells.len();
            let ok = {
                let guard;
                let rules = if let Some(r) = conflict {
                    r
                } else {
                    guard = crate::network_tool_read_data::TILE_CONFLICT_RULES
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    &*guard
                };
                self.adjust_tile_subsets_in(rules, &mut cells, &mut len, retry_subsets)
            } && {
                let guard;
                let rules = if let Some(r) = verify {
                    r
                } else {
                    guard = crate::network_tool_read_data::TILE_PATTERN_VERIFY_RULES
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    &*guard
                };
                self.verify_tile_subsets_in(rules, &mut cells, &mut len)
            };
            cells.truncate(len);
            ok
        };
        if !ok {
            return self.valid_step_count().wrapping_sub(1);
        }
        self.lowest_unsolved_step()
    }

    /// Tail of the solve: lowers the valid step count by the cells in the solve set. See [`Self::solve_network`].
    fn lowest_unsolved_step(&self) -> i32 {
        let mut step = self.valid_step_count();
        let ids: Vec<u32> = self.cells_to_solve.borrow().iter().copied().collect();
        for id in ids {
            match self.get_cell_info(id, |c| (c.byte18(), c.words_18[1].cast_signed())) {
                Some((b18, s)) if b18 != 0 => {
                    if s <= step {
                        step = s;
                    }
                }
                _ => {
                    let valid = self.valid_step_count();
                    if step == valid {
                        step = valid.wrapping_sub(1);
                    }
                }
            }
        }
        step
    }

    /// Applies the network rules to the cells to solve against the targets. Cells that fail go back into the solve set while targets remain.
    /// The network type argument is passed through unchanged; the rule application does not read it.
    pub fn solve_using_evaluator(
        &self,
        to_solve: &mut UnorderedSet<u32>,
        targets: &mut UnorderedSet<u32>,
        evaluator: &crate::network_rules::TileEvaluator,
        occupant_manager: Option<&Rc<dyn OccupantManagerInterface>>,
        network_type: u32,
    ) {
        let mut failed: UnorderedSet<u32> = UnorderedSet::new();
        self.apply_network_rules(to_solve, targets, &mut failed, evaluator, occupant_manager, network_type);
        if !targets.is_empty() {
            for &v in failed.iter() {
                to_solve.insert(v);
            }
        }
    }

    /// Adjusts tile subsets against the tile-conflict rules. See [`Self::adjust_tile_subsets_in`].
    pub fn adjust_tile_subsets(&self, cells: &mut Vec<SolvedCell>, allow_remove: bool) -> bool {
        let rules = crate::network_tool_read_data::TILE_CONFLICT_RULES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut len = cells.len();
        let ok = self.adjust_tile_subsets_in(&rules, cells, &mut len, allow_remove);
        cells.truncate(len);
        ok
    }

    /// `buf[..len]` is the vector. Slots past `len` hold what erases left there and are read as their last value.
    /// Empty rules or cells: true. The budget is max(8 × n, 100), where n is the cell count.
    /// For each cell (from the first) with its range in the tile-conflict rules, the four edge neighbours found in the cache are paired with it. A solved neighbour uses its vector slot. An unsolved one with an occupant uses a local copy (cell, piece ID, rotation). A neighbour with its flag set uses a local copy with ID 0. The pair is patched in that direction; for a local copy that found no rule, the reverse pair is patched too.
    /// With no budget left, returns false. A local copy is pushed with its solved index set to the old size. Each patch costs one budget unit, and the scan restarts from the cell's range and neighbours until its 101st patch moves on.
    /// With `allow_remove`, the cell goes into the solve set and leaves the vector (later solved indices drop by one), and everything restarts from the first cell; an empty vector gives true. Otherwise returns false. At the end of the vector: true, or after a patch, everything runs once more.
    /// A solved index past every slot used in this solve skips that neighbour. Past a reallocation, stale slots keep their last value.
    /// (B0415) Lookups use a [`TilePairIndex`] per range, built once per call for ranges longer than its minimum. Cycle detection (Brent's) over the whole vector, between pushes and removals, skips whole cycles the remaining budget would pay for. This gives the same answer, vector, indices and solve set.
    fn adjust_tile_subsets_in(
        &self,
        rules: &crate::network_tool_read_data::TileConflictRules,
        buf: &mut Vec<SolvedCell>,
        len: &mut usize,
        allow_remove: bool,
    ) -> bool {
        // A registered tile-subset hook (the rules a host claimed while they loaded).
        if let Some(ok) = crate::extension_hooks::adjust_tile_subsets(self, buf, len) {
            return ok;
        }
        self.adjust_tile_subsets_impl(rules, buf, len, allow_remove, true)
    }

    /// [`Self::adjust_tile_subsets_in`]; `fast` false is the original's plain loop (linear scans,
    /// no cycle skip), kept so the tests can hold the B0415 fast path to it.
    fn adjust_tile_subsets_impl(
        &self,
        rules: &crate::network_tool_read_data::TileConflictRules,
        buf: &mut Vec<SolvedCell>,
        len: &mut usize,
        allow_remove: bool,
        fast: bool,
    ) -> bool {
        if rules.values().map(Vec::len).sum::<usize>() == 0 || *len == 0 {
            return true;
        }
        let range_of = |id: u32| -> &[NetworkTileConflictRule] { rules.get(&id).map_or(&[], |v| v.as_slice()) };
        // B0415: the per-call index of each long range, built on first use.
        let mut indexes: std::collections::HashMap<u32, Option<Rc<TilePairIndex>>> = std::collections::HashMap::new();
        let mut index_of = |id: u32| -> Option<Rc<TilePairIndex>> {
            if !fast {
                return None;
            }
            indexes
                .entry(id)
                .or_insert_with(|| {
                    let range = range_of(id);
                    (range.len() > TilePairIndex::MIN_RANGE).then(|| Rc::new(TilePairIndex::build(range)))
                })
                .clone()
        };
        // B0415: Brent's cycle detection over the pass starts. `epoch` counts the pushes and
        // removals (a checkpoint from another epoch never matches); `seen` is the checkpoint
        // (vector, length, budget), `power`/`lam` Brent's counters; one skip at most.
        let mut epoch: u64 = 0;
        let mut seen: Option<(Vec<SolvedCell>, usize, i32, u64)> = None;
        let (mut power, mut lam) = (1u64, 0u64);
        let mut skipped = !fast;
        let n = ((((*len as u64).wrapping_mul(12)).trunc::<u32>()) >> 2).wrapping_mul(0x5555_5558).cast_signed();
        let mut budget = if n > 99 { n } else { 100 };
        let mut changed = false;
        let mut i = 0usize;
        'cell: loop {
            let mut range = range_of(buf[i].id);
            let mut index = index_of(buf[i].id);
            let mut count: u32 = 0;
            'again: loop {
                let cell = buf[i].cell;
                for dir in 0..4usize {
                    let nb = (cell & 0xffff)
                        .wrapping_add(K_NEXT_X_EDGE[dir].cast_unsigned())
                        .wrapping_add(((K_NEXT_Z_EDGE[dir].cast_unsigned()) << 16).wrapping_add(cell) & 0xffff_0000);
                    let Some((fc0, occ, f5b, f5e)) = self
                        .world_cache
                        .borrow_mut()
                        .get_cell(nb)
                        .map(|c| (c.solved_cell_id, c.occupant.clone(), c.byte_at(0x5b), c.byte_at(0x5e)))
                    else {
                        continue;
                    };
                    let mut local = SolvedCell::default();
                    let mut slot: Option<usize> = None;
                    if fc0 >= 0 {
                        if fc0.wrap::<usize>() >= buf.len() {
                            continue;
                        }
                        slot = Some(fc0.wrap::<usize>());
                    } else {
                        let Some(occ) = occ else { continue };
                        local.cell = nb;
                        local.id = occ.piece_id().cast_unsigned();
                        local.rotation = occ.get_rotation_and_flip().trunc::<u8>();
                    }
                    if f5b != 0 || f5e != 0 {
                        if let Some(j) = slot.take() {
                            local = buf[j];
                        }
                        local.id = 0;
                    }
                    let ix = index.as_deref();
                    let mut r = match slot {
                        None => Self::patch_tile_pair_with(range, ix, &mut buf[i], &mut local, dir.trunc::<i32>()),
                        Some(j) if j == i => Self::patch_tile_pair_same(range, ix, &mut buf[i], dir.trunc::<i32>()),
                        Some(j) if j > i => {
                            let (lo, hi) = buf.split_at_mut(j);
                            Self::patch_tile_pair_with(range, ix, &mut lo[i], &mut hi[0], dir.trunc::<i32>())
                        }
                        Some(j) => {
                            let (lo, hi) = buf.split_at_mut(i);
                            Self::patch_tile_pair_with(range, ix, &mut hi[0], &mut lo[j], dir.trunc::<i32>())
                        }
                    };
                    let rev = (dir.trunc::<i32>() + 2) & 3;
                    let mut reversed = false;
                    loop {
                        if r == 1 {
                            if budget <= 0 {
                                return false;
                            }
                            if slot.is_none() {
                                if let Some(c) = self.world_cache.borrow_mut().get_cell(nb) {
                                    c.solved_cell_id = (*len).trunc::<i32>();
                                }
                                if *len < buf.len() {
                                    buf[*len] = local;
                                } else {
                                    buf.push(local);
                                }
                                *len += 1;
                                epoch += 1;
                            }
                            budget -= 1;
                            let old = count;
                            count = count.wrapping_add(1);
                            range = range_of(buf[i].id);
                            index = index_of(buf[i].id);
                            changed = true;
                            if old < 100 {
                                continue 'again;
                            }
                            break 'again;
                        }
                        if r == 2 {
                            if !allow_remove {
                                return false;
                            }
                            self.cells_to_solve.borrow_mut().insert(buf[i].cell);
                            for s in &buf[i + 1..*len] {
                                if let Some(c) = self.world_cache.borrow_mut().get_cell(s.cell) {
                                    c.solved_cell_id = c.solved_cell_id.wrapping_sub(1);
                                }
                            }
                            buf.copy_within(i + 1..*len, i);
                            *len -= 1;
                            epoch += 1;
                            changed = false;
                            if *len == 0 {
                                return true;
                            }
                            i = 0;
                            continue 'cell;
                        }
                        if slot.is_some() || reversed {
                            break;
                        }
                        let lix = index_of(local.id);
                        r = Self::patch_tile_pair_with(
                            range_of(local.id),
                            lix.as_deref(),
                            &mut local,
                            &mut buf[i],
                            rev,
                        );
                        reversed = true;
                    }
                }
                break 'again;
            }
            i += 1;
            if i != *len {
                continue 'cell;
            }
            if !changed {
                return true;
            }
            changed = false;
            i = 0;
            // B0415: a pass start equal to the checkpoint (same epoch) is a cycle of
            // `cp_budget - budget` (>= 1) patches; only its last, partial turn is run.
            if !skipped {
                match &seen {
                    Some((v, l, b, e)) if *e == epoch && *l == *len && v[..] == buf[..] => {
                        let period = *b - budget;
                        if period > 0 {
                            budget %= period;
                        }
                        skipped = true;
                        #[cfg(test)]
                        B0415_CYCLE_SKIPS.with(|c| c.set(c.get() + 1));
                    }
                    _ => {
                        lam += 1;
                        let stale = seen.as_ref().is_none_or(|s| s.3 != epoch);
                        if stale || lam >= power {
                            if !stale {
                                power *= 2;
                            }
                            seen = Some((buf.clone(), *len, budget, epoch));
                            lam = 0;
                        }
                    }
                }
            }
        }
    }

    /// Checks each solved cell against the tile-pattern verification rules. See [`Self::verify_tile_subsets_in`].
    pub fn verify_tile_subsets(&self, cells: &mut Vec<SolvedCell>) -> bool {
        let rules = crate::network_tool_read_data::TILE_PATTERN_VERIFY_RULES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut len = cells.len();
        let ok = self.verify_tile_subsets_in(&rules, cells, &mut len);
        cells.truncate(len);
        ok
    }

    /// Each solved cell whose ID has patterns must match one of them.
    /// Every entry's meta position, turned by the cell's rotation (bit 0 swaps and negates the axes, bit 1 negates both, bit 7 negates x), must lie inside the city and in the cache, and hold the entry's ID and rotation. The held values are the solved index if solved, the occupant's piece and rotation otherwise, or 0 and 0. Rotation is compared as `(r + (flips differ ? rot : 8 - rot)) & 0x83`.
    /// An empty pattern matches. A cell with no match goes into the solve set and leaves the vector (later indices drop by one), and the next cell is checked in its place. Returns true when none are left.
    /// A solved index past every slot used in this solve fails the entry.
    fn verify_tile_subsets_in(
        &self,
        rules: &crate::network_tool_read_data::TilePatternVerifyRules,
        buf: &mut [SolvedCell],
        len: &mut usize,
    ) -> bool {
        if rules.is_empty() || *len == 0 {
            return true;
        }
        let mut removed = false;
        let mut i = 0usize;
        loop {
            let cur = buf[i];
            let mut patterns = rules.get_all(&cur.id).peekable();
            if patterns.peek().is_some() {
                let matched = patterns.any(|pat| self.tile_pattern_matches(pat, buf, cur));
                if !matched {
                    self.cells_to_solve.borrow_mut().insert(cur.cell);
                    for slot in &buf[i + 1..*len] {
                        if let Some(c) = self.world_cache.borrow_mut().get_cell(slot.cell) {
                            c.solved_cell_id = c.solved_cell_id.wrapping_sub(1);
                        }
                    }
                    buf.copy_within(i + 1..*len, i);
                    *len -= 1;
                    removed = true;
                    if i == *len {
                        break;
                    }
                    continue;
                }
            }
            i += 1;
            if i == *len {
                break;
            }
        }
        !removed
    }

    /// Checks one pattern entry against the solved cell `cur`.
    fn tile_pattern_matches(
        &self,
        pat: &[crate::network_tool_read_data::NetworkTileVerificationEntry],
        buf: &[SolvedCell],
        cur: SolvedCell,
    ) -> bool {
        let rot = cur.rotation;
        let (cx, cz) = (cur.cell & 0xffff, cur.cell >> 16);
        for e in pat {
            let (mut dx, mut dz) = (0i8, 0i8);
            crate::network_rules::TileInfo::convert_meta_to_relative_pos(e.meta_pos, &mut dx, &mut dz);
            if rot & 1 != 0 {
                let (ox, oz) = (dx, dz);
                dz = ox;
                dx = oz.wrapping_neg();
            }
            if rot & 2 != 0 {
                dx = dx.wrapping_neg();
                dz = dz.wrapping_neg();
            }
            if (rot.cast_signed()) < 0 {
                dx = dx.wrapping_neg();
            }
            let x = (i32::from(dx).cast_unsigned()).wrapping_add(cx);
            if self.cell_count_x() <= x {
                return false;
            }
            let z = (i32::from(dz).cast_unsigned()).wrapping_add(cz);
            if self.cell_count_z() <= z {
                return false;
            }
            let Some((fc0, occ)) = self
                .world_cache
                .borrow_mut()
                .get_cell((z << 16).wrapping_add(x))
                .map(|c| (c.solved_cell_id, c.occupant.clone()))
            else {
                return false;
            };
            let (id, r) = if fc0 >= 0 {
                match buf.get(fc0.wrap::<usize>()) {
                    Some(s) => (s.id, s.rotation),
                    None => return false,
                }
            } else {
                match occ {
                    None => (0, 0),
                    Some(o) => (o.piece_id().cast_unsigned(), o.get_rotation_and_flip().trunc::<u8>()),
                }
            };
            if id != e.id {
                return false;
            }
            let adj = if ((r ^ rot).cast_signed()) < 0 { rot } else { 8u8.wrapping_sub(rot) };
            if r.wrapping_add(adj) & 0x83 != e.rotation {
                return false;
            }
        }
        true
    }

    /// The occupants pushed into `destroy` from `GetAllIntersectionPieces` (`SL::NetworkManager()`
    /// slot 12, args (occ, &list, 0, 0)): each OccupantInterface of the list QI'd to
    /// NetworkOccupantInterface (0xa821ef94) goes into the set once (the original Releases the
    /// duplicate; here the Rc drops).
    fn collect_intersection_pieces_01c(
        occ: &Rc<dyn NetworkOccupantInterface>,
        destroy: &mut std::collections::BTreeMap<usize, Rc<dyn NetworkOccupantInterface>>,
    ) {
        let nm = ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager() null: the original crashes");
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        nm.get_all_intersection_pieces(Some(occ), &mut list, None, None);
        for o in &list {
            if let Some(n) = o.as_network_occupant() {
                destroy.entry(occupant_key(&n)).or_insert(n);
            }
        }
    }

    /// Destroys the given occupants and re-solves the network around them. Empty input does nothing. Otherwise sets the tool's flag and building flag (restored at the end) and loops until no queue and no cells to resolve remain.
    /// 1. Drains the FIFO queue, initial occupants first. Reads each popped occupant's network flags. On a first visit, it goes into the destroy set and its four neighbours inside the city are walked. For each network type in the flags, a neighbour whose edge toward the occupant is set is queued and its edge cleared; its cell joins the cells when the occupant's cell is one. Otherwise a non-zero edge byte clears the neighbour's opposite edge (one-way bits too for type 10), and if no edges remain and several types are present, its type flag is cleared. A touched neighbour that is a `0x200000` or non-`0x400000` occupant becomes a cell to resolve. Flag `0x10_0000` sends its intersection pieces to the destroy set; otherwise it is queued. Flag `0x80000` queues the tunnel's other end.
    /// 2. Clears the world cache. For each destroyed occupant, in ascending address order: sends the message `0xaa7a014d`, removes it (via `RemoveOrReplaceOccupant` for cells outside the cells list, otherwise from the occupant manager), re-resolves its cell if replaced (otherwise erases it), and shuts it down.
    /// 3. Clears the solve set and re-initialises the height satisfier with 0 and the maximum allowed height + 20. Around each cell to resolve (±2, clamped), fixes the network corners at their heights: all four, or for `0x200000` those whose pin edges meet the active edges. Cells without `0x400000` go to the solve set.
    ///    Then resets the drag count, solves the network with -1 and retain, and inserts the solved cells (slot 57, not previewing). For each cell in the solve set: with exactly two types the one with fewer edges is stripped (its neighbours' opposite edges too, and those cells are resolved again). The same count or another type set queues it. Flag `0x200000` makes it unusable. Finally, occupants are marked usable.
    ///    Solving goes through [`NetworkToolHooks::solve_network`].
    ///    Smart pointers replace manual reference counting. The solved-cell vector is taken out of the tool during insertion. An unused set is not built.
    ///    The visited and destroy sets are keyed by object address. This port keys them by the `Rc` address, which keeps the ascending order but not the addresses, so two occupants destroyed in one pass can run in the other order. Only the order of events changes. `to_resolve` differs only if two destroyed occupants share a cell. The test suite allocates fakes in ascending address order to compare logs line by line.
    pub fn destroy_occupants_and_resolve(&self, occupants: &[Rc<dyn NetworkOccupantInterface>]) {
        use std::collections::{BTreeMap, BTreeSet, VecDeque};
        if occupants.is_empty() {
            return;
        }
        self.store_force_reload_flag(1);
        let saved_f98 = self.building();
        self.store_building(1);
        let hooks = self.hooks();
        let filter = self.occupant_filter.borrow().clone();
        let mut queue: VecDeque<Rc<dyn NetworkOccupantInterface>> = VecDeque::new();
        // The cells of the vector's occupants; the cells to resolve.
        let mut first_cells: UnorderedSet<u32> = UnorderedSet::new();
        let mut to_resolve: UnorderedSet<u32> = UnorderedSet::new();
        for o in occupants {
            queue.push_back(o.clone());
            let (mut x, mut z) = (0u32, 0u32);
            o.get_occupied_cell(&mut x, &mut z);
            first_cells.insert(x.wrapping_add(z << 16));
        }
        loop {
            let mut visited: BTreeSet<usize> = BTreeSet::new();
            let mut destroy: BTreeMap<usize, Rc<dyn NetworkOccupantInterface>> = BTreeMap::new();
            while let Some(occ) = queue.pop_front() {
                let flags = occ.get_network_flag();
                if !visited.insert(occupant_key(&occ)) {
                    continue;
                }
                destroy.entry(occupant_key(&occ)).or_insert_with(|| occ.clone());
                let (mut x, mut z) = (0u32, 0u32);
                occ.get_occupied_cell(&mut x, &mut z);
                for dir in 0..4usize {
                    let nx = x.wrapping_add(K_NEXT_X_EDGE[dir].cast_unsigned());
                    if self.cell_count_x() <= nx {
                        continue;
                    }
                    let nz = z.wrapping_add(K_NEXT_Z_EDGE[dir].cast_unsigned());
                    if self.cell_count_z() <= nz {
                        continue;
                    }
                    let mut nb = None;
                    if !hooks.get_network_occupant(self, nx, nz, filter.as_ref(), &mut nb) {
                        continue;
                    }
                    let nb = nb.expect("GetNetworkOccupant true with a null occupant (the original crashes)");
                    let opp = ((dir + 2) & 3).trunc::<i32>();
                    let one_way_mask = (!(3u32 << (2 * opp))).trunc::<u8>();
                    let ncell = (nz << 16).wrapping_add(nx);
                    let mut touched = false;
                    for t in 0..=12u32 {
                        let tflag = K_FLAG_FOR_NETWORK_TYPE[t as usize];
                        if tflag & flags == 0 {
                            continue;
                        }
                        let ty = NetworkManager_eNetworkType(t);
                        let e = ((occ.get_edge_types_flag(ty).cast_unsigned()) >> (dir * 8)).trunc::<u8>();
                        if e & 4 == 0 {
                            if e == 0 {
                                continue;
                            }
                            nb.set_edge_type(ty, opp, 0);
                            if t == 10 {
                                let ow = nb.get_one_way_directions().trunc::<u8>();
                                nb.set_one_way_directions(ow & one_way_mask);
                            }
                            let left = nb.get_edge_types_flag(ty);
                            touched = true;
                            if left == 0 && has_several_types_01c(nb.get_network_flag()) {
                                nb.clear_network_flag(tflag);
                            }
                        } else {
                            queue.push_back(nb.clone());
                            nb.set_edge_type(ty, opp, 0);
                            if first_cells.contains(&x.wrapping_add(z << 16)) {
                                first_cells.insert(ncell);
                            }
                        }
                    }
                    if touched {
                        if nb.has_network_flag(0x20_0000) || !nb.has_network_flag(0x40_0000) {
                            to_resolve.insert(ncell);
                        } else if !nb.has_network_flag(0x10_0000) {
                            queue.push_back(nb.clone());
                        } else {
                            Self::collect_intersection_pieces_01c(&nb, &mut destroy);
                        }
                    }
                }
                if flags & 0x8_0000 != 0 {
                    let tunnel = occ
                        .as_tunnel_occupant()
                        .expect("QI 0x8a4bd52b null: GetOtherEndOccupant(null) crashes in the original");
                    let other =
                        tunnel.get_other_end_occupant().expect("tunnel without other end: the original crashes");
                    queue.push_back(other);
                }
                if flags & 0x10_0000 != 0 {
                    Self::collect_intersection_pieces_01c(&occ, &mut destroy);
                }
            }

            self.world_cache.borrow_mut().clear();
            for occ in destroy.values() {
                // Message 0xaa7a014d sets its void and unknown fields, each through its own
                // occupant conversion,
                // then sends.
                let occupant_ptr = occ.as_occupant().as_ref().map_or(0, |o| Rc::as_ptr(o).cast::<()>() as usize as u64);
                let occupant = occ.as_occupant();
                sl_ms2_01c().send(&msg::NetworkOccupantDestroyed { occupant_ptr, occupant });
                let mut replaced = false;
                let (mut x, mut z) = (0u32, 0u32);
                occ.get_occupied_cell(&mut x, &mut z);
                let cell = x.wrapping_add(z << 16);
                if first_cells.contains(&cell) {
                    let om = ctx().occupant_manager();
                    om.remove_occupant(occ.as_occupant().as_ref(), false, 0);
                } else {
                    let nm = ::av_lib::sl_accessor::network_manager()
                        .expect("SL::NetworkManager() null: the original crashes");
                    nm.remove_or_replace_occupant(self, occ.as_occupant().as_ref(), &mut replaced);
                }
                if replaced {
                    to_resolve.insert(cell);
                } else {
                    to_resolve.remove(&cell);
                }
                occ.as_occupant().expect("AsOccupant null: the original crashes").shutdown();
            }
            drop(destroy);
            self.cells_to_solve.borrow_mut().clear();
            self.satisfier_228.borrow_mut().shutdown();
            self.solved_cells.borrow_mut().clear();
            let max_h = self.terrain().max_allowed_height();
            self.satisfier_228.borrow_mut().init(0.0, max_h + 20.0);
            let w = self.vert_count_x().cast_unsigned();
            let cells: Vec<u32> = to_resolve.iter().copied().collect();
            for cell in cells {
                let (cx, cz) = (cell & 0xffff, cell >> 16);
                let x0 = cx.saturating_sub(2);
                let x1 = if cx + 2 < self.cell_count_x() { cx + 2 } else { self.cell_count_x().wrapping_sub(1) };
                let mut z = if cell > 0x2_ffff { cz - 2 } else { 0 };
                let z1 = if cz + 2 < self.cell_count_z() { cz + 2 } else { self.cell_count_z().wrapping_sub(1) };
                while z <= z1 {
                    let mut x = x0;
                    while x <= x1 {
                        let mut o = None;
                        if hooks.get_network_occupant(self, x, z, filter.as_ref(), &mut o) {
                            let o = o.expect("GetNetworkOccupant true with a null occupant (the original crashes)");
                            let mut bits = 15u8;
                            if o.has_network_flag(0x20_0000) {
                                let active = o.get_active_edges().trunc::<u8>();
                                for (k, m) in K_EDGES_TO_FIX_VERTEX.iter().enumerate() {
                                    if m & active == 0 {
                                        bits &= !(1u8 << k);
                                    }
                                }
                            }
                            let mut h = [0f32; 4];
                            o.get_vertex_heights(&mut h);
                            let v = w.wrapping_mul(z).wrapping_add(x);
                            {
                                let mut s = self.satisfier_228.borrow_mut();
                                if bits & 1 != 0 {
                                    s.insert_fixed_vertex(v.cast_signed(), h[0]);
                                }
                                if bits & 2 != 0 {
                                    s.insert_fixed_vertex(v.wrapping_add(w).cast_signed(), h[1]);
                                }
                                if bits & 4 != 0 {
                                    s.insert_fixed_vertex(v.wrapping_add(w).wrapping_add(1).cast_signed(), h[2]);
                                }
                                if bits & 8 != 0 {
                                    s.insert_fixed_vertex(v.wrapping_add(1).cast_signed(), h[3]);
                                }
                            }
                            if !o.has_network_flag(0x40_0000) {
                                self.cells_to_solve.borrow_mut().insert(x.wrapping_add(z << 16));
                            }
                        }
                        x = x.wrapping_add(1);
                    }
                    z = z.wrapping_add(1);
                }
            }
            to_resolve.clear();
            self.store_valid_step_count(0);
            hooks.solve_network(self, -1, true);
            let mut new_occs: Vec<Rc<dyn NetworkOccupantInterface>> = Vec::new();
            let mut solved = std::mem::take(&mut *self.solved_cells.borrow_mut());
            hooks.insert_occupants_for_solved_cells(self, &mut solved, Some(&mut new_occs), false);
            *self.solved_cells.borrow_mut() = solved;
            let om = self.occupant_manager.borrow().clone().expect("cSC4NetworkTool+0x88 (occupant manager)");
            let ids: Vec<u32> = self.cells_to_solve.borrow().iter().copied().collect();
            for cell in ids {
                let mut first: Option<Rc<dyn OccupantInterface>> = None;
                if !om.get_first_occupant_by_standard_city_cell_filter(
                    &mut first,
                    (cell & 0xffff).cast_signed(),
                    (cell >> 16).cast_signed(),
                    filter.as_ref(),
                ) {
                    continue;
                }
                // static_cast<NetworkOccupant*> of the OccupantInterface (`-8`): a QI here.
                let no = first
                    .as_ref()
                    .and_then(|o| o.as_network_occupant())
                    .expect("the cell's occupant is a cSC4NetworkOccupant (static_cast in the original)");
                if no.has_network_flag(0x20_0000) {
                    no.set_usable(false);
                    continue;
                }
                let (mut cx, mut cz) = (0u32, 0u32);
                no.get_occupied_cell(&mut cx, &mut cz);
                let nf = no.get_network_flag();
                let types = nf & 0x1fff;
                let rest = nf.wrapping_add(0x1fff) & types;
                if rest == 0 || rest.wrapping_add(0x1fff) & rest != 0 {
                    queue.push_back(no.clone());
                    continue;
                }
                let low = rest ^ types;
                let (i1, i2) = (network_type_index_01c(low), network_type_index_01c(rest));
                let e1 = no.get_edge_types_flag(NetworkManager_eNetworkType(i1)).cast_unsigned();
                let e2 = no.get_edge_types_flag(NetworkManager_eNetworkType(i2)).cast_unsigned();
                let (c1, c2) = (edge_count_01c(e1), edge_count_01c(e2));
                let (flag, ty, edges) = if c1 < c2 { (low, i1, e1) } else { (rest, i2, e2) };
                if c1 == c2 {
                    queue.push_back(no.clone());
                    continue;
                }
                let ty = NetworkManager_eNetworkType(ty);
                for dir in 0..4usize {
                    if (0xffu32 << (dir * 8)) & edges == 0 {
                        continue;
                    }
                    let nx = cx.wrapping_add(K_NEXT_X_EDGE[dir].cast_unsigned());
                    let nz = cz.wrapping_add(K_NEXT_Z_EDGE[dir].cast_unsigned());
                    let mut nb = None;
                    if hooks.get_network_occupant(self, nx, nz, filter.as_ref(), &mut nb) {
                        let nb = nb.expect("GetNetworkOccupant true with a null occupant (the original crashes)");
                        nb.set_edge_type(ty, ((dir + 2) & 3).trunc::<i32>(), 0);
                        if nb.get_edge_types_flag(ty) == 0 && has_several_types_01c(nb.get_network_flag()) {
                            nb.clear_network_flag(flag);
                        }
                        to_resolve.insert((nz << 16).wrapping_add(nx));
                    }
                }
                no.set_edge_types_flag(ty, 0);
                no.clear_network_flag(flag);
                to_resolve.insert(cx.wrapping_add(cz << 16));
            }
            crate::network_construction_crew::mark_occupants_usable(Some(&mut new_occs), true);
            if queue.is_empty() && to_resolve.is_empty() {
                break;
            }
        }
        self.store_building(saved_f98);
    }

    /// For each cell in the position-changed list, refreshes its four corner heights from the network vertex heights (plus 100000 at network height).
    /// If any height changed and the cell is unsolved, its preview is adjusted for the new heights. Cell info is not null-checked.
    pub fn update_position_changed_previews_for_previous_segments(&self) {
        let hooks = self.hooks();
        let ids: Vec<u32> = self.smoothing_cells.borrow().iter().copied().collect();
        for id in ids {
            let (verts, off) = self
                .get_cell_info(id, |c| (Self::cell_vertices(c), Self::network_vertex_offset(c)))
                .expect("GetCellInfo null (the original crashes)");
            let mut changed = false;
            for (k, &v) in verts.iter().enumerate() {
                let h = hooks.get_network_vertex_ht(self, v.wrapping_add(off).cast_signed());
                self.get_cell_info(id, |c| {
                    if !(h == c.height(k)) {
                        changed = true;
                    }
                    c.set_height(k, h);
                });
            }
            let (pos, heights, flat, solved) = self
                .get_cell_info(id, |c| {
                    (
                        GridPoint { x: c.x().cast_signed(), y: c.z().cast_signed() },
                        [c.height(0), c.height(1), c.height(2), c.height(3)],
                        c.byte_at(0x5e) != 0,
                        // The cell's `solved_cell_id` ends the block that reads the flag byte.
                        c.solved_cell_id,
                    )
                })
                .expect("GetCellInfo null (the original crashes)");
            if changed && solved < 0 {
                hooks.preview_adjust_cell_heights(self, &pos, &heights, flat);
            }
        }
    }
}

// ---- R-O0-01d: the set of cells to be solved, bridge spans and bridge types ----

impl NetworkTool {
    /// Expands the cells to solve by connectivity over `iterations` rounds. Each cell is taken out and pushed back, followed by its connected neighbours across edges. A neighbour joins the solve set and is pushed when it is inside the city, not yet in the solve set, present, and not flagged.
    /// A missing cell only skips its neighbours.
    pub fn expand_to_solve_set_based_on_connectivity(&self, cells: &mut Vec<u32>, iterations: i32) {
        let mut round = 0;
        while round < iterations {
            let prev = std::mem::take(cells);
            for &id in &prev {
                cells.push(id);
                let Some((x, z, nb)) = self.get_cell_info(id, |c| (c.x(), c.z(), c.neighborhood_54)) else {
                    continue;
                };
                for e in 0..4i32 {
                    if !nb.has_connection_on_edge(e) {
                        continue;
                    }
                    let nx = x.wrapping_add(K_NEXT_X_EDGE[e.wrap::<usize>()].cast_unsigned());
                    if self.cell_count_x() <= nx {
                        continue;
                    }
                    let nz = z.wrapping_add(K_NEXT_Z_EDGE[e.wrap::<usize>()].cast_unsigned());
                    if self.cell_count_z() <= nz {
                        continue;
                    }
                    let nid = (nz << 16).wrapping_add(nx);
                    if self.cells_to_solve.borrow().contains(&nid) {
                        continue;
                    }
                    let take = self.get_cell_info(nid, |c| {
                        let ok = c.byte_at(0x5b) == 0 && c.byte_at(0x5d) == 0;
                        if ok {
                            c.set_byte_at(0x5f, 1);
                        }
                        ok
                    });
                    if take == Some(true) {
                        self.cells_to_solve.borrow_mut().insert(nid);
                        cells.push(nid);
                    }
                }
            }
            round += 1;
        }
    }

    /// Removes the cells of bridge pieces from the set, for bridges up to the first whose last step is not valid (at or past the valid step count).
    pub fn remove_bridge_pieces_from_set_of_cells_to_be_solved(&self, set: &mut UnorderedSet<u32>) {
        let valid = self.valid_step_count();
        for b in self.bridges.borrow().iter() {
            if b.last_step.cast_signed() >= valid {
                return;
            }
            for p in &b.pieces {
                set.remove(&p.x.wrapping_add(p.z << 16));
            }
        }
    }

    /// For intersections up to the first with an invalid step, removes each footprint cell (moved to the origin) from the set and records it on the intersection's cell list. A missing rule is created empty.
    pub fn remove_highway_intersection_pieces_from_set_of_cells_to_be_solved(&self, set: &mut UnorderedSet<u32>) {
        let valid = self.valid_step_count();
        let mut inters = self.intersections.borrow_mut();
        for ix in inters.iter_mut() {
            if ix.step >= valid {
                return;
            }
            let footprint =
                with_s_intersection_rules(|m| m.get_or_insert_with(ix.rule, Default::default).footprint.clone());
            for p in &footprint {
                let id = (p.x.wrapping_add(ix.x).cast_unsigned())
                    .wrapping_add((p.y.wrapping_add(ix.z).cast_unsigned()) << 16);
                if set.contains(&id) {
                    set.remove(&id);
                }
                ix.cells.push(id);
            }
        }
    }

    /// For tunnels up to the first with an invalid last step, removes the dragged cells of every step from first to last from the set.
    pub fn remove_tunnel_pieces_from_set_of_cells_to_be_solved(&self, set: &mut UnorderedSet<u32>) {
        let valid = self.valid_step_count();
        let tunnels = self.tunnels.borrow();
        let steps = self.dragged_steps.borrow();
        for t in tunnels.iter() {
            if t.last_step >= valid {
                return;
            }
            let mut s = t.first_step;
            if s > t.last_step {
                continue;
            }
            loop {
                let st = steps[(s as isize).cast_unsigned()];
                let mut i = st.first;
                if i <= st.last {
                    loop {
                        set.remove(&self.dragged_cell_id(i64::from(i.cast_signed())));
                        i = i.wrapping_add(1);
                        if steps[(s as isize).cast_unsigned()].last < i {
                            break;
                        }
                    }
                }
                let more = s < t.last_step;
                s += 1;
                if !more {
                    break;
                }
            }
        }
    }

    /// Builds the set of cells to be solved. Dragged cells of valid steps that do not have the flag set join the set and a vector, and get flagged.
    /// Then the pending cells inside the city join the vector and the set and get flagged. The vector is grown by connectivity expansion (4), and highway intersection, tunnel and bridge cells leave the set.
    /// A missing cell panics.
    pub fn build_set_of_cells_to_be_solved(&self) {
        let mut cells: Vec<u32> = Vec::new();
        let mut step = 0i32;
        while step < self.valid_step_count() {
            let st = self.dragged_steps.borrow()[step.wrap::<usize>()];
            let mut i = i64::from(st.first.cast_signed());
            if st.first <= st.last {
                loop {
                    let id = self.dragged_cell_id(i);
                    let take = self
                        .get_cell_info(id, |c| {
                            let ok = c.byte_at(0x5b) == 0;
                            if ok {
                                c.set_byte_at(0x5f, 1);
                            }
                            ok
                        })
                        .expect("GetCellInfo null in BuildSetOfCellsToBeSolved: the original crashes");
                    if take {
                        self.cells_to_solve.borrow_mut().insert(id);
                        cells.push(id);
                    }
                    i += 1;
                    if self.dragged_steps.borrow()[step.wrap::<usize>()].last < i.trunc::<u32>() {
                        break;
                    }
                }
            }
            step += 1;
        }
        let reserved = self.reserved_tile_checks.borrow().clone();
        for e in &reserved {
            if self.cell_count_x() > e.x.cast_unsigned() && self.cell_count_z() > e.z.cast_unsigned() {
                let id = (e.x.cast_unsigned()).wrapping_add((e.z.cast_unsigned()) << 16);
                self.get_cell_info(id, |c| c.set_byte_at(0x5f, 1))
                    .expect("GetCellInfo null in BuildSetOfCellsToBeSolved: the original crashes");
                cells.push(id);
                self.cells_to_solve.borrow_mut().insert(id);
            }
        }
        self.expand_to_solve_set_based_on_connectivity(&mut cells, 4);
        let mut set = std::mem::take(&mut *self.cells_to_solve.borrow_mut());
        self.remove_highway_intersection_pieces_from_set_of_cells_to_be_solved(&mut set);
        self.remove_tunnel_pieces_from_set_of_cells_to_be_solved(&mut set);
        self.remove_bridge_pieces_from_set_of_cells_to_be_solved(&mut set);
        *self.cells_to_solve.borrow_mut() = set;
    }

    /// Returns false if a present cell of the dragged step has a network type other than `network_type` (masked), or has an edge bit in its neighbourhood for `network_type` that matches the mask for its place in the step (first, last, middle, or only cell; diagonal masks when the drag flag's bit 1 is set).
    /// Missing cells are skipped. Otherwise returns true.
    pub fn check_bridge_step_edge_types(&self, step: i32, network_type: i32) -> bool {
        let si = (step as isize).cast_unsigned();
        let mut i = self.dragged_steps.borrow()[si].first;
        if i > self.dragged_steps.borrow()[si].last {
            return true;
        }
        loop {
            let id = self.dragged_cell_id(i64::from(i.cast_signed()));
            let cell = self.get_cell_info(id, |c| {
                (c.network_types(), c.neighborhoods[(network_type as isize).cast_unsigned()].0.cast_unsigned())
            });
            let st = self.dragged_steps.borrow()[si];
            let last = st.last;
            if let Some((types, nb)) = cell {
                if (types & !K_FLAG_FOR_NETWORK_TYPE[(network_type as isize).cast_unsigned()]) & 0x1fff != 0 {
                    return false;
                }
                // Edge masks for the step positions, selected by the drag direction.
                let mask: u32 = if self.drag_direction() & 2 == 0 {
                    if last == st.first {
                        0xfffd_fffd
                    } else if i != st.first {
                        if i == last { 0xfffd_fbfd } else { 0xfbfd_fbfd }
                    } else {
                        0xfbfd_fffd
                    }
                } else if last != st.first {
                    if i == st.first {
                        0xfdfb_fdff
                    } else if i == last {
                        0xfdff_fdfb
                    } else {
                        0xfdfb_fdfb
                    }
                } else {
                    0xfdff_fdff
                };
                if nb & mask != 0 {
                    return false;
                }
            }
            i = i.wrapping_add(1);
            if last < i {
                return true;
            }
        }
    }

    /// Grows the step range to `min_span` steps, alternating one step before the first and one after the last.
    /// A step before is only added while first is at least 3 and the two steps before are regular and pass the edge-type check. A step after is added while below the step limit, and only if it is regular and passes. A side that fails stops for good.
    /// Returns true when the span reaches `min_span` with last below the step limit.
    pub fn pad_steps_to_make_min_bridge_span(
        &self,
        min_span: i32,
        first: &mut i32,
        last: &mut i32,
        network_type: u32,
    ) -> bool {
        let span = last.wrapping_sub(*first).wrapping_add(1);
        if span >= min_span {
            return true;
        }
        let mut need = min_span.wrapping_sub(span);
        let mut front = *first > 1;
        let mut back = true;
        loop {
            if !front && !back {
                return false;
            }
            if front {
                let f = *first;
                if f >= 3 {
                    *first = f - 1;
                    let regular = {
                        let steps = self.dragged_steps.borrow();
                        steps[(f - 1).wrap::<usize>()].kind == 0 && steps[(f - 2).wrap::<usize>()].kind == 0
                    };
                    if regular && self.check_bridge_step_edge_types(f - 1, network_type.cast_signed()) {
                        need -= 1;
                    } else {
                        *first += 1;
                        front = false;
                    }
                } else {
                    *first = f.wrapping_sub(1);
                    *first = first.wrapping_add(1);
                    front = false;
                }
            }
            if back && need > 0 {
                let l = last.wrapping_add(1);
                *last = l;
                let mut last_candidate = l;
                if l < self.valid_step_count() && self.dragged_steps.borrow()[(l as isize).cast_unsigned()].kind == 0 {
                    if self.check_bridge_step_edge_types(l, network_type.cast_signed()) {
                        need -= 1;
                        if need <= 0 {
                            break;
                        }
                        continue;
                    }
                    last_candidate = *last;
                }
                *last = last_candidate.wrapping_sub(1);
                back = false;
                continue;
            }
            if need <= 0 {
                break;
            }
        }
        if *last >= self.straight_step_count() {
            return false;
        }
        last.wrapping_add(1).wrapping_sub(*first) >= min_span
    }

    /// Finds the best bridge type. It considers the water or land types (land only when the preferred value is not negative) whose altitude range contains `altitude` and whose span range contains the span, or reaches it by padding on copies.
    /// Picks the one whose minimum span is nearest; a span shorter than the minimum is penalised by 100000. A shorter one pads the real first and last. A non-empty candidate list replaces the stored bridge list. Returns -1 if none.
    pub fn find_best_bridge_type(
        &self,
        first: &mut i32,
        last: &mut i32,
        water: bool,
        altitude: f32,
        network_type: u32,
    ) -> i32 {
        let ti = self.type_info_index();
        let candidates =
            if water { self.water_bridge_types.borrow().clone() } else { self.land_bridge_types.borrow().clone() };
        let span = ((*last).cast_unsigned()).wrapping_add(1).wrapping_sub((*first).cast_unsigned());
        let n = candidates.len().trunc::<i32>();
        if n <= 0 {
            return -1;
        }
        // (min span, max span, min altitude, max altitude)
        let info = |bt: i32| {
            with_s_network_type_info(|v| {
                let b = &v[ti].bridge_types[(bt as isize).cast_unsigned()];
                (b.min_length, b.max_length, b.floats_120[4], b.floats_120[5])
            })
        };
        let mut found: Vec<i32> = Vec::new();
        for &bt in candidates.iter().take(n.wrap::<usize>()) {
            let preferred = self.preferred_bridge();
            if preferred < 0 || bt == preferred {
                let (min_span, max_span, lo, hi) = info(bt);
                if altitude >= lo && hi >= altitude && max_span >= span {
                    if min_span > span {
                        let (mut f, mut l) = (*first, *last);
                        if self.pad_steps_to_make_min_bridge_span(min_span.cast_signed(), &mut f, &mut l, network_type)
                        {
                            found.push(bt);
                        }
                    } else {
                        found.push(bt);
                    }
                }
            }
        }
        if found.is_empty() {
            return -1;
        }
        let mut best = -1;
        let mut best_d = i32::MAX;
        for &bt in &found {
            let d = span.wrapping_sub(info(bt).0).cast_signed();
            let d = if d < 0 { d.wrapping_sub(100000) } else { d };
            let a = if d > 0 { d } else { d.wrapping_neg() };
            let b = if best_d > 0 { best_d } else { best_d.wrapping_neg() };
            if a < b {
                best = bt;
                best_d = d;
            }
        }
        if best_d < 0 {
            let min_span = info(best).0;
            self.pad_steps_to_make_min_bridge_span(min_span.cast_signed(), first, last, network_type);
        }
        *self.possible_bridges.borrow_mut() = found;
        best
    }

    /// Reference corner of a span for each rotation: the corner at the span's near end.
    pub const K_REF_SPAN_VERT: [i32; 4] = [1, 0, 3, 2];

    /// Piece rotation for a drag direction, `(dir / 2 + 3) % 4`, using signed division and remainder as in C.
    fn bridge_rotation(dir: i32) -> i32 {
        (dir / 2).wrapping_add(3) % 4
    }

    /// The cells `[start, end)` (end exclusive, walked by `step_dir`) of dragged step `s` as the bridge builders read them: from `first` up when the rotation byte is below 2, else from `last` down.
    fn bridge_step_cells(&self, s: i64, rot_u8: u32, step_dir: i32) -> (i64, i32) {
        let step = self.dragged_steps.borrow()[s.wrap::<usize>()];
        let (start, other) = if rot_u8 < 2 { (step.first, step.last) } else { (step.last, step.first) };
        (i64::from(start.cast_signed()), (other.cast_signed()).wrapping_add(step_dir))
    }

    /// Does nothing when the first step is past the last. For each step `k` from the first, each cell
    /// (walked from `first` up when the rotation `r = (drag_direction / 2 + 3) % 4` is below 2, else from
    /// `last` down) appends a zeroed bridge piece to the bridge's piece list, filled from the next
    /// specialization piece `e`: `column_height` = e.value, the cell, `model_id` = e.a, `rotation` =
    /// (e.b + r) & 3, `deck_altitude` = altitude + e.height + the type's extra height, the corners of the
    /// reference span vertices for `r` (and the next) at altitude + heights[k], the other two at altitude
    /// + heights[k + 1]. While a suspension is open (or the piece is a pylon / end) the cable heights are 1,
    ///   a piece field is set to the type's cable value and `suspension_flags` gets the side (1 or 2), 4 for
    ///   a pylon and, with several models per span, 8 or 16 by the cell's parity. A step whose last non-zero
    ///   kind is set closes the open suspension by plotting its wires (mode 0, 1 or 2 from the previous closing
    ///   kind and this one) and opens the next at `k`, except that an `end` closes it for good.
    ///   The vectors are indexed without bounds checks, so a short vector panics.
    pub fn construct_specialized_bridge(
        &self,
        bridge: &mut Bridge,
        spec: &crate::network_tool_read_data::NetworkBridgeSpecialization,
    ) {
        let mut s = i64::from(bridge.first_step.cast_signed());
        if s > i64::from(bridge.last_step.cast_signed()) {
            return;
        }
        let ti = self.type_info_index();
        let (models_per_span, sag_tower, sag_end, f10c, f13c) = with_s_network_type_info(|v| {
            let b = &v[ti].bridge_types[(bridge.bridge_type as isize).cast_unsigned()];
            (b.models_per_span, b.floats_104[0], b.floats_104[1], b.floats_104[2], b.floats_120[7])
        });
        let r = Self::bridge_rotation(self.drag_direction());
        let rot_u8 = u32::from(r.trunc::<u8>());
        let step_dir: i32 = if rot_u8 < 2 { 1 } else { -1 };
        let side: u8 = if (rot_u8 | 2) == 3 { 2 } else { 1 };
        let side_pylon = side | 4;
        let odd_first = rot_u8 == 3 || rot_u8 == 0;
        let kref = Self::K_REF_SPAN_VERT[rot_u8 as usize].wrap::<usize>();
        let mut k: i64 = 0;
        let mut e: i32 = 0;
        let mut wires_from: i32 = -1;
        // -0x50: only read once a suspension was opened, which writes it first.
        let mut closed_kind: i32 = 0;
        loop {
            let (start, end) = self.bridge_step_cells(s, rot_u8, step_dir);
            if start.trunc::<i32>() != end {
                let count = end.wrapping_sub(start.trunc::<i32>());
                let mut j: i32 = 0;
                let mut kind_seen: i32 = 0;
                loop {
                    let ep = spec.pieces[(e as isize).cast_unsigned()];
                    let c = self.dragged_cells.borrow()[(start + i64::from(j)).wrap::<usize>()];
                    let mut p = BridgePiece {
                        column_height: ep.value,
                        x: c.x,
                        z: c.y,
                        kind: 0,
                        model_id: ep.a,
                        ..Default::default()
                    };
                    p.rotation = ((u32::from(ep.b)).wrapping_add(r.cast_unsigned()) & 3) as u8;
                    p.deck_altitude = bridge.altitude + ep.height + f13c;
                    p.suspension_flags = 0;
                    let near = spec.heights[k.wrap::<usize>()] + bridge.altitude;
                    let far = bridge.altitude + spec.heights[k.wrap::<usize>() + 1];
                    p.corner_heights[kref] = near;
                    p.corner_heights[(kref + 1) & 3] = near;
                    p.corner_heights[(kref + 2) & 3] = far;
                    p.corner_heights[(kref + 3) & 3] = far;
                    if !(wires_from < 0 && ep.kind == 0) {
                        // Four `1.0f32` values.
                        p.cable = [1.0; 4];
                        p.suspension_height_factor = f10c;
                        let mut fl = if ep.kind == 1 { side_pylon } else { side };
                        if models_per_span > 1 {
                            fl |= if (j == 0) ^ odd_first { 0x10 } else { 8 };
                        }
                        p.suspension_flags = fl;
                        if ep.kind != 0 {
                            kind_seen = ep.kind;
                        }
                    }
                    bridge.pieces.push(p);
                    j = j.wrapping_add(step_dir);
                    e = e.wrapping_add(1);
                    if j == count {
                        break;
                    }
                }
                if kind_seen != 0 {
                    if wires_from >= 0 {
                        let rows = 1i32.wrapping_sub(wires_from).wrapping_add(k.trunc::<i32>());
                        let off = i64::from((models_per_span.cast_signed()).wrapping_mul(wires_from)).wrap::<usize>();
                        let cols = models_per_span.cast_signed();
                        if closed_kind == 1 {
                            if kind_seen == 2 {
                                Self::plot_bridge_suspension_wires(&mut bridge.pieces[off..], rows, cols, sag_end, 2);
                            } else {
                                Self::plot_bridge_suspension_wires(&mut bridge.pieces[off..], rows, cols, sag_tower, 1);
                            }
                        } else if kind_seen != 2 {
                            Self::plot_bridge_suspension_wires(&mut bridge.pieces[off..], rows, cols, sag_end, 0);
                        }
                    }
                    let ends = wires_from >= 0 && kind_seen == 2;
                    if !ends {
                        closed_kind = kind_seen;
                    }
                    wires_from = if ends { -1 } else { k.trunc::<i32>() };
                }
            }
            k += 1;
            if s >= i64::from(bridge.last_step.cast_signed()) {
                return;
            }
            s += 1;
        }
    }

    /// Builds the towers and deck of a parametric bridge from the bridge type `bt` (taken from
    /// `type_info`): the towers' span runs from the first step plus the type's end margin and approach
    /// length, to the last step minus the same amounts; with towers and room for them, the tower count
    /// comes from the span (a fixed number per tower, clamped to the type's minimum and maximum, at most
    /// half the span) and, once, the first tower is moved in by the deck share, floored by the magic
    /// number, minus the approach length; too short a span, and the type's minimum: one tower in the
    /// middle. Then each cell of each step appends a zeroed bridge piece (column height -1): the first and
    /// last end spans use the end models and column heights and deck heights for the far end turned by 2;
    /// the towers use the tower models and column heights every few steps from the first tower while they
    /// fit, the rest deck, with the rotation adding `r = (drag_direction / 2 + 3) % 4`. With suspension and a
    /// tower the cable flags are set as in `ConstructSpecializedBridge`, then the wires are plotted from the
    /// start to the first tower (mode 0), tower to tower (1) and from the last to the end (2); without it,
    /// with the cable block, the cables are plotted along the outline.
    /// The type's vectors are indexed without bounds checks, so a short vector panics.
    pub fn construct_parametric_bridge(&self, bridge: &mut Bridge) {
        let ti = self.type_info_index();
        let bt =
            with_s_network_type_info(|v| v[ti].bridge_types[(bridge.bridge_type as isize).cast_unsigned()].clone());
        let dir = self.drag_direction();
        let first = bridge.first_step.cast_signed();
        let last = bridge.last_step.cast_signed();
        let fc = bt.models_per_span;
        let mut tower_start =
            bt.last_index_cc.wrapping_add(first.cast_unsigned()).wrapping_add(bt.value_54).cast_signed();
        let mut tower_end =
            (last.cast_unsigned()).wrapping_sub(bt.last_index_cc).wrapping_sub(bt.value_54).cast_signed();
        let mut tower_gap: i32 = 100000;
        let mut tower_first: i32 = -1;
        if bt.count_5c != 0 {
            if tower_end < tower_start {
                if bt.values_110[0] != 0 {
                    tower_end = first.wrapping_add(last) / 2;
                    tower_start = tower_end;
                }
            } else {
                let mut span_len = tower_end.wrapping_sub(tower_start);
                let cells = (1i32.wrapping_sub(first).wrapping_add(last)).to_f32_lossy();
                let (min_t, max_t) = (bt.values_110[0], bt.values_110[1]);
                let max_idx = if max_t == 0 { max_t } else { max_t.wrapping_sub(1) };
                let min_idx = if min_t == 0 { min_t } else { min_t.wrapping_sub(1) };
                let approach = bt.value_54.wrapping_add(bt.last_index_cc).cast_signed();
                let mut moved = false;
                loop {
                    let per_tower = (span_len.cast_unsigned()) / bt.value_50;
                    let mut c = if max_t.wrapping_sub(1) == 0 { per_tower } else { max_idx };
                    if per_tower <= max_t {
                        c = per_tower;
                    }
                    let mut a = if c >= min_t { c } else { min_idx };
                    if min_t.wrapping_sub(1) == 0 {
                        a = c;
                    }
                    let half = span_len / 2;
                    let n = if (a.cast_signed()) <= half { a.cast_signed() } else { half };
                    if n <= 0 {
                        tower_first = tower_start;
                        tower_gap = 100000;
                        break;
                    }
                    let q = span_len / n;
                    if moved {
                        tower_first = tower_start;
                        tower_gap = q;
                        break;
                    }
                    // Floor by the magic number: the constants `-0.5f` and `12582912.0f`.
                    let share = cells / (bt.float_58 + bt.float_58 + n.to_f32_lossy()) * bt.float_58;
                    let bits = ((share + -0.5f32) + 12_582_912.0f32).to_bits().cast_signed();
                    let lo = bits.wrapping_sub(0x4b40_0000);
                    let hi = bits.wrapping_add(0xb4c0_0001u32.cast_signed());
                    let d = (if share == hi.to_f32_lossy() { hi } else { lo }).wrapping_sub(approach);
                    if d <= 0 {
                        tower_first = tower_start;
                        tower_gap = q;
                        break;
                    }
                    tower_start = tower_start.wrapping_add(d);
                    tower_end = tower_end.wrapping_sub(d);
                    span_len = span_len.wrapping_sub(d << 1);
                    moved = true;
                }
            }
        }
        let sag_tower = bt.floats_104[0];
        let sag_end = bt.floats_104[1];
        let mut tower_count: i32 = -1;
        if first <= last {
            let r = Self::bridge_rotation(dir);
            let rot_u8 = u32::from(r.trunc::<u8>());
            let step_dir: i32 = if rot_u8 < 2 { 1 } else { -1 };
            let rot_far = (r.wrapping_add(2) & 3).cast_unsigned();
            let odd_first = rot_u8 == 3 || rot_u8 == 0;
            let mut s = i64::from(first);
            loop {
                let (start, end) = self.bridge_step_cells(s, rot_u8, step_dir);
                if start.trunc::<i32>() != end {
                    let mut j: u32 = 0;
                    let mut cell = start;
                    loop {
                        let c = self.dragged_cells.borrow()[cell.wrap::<usize>()];
                        let mut p = BridgePiece { column_height: -1.0, x: c.x, z: c.y, ..Default::default() };
                        let su = s.trunc::<u32>();
                        if (first.cast_unsigned()).wrapping_add(bt.span_count) > su
                            || (last.cast_unsigned()).wrapping_sub(bt.span_count) < su
                        {
                            let (m, rot, kidx) = if (first.cast_unsigned()).wrapping_add(bt.span_count) > su {
                                let m = (s.trunc::<i32>()).wrapping_sub(first).cast_unsigned();
                                let m = m.wrapping_mul(fc).wrapping_add(j);
                                let mi = bt.models_18[(m.cast_signed() as isize).cast_unsigned()];
                                p.model_id = mi.id;
                                (m, mi.flags, rot_u8)
                            } else {
                                let m = (last.wrapping_sub(s.trunc::<i32>()).cast_unsigned())
                                    .wrapping_mul(fc)
                                    .wrapping_add(fc.wrapping_sub(j).wrapping_sub(1));
                                let mi = bt.models_18[(m.cast_signed() as isize).cast_unsigned()];
                                p.model_id = mi.id;
                                (m, mi.flags.wrapping_add(2) & 3, rot_far)
                            };
                            p.kind = 0;
                            let g = m / fc;
                            p.column_height = bt.floats_30[g as usize];
                            p.rotation = ((u32::from(rot)).wrapping_add(r.cast_unsigned()) & 3) as u8;
                            let kr = Self::K_REF_SPAN_VERT[kidx as usize].wrap::<usize>();
                            let g = (g.cast_signed() as isize).cast_unsigned();
                            p.deck_altitude = bridge.altitude - bt.floats_b0[g] + bt.floats_120[7];
                            let near = bridge.altitude - bt.floats_98[g];
                            p.corner_heights[(kr + 1) & 3] = near;
                            p.corner_heights[kr] = near;
                            let far = bridge.altitude - bt.floats_98[g + 1];
                            p.corner_heights[(kr + 3) & 3] = far;
                            p.corner_heights[(kr + 2) & 3] = far;
                        } else {
                            let (rot, tower) = self.parametric_middle_piece(
                                &bt,
                                &mut p,
                                s.trunc::<i32>(),
                                j,
                                tower_gap,
                                tower_end,
                                &mut tower_count,
                                &mut tower_first,
                            );
                            p.rotation = ((u32::from(rot)).wrapping_add(r.cast_unsigned()) & 3) as u8;
                            p.deck_altitude = bridge.altitude + bt.floats_120[7];
                            if tower {
                                p.deck_altitude += bt.floats_120[3];
                            }
                            p.corner_heights = [bridge.altitude; 4];
                        }
                        if (tower_count & tower_first) != -1 && bt.values_110[2] != 0 && bt.values_110[3] != 0 {
                            let kr = Self::K_REF_SPAN_VERT[rot_u8 as usize];
                            let a = (kr.wrapping_add(3) & 3).wrapping_add(kr);
                            let b = (kr.wrapping_add(2) & 3).wrapping_add(kr.wrapping_add(1) & 3);
                            let mut fl: u8 = u8::from(a == b) + 1;
                            if tower_count == s.trunc::<i32>() {
                                fl |= 4;
                            }
                            p.suspension_flags = fl;
                            p.cable = [1.0; 4];
                            p.suspension_height_factor = bt.floats_104[2];
                            if fc >= 2 {
                                fl |= if (j == 0) ^ odd_first { 0x10 } else { 8 };
                                p.suspension_flags = fl;
                            }
                        } else {
                            p.suspension_flags = 0;
                        }
                        bridge.pieces.push(p);
                        cell += i64::from(step_dir);
                        j = j.wrapping_add(1);
                        if end == cell.trunc::<i32>() {
                            break;
                        }
                    }
                }
                if s >= i64::from(last) {
                    break;
                }
                s += 1;
            }
        }
        let cols = fc.cast_signed();
        if bt.values_110[2] != 0 && tower_count != -1 && bt.values_110[3] != 0 {
            Self::plot_bridge_suspension_wires(
                &mut bridge.pieces[..],
                tower_start.wrapping_add(1).wrapping_sub(first),
                cols,
                sag_end,
                0,
            );
            let mut a = tower_start;
            if a < tower_count {
                loop {
                    let next = a.wrapping_add(tower_gap);
                    let to = if next > tower_count { tower_count } else { next };
                    let off = (a.wrapping_sub(first).cast_unsigned()).wrapping_mul(fc) as usize;
                    Self::plot_bridge_suspension_wires(
                        &mut bridge.pieces[off..],
                        1i32.wrapping_sub(a).wrapping_add(to),
                        cols,
                        sag_tower,
                        1,
                    );
                    if tower_count <= next {
                        break;
                    }
                    a = to;
                }
            }
            let off = (tower_count.wrapping_sub(first).cast_unsigned()).wrapping_mul(fc) as usize;
            Self::plot_bridge_suspension_wires(
                &mut bridge.pieces[off..],
                1i32.wrapping_sub(tower_count).wrapping_add(last),
                cols,
                sag_end,
                2,
            );
            return;
        }
        if bt.block_read.trunc::<u8>() == 0 {
            return;
        }
        Self::parametric_bridge_cables(
            &bt,
            bridge,
            tower_start.wrapping_sub(first),
            tower_count.wrapping_sub(first),
            tower_gap,
            last.wrapping_sub(first).wrapping_add(1),
        );
    }

    /// The middle of the cell loop in `ConstructParametricBridge`: a tower piece (kind 1, the tower
    /// model and column height) while the step is within the type's tower spacing of the current tower or
    /// of the next one (at it, the current tower becomes the next and the next moves on, -1 past the
    /// last), else a deck piece (kind 2, deck model, rotation from the type's rotation base plus 2 per
    /// step, mod 4). Gives the rotation before `r` and whether it is a tower.
    #[allow(clippy::too_many_arguments)]
    fn parametric_middle_piece(
        &self,
        bt: &NetworkBridgeTypeInfo,
        p: &mut BridgePiece,
        s: i32,
        j: u32,
        spacing: i32,
        limit: i32,
        tower: &mut i32,
        next_tower: &mut i32,
    ) -> (u8, bool) {
        let fc = bt.models_per_span;
        if *tower >= 0 && (s.wrapping_sub(*tower).cast_unsigned()) < bt.count_5c {
            let offset = s.wrapping_sub(*tower);
            let idx =
                ((offset.cast_unsigned()).wrapping_mul(fc).wrapping_add(j).cast_signed() as isize).cast_unsigned();
            p.kind = 1;
            p.model_id = bt.models_60[idx].id;
            p.column_height = bt.floats_78[(offset as isize).cast_unsigned()];
            return (bt.models_60[idx].flags, true);
        }
        if *next_tower > 0 {
            let d = next_tower.wrapping_sub(s);
            let idx = (((if d < 0 { 0 } else { d }).cast_unsigned()).wrapping_mul(fc).wrapping_add(j).cast_signed()
                as isize)
                .cast_unsigned();
            if *next_tower <= s {
                p.kind = 1;
                p.model_id = bt.models_60[idx].id;
                p.column_height = bt.floats_78[0];
                let nx = next_tower.wrapping_add(spacing);
                *tower = *next_tower;
                *next_tower = if nx > limit { -1 } else { nx };
                return (bt.models_60[idx].flags, true);
            }
            if (d.cast_unsigned()) < bt.count_5c {
                p.kind = 1;
                p.model_id = bt.models_60[idx].id;
                p.column_height = bt.floats_78[(d as isize).cast_unsigned()];
                return (bt.models_60[idx].flags.wrapping_add(2) & 3, true);
            }
        }
        p.kind = 2;
        p.model_id = bt.value_48;
        // `eax - ((eax + (eax >> 31 >>> 30)) & 0xfc)`, the low byte.
        let e = (i32::from(bt.byte_4c)).wrapping_add((j.cast_signed()).wrapping_mul(2));
        let bias = (((e >> 31).cast_unsigned()) >> 30).cast_signed();
        let rot = e.wrapping_sub(bias.wrapping_add(e) & 0xfc).trunc::<u8>();
        (rot, false)
    }

    /// The cable block of `ConstructParametricBridge`, when the type has one: with the outline (24
    /// floats), `alt` the bridge altitude and `x(i) = (i << 4)`, the cables are plotted from the start to the
    /// first tower (`t0 = v9 - first`), then two per tower pair up to the last tower (`t1 = v42 - first`,
    /// `v12` apart) and the last (10 cables) from it to the end; the flags, the sag and the cable count are
    /// set on the bridge. Every `+ 0.0` is kept (it turns -0 into +0).
    fn parametric_bridge_cables(
        bt: &NetworkBridgeTypeInfo,
        bridge: &mut Bridge,
        t0: i32,
        t1: i32,
        spacing: i32,
        rows: i32,
    ) {
        let o: Vec<f32> =
            bt.vector_pairs_14c.iter().flat_map(|pair| pair.iter().flat_map(|v| v.iter().copied())).collect();
        let alt = bridge.altitude;
        let cols = bt.models_per_span.cast_signed();
        let count = bt.value_1ac.cast_signed();
        let (flags, sag) = (bt.value_144, bt.float_148);
        // `8.0f`.
        let v = |x: f32, y: f32, z: f32| Vector3 { x, y, z };
        let at = |i: usize, dx: f32| v((o[i] + dx) + 8.0, (o[i + 1] + 0.0) + alt, (o[i + 2] + 0.0) + 8.0);
        let start_x = o[0] + 8.0;
        let start_y = o[1] + alt;
        let start_z = o[2] + 8.0;
        let end_x = o[3] + 8.0;
        let end_y = o[4] + alt;
        let end_z = o[5] + 8.0;
        let near_x = o[6] + 8.0;
        let side_x = o[9] + 8.0;
        let (top_y, top_z, far_y, far_z) = (o[7] + alt, o[8] + 8.0, o[10] + alt, o[11] + 8.0);
        let x0 = (t0 << 4).to_f32_lossy();
        let plot = |pieces: &mut [BridgePiece], a: &Vector3, b: &Vector3, c: &Vector3, d: &Vector3, n: i32| {
            Self::plot_bridge_cables(pieces, rows, cols, a, b, c, d, n, flags, sag, Self::plot_bridge_cable);
        };
        let (bank_y, bank_z) = (start_y + 0.0, start_z + 0.0);
        let (cap_y, cap_z) = (end_y + 0.0, end_z + 0.0);
        plot(
            &mut bridge.pieces,
            &at(12, x0),
            &at(15, x0),
            &v(start_x + x0, bank_y, bank_z),
            &v(x0 + end_x, cap_y, cap_z),
            count,
        );
        let (l130, l129, l131, l132) = (top_y + 0.0, top_z + 0.0, far_y + 0.0, far_z + 0.0);
        let mut a = t0;
        if a < t1 {
            loop {
                let next = a.wrapping_add(spacing);
                let to = if next > t1 { t1 } else { next };
                let xa = (a << 4).to_f32_lossy();
                let xb = (to << 4).to_f32_lossy();
                let (pa, pb, pc, pd) = (at(18, xa), at(21, xa), at(12, xb), at(15, xb));
                plot(&mut bridge.pieces, &v(near_x + xa, l130, l129), &v(xa + side_x, l131, l132), &pa, &pb, count);
                plot(
                    &mut bridge.pieces,
                    &pc,
                    &pd,
                    &v(start_x + xb, bank_y, bank_z),
                    &v(xb + end_x, cap_y, cap_z),
                    count,
                );
                if t1 <= next {
                    break;
                }
                a = to;
            }
        }
        let xe = (t1 << 4).to_f32_lossy();
        let pd = v((xe + o[21]) + 8.0, (o[22] + 0.0) + alt, (0.0 + o[23]) + 8.0);
        plot(&mut bridge.pieces, &v(near_x + xe, l130, l129), &v(side_x + xe, l131, l132), &at(18, xe), &pd, 10);
    }
}

// Bridge and tunnel identification, and insertion of bridge pieces.

/// `minss dst, src` of the x86: `dst < src ? dst : src` (src when unordered).
fn minss_01e(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

/// `maxss dst, src` of the x86: `dst > src ? dst : src` (src when unordered).
fn maxss_01e(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

impl NetworkTool {
    fn step_01e(&self, s: i64) -> DraggedStep {
        self.dragged_steps.borrow()[s.wrap::<usize>()]
    }

    fn set_step_kind_01e(&self, s: i64, kind: i32) {
        self.dragged_steps.borrow_mut()[s.wrap::<usize>()].kind = kind;
    }

    fn cell_01e(&self, i: u32) -> GridPoint<u32> {
        self.dragged_cells.borrow()[i as usize]
    }

    /// A float of the placement parameters, by its byte offset into them (head, `mid40` and the
    /// trailing block).
    fn params_f32_01e(&self, off: usize) -> f32 {
        let p = self.placement_params.borrow();
        let b: &[u8] = match off {
            0x00..=0x22 => &p.head[off..off + 4],
            0x40..=0x5c => &p.mid40[off - 0x40..off - 0x40 + 4],
            0xa8..=0xcc => &p.mida8[off - 0xa8..off - 0xa8 + 4],
            _ => panic!("tPlacementParams+{off:#x} is not a float of the copied blocks"),
        };
        f32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }

    /// Whether the step is good for a bridge, given `occupant_manager`, `occupant_filter`, the
    /// first cell of step `s` and the last cell of step `s`.
    fn step_good_for_bridge_01e(&self, s: i64) -> bool {
        let st = self.step_01e(s);
        let (a, b) = (self.cell_01e(st.first), self.cell_01e(st.last));
        let om = self.occupant_manager.borrow().clone().expect("cSC4NetworkTool+0x88 (occupant manager)");
        let filter = self.occupant_filter.borrow().clone();
        is_step_good_for_bridge(
            &*om,
            filter.as_ref(),
            a.x.cast_signed(),
            a.y.cast_signed(),
            b.x.cast_signed(),
            b.y.cast_signed(),
        )
    }

    /// The loop of `AdjustBridgeSpan` over the cells of step `s` (unsigned range): the max, from
    /// 0, of the lowest of the four `GetCellCornerAltitudes` (slot 17) of each cell.
    fn max_min_corner_01e(&self, ter: &dyn TerrainInterface, s: i64) -> f32 {
        let st = self.step_01e(s);
        let mut m = 0.0f32;
        let mut i = st.first;
        if i > st.last {
            return m;
        }
        loop {
            let p = self.cell_01e(i);
            let mut q = [0.0f32; 4];
            ter.get_cell_corner_altitudes(p.x, p.y, &mut q);
            let hi = minss_01e(q[3], q[2]);
            let lo = minss_01e(q[1], q[0]);
            m = maxss_01e(minss_01e(hi, lo), m);
            i = i.wrapping_add(1);
            if self.step_01e(s).last < i {
                return m;
            }
        }
    }

    /// The max, from 0, of `GetMaxSurfaceLevel` (slot 18) over the cells of step `s`.
    fn max_surface_01e(&self, ter: &dyn TerrainInterface, s: i64) -> f32 {
        let st = self.step_01e(s);
        let mut m = 0.0f32;
        let mut i = st.first;
        if i > st.last {
            return m;
        }
        loop {
            let p = self.cell_01e(i);
            m = maxss_01e(ter.get_max_surface_level(p.x, p.y), m);
            i = i.wrapping_add(1);
            if self.step_01e(s).last < i {
                return m;
            }
        }
    }

    /// The four-corner average: the altitude of the vertices at the `d` entries of the first and of the
    /// last cell, summed in a fixed order and times 0.25.
    fn step_altitude_01e(&self, ter: &dyn TerrainInterface, first: u32, last: u32, d: usize) -> f32 {
        let w = self.vert_count_x();
        let (a, b) = (self.cell_01e(first), self.cell_01e(last));
        let base0 = (a.y.cast_signed()).wrapping_mul(w).wrapping_add(a.x.cast_signed());
        let base1 = (b.y.cast_signed()).wrapping_mul(w).wrapping_add(b.x.cast_signed());
        let (bc, dc) = (self.corner_vert_offsets_a()[d], self.corner_vert_offsets_b()[d]);
        let s = ter.get_altitude_by_index(base0.wrapping_add(bc));
        let s = ter.get_altitude_by_index(dc.wrapping_add(base0)) + s;
        let s = ter.get_altitude_by_index(bc.wrapping_add(base1)) + s;
        (ter.get_altitude_by_index(base1.wrapping_add(dc)) + s) * 0.25
    }

    /// The tail of the land bridge and bridge cell identification: construct a specialized bridge
    /// with the specialization of bridge type `bt` (from `type_info`'s specialization vector) for
    /// `span` steps (a lookup by span: the first entry not below it, and an exact match), else
    /// construct a parametric bridge, on the last bridge of `bridges`. The bridge stays borrowed
    /// from the vector, as the original passes a reference into it.
    fn construct_last_bridge_01e(&self, bt: i32, span: i32) {
        let ti = self.type_info_index();
        let spec = with_s_network_type_info(|v| {
            v[ti].bridge_types[(bt as isize).cast_unsigned()].specializations.get(&span).cloned()
        });
        let hooks = self.hooks();
        let mut bridges = self.bridges.borrow_mut();
        let bridge = bridges.last_mut().expect("the bridge just pushed");
        match spec {
            Some(s) => hooks.construct_specialized_bridge(self, bridge, &s),
            None => hooks.construct_parametric_bridge(self, bridge),
        }
    }

    /// `find_best_bridge_type` over land (altitude 0); fails when there is none, or when the
    /// occupant query with no filter finds occupants in the box of the first cell of the first step
    /// and the last cell of the last step grown by one (then the stored occupant list is emptied).
    /// Else the (padded) steps become kind 1 and a land bridge (its type field set to 1) of a stored
    /// size at `altitude` is pushed onto the bridge list and constructed.
    pub fn create_land_bridge(&self, first: i32, last: i32, altitude: f32, network_type: u32) -> bool {
        let (mut f, mut l) = (first, last);
        let bt = self.find_best_bridge_type(&mut f, &mut l, false, 0.0, network_type);
        if bt < 0 {
            return false;
        }
        let c0 = self.cell_01e(self.step_01e(i64::from(f)).first);
        let c1 = self.cell_01e(self.step_01e(i64::from(l)).last);
        let lo = [
            (if c1.x < c0.x { c1.x } else { c0.x }).wrapping_sub(1).cast_signed(),
            (if c1.y < c0.y { c1.y } else { c0.y }).wrapping_sub(1).cast_signed(),
        ];
        let hi = [
            (if c0.x < c1.x { c1.x } else { c0.x }).wrapping_add(1).cast_signed(),
            (if c0.y < c1.y { c1.y } else { c0.y }).wrapping_add(1).cast_signed(),
        ];
        let om = self.occupant_manager.borrow().clone().expect("cSC4NetworkTool+0x88 (occupant manager)");
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if om.get_occupants_by_standard_city_cells_filter(&mut list, Some(&lo), Some(&hi), None, 0xffff_ffff) {
            let n = list.len();
            om.release_occupant_list(&mut list);
            if n != 0 {
                self.possible_bridges.borrow_mut().clear();
                return false;
            }
        }
        if f <= l {
            for s in i64::from(f)..=i64::from(l) {
                self.set_step_kind_01e(s, 1);
            }
        }
        self.bridges.borrow_mut().push(Bridge {
            network_type: self.network_type(),
            first_step: f.cast_unsigned(),
            last_step: l.cast_unsigned(),
            bridge_type: bt,
            altitude,
            reference_altitude: altitude,
            land_bridge: 1,
            pieces: Vec::new(),
        });
        self.construct_last_bridge_01e(bt, 1 - f + l);
        true
    }

    /// With `h` set to 16 times a stored constant, scans back from `first` and on from `last` over
    /// regular steps that are good for a bridge and pass the edge-type check, noting the bank height
    /// where it rises more than 7h/8 and more than h/4 over the step beside it (the forward scan stops
    /// noting at the first rise <= h/4); `altitude` gets the lower of the higher 7h/8 bank and the
    /// lower h/4 bank (a stored value when that is 0 or more; the first cell's maximum surface level
    /// when below 0.01), `first`/`last` move inwards while the bank is below it and `clearance` is the
    /// most `altitude` clears a water cell by. Always true.
    /// When the forward scan does not run, the comparison uses 0 in place of a leftover stack slot.
    /// This picks the same value: both candidates are then 0, or the slot would hold a denormal below
    /// any bank height.
    pub fn adjust_bridge_span(
        &self,
        first: &mut i32,
        last: &mut i32,
        clearance: &mut f32,
        altitude: &mut f32,
        network_type: u32,
    ) -> bool {
        let ter = self.terrain();
        // Constants: 16.0, 7.0, 0.125 and 0.25.
        let unit = self.params_f32_01e(0) * 16.0;
        let high_bank = 7.0f32 * unit * 0.125;
        let low_bank = unit * 0.25;
        let nt = network_type.cast_signed();
        let kind = |s: i64| self.step_01e(s).kind;
        let (mut l168, mut l164) = (0.0f32, 0.0f32);
        let (mut hi_bank, mut lo_bank) = (0.0f32, 0.0f32);
        let mut cell = i64::from(*first);
        if cell >= 2 {
            loop {
                if kind(cell) != 0 {
                    break;
                }
                let prev = cell - 1;
                if kind(prev) != 0 || kind(cell - 2) != 0 {
                    break;
                }
                if !self.step_good_for_bridge_01e(cell) || !self.check_bridge_step_edge_types(cell.trunc::<i32>(), nt) {
                    break;
                }
                let min_corner = self.max_min_corner_01e(&*ter, cell);
                let surface = self.max_surface_01e(&*ter, prev);
                let rise = surface - min_corner;
                if rise > high_bank {
                    l168 = surface;
                    hi_bank = surface;
                }
                if rise > low_bank {
                    l164 = surface;
                    lo_bank = surface;
                }
                if cell <= 2 {
                    cell = 1;
                    break;
                }
                cell = prev;
            }
        } else {
            cell = 1;
        }
        let (mut l160, mut l156) = (0.0f32, 0.0f32);
        let max_step = i64::from(self.valid_step_count()) - 2;
        let mut fwd_end = max_step.trunc::<i32>();
        let mut scan_last = i64::from(*last);
        let mut stop = false;
        let (mut fwd_hi, mut fwd_lo) = (0.0f32, 0.0f32);
        if (scan_last.trunc::<i32>()) < (max_step.trunc::<i32>()) {
            loop {
                let scan_cur = scan_last;
                if kind(scan_cur) != 0 {
                    fwd_end = scan_cur.trunc::<i32>();
                    break;
                }
                scan_last += 1;
                if kind(scan_last) != 0 || kind(scan_cur + 2) != 0 {
                    fwd_end = scan_cur.trunc::<i32>();
                    break;
                }
                if !self.step_good_for_bridge_01e(scan_cur)
                    || !self.check_bridge_step_edge_types(scan_cur.trunc::<i32>(), nt)
                {
                    fwd_end = scan_cur.trunc::<i32>();
                    break;
                }
                if !stop {
                    let cand = self.max_min_corner_01e(&*ter, scan_cur);
                    let pos = self.max_surface_01e(&*ter, scan_last);
                    let top = pos - cand;
                    if top > high_bank {
                        l160 = pos;
                        fwd_hi = pos;
                    }
                    if top > low_bank {
                        l156 = pos;
                        fwd_lo = pos;
                    } else {
                        stop = true;
                    }
                }
                if scan_last >= max_step {
                    break;
                }
            }
        }
        let (bank_hi, bank_lo) = (fwd_hi, fwd_lo);
        let p83 = if bank_hi > hi_bank { l160 } else { l168 };
        let p84 = if lo_bank > bank_lo { l156 } else { l164 };
        *altitude = if p83 > p84 { p84 } else { p83 };
        let ov = self.bridge_altitude_override();
        if ov >= 0.0 {
            *altitude = ov;
        }
        while i64::from(*first) > cell {
            let s = i64::from(*first);
            let h = self.max_surface_01e(&*ter, s);
            if h >= *altitude {
                break;
            }
            *first = (s - 1).trunc::<i32>();
        }
        while (i64::from(*last)) < i64::from(fwd_end) {
            let s = i64::from(*last);
            let h = self.max_surface_01e(&*ter, s);
            if h >= *altitude {
                break;
            }
            *last = (s + 1).trunc::<i32>();
        }
        // `0.01`, as a double.
        if (f64::from(*altitude)) < 0.01 {
            let p = self.cell_01e(self.step_01e(i64::from(*first)).first);
            *altitude = ter.get_max_surface_level(p.x, p.y);
        }
        *clearance = 0.0;
        let mut s = i64::from(*first);
        while s < i64::from(*last) {
            let st = self.step_01e(s);
            let mut i = st.first;
            if i <= st.last {
                loop {
                    let p = self.cell_01e(i);
                    if ter.cell_has_water(p.x, p.y) {
                        let h0 = *altitude;
                        let d = h0 - ter.get_max_surface_level(p.x, p.y);
                        if d > *clearance {
                            *clearance = d;
                        }
                        break;
                    }
                    i = i.wrapping_add(1);
                    if self.step_01e(s).last < i {
                        break;
                    }
                }
            }
            s += 1;
        }
        true
    }

    /// The bridge starts at `step - 1` (regular, passes the edge-type check) and runs on from
    /// `step + 1` while each step is regular, good for a bridge, passes the edge types and has a water
    /// cell (the cell has water), see `walk_to_far_abutment`. At the first dry step (below `straight_step_count`)
    /// `adjust_bridge_span` and `find_best_bridge_type` over water with the clearance give `bridge_type`.
    /// False when a test fails or the drag ends first.
    pub fn select_bridge_start_and_end(
        &self,
        step: i32,
        first: &mut i32,
        last: &mut i32,
        bridge_type: &mut i32,
        altitude: &mut f32,
        network_type: u32,
    ) -> bool {
        let nt = network_type.cast_signed();
        *first = step.wrapping_sub(1);
        if step <= 0 {
            return false;
        }
        if self.step_01e(i64::from(*first)).kind != 0 || !self.check_bridge_step_edge_types(*first, nt) {
            return false;
        }
        *last = step.wrapping_add(1);
        if !self.walk_to_far_abutment(last, nt) {
            return false;
        }
        if *last >= self.straight_step_count() {
            return false;
        }
        let mut clearance = 0.0f32;
        self.adjust_bridge_span(first, last, &mut clearance, altitude, network_type);
        let bt = self.find_best_bridge_type(first, last, true, clearance, network_type);
        *bridge_type = bt;
        bt >= 0
    }

    /// The far side of `select_bridge_start_and_end`: from `*last`, walks on while each step is regular, good for a
    /// bridge, passes the edge types and has a water cell, and stops at the first dry step, the far abutment, which
    /// it leaves in `*last`. False when a test fails or the drag ends first: the walk must stay before the last
    /// dragged step, so a drag has to go one step past the far bank.
    ///
    /// A registered far-abutment hook ([`crate::extension_hooks::register_bridge_far_abutment_hook`]) may answer
    /// instead, from the facts of the steps ([`Self::far_abutment_by_hook`]).
    fn walk_to_far_abutment(&self, last: &mut i32, nt: i32) -> bool {
        if let Some(answer) = self.far_abutment_by_hook(*last, nt) {
            return match answer {
                Some(far) => {
                    *last = far;
                    true
                }
                None => false,
            };
        }
        let end = self.valid_step_count() - 1;
        if *last >= end {
            return false;
        }
        let ter = self.terrain();
        loop {
            let s = i64::from(*last);
            if self.step_01e(s).kind != 0
                || !self.step_good_for_bridge_01e(s)
                || !self.check_bridge_step_edge_types(*last, nt)
            {
                return false;
            }
            let s = i64::from(*last);
            let st = self.step_01e(s);
            let mut water = false;
            let mut i = st.first;
            if i <= st.last {
                loop {
                    let p = self.cell_01e(i);
                    if ter.cell_has_water(p.x, p.y) {
                        water = true;
                        break;
                    }
                    i = i.wrapping_add(1);
                    if self.step_01e(s).last < i {
                        break;
                    }
                }
            }
            if !water {
                return true;
            }
            *last = (s + 1).trunc::<i32>();
            if *last >= end {
                return false;
            }
        }
    }

    /// The registered far-abutment hook's answer for a walk from step `start` (`None` with no hook, or when it leaves
    /// the game's walk; `Some(None)` places no bridge). The hook gets the facts of the steps from `start` to the last
    /// valid one; a step index past `i32` places no bridge.
    fn far_abutment_by_hook(&self, start: i32, nt: i32) -> Option<Option<i32>> {
        use crate::extension_hooks::{
            BridgeStepFacts, FarAbutmentQuery, bridge_far_abutment, bridge_far_abutment_hooked,
        };
        if !bridge_far_abutment_hooked() {
            return None;
        }
        let ter = self.terrain();
        let steps: Vec<BridgeStepFacts> = (start.max(0)..self.valid_step_count())
            .map(|s| {
                let regular = self.step_01e(i64::from(s)).kind == 0;
                BridgeStepFacts {
                    regular,
                    good_for_bridge: regular && self.step_good_for_bridge_01e(i64::from(s)),
                    edge_types_ok: regular && self.check_bridge_step_edge_types(s, nt),
                    water: self.step_has_water(&*ter, s),
                }
            })
            .collect();
        let query =
            FarAbutmentQuery { start: start.max(0).cast_unsigned(), network_type: nt.cast_unsigned(), steps: &steps };
        bridge_far_abutment(&query).map(|answer| answer.and_then(|far| i32::try_from(far).ok()))
    }

    /// Whether a cell of step `s` has water.
    fn step_has_water(&self, ter: &dyn TerrainInterface, s: i32) -> bool {
        let st = self.step_01e(i64::from(s));
        (st.first..=st.last).any(|i| {
            let p = self.cell_01e(i);
            ter.cell_has_water(p.x, p.y)
        })
    }

    /// The running height starts at a stored base value. For each step in the range the bridge covers,
    /// the last cell's maximum surface level plus a stored offset (when the cell has water), or the
    /// bridge type's stored value, raises it.
    /// A step with no cells reuses the previous step's height. As the first step, the starting value is 0.
    pub fn select_bridge_elevation(&self, bridge: &mut Bridge) {
        let ti = self.type_info_index();
        let bt = (bridge.bridge_type as isize).cast_unsigned();
        let ov = self.bridge_altitude_override();
        bridge.altitude = ov;
        let mut i = i64::from(bridge.first_step.cast_signed());
        if i >= i64::from(bridge.last_step.cast_signed()) {
            return;
        }
        let ter = self.terrain();
        let (mut x0, mut x1) = (0.0f32, ov);
        loop {
            let st = self.step_01e(i);
            let mut c = st.first;
            if c <= st.last {
                let mut water;
                loop {
                    let p = self.cell_01e(c);
                    water = ter.cell_has_water(p.x, p.y);
                    x0 = ter.get_max_surface_level(p.x, p.y);
                    c = c.wrapping_add(1);
                    if self.step_01e(i).last < c {
                        break;
                    }
                }
                let off = with_s_network_type_info(|v| {
                    let b = &v[ti].bridge_types[bt];
                    if water { b.float_90 } else { b.total_length }
                });
                x0 += off;
                x1 = bridge.altitude;
            }
            if x0 > x1 {
                bridge.altitude = x0;
                x1 = x0;
            }
            i += 1;
            if i >= i64::from(bridge.last_step.cast_signed()) {
                return;
            }
        }
    }

    /// With `allow_bridges` set, 4 <= count <= `straight_step_count`, and bridge types for
    /// `network_type`, every step from 2 that is regular with the two before it, good for a bridge, has
    /// water in some cell (all of them are asked) and passes the edge types starts
    /// `select_bridge_start_and_end`; a span of 5+ steps not below the type's minimum (unsigned) becomes
    /// kind 1 and a water bridge (`select_bridge_elevation`, then constructed). The first failed selection
    /// stops the walk, and `count` gets the step it stopped at.
    pub fn identify_bridge_cells(&self, count: &mut i32, network_type: u32) {
        if !self.hooks().allow_bridges(self) || *count < 4 || *count > self.straight_step_count() {
            return;
        }
        if with_s_network_type_info(|v| v[network_type as usize].bridge_types.is_empty()) {
            return;
        }
        let nt = network_type.cast_signed();
        let ter = self.terrain();
        let mut step: i32 = 2;
        loop {
            let s = i64::from(step);
            if self.step_01e(s).kind == 0
                && self.step_01e(s - 1).kind == 0
                && self.step_01e(s - 2).kind == 0
                && self.step_good_for_bridge_01e(s)
            {
                let st = self.step_01e(s);
                let mut water = false;
                let mut i = st.first;
                if i <= st.last {
                    loop {
                        let p = self.cell_01e(i);
                        if ter.cell_has_water(p.x, p.y) {
                            water = true;
                        }
                        i = i.wrapping_add(1);
                        if self.step_01e(s).last < i {
                            break;
                        }
                    }
                }
                let edge = self.check_bridge_step_edge_types(step, nt);
                if water && edge {
                    let (mut start, mut end, mut bt, mut alt) = (0i32, 0i32, -1i32, 0.0f32);
                    let ok =
                        self.select_bridge_start_and_end(step, &mut start, &mut end, &mut bt, &mut alt, network_type);
                    if bt < 0 || !ok {
                        break;
                    }
                    if end - start >= 4 {
                        let ti = self.type_info_index();
                        let span = end + 1 - start;
                        let min_span = with_s_network_type_info(|v| v[ti].bridge_types[bt.wrap::<usize>()].min_length);
                        if span.cast_unsigned() >= min_span {
                            if end >= start {
                                for k in i64::from(start)..=i64::from(end) {
                                    self.set_step_kind_01e(k, 1);
                                }
                            }
                            self.bridges.borrow_mut().push(Bridge {
                                network_type,
                                first_step: start.cast_unsigned(),
                                last_step: end.cast_unsigned(),
                                bridge_type: bt,
                                altitude: 0.0,
                                reference_altitude: alt,
                                land_bridge: 0,
                                pieces: Vec::new(),
                            });
                            {
                                let mut bridges = self.bridges.borrow_mut();
                                let b = bridges.last_mut().expect("the bridge just pushed");
                                self.select_bridge_elevation(b);
                            }
                            self.construct_last_bridge_01e(bt, span);
                        }
                    }
                }
            }
            step += 1;
            if step >= *count {
                break;
            }
        }
        *count = step;
    }

    /// With `allow_bridges` set and at least 5 steps (the least of `count` and `straight_step_count`),
    /// walks steps 1.. on regular steps that pass the edge types, with the min and max of the altitude
    /// at the vertices of the step's first cell at index `drag_direction & 3`: a step whose max is below
    /// the previous min opens a dip; the dip closes at the first step back at the bank height, and
    /// `create_land_bridge` spans it when it is 3+ steps, deeper than a stored depth limit and the banks
    /// differ by at most a stored tolerance.
    pub fn identify_land_bridge_cells(&self, count: i32, network_type: u32) {
        if !self.hooks().allow_bridges(self) {
            return;
        }
        let ssc = self.straight_step_count();
        let span = if ssc < count { ssc } else { count };
        if span < 5 {
            return;
        }
        let last_idx = span - 1;
        let d = (self.drag_direction() & 3).wrap::<usize>();
        let ter = self.terrain();
        let nt = network_type.cast_signed();
        let (mut dip_low, mut dip_bank) = (0.0f32, 0.0f32);
        let mut prev_max = 0.0f32;
        let mut dip_min = f32::MAX;
        let mut dip = false;
        let mut prev_min = 0.0f32;
        let mut dip_start: i32 = i32::MAX;
        let mut step: i64 = 0;
        loop {
            let idx = step.trunc::<i32>();
            if self.step_01e(step + 1).kind == 0 {
                let step_no = idx + 1;
                if self.check_bridge_step_edge_types(step_no, nt) {
                    let p = self.cell_01e(self.step_01e(step + 1).first);
                    let vert_base =
                        (p.x.cast_signed()).wrapping_add((p.y.cast_signed()).wrapping_mul(self.vert_count_x()));
                    let vert_a = self.corner_vert_offsets_a()[d].wrapping_add(vert_base);
                    let vert_b = vert_base.wrapping_add(self.corner_vert_offsets_b()[d]);
                    let alt_a = ter.get_altitude_by_index(vert_a);
                    let alt_b = ter.get_altitude_by_index(vert_b);
                    let hi_a = if alt_a > -f32::MAX { alt_a } else { -f32::MAX };
                    let step_max = if alt_b > hi_a { alt_b } else { hi_a };
                    let lo_a = if alt_a < f32::MAX { alt_a } else { f32::MAX };
                    let step_min = if alt_b < lo_a { alt_b } else { lo_a };
                    if !dip {
                        if prev_min > step_max {
                            dip_low = step_max;
                            dip_bank = prev_max;
                            dip_start = idx;
                            dip_min = f32::MAX;
                            dip = true;
                        } else {
                            prev_max = step_max;
                            prev_min = step_min;
                        }
                    } else if !(step_max >= dip_bank) && (!(prev_max >= dip_low) || !(step_max >= dip_low)) {
                        if dip_min > step_min {
                            dip_min = step_min;
                        }
                    } else {
                        let shift = i32::from(dip_bank > step_max);
                        if shift != 0 {
                            dip_bank = dip_low;
                        }
                        let dip_idx = dip_start.wrapping_add(shift);
                        let depth = (dip_bank - step_max).abs();
                        if idx.wrapping_add(dip_start.wrapping_neg().wrapping_sub(shift)).wrapping_add(1) >= 3
                            && dip_bank - dip_min > self.params_f32_01e(0x48)
                            && self.params_f32_01e(0x4c) >= depth
                        {
                            self.create_land_bridge(dip_idx, step_no, dip_bank, network_type);
                        }
                        dip_start = dip_idx;
                        dip = false;
                    }
                } else {
                    dip = false;
                }
            } else {
                dip = false;
            }
            if step + 2 >= i64::from(last_idx) {
                return;
            }
            step += 1;
        }
    }

    /// From the step after the starting step, over regular dry steps below `straight_step_count`, the
    /// four-corner average altitude (vertices at direction `(drag_direction + 4) & 7`) nearest the start
    /// height among those below the previous step's becomes the end, until the ground is back within a
    /// stored tolerance of the start height. True for an end 3+ steps on, whose height difference is at
    /// most `tanf(slope) * steps * scale`, where slope and scale are stored values.
    pub fn find_tunnel_end(&self, t: &mut Tunnel) -> bool {
        let mut prev_alt = t.elevation0;
        let d = ((self.drag_direction().wrapping_add(4)) & 7).wrap::<usize>();
        t.last_step = -1;
        let mut step = i64::from(t.first_step) + 1;
        let mut best_diff = f32::MAX;
        if (step.trunc::<i32>()) < self.valid_step_count() - 1 {
            let ter = self.terrain();
            'walk: loop {
                let step_i = step.trunc::<i32>();
                let st = self.step_01e(step);
                if st.kind != 0 || step >= i64::from(self.straight_step_count()) {
                    break;
                }
                let mut i = st.first;
                if i <= st.last {
                    loop {
                        let p = self.cell_01e(i);
                        if ter.cell_has_water(p.x, p.y) {
                            break 'walk;
                        }
                        i = i.wrapping_add(1);
                        if self.step_01e(step).last < i {
                            break;
                        }
                    }
                }
                let st = self.step_01e(step);
                let alt = self.step_altitude_01e(&*ter, st.first, st.last, d);
                let start_alt = t.elevation0;
                if prev_alt > alt {
                    let diff = (alt - start_alt).abs();
                    if best_diff > diff {
                        t.last_step = step_i;
                        t.elevation1 = alt;
                        best_diff = diff;
                    }
                }
                let tolerance = self.placement_params.borrow().v90[0];
                if start_alt + tolerance >= alt {
                    break;
                }
                step += 1;
                if step >= i64::from(self.valid_step_count()) - 1 {
                    break;
                }
                prev_alt = alt;
            }
        }
        if t.last_step < 0 {
            return false;
        }
        let steps = t.last_step.wrapping_sub(t.first_step);
        let span_len = steps.to_f32_lossy() * self.cell_width();
        let tan_slope = framework::x86_libm::tanf(self.params_f32_01e(0x1c));
        if best_diff > tan_slope * span_len {
            return false;
        }
        steps > 2
    }

    /// With `allow_tunnels` set and 4+ steps, from the first regular step on, each step whose four-corner
    /// average (direction `drag_direction`) rises more than a stored threshold over the previous one
    /// (both regular, the one before too, below `straight_step_count`) tries `find_tunnel_end` from the
    /// previous step; a tunnel of 4+ steps is pushed onto the stored tunnel list, its ends become kind 2
    /// and the steps between kind 3.
    pub fn identify_tunnel_cells(&self, count: &mut i32) {
        let allow = self.hooks().allow_tunnels(self);
        if *count < 4 || !allow {
            return;
        }
        let d = (self.drag_direction() as isize).cast_unsigned();
        let ter = self.terrain();
        let mut idx: i32 = 1;
        loop {
            if self.step_01e(i64::from(idx) - 1).kind == 0 {
                let st = self.step_01e(i64::from(idx) - 1);
                let mut prev_alt = self.step_altitude_01e(&*ter, st.first, st.last, d);
                let mut prev_step = idx - 1;
                while idx < *count {
                    let step = i64::from(idx);
                    let regular = self.step_01e(step).kind == 0
                        && self.step_01e(i64::from(prev_step)).kind == 0
                        && !(prev_step > 0 && self.step_01e(i64::from(prev_step) - 1).kind != 0)
                        && step < i64::from(self.straight_step_count());
                    let mut alt = prev_alt;
                    if regular {
                        let st = self.step_01e(step);
                        alt = self.step_altitude_01e(&*ter, st.first, st.last, d);
                        if prev_step > 0 && alt - prev_alt > self.tunnel_rise_threshold() {
                            let mut tun =
                                Tunnel { elevation0: prev_alt, elevation1: 0.0, first_step: prev_step, last_step: 0 };
                            if self.find_tunnel_end(&mut tun) && tun.last_step - tun.first_step >= 4 {
                                self.tunnels.borrow_mut().push(tun);
                                self.set_step_kind_01e(i64::from(tun.first_step), 2);
                                self.set_step_kind_01e(i64::from(tun.last_step), 2);
                                let mut k = i64::from(tun.first_step) + 1;
                                while k < i64::from(tun.last_step) {
                                    self.set_step_kind_01e(k, 3);
                                    k += 1;
                                }
                            }
                        }
                    }
                    prev_alt = alt;
                    prev_step = idx;
                    idx += 1;
                }
                return;
            }
            let more = idx < *count;
            idx += 1;
            if !more {
                return;
            }
        }
    }

    /// For the bridges, in order, up to the first whose last step is not below the step limit,
    /// each piece's cell (`GetCellInfo` of `x + (z << 16)`) gets a flag set to 1 and goes to
    /// `InsertBridgePiece` with the bridge's type.
    /// The cell is copied from the cache and stored back. The bridge type is looked up by index,
    /// since `NetworkBridgeTypeInfo` is not Clone and lives in the sNetworkTypeInfo thread-local.
    pub fn insert_bridge_pieces(&self, mut list: Option<&mut Vec<Rc<dyn NetworkOccupantInterface>>>) {
        let n = self.bridges.borrow().len();
        for bi in 0..n {
            let (last, bt, pieces) = {
                let b = &self.bridges.borrow()[bi];
                (b.last_step.cast_signed(), b.bridge_type, b.pieces.clone())
            };
            if last >= self.valid_step_count() {
                return;
            }
            for p in &pieces {
                let id = p.x.wrapping_add(p.z << 16);
                let mut cell =
                    self.copy_cell_info(id).expect("GetCellInfo of a bridge piece (NULL in the original: crash)");
                cell.set_byte_at(0x59, 1);
                self.store_cell_info(id, cell.clone());
                self.insert_bridge_piece(p, &mut cell, bt, list.as_deref_mut());
                self.store_cell_info(id, cell);
            }
        }
    }

    /// Texture coordinates of a cable quad's four corners.
    pub const BRIDGE_CABLE_TEXCOORDS: [[f32; 2]; 4] = [[0.0, 1.0], [0.0, 0.0], [1.0, 0.0], [1.0, 1.0]];
    pub const BRIDGE_CABLE_TRI_INDICES: [[u32; 3]; 4] = [[0, 1, 2], [0, 2, 3], [0, 2, 1], [0, 3, 2]];

    /// Inserts a bridge piece. A bridge occupant (`CreateNetworkOccupant`, clsid 0x49cc1bcd) gets the piece's exemplar at an offset of the piece's height minus `position.y` (`SetExemplarForOccupant`), plus `SetQuadDraw`. Flags: clear 0x2000000 and 0x4000000, set 0x8000000 and 0x4000 (0x4000 cleared when it has `0x1000_0000`).
    /// If the exemplar's 0xabe1b5a3 (Bridge Obstruction) is absent or false (only its presence is tested, not its value), the passage ceiling is set to the lowest cell height minus the type's clearance.
    /// With a column (offset >= 0) whose top (`position.y` minus that offset) is not below the lowest terrain corner, `AddSupportColumnToOccupant` runs from the top to that corner over the type's outline (a different one for a tower piece), turned by the piece's rotation. When the water (`GetWaterLevel` at the position) is above the bottom, the column stops 0.01 under it, and if the top is above the water a second column runs from the top to there.
    /// Then follow `AddSuspendedBridgeStructures` when present, and the cable quads (four `AddPart` each, with the cable's flags). When building: ClearNetworkOccsFromCell(x, z). Then SetImmovable(true), `InsertOccupant` into the cell (with a tile grid), and the push to `list`.
    pub fn insert_bridge_piece(
        &self,
        piece: &BridgePiece,
        cell: &mut NetworkCellInfo,
        bridge_type: i32,
        list: Option<&mut Vec<Rc<dyn NetworkOccupantInterface>>>,
    ) {
        let hooks = self.hooks();
        let ti = self.type_info_index();
        let (outline_d0, outline_e8, ceiling_gap) = with_s_network_type_info(|v| {
            let b = &v[ti].bridge_types[(bridge_type as isize).cast_unsigned()];
            (b.floats_d0.clone(), b.floats_e8.clone(), b.floats_120[6])
        });
        let mut out: Option<Rc<dyn NetworkOccupantInterface>> = None;
        let mut corners = [[0f32; 3]; 4];
        hooks.create_network_occupant(self, cell, &mut out, &mut corners, CLSID_NETWORK_BRIDGE_OCCUPANT);
        let occ = out.expect("CreateNetworkOccupant gave no occupant (the original calls through the null)");
        let as_occ = || occ.as_occupant().expect("AsOccupant null (the original calls through it)");
        let mut pos = [0f32; 3];
        as_occ().get_position(&mut pos);
        // The offset is three floats; the fourth slot of the original's stack array is the
        // position's x (SetExemplarForOccupant reads three).
        let offset = [0.0, piece.deck_altitude - pos[1], 0.0, pos[0]];
        hooks.set_exemplar_for_occupant(self, &occ, piece.model_id, &offset, piece.rotation, 0);
        occ.set_quad_draw(piece.model_id, piece.rotation);
        occ.clear_network_flag(0x0200_0000);
        occ.clear_network_flag(0x0400_0000);
        occ.set_network_flag(0x0800_0000);
        if occ.get_network_flag() & 0x1000_0000 == 0 {
            occ.set_network_flag(0x4000);
        } else {
            occ.clear_network_flag(0x4000);
        }
        if let Some(ex) = self.get_occupant_exemplar(piece.model_id, 0) {
            let holder = ex.as_isc_property_holder().expect("AsISCPropertyHolder null (the original calls through it)");
            // A piece whose exemplar has the 'Bridge Obstruction' property gets no passage ceiling, whatever its value.
            let asked =
                framework::extension::decide::has_subscriber(framework::extension::decide::Site::BridgeObstruction);
            let has_property = holder.get_property(0xabe1_b5a3).is_some();
            let mut value = false;
            if asked {
                crate::network_tool_placement::get_property_value_bool(&*holder, 0xabe1_b5a3, &mut value);
            }
            let obstruction = bridge_piece_obstructs(has_property, value);
            if !obstruction {
                let mut low = cell.height(0);
                for k in 1..4 {
                    if low > cell.height(k) {
                        low = cell.height(k);
                    }
                }
                occ.set_passage_ceiling(low - ceiling_gap);
            }
        }
        if piece.column_height >= 0.0 {
            let mut p = [0f32; 3];
            as_occ().get_position(&mut p);
            let top = p[1] - piece.column_height;
            let ter = self.terrain();
            // `f32::MAX` start value; as with `minss`, a NaN keeps the running value.
            let mut low = f32::MAX;
            for k in 0..4 {
                let a = ter.get_altitude_by_index(cell.vertex(k));
                low = if a < low { a } else { low };
            }
            if top >= low {
                let outline = if piece.kind == 1 { &outline_e8 } else { &outline_d0 };
                let r = piece.rotation as usize * 8;
                let mut t = [[0f32; 3]; 4];
                let mut b = [[0f32; 3]; 4];
                for i in 0..4 {
                    let x = outline[r + 2 * i] + p[0];
                    let z = outline[r + 2 * i + 1] + p[2];
                    t[i] = [x, top, z];
                    b[i] = [x, low, z];
                }
                let water = ter.get_water_level_xz(p[0], p[2]);
                // The four-corner average uses `0.25f`.
                if water > (((b[0][1] + b[1][1]) + b[2][1]) + b[3][1]) * 0.25 {
                    // `-0.01`, as a double.
                    let lim = ((f64::from(water)) + -0.01).to_f32_lossy();
                    let mut m = b;
                    for i in 0..4 {
                        m[i][1] = if t[i][1] > lim { lim } else { t[i][1] };
                    }
                    if (((t[0][1] + t[1][1]) + t[2][1]) + t[3][1]) * 0.25 > water {
                        Self::add_support_column_to_occupant(&*occ, &t, &m, false);
                    }
                    Self::add_support_column_to_occupant(&*occ, &m, &b, false);
                } else {
                    Self::add_support_column_to_occupant(&*occ, &t, &b, false);
                }
            }
        }
        if piece.suspension_flags != 0 {
            self.add_suspended_bridge_structures(&*occ, piece, cell, bridge_type);
        }
        for c in &piece.cables {
            let q = [
                [c.start[0], c.start[1] + c.sag, c.start[2]],
                [c.start[0], c.start[1] - c.sag, c.start[2]],
                [c.end[0], c.end[1] - c.sag, c.end[2]],
                [c.end[0], c.end[1] + c.sag, c.end[2]],
            ];
            for tri in &Self::BRIDGE_CABLE_TRI_INDICES {
                occ.add_part(&q, &Self::BRIDGE_CABLE_TEXCOORDS, tri, c.flags);
            }
        }
        if self.building() != 0 {
            let filter = self.occupant_filter.borrow().clone();
            hooks.clear_network_occs_from_cell(self, piece.x, piece.z, filter.as_ref());
        }
        occ.set_immovable(true);
        let om = self.occupant_manager.borrow().clone();
        if let Some(om) = om {
            let r = om.insert_occupant(occ.as_occupant().as_ref(), self.insert_occupant_arg());
            cell.set_byte_at(0x5c, u8::from(r));
        }
        if let Some(list) = list {
            // The AddRef (on AsOccupant) is the clone the list keeps.
            list.push(occ.clone());
        }
    }

    /// Nothing happens without the cell's flag. The cell's corners go in the order `[0, 1, 2, 3]`
    /// (side 1: the flag & 3 equals 1) or `[1, 2, 3, 0]`. Two passes run over the corner pairs
    /// (0, 1 | 3) and (2, 3 | 1). The first pass is skipped when `flag & 0x10` is set,
    /// the second when `flag & 8` is set. In each pass, the two corners, in metres (vertex lookup times
    /// a scale), are moved by the type's shift value towards the third corner, and
    /// `AddSuspendedTileStructures` runs between them. Its length is the type's length, or the longer
    /// side when that is 0. Its bases are `base + 0x14` plus the type's base value; its heights are the
    /// cable height times the height value; its parts come from the type's two part fields.
    /// A pylon (`flag & 4`) splits the quad at its middle into two calls, whose middle height is the
    /// height value itself (uv u 0.5).
    pub fn add_suspended_bridge_structures(
        &self,
        occ: &dyn NetworkOccupantInterface,
        piece: &BridgePiece,
        cell: &NetworkCellInfo,
        bridge_type: i32,
    ) {
        let flags = piece.suspension_flags;
        if flags == 0 {
            return;
        }
        let ti = self.type_info_index();
        let (len_fixed, base_add, inset, part0, part1) = with_s_network_type_info(|v| {
            let b = &v[ti].bridge_types[(bridge_type as isize).cast_unsigned()];
            (b.floats_120[0], b.floats_120[1], b.floats_120[2], b.values_110[2], b.values_110[3])
        });
        let one = usize::from((flags & 3) == 1);
        let order = [1 - one, 2 - one, 3 - one, 3 * one];
        let n = self.vert_count_x().cast_unsigned();
        let w = self.cell_width();
        let metres = |k: usize| {
            let v = cell.vertex(k).cast_unsigned();
            ((v % n).to_f32_lossy() * w, (v / n).to_f32_lossy() * w)
        };
        // `1.0f` and `-1.0f`: the step towards the third corner, 0 when on it.
        let towards = |a: f32, c: f32| {
            if c == a {
                0.0f32
            } else if a < c {
                1.0
            } else {
                -1.0
            }
        };
        let longer = |ax: f32, az: f32, bx: f32, bz: f32| {
            let (dx, dz) = ((ax - bx).abs(), (az - bz).abs());
            if dz > dx { dz } else { dx }
        };
        // The y of the quad and the v of uv 2 / 3 are written by AddSuspendedTileStructures; the
        // original leaves them uninitialised on its stack.
        let mut quad = [[0f32; 3]; 4];
        let mut uv = [[0f32; 2]; 4];
        for pass in 0..2 {
            if (pass == 0 && flags & 0x10 != 0) || (pass == 1 && flags & 8 != 0) {
                continue;
            }
            let (first_corner, second_corner, third_corner) =
                if pass == 0 { (order[0], order[1], order[3]) } else { (order[2], order[3], order[1]) };
            let (ax, az) = metres(first_corner);
            let (bx, bz) = metres(second_corner);
            let (cx, cz) = metres(third_corner);
            let dx = towards(ax, cx) * inset;
            let dz = inset * towards(az, cz);
            let (ax, az, bx, bz) = (ax + dx, az + dz, bx + dx, bz + dz);
            let len = if len_fixed == 0.0 { longer(ax, az, bx, bz) } else { len_fixed };
            let base0 = piece.corner_heights[first_corner] + base_add;
            let base1 = base_add + piece.corner_heights[second_corner];
            let set = |q: &mut [[f32; 3]; 4], a: (f32, f32), b: (f32, f32)| {
                for (i, p) in [a, b, a, b].iter().enumerate() {
                    q[i][0] = p.0;
                    q[i][2] = p.1;
                }
            };
            if flags & 4 == 0 {
                set(&mut quad, (ax, az), (bx, bz));
                // uv 0 = (0, 0), uv 1 = (1, 0); then uv 2.u = 0, uv 3.u = 1.
                uv[0] = [0.0, 0.0];
                uv[1] = [1.0, 0.0];
                uv[2][0] = 0.0;
                uv[3][0] = 1.0;
                let h0 = piece.cable[first_corner] * piece.suspension_height_factor;
                let h1 = piece.suspension_height_factor * piece.cable[second_corner];
                add_suspended_tile_structures(occ, &mut quad, &mut uv, len, base0, h0, base1, h1, part0, part1);
            } else {
                // uv 0 = (0, 0), uv 1 = (0.5, 0); then uv 2.u = 0, uv 3.u = 0.5.
                uv[0] = [0.0, 0.0];
                uv[1] = [0.5, 0.0];
                uv[2][0] = 0.0;
                uv[3][0] = 0.5;
                // `0.5f`.
                let (mx, mz) = ((ax + bx) * 0.5, (az + bz) * 0.5);
                set(&mut quad, (ax, az), (mx, mz));
                let h0 = piece.cable[first_corner] * piece.suspension_height_factor;
                let mid = (base0 + base1) * 0.5;
                add_suspended_tile_structures(
                    occ,
                    &mut quad,
                    &mut uv,
                    len,
                    base0,
                    h0,
                    mid,
                    piece.suspension_height_factor,
                    part0,
                    part1,
                );
                set(&mut quad, (mx, mz), (bx, bz));
                let h1 = piece.cable[second_corner] * piece.suspension_height_factor;
                add_suspended_tile_structures(
                    occ,
                    &mut quad,
                    &mut uv,
                    len,
                    mid,
                    piece.suspension_height_factor,
                    base1,
                    h1,
                    part0,
                    part1,
                );
            }
        }
    }
}

/// Potential intersection, stored in a list: the origin cell of a highway intersection closed by
/// `IdentifyHighwayIntersections`, and the network type it pushed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PotentialIntersection {
    pub x: i32,
    pub z: i32,
    pub network_type: u32,
}

/// `kOneWayTypeForEdge` (`[2][8]` bytes): the one-way bits of an edge by the edge's parity and the drag direction (0..7).
pub const K_ONE_WAY_TYPE_FOR_EDGE: [[u8; 8]; 2] = [[2, 2, 0, 1, 1, 1, 0, 2], [0, 2, 2, 2, 0, 1, 1, 1]];

/// The names `PlaceNetwork` passes to `DebugDumpEdgeTypes` (short `std::strings` built in place).
const DUMP_INITIAL: &str = "ET: Initial";
const DUMP_POST_SOLVE: &str = "ET: Post-solve";
const DUMP_FINAL: &str = "ET: Final";

/// `RecomputeEdgesFromAllTypes()` on the cache cell: the combined edge field is the OR of the
/// 13 per-type neighborhoods.
fn recompute_edges_01f(c: &mut NetworkCellInfo) {
    let mut r = 0u32;
    for n in &c.neighborhoods {
        r |= n.0.cast_unsigned();
    }
    c.neighborhood_54 = TileNeighborhoodCompact(r.cast_signed());
}

/// Counts the edges of a compact neighborhood whose low three bits are set, the same way `ResolveOneWayConflicts` does: `((nb & 0x07070707) + 0x07070707 & 0x08080808) * 0x01010101 >> 27`.
fn connected_edge_count_01f(nb: u32) -> u32 {
    ((nb & 0x0707_0707).wrapping_add(0x0707_0707) & 0x0808_0808).wrapping_mul(0x0101_0101) >> 27
}

impl NetworkTool {
    /// For every cell of the valid steps (re-read per step), a neighborhood built from scratch: on the
    /// straight steps the edge `first direction / 2` toward the next step (the first direction before
    /// the last straight step, the second direction after; not on the last valid step of the entry's
    /// step limit) and the opposite edge `(e + 2) % 4` from the previous one (first direction; not on
    /// step 0); past them, every edge whose neighbour cell has its flag set (second direction). For the
    /// one-way road (type 10) the edge's two bits of the flag come from kOneWayTypeForEdge[edge & 1]
    /// [first direction] (the second direction off the straight part).
    /// Then the type's neighborhood gets `ResetEdgeMinorTypes`, Merge and `RecomputeEdgesFromAllTypes`.
    /// The cell is not null-checked, so a missing cell panics. First/last of a step compare unsigned.
    pub fn assign_edge_major_types(&self, network_type: u32) {
        let ty = network_type as usize;
        let fe0 = self.drag_direction();
        let fe4 = self.drag_direction_after_straight();
        let valid0 = i64::from(self.valid_step_count());
        let straight0 = i64::from(self.straight_step_count());
        let mut step = 0i32;
        while step < self.valid_step_count() {
            let s = i64::from(step);
            let e_in = fe0 / 2;
            let e_out = (e_in + 2) % 4;
            let (sh_in, sh_out) = (e_in << 1, e_out << 1);
            let mask_in = (3i32 << sh_in) ^ 0xff;
            let mask_out = (3i32 << sh_out) ^ 0xff;
            let dir_next = if s < straight0 - 1 { fe0 } else { fe4 };
            let mut i = self.dragged_steps.borrow()[step.wrap::<usize>()].first;
            if i <= self.dragged_steps.borrow()[step.wrap::<usize>()].last {
                loop {
                    let c = self.dragged_cells.borrow()[i as usize];
                    let (x, z) = (c.x, c.y);
                    let id = (z << 16).wrapping_add(x);
                    let mut f58 = self
                        .get_cell_info(id, |c| i32::from(c.byte_58))
                        .expect("AssignEdgeMajorTypes: GetCellInfo null (the original crashes)");
                    let mut l56 = TileNeighborhoodCompact(0);
                    if s < i64::from(self.straight_step_count()) {
                        if s < valid0 - 1 {
                            l56.set_edge_connection_direction(e_in, dir_next.trunc::<u8>());
                            if network_type == 10 {
                                let t =
                                    i32::from(K_ONE_WAY_TYPE_FOR_EDGE[(e_in & 1).wrap::<usize>()][fe0.wrap::<usize>()]);
                                f58 = i32::from(((t << sh_in).wrapping_add(f58 & mask_in)).trunc::<u8>());
                            }
                        }
                        if step != 0 {
                            l56.set_edge_connection_direction(e_out, fe0.trunc::<u8>());
                            if network_type == 10 {
                                let t = i32::from(
                                    K_ONE_WAY_TYPE_FOR_EDGE[(e_out & 1).wrap::<usize>()][fe0.wrap::<usize>()],
                                );
                                f58 = i32::from(((t << sh_out).wrapping_add(f58 & mask_out)).trunc::<u8>());
                            }
                        }
                    } else {
                        for e in 0..4usize {
                            let nx = (K_NEXT_X_EDGE[e].cast_unsigned()).wrapping_add(x);
                            let nz = (K_NEXT_Z_EDGE[e].cast_unsigned()).wrapping_add(z);
                            if self.get_cell_info((nz << 16).wrapping_add(nx), |n| n.byte18() != 0).unwrap_or(false) {
                                l56.set_edge_connection_direction(e.trunc::<i32>(), fe4.trunc::<u8>());
                                if network_type == 10 {
                                    let sh = 2 * e.trunc::<i32>();
                                    let t = i32::from(K_ONE_WAY_TYPE_FOR_EDGE[e & 1][fe4.wrap::<usize>()]);
                                    f58 = i32::from(((t << sh).wrapping_add(!(3i32 << sh) & f58)).trunc::<u8>());
                                }
                            }
                        }
                    }
                    self.get_cell_info(id, |c| {
                        c.byte_58 = f58.trunc::<u8>();
                        let nb = &mut c.neighborhoods[ty];
                        nb.reset_edge_minor_types();
                        nb.merge(&l56);
                        recompute_edges_01f(c);
                    });
                    i = i.wrapping_add(1);
                    if i > self.dragged_steps.borrow()[step.wrap::<usize>()].last {
                        break;
                    }
                }
            }
            step += 1;
        }
    }

    /// Only runs when the first value of `type_info_grouping` for this type is at least 2 (unsigned).
    /// Edge `s` is a byte of the type info, and `e` is 2 when `s` is 0, else 3. For the steps below the
    /// smaller of the two step limits, every cell with a cell info gets
    /// SetEdgeCondition(e, (byte e & 0xf8) | 4) when it is not the step's last cell and
    /// SetEdgeCondition(s, ...) when it is not the first, then `RecomputeEdgesFromAllTypes`.
    /// Cell indices compare unsigned.
    pub fn add_grouping_info(&self, network_type: u32) {
        let ty = network_type as usize;
        if type_info_grouping(network_type).0 < 2 {
            return;
        }
        let e_start = i32::from(self.drag_start_edge());
        let e_end = if (e_start.cast_unsigned()) < 1 { 2 } else { 3 };
        let n = self.valid_step_count().min(self.straight_step_count());
        for step in 0..n {
            let mut i = self.dragged_steps.borrow()[step.wrap::<usize>()].first;
            if i <= self.dragged_steps.borrow()[step.wrap::<usize>()].last {
                loop {
                    let c = self.dragged_cells.borrow()[i as usize];
                    let id = c.x.wrapping_add(c.y << 16);
                    self.get_cell_info(id, |cell| {
                        let st = self.dragged_steps.borrow()[step.wrap::<usize>()];
                        let nb = &mut cell.neighborhoods[ty];
                        if st.last > i {
                            let b = ((nb.0 >> (e_end * 8)).trunc::<u8>() & 0xf8) | 4;
                            nb.set_edge_condition(e_end, b);
                        }
                        if st.first < i {
                            let b = ((nb.0 >> (e_start * 8)).trunc::<u8>() & 0xf8) | 4;
                            nb.set_edge_condition(e_start, b);
                        }
                        recompute_edges_01f(cell);
                    });
                    i = i.wrapping_add(1);
                    if self.dragged_steps.borrow()[step.wrap::<usize>()].last < i {
                        break;
                    }
                }
            }
        }
    }

    /// Applies each entry of the additional-draw list that lies inside the city. Each entry gets its cell info, or a placeholder cell info of its type when none exists.
    /// Sets the cell's type flag, resets the type's neighbourhood edge minor types, and merges in the entry's type value.
    /// Forces the entry's 0x04 bits into their bytes with `nb = (nb & !((b >> 2) * 255)) + b`, then recomputes edges from all types.
    /// When the entry's 0x11 flag is set, the cell's field becomes `(field & !flag) + addend`.
    pub fn do_additional_draws(&self) {
        let n = self.reserved_tile_checks.borrow().len();
        for k in 0..n {
            let e = self.reserved_tile_checks.borrow()[k];
            if !(self.cell_count_x() > e.x.cast_unsigned() && self.cell_count_z() > e.z.cast_unsigned()) {
                continue;
            }
            let id = (e.x.cast_unsigned()).wrapping_add((e.z.cast_unsigned()) << 16);
            if self.get_cell_info(id, |_| ()).is_none() {
                // The original's pointer is never null (CreateCell); the cell is in the cache now.
                self.create_placeholder_cell_info(e.x.cast_unsigned(), e.z.cast_unsigned(), e.network_type);
            }
            let ty = e.network_type as usize;
            self.get_cell_info(id, |c| {
                c.words_00[2] |= K_FLAG_FOR_NETWORK_TYPE[ty];
                let nb = &mut c.neighborhoods[ty];
                nb.reset_edge_minor_types();
                nb.merge(&TileNeighborhoodCompact(e.edges.cast_signed()));
                let b = e.edges & 0x0404_0404;
                if b != 0 {
                    nb.0 = ((!((b >> 2).wrapping_mul(255)) & nb.0.cast_unsigned()).wrapping_add(b)).cast_signed();
                }
                recompute_edges_01f(c);
                if e.one_way_mask != 0 {
                    c.byte_58 = (c.byte_58 & !e.one_way_mask).wrapping_add(e.one_way_value);
                }
            });
        }
    }

    /// Looks up the intersection's rule in the rule table, using a default rule when none exists.
    /// Sets the flag on every footprint cell around the origin that has a cell info. The cell id is `(x + dx) + ((z + dz) << 16)` in 32 bits.
    pub fn mark_intersection(&self, it: &Intersection, mark_value: bool) {
        let fp = with_s_intersection_rules(|m| {
            m.get_or_insert_with(it.rule, crate::network_intersections::IntRule::default).footprint.clone()
        });
        for p in fp {
            let x = (it.x.cast_unsigned()).wrapping_add(p.x.cast_unsigned());
            let z = (it.z.cast_unsigned()).wrapping_add(p.y.cast_unsigned());
            self.get_cell_info(x.wrapping_add(z << 16), |c| c.set_byte_at(0x5a, u8::from(mark_value)));
        }
    }

    /// Marks the highway intersection pieces in order with `flag`, stopping at the first whose step index is not below the valid step count (signed comparison).
    pub fn mark_highway_intersection_pieces(&self, mark_value: bool) {
        let n = self.intersections.borrow().len();
        for k in 0..n {
            let it = self.intersections.borrow()[k].clone();
            if it.step >= self.valid_step_count() {
                return;
            }
            self.mark_intersection(&it, mark_value);
        }
    }

    /// Fills in the step and the rule's two values (looked up in the rule table), appends the intersection to the end of the intersection list with an empty vector, and appends a potential intersection (x, z, `network_type`) to the end of the potential list.
    /// The field that is uninitialized in the source is not kept.
    fn push_intersection_01f(&self, cur: &mut Intersection, network_type: u32) {
        let f20 = with_s_intersection_rules(|m| {
            m.get_or_insert_with(cur.rule, crate::network_intersections::IntRule::default).point_20
        });
        cur.step_plus_rule_offset = cur.first_step.wrapping_add(f20.x);
        cur.step = cur.first_step.wrapping_add(f20.y);
        self.intersections.borrow_mut().push(cur.clone());
        self.potential_intersections.borrow_mut().push(PotentialIntersection { x: cur.x, z: cur.z, network_type });
    }

    /// Clears the intersection list, then for the first `count` steps checks every cell that has a cell info and an occupant. Each such cell has its edge types computed, with the result unused.
    /// Rules are tried in table order. A rule matches when it is enabled, its mask intersects the cell's types, the cell lies within the city bounds, and its test at (x, z) returns 0.
    /// The first match, while none is pending, is recorded as (rule, x, z, step) and marked. A step without a match closes the pending one by pushing it with `type`.
    /// After the last step, a still-pending intersection is pushed with type 4, not `type`. Returns `count`, which is never lowered.
    pub fn identify_highway_intersections(&self, count: i32, network_type: u32) -> i32 {
        let hooks = self.hooks();
        self.intersections.borrow_mut().clear();
        if count > 0 {
            let mut pending = false;
            let mut cur = Intersection::default();
            for step in 0..count {
                let mut found = false;
                let mut i = self.dragged_steps.borrow()[step.wrap::<usize>()].first;
                if i <= self.dragged_steps.borrow()[step.wrap::<usize>()].last {
                    loop {
                        let c = self.dragged_cells.borrow()[i as usize];
                        let (x, z) = (c.x.cast_signed(), c.y.cast_signed());
                        let id = (c.y << 16).wrapping_add(c.x);
                        if let Some((Some(occ), ())) = self.get_cell_info(id, |c| (c.occupant.clone(), ())) {
                            let _ = occ.get_edge_types_flag(NetworkManager_eNetworkType(network_type));
                            let keys: Vec<u32> = with_s_intersection_rules(|m| m.iter().map(|(k, _)| *k).collect());
                            for key in keys {
                                let flags = self.get_cell_info(id, |c| c.words_00[2]).unwrap_or(0);
                                let (w, h) = (self.cell_count_x(), self.cell_count_z());
                                let inside = with_s_intersection_rules(|m| {
                                    let r = m.get_or_insert_with(key, crate::network_intersections::IntRule::default);
                                    r.has_one_way_direction != 0
                                        && (r.network_flags & flags) != 0
                                        && r.is_within_bounds(x, z, w, h)
                                });
                                if inside && hooks.int_rule_test(self, key, x, z) == 0 {
                                    if !pending {
                                        cur.rule = key;
                                        cur.x = x;
                                        cur.z = z;
                                        cur.first_step = step;
                                        self.mark_intersection(&cur, true);
                                        pending = true;
                                    }
                                    found = true;
                                }
                            }
                        }
                        i = i.wrapping_add(1);
                        if i > self.dragged_steps.borrow()[step.wrap::<usize>()].last {
                            break;
                        }
                    }
                }
                if !found && pending {
                    self.push_intersection_01f(&mut cur, network_type);
                    pending = false;
                }
            }
            if pending {
                self.push_intersection_01f(&mut cur, 4);
            }
        }
        count
    }

    /// Two passes over the one-way bits, which are stored two per edge.
    /// Pass one builds a front of (x, z, entry edge = -1) from the cells of the first and last dragged steps. Each front cell's cache entry is fetched without a null check. Its pending marker is set to 1, and when its flag was 0 it becomes 1 and its id is recorded in the id set.
    /// A cell with one or two connected edges of `type` looks for a tunnel's other end, if it has one. The edge toward that end is the first of the -x, -z, +x or +z directions that points at it.
    /// For each edge with one-way bits, takes the neighbour (or the other tunnel end) inside the city whose cell info has its flag at 0. If the front cell's marker is 0, that neighbour is the exit. Otherwise it is the exit unless the edge is the entry or no entry exists yet, in which case the edge becomes the entry.
    /// When both exit and entry are set, the exit takes the entry's bits, flipped when exit equals entry ^ 1. If the bits changed, the neighbour's opposite edge is updated too, and the neighbour joins the next front with that edge.
    /// Pass two walks a copy of the id set in its iteration order. For each cell (fetched without a null check) and each edge with bits, the target edge `(type bits + e) & 3` gets `bits` or `bits ^ 3`.
    /// A second, different claim on a target clears the cell's bits there, using the value read for this edge, and clears the neighbour's opposite bits. When the neighbour's flag was 0 it becomes 1, and the current cell's id (not the neighbour's) goes into the next set.
    /// That next set is added to the id set, swapped in, and cleared.
    pub fn resolve_one_way_conflicts(&self, network_type: u32) {
        let ty = network_type as usize;
        let mut cur: Vec<(u32, u32, i32)> = Vec::new();
        let total = self.total_step_count();
        let mut step = 0i32;
        loop {
            let mut i = self.dragged_steps.borrow()[step.wrap::<usize>()].first;
            if i <= self.dragged_steps.borrow()[step.wrap::<usize>()].last {
                loop {
                    let c = self.dragged_cells.borrow()[i as usize];
                    cur.push((c.x, c.y, -1));
                    i = i.wrapping_add(1);
                    if self.dragged_steps.borrow()[step.wrap::<usize>()].last < i {
                        break;
                    }
                }
            }
            let last = total - 1;
            if step == last {
                break;
            }
            step = last;
        }
        let mut next: Vec<(u32, u32, i32)> = Vec::new();
        while !cur.is_empty() {
            for &(x, z, entry) in &cur {
                let id = (z << 16).wrapping_add(x);
                let (newly, nb, occ, f58) = {
                    let mut wc = self.world_cache.borrow_mut();
                    let c = wc.get_cell(id).expect("ResolveOneWayConflicts: GetCell null (the original crashes)");
                    c.words_18[0] = (c.words_18[0] & !0xff) | 1;
                    let newly = c.byte_at(0x5f) == 0;
                    if newly {
                        c.set_byte_at(0x5f, 1);
                    }
                    (newly, c.neighborhoods[ty].0.cast_unsigned(), c.occupant.clone(), i32::from(c.byte_58))
                };
                if newly {
                    self.cells_to_solve.borrow_mut().insert(id);
                }
                if connected_edge_count_01f(nb).wrapping_sub(1) > 1 {
                    continue;
                }
                let (mut tunnel_edge, mut ox, mut oz) = (-1i32, 0i32, 0i32);
                if let Some(occ) = occ
                    && occ.has_network_flag(0x80000)
                {
                    let tunnel = occ.as_tunnel_occupant();
                    if let Some(tunnel) = tunnel {
                        let other =
                            tunnel.get_other_end_occupant().expect("GetOtherEndOccupant null: the original crashes");
                        let (mut a, mut b) = (0u32, 0u32);
                        other.get_occupied_cell(&mut a, &mut b);
                        ox = a.cast_signed();
                        oz = b.cast_signed();
                        tunnel_edge = if ox < x.cast_signed() {
                            0
                        } else if oz < z.cast_signed() {
                            1
                        } else if ox > x.cast_signed() {
                            2
                        } else if oz > z.cast_signed() {
                            3
                        } else {
                            -1
                        };
                    }
                }
                let mut entry_edge = entry;
                let mut exit_edge = -1i32;
                let mut exit_cell: Option<u32> = None;
                for e in 0..4i32 {
                    if f58 & (3 << (2 * e)) == 0 {
                        continue;
                    }
                    let (nx, nz) = if tunnel_edge == e {
                        (ox, oz)
                    } else {
                        (
                            (x.cast_signed()).wrapping_add(K_NEXT_X_EDGE[e.wrap::<usize>()]),
                            (z.cast_signed()).wrapping_add(K_NEXT_Z_EDGE[e.wrap::<usize>()]),
                        )
                    };
                    if !(self.cell_count_x() > nx.cast_unsigned() && self.cell_count_z() > nz.cast_unsigned()) {
                        continue;
                    }
                    let nid = ((nz.cast_unsigned()) << 16).wrapping_add(nx.cast_unsigned());
                    let Some((b5a, b18)) = self.get_cell_info(nid, |c| (c.byte_at(0x5a), c.byte18())) else {
                        continue;
                    };
                    if b5a != 0 {
                        continue;
                    }
                    if b18 == 0 || !(e == entry_edge || entry_edge < 0) {
                        exit_cell = Some(nid);
                        exit_edge = e;
                    } else {
                        entry_edge = e;
                    }
                }
                if (entry_edge | exit_edge) < 0 {
                    continue;
                }
                let mut want = (f58 >> (2 * entry_edge)) & 3;
                let have = (f58 >> (2 * exit_edge)) & 3;
                if exit_edge == (entry_edge ^ 1) {
                    want ^= 3;
                }
                if have == want {
                    continue;
                }
                let sh = 2 * exit_edge;
                self.get_cell_info(id, |c| c.byte_58 = ((f58 & !(3 << sh)).wrapping_add(want << sh)).trunc::<u8>());
                if let Some(nid) = exit_cell {
                    let opp = (exit_edge + 2) & 3;
                    let osh = 2 * opp;
                    let (nx, nz) = self
                        .get_cell_info(nid, |c| {
                            c.byte_58 =
                                (((i32::from(c.byte_58)) & !(3 << osh)).wrapping_add(want << osh)).trunc::<u8>();
                            (c.x(), c.z())
                        })
                        .expect("cell info found above");
                    next.push((nx, nz, opp));
                }
            }
            std::mem::swap(&mut cur, &mut next);
            next.clear();
        }

        let mut set_a: UnorderedSet<u32> = UnorderedSet::new();
        {
            let src = self.cells_to_solve.borrow();
            set_a.rehash(src.bucket_count());
            for v in src.iter() {
                set_a.insert(*v);
            }
        }
        let mut set_b: UnorderedSet<u32> = UnorderedSet::new();
        while !set_a.is_empty() {
            let ids: Vec<u32> = set_a.iter().copied().collect();
            for id in ids {
                let mut claimed = [0i32; 4];
                for e in 0..4i32 {
                    let (nbw, f58) = self
                        .get_cell_info(id, |c| (c.neighborhoods[ty].0, i32::from(c.byte_58)))
                        .expect("ResolveOneWayConflicts: GetCellInfo null (the original crashes)");
                    let bits = f58 >> (2 * e);
                    if bits.trailing_zeros() >= 2 {
                        continue;
                    }
                    let t = ((nbw >> (e * 8)) & 7) + e;
                    let target = (t & 3).wrap::<usize>();
                    let b = bits & 3;
                    let v = if (t ^ e) & 2 != 0 { b } else { b ^ 3 };
                    if claimed[target] != 0 && claimed[target] != v {
                        self.get_cell_info(id, |c| {
                            c.byte_58 = (!(3i32 << (2 * target.trunc::<i32>())) & f58).trunc::<u8>();
                        });
                        let nx = (K_NEXT_X_EDGE[target].cast_unsigned()).wrapping_add(id & 0xffff);
                        if self.cell_count_x() > nx {
                            let nz = (K_NEXT_Z_EDGE[target].cast_unsigned()).wrapping_add(id >> 16);
                            if self.cell_count_z() > nz {
                                let osh = ((t << 1) + 4) & 6;
                                let newly = self.get_cell_info((nz << 16).wrapping_add(nx), |n| {
                                    n.byte_58 &= !(3u8 << osh);
                                    let newly = n.byte_at(0x5f) == 0;
                                    if newly {
                                        n.set_byte_at(0x5f, 1);
                                    }
                                    newly
                                });
                                if newly == Some(true) {
                                    set_b.insert(id);
                                }
                            }
                        }
                    }
                    claimed[target] = v;
                }
            }
            for v in set_b.iter() {
                self.cells_to_solve.borrow_mut().insert(*v);
            }
            std::mem::swap(&mut set_a, &mut set_b);
            set_b.clear();
        }
    }

    /// Returns true at once when there is no dragged step or when the network-specific placement hook says so.
    /// Otherwise sets `build` and clears two further lists.
    /// Each attempt pushes the cache, clears bridges, tunnels and intersections, and sets the valid step
    /// count to the dragged step count. It then runs the identification steps: starting conditions,
    /// tunnel cells, reserved tiles, occupant highlights, bridge cells and good terrain.
    /// Each failure records its code (0xf0000001, 4, 2, 2, 3, 1) and sets the valid step count to 0.
    /// Land-bridge cells are identified when the land-bridge option is set.
    /// With steps left, the attempt clears the cell-info set, the pending set, the solved ids
    /// and the placement list. It then creates the cell infos for the current placement tiles,
    /// assigns edge major types, adds grouping info when the type's grouping value is 2 or more,
    /// does additional draws, identifies highway intersections, builds the set of cells to solve,
    /// and resolves one-way conflicts for type 10.
    /// It then marks neighbour connections, solves the network for this type, and smoothens the network
    /// for each pass: pass 0 without bridges, passes 1 to 3 with them.
    /// Tile support on terrain is checked through the hook at each pass.
    /// A failure (0xf0000005 to 0xf0000008) sets the valid step count to 0 and pops the attempt.
    /// The call returns false when the retry-on-failure flag is clear.
    /// Otherwise the loop continues but cannot retry, since the count is 0.
    /// With `retry_neighbors` and every step valid, neighbour connections are attempted
    /// (needing 2 or more anchors) and highway intersection pieces are marked as not flagged, once,
    /// then the same again. When building, neighbour connections are placed afterwards.
    /// With valid steps, previewing updates the position-changed previews for the previous segments.
    /// Building starts placing, destroys highlighted occupants, updates terrain heights,
    /// and marks both solved-cell sets as newly solved.
    /// If the insert flag is set, building also inserts occupants for solved cells and adds the bridge,
    /// tunnel and intersection pieces to the list.
    /// Previewing converts each listed occupant to a preview occupant and adds it to the preview set,
    /// and sets the terrain highlight when the flag is set.
    /// Building has the crew add the network segment when there are no straight steps, when all steps
    /// are straight, or when the type's two values are both 1. It then marks the listed occupants usable.
    /// Start-placing is a virtual hook method. Every callee goes through [`NetworkToolHooks`].
    /// Unlike the original game, the crew comes with its own hooks. The solved cells leave the pending set while the occupant-insert hook runs, because of the port's exclusive borrow. The dragged steps leave while the crew runs. A missing occupant is not added to the preview set.
    pub fn place_network(
        &self,
        build: bool,
        crew: Option<(
            &crate::network_construction_crew::NetworkConstructionCrew,
            &dyn crate::network_construction_crew::CrewHooks,
        )>,
        connect_neighbors: bool,
        retry_neighbors: bool,
        network_type: u32,
    ) -> bool {
        if self.total_step_count() == 0 {
            return true;
        }
        let hooks = self.hooks();
        self.store_building(u8::from(build));
        self.neighbor_edge_marks.borrow_mut().clear();
        self.neighbor_connections.borrow_mut().clear();
        if hooks.do_network_specific_placement(self, connect_neighbors, retry_neighbors) {
            return true;
        }
        let fail = |reason: u32| {
            self.store_failure_reason(reason);
            self.store_valid_step_count(0);
        };
        let mut neighbors_done = false;
        loop {
            hooks.world_cache_push(self);
            self.bridges.borrow_mut().clear();
            self.tunnels.borrow_mut().clear();
            self.intersections.borrow_mut().clear();
            self.store_valid_step_count(self.total_step_count());
            let mut count = self.total_step_count();
            hooks.identify_starting_conditions(self, &mut count);
            if count < self.valid_step_count() {
                fail(0xf000_0001);
            }
            hooks.identify_tunnel_cells(self, &mut count);
            if count < self.valid_step_count() {
                fail(0xf000_0004);
            }
            hooks.check_for_reserved_tiles(self, &mut count, network_type, false);
            if count < self.valid_step_count() {
                fail(0xf000_0002);
            }
            count = hooks.update_occupant_highlights(self, self.valid_step_count());
            if count < self.valid_step_count() {
                fail(0xf000_0002);
            }
            hooks.identify_bridge_cells(self, &mut count, network_type);
            if count < self.valid_step_count() {
                fail(0xf000_0003);
            }
            hooks.check_for_good_terrain(self, &mut count);
            if count < self.valid_step_count() {
                fail(0xf000_0001);
            }
            if self.has_bridge_types() != 0 {
                hooks.identify_land_bridge_cells(self, self.valid_step_count(), network_type);
            }
            if self.valid_step_count() > 0 {
                loop {
                    self.cells_to_solve.borrow_mut().clear();
                    self.solved_cells.borrow_mut().clear();
                    hooks.reset_solved_cell_ids(self);
                    self.potential_intersections.borrow_mut().clear();
                    hooks.create_cell_infos_for_current_placement_tiles(self, network_type);
                    self.assign_edge_major_types(network_type);
                    if type_info_grouping(network_type).0 >= 2 {
                        self.add_grouping_info(network_type);
                    }
                    if self.building() != 0 {
                        hooks.debug_dump_edge_types(self, DUMP_INITIAL);
                    }
                    self.do_additional_draws();
                    count = self.identify_highway_intersections(self.valid_step_count(), network_type);
                    let reason;
                    if count >= self.valid_step_count() {
                        hooks.build_set_of_cells_to_be_solved(self);
                        if network_type == 10 {
                            self.resolve_one_way_conflicts(10);
                        }
                        hooks.mark_neighbor_connections(self);
                        count = hooks.solve_network(self, network_type.cast_signed(), false);
                        if count >= self.valid_step_count() {
                            if self.building() != 0 {
                                hooks.debug_dump_edge_types(self, DUMP_POST_SOLVE);
                            }
                            let mut pass: i32 = if self.bridges.borrow().is_empty() { -1 } else { 0 };
                            let mut last;
                            loop {
                                pass += 1;
                                if !hooks.smoothen_network(self, pass) {
                                    last = 0xf000_0006;
                                } else if hooks.can_tiles_be_supported_on_terrain(self, network_type) {
                                    last = 0;
                                    break;
                                } else {
                                    last = 0xf000_0008;
                                }
                                if pass >= 3 {
                                    break;
                                }
                            }
                            reason = last;
                        } else {
                            reason = 0xf000_0007;
                        }
                    } else {
                        reason = 0xf000_0005;
                    }
                    if reason == 0 {
                        break;
                    }
                    fail(reason);
                    hooks.world_cache_pop(self);
                    if self.fail_on_solve_failure() == 0 {
                        return false;
                    }
                    if self.valid_step_count() <= 0 {
                        break;
                    }
                }
            }
            if !retry_neighbors || self.valid_step_count() != self.total_step_count() {
                break;
            }
            if neighbors_done {
                if self.building() != 0 {
                    hooks.place_neighbor_connections(self);
                }
                break;
            }
            if self.anchor_points.borrow().len() >= 2 {
                if !hooks.attempt_neighbor_connections(self, connect_neighbors, network_type) {
                    break;
                }
                hooks.mark_highway_intersection_pieces(self, false);
                neighbors_done = true;
                continue;
            }
            break;
        }
        let mut list: Vec<Rc<dyn NetworkOccupantInterface>> = Vec::new();
        if self.valid_step_count() > 0 {
            if self.building() == 0 {
                hooks.update_position_changed_previews_for_previous_segments(self);
            } else {
                let mut changed: Vec<u32> = Vec::new();
                hooks.start_placing(self);
                hooks.destroy_hilighted_occupants(self);
                hooks.update_terrain_heights(self, &mut changed);
                hooks.mark_position_changed_existing_occupants_as_newly_solved(self);
                hooks.mark_terrain_changed_existing_occupants_as_newly_solved(self, &changed);
            }
            if self.preview_update_enabled() != 0 {
                let mut cells = std::mem::take(&mut *self.solved_cells.borrow_mut());
                hooks.insert_occupants_for_solved_cells(self, &mut cells, Some(&mut list), false);
                *self.solved_cells.borrow_mut() = cells;
                hooks.insert_bridge_pieces(self, Some(&mut list));
                hooks.insert_tunnel_pieces(self, network_type);
                hooks.insert_highway_intersection_pieces(self, Some(&mut list));
            }
        }
        if self.building() == 0 {
            for occ in &list {
                if let Some(o) = occ.as_occupant() {
                    let key = Rc::as_ptr(&o).cast::<()>() as usize;
                    self.cell_previews.borrow_mut().entry(key).or_insert(o);
                }
            }
            if self.preview_update_enabled() != 0 {
                hooks.set_terrain_hilight(self, self.valid_step_count());
            }
        } else {
            if let Some((crew, crew_hooks)) = crew {
                let straight = self.straight_step_count();
                if straight == 0 || straight == self.valid_step_count() || type_info_grouping(network_type) == (1, 1) {
                    let mut steps = std::mem::take(&mut *self.dragged_steps.borrow_mut());
                    let cells = self.dragged_cells.borrow().clone();
                    hooks.crew_add_network_segment(self, crew, crew_hooks, &mut list, &mut steps, &cells);
                    *self.dragged_steps.borrow_mut() = steps;
                }
            }
            hooks.mark_occupants_usable(self, &mut list, true);
        }
        if self.building() != 0 {
            hooks.debug_dump_edge_types(self, DUMP_FINAL);
        }
        true
    }
}

#[cfg(test)]
mod tests_place_network;

// ---------------------------------------------------------------- R-O0-01g

/// Solver-side call on the vertex height satisfier, applied in order. The tool applies it through [`apply_ht_op`], and the test log records it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HtOp {
    Equality(i32, i32),
    Slope(i32, i32, f32),
    /// Inserted without the tool's filter.
    Smoothness(i32, i32, i32, f32),
    AddVertex(i32, f32),
    Fixed(i32, f32),
    Range(i32, f32, f32),
    Preferred(i32, f32),
}

/// Applies one [`HtOp`] to a satisfier.
pub fn apply_ht_op(sat: &mut VertexHtConstraintSatisfier, op: HtOp) {
    match op {
        HtOp::Equality(a, b) => sat.insert_equality_constraint(a, b),
        HtOp::Slope(a, b, m) => sat.insert_slope_constraint(a, b, m),
        HtOp::Smoothness(a, b, c, t) => sat.insert_smoothness_constraint(a, b, c, t),
        HtOp::AddVertex(v, h) => sat.add_vertex_to_solve(v, h),
        HtOp::Fixed(v, h) => sat.insert_fixed_vertex(v, h),
        HtOp::Range(v, lo, hi) => sat.insert_range_constraint(v, lo, hi),
        HtOp::Preferred(v, h) => sat.insert_preferred_value_constraint(v, h),
    }
}

/// Per drag direction, the (x, z) offsets of the two vertices of the cell edge that the reference plane runs through.
const K_VERT1_OFFSET: [[i32; 2]; 8] = [[1, 1], [0, 1], [0, 1], [0, 0], [0, 0], [1, 0], [1, 0], [1, 1]];
const K_VERT2_OFFSET: [[i32; 2]; 8] = [[1, 0], [1, 0], [1, 1], [1, 1], [0, 1], [0, 1], [0, 0], [0, 0]];
/// X offsets of the four cell corners, in corner order.
const K_X_OFFSET_FOR_VERT: [u32; 4] = [0, 0, 1, 1];
const K_Z_OFFSET_FOR_VERT: [u32; 4] = [0, 1, 1, 0];
/// Per-neighbour x steps for the four cells around a vertex.
const K_X_INCR_TO_NEIGHBOR: [i32; 4] = [0, 0, -1, -1];
const K_Z_INCR_TO_NEIGHBOR: [i32; 4] = [0, -1, -1, 0];
/// Per-direction x steps to the four neighbouring cells, used when placing network occupants.
const K_NEXT_X_01G: [i32; 4] = [-1, 0, 1, 0];
const K_NEXT_Z_01G: [i32; 4] = [0, -1, 0, 1];
/// Masks selecting each edge's two bits in the 32-bit edge-bits word, one per byte.
const EDGE_MASKS_01G: [u32; 4] = [0x3, 0x300, 0x3_0000, 0x300_0000];

/// `(v >> 31) - (-v >> 31)`, the sign `PlaceNetworkOccupants` takes of a drag delta.
fn sign_01g(v: i32) -> i32 {
    (v >> 31) - (v.wrapping_neg() >> 31)
}

impl NetworkTool {
    fn type_ids_01g(&self) -> NetworkTypeIds {
        let t = self.type_info_index();
        with_s_network_type_ids(|ids| ids[t])
    }

    /// The f32 at `0x500 + off` (in the placement parameters: `head`, or `mid40`).
    fn placement_f32_01g(&self, off: usize) -> f32 {
        let p = self.placement_params.borrow();
        let b = if off >= 0x40 { &p.mid40[off - 0x40..off - 0x3c] } else { &p.head[off..off + 4] };
        f32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }

    // ---- triviais ----

    /// Returns the view control id held in the tool's shared data.
    pub fn view_input_control_id(&self) -> i32 {
        self.type_ids_01g().view_input_control_id.cast_signed()
    }

    /// Returns the cursor id held in the tool's shared data.
    pub fn cursor_id(&self) -> i32 {
        self.type_ids_01g().cursor_id.cast_signed()
    }

    /// Returns the directional cursor base id.
    pub fn directional_cursor_base(&self) -> i32 {
        self.type_ids_01g().directional_cursor_base.cast_signed()
    }

    /// Writes the pen width and height from the tool's shared data.
    pub fn pen_width(&self, w: &mut i32, h: &mut i32) {
        let ids = self.type_ids_01g();
        *w = ids.pen_width.cast_signed();
        *h = ids.pen_height.cast_signed();
    }

    /// Returns the tool view id from the shared data.
    pub fn get_tool_view_id(&self) -> i32 {
        self.type_ids_01g().tool_view_id.cast_signed()
    }

    /// Looks up the cell at x + (z << 16). If it has the occupant flag and its type matches `flags`, its compact neighbourhood is written out, stored at offset 0x20 + 4 × type in the neighbourhood table.
    pub fn occupant_exists(&self, x: i32, z: i32, flags: u32, out: &mut u32) -> bool {
        let t = self.network_type() as usize;
        let id = x.wrapping_add(z << 16).cast_unsigned();
        match self.get_cell_info(id, |c| (c.byte_at(0x59), c.network_types(), c.neighborhoods[t].0)) {
            Some((f59, types, nb)) if f59 != 0 && types & flags != 0 => {
                *out = nb.cast_unsigned();
                true
            }
            _ => false,
        }
    }

    /// Sets highlight off on every highlighted occupant, in address order,
    /// then empties the set and drops the region.
    /// Unlike the original game, the set is ordered by occupant pointer.
    /// The port keeps that rule with a `BTreeSet` keyed by the Rc address,
    /// but heap addresses vary between runs, so the highlight order is ascending address
    /// within a run only.
    pub fn clear_occupant_highlights(&self) {
        let set = std::mem::take(&mut *self.highlighted.borrow_mut());
        for o in &set {
            o.0.set_highlight(0, false);
        }
        drop(set);
        *self.demolition_region.borrow_mut() = None;
    }

    /// When a highlight region exists, demolishes it through the demolition service with the by-networks occupant filter and flags 0x2001. The region is taken out for the call, and the highlights are cleared afterwards, which deletes it.
    pub fn destroy_hilighted_occupants(&self) {
        let region = self.demolition_region.borrow_mut().take();
        if let Some(r) = region.as_deref() {
            let demolition = ctx().demolition();
            let filter: Rc<dyn OccupantFilterInterface> =
                crate::network_placement_utils::DemolishByNetworksOccupantFilter::new();
            demolition.demolish_region(
                true,
                r,
                Demolition_PrivilegeType(1),
                0x2001,
                false,
                Some(&filter),
                None,
                None,
                None,
                0,
                0,
            );
        }
        drop(region);
        self.hooks().clear_occupant_highlights(self);
    }

    /// With no valid step, clears the highlights and returns 0.
    /// Otherwise computes the demolition region for the valid steps' cells that are not kind 3 and have no cell info at network height. Stores the region, then swaps the highlight set to the new set. Returns `count - 1` when the region computation failed.
    pub fn update_occupant_highlights(&self, count: i32) -> i32 {
        let mut n = self.valid_step_count();
        if n == 0 {
            self.hooks().clear_occupant_highlights(self);
            return 0;
        }
        let mut cells: Vec<GridPoint<i32>> = Vec::new();
        let mut step = 0i32;
        while step < n {
            let s = self.dragged_steps.borrow()[step.wrap::<usize>()];
            if s.kind != 3 {
                let mut i = s.first;
                if i <= s.last {
                    loop {
                        let c = self.dragged_cells.borrow()[(i.cast_signed() as isize).cast_unsigned()];
                        let (x, z) = (c.x.cast_signed(), c.y.cast_signed());
                        let id = (z << 16).wrapping_add(x).cast_unsigned();
                        if self.get_cell_info(id, |c| c.byte_at(0x5e)).unwrap_or(0) == 0 {
                            cells.push(GridPoint { x, y: z });
                        }
                        i = i.wrapping_add(1);
                        if self.dragged_steps.borrow()[step.wrap::<usize>()].last < i {
                            break;
                        }
                    }
                    n = self.valid_step_count();
                }
            }
            step += 1;
        }
        *self.demolition_region.borrow_mut() = None;
        let mut set = std::collections::BTreeSet::new();
        let mut cost = (((u64::from(self.cost_base_high())) << 32) | u64::from(self.cost_base())).cast_signed();
        let filter = self.occupant_filter.borrow().clone();
        let mut region = None;
        let ok = crate::network_placement_utils::compute_demolition_region_for_placement_cells(
            &cells,
            &mut region,
            &mut cost,
            &mut set,
            filter.as_ref(),
        );
        *self.demolition_region.borrow_mut() = region;
        self.store_cost_base(cost.trunc::<u32>());
        self.store_cost_base_high((cost >> 32).trunc::<u32>());
        let old = std::mem::take(&mut *self.highlighted.borrow_mut());
        crate::network_placement_utils::update_highlights(&old, &set);
        *self.highlighted.borrow_mut() = set;
        drop(old);
        count.wrapping_sub(i32::from(!ok))
    }

    /// Clears the cache, the highlights and the cell previews, and empties the remaining working lists.
    /// Sets the two cached values to -1 and -1.0, stored as one 8-byte write, then clears the failure reason and the one-way list.
    pub fn reset(&self) {
        self.world_cache.borrow_mut().clear();
        // The two hook calls go through the hook table.
        let hooks = self.hooks();
        hooks.clear_occupant_highlights(self);
        hooks.clear_cell_previews(self);
        self.anchor_points.borrow_mut().clear();
        self.dragged_cells.borrow_mut().clear();
        self.store_preferred_bridge(-1);
        self.store_bridge_altitude_override(f32::from_bits(0xbf80_0000));
        self.possible_bridges.borrow_mut().clear();
        self.hooks().clear_failure_reason(self);
        self.reserved_tile_checks.borrow_mut().clear();
    }

    /// Clamps both ends into the city and resets the drag state. The cache is cleared when building.
    /// With flags 0, the two ends are the anchor points. The line is drawn through the hook and placed.
    /// Otherwise, a network-occupant filter for those flags is used. A diagonal drag does nothing and returns true. A one-cell drag takes its direction from the network occupants of its four neighbours.
    /// Then, for each direction (x first), each end is pushed one cell outward when the cell beyond holds an occupant of the type. Without one, and when not building, a cached cell of those flags is used instead.
    /// An occupant of another type adds the rectangle to the other list through the hook, with flags 0, when the tool's flag is set. The line is then drawn and placed.
    /// Returns true when the last placement worked and the failure reason is 0. The anchor list is emptied at the end, and the drag mode is set to 1 (3 while running).
    #[allow(clippy::too_many_arguments)]
    pub fn place_network_occupants(
        &self,
        x0: i32,
        z0: i32,
        x1: i32,
        z1: i32,
        flags: u32,
        other: Option<&Rc<dyn NetworkToolInterface>>,
        build: bool,
        network_type: i32,
    ) -> bool {
        let t = if network_type < 0 { self.network_type() } else { network_type.cast_unsigned() };
        self.store_insert_occupant_arg(3);
        self.store_failure_reason(0);
        let (cx, cz) = (self.cell_count_x().cast_signed(), self.cell_count_z().cast_signed());
        let clamp = |v: i32, n: i32| {
            let m = n.wrapping_sub(1);
            let a = if m < v { m } else { v };
            if a < 0 { 0 } else { a }
        };
        let start = GridPoint { x: clamp(x0, cx).cast_unsigned(), y: clamp(z0, cz).cast_unsigned() };
        let end = GridPoint { x: clamp(x1, cx).cast_unsigned(), y: clamp(z1, cz).cast_unsigned() };
        self.dragged_steps.borrow_mut().clear();
        self.store_total_step_count(0);
        self.store_straight_step_count(0);
        if build {
            self.world_cache.borrow_mut().clear();
        }
        let h = self.hooks();
        let draw_and_place = |mut p0: GridPoint<u32>, mut p1: GridPoint<u32>| -> bool {
            self.set_anchor_points(&[p0, p1]);
            if h.draw_network_line(self, &mut p0, &mut p1, false, t) {
                self.place_network(build, None, false, false, t)
            } else {
                false
            }
        };
        if flags == 0 {
            let ok = draw_and_place(start, end);
            let r = self.failure_reason() == 0 && ok;
            self.anchor_points.borrow_mut().clear();
            self.store_insert_occupant_arg(1);
            return r;
        }
        let filter: Rc<dyn OccupantFilterInterface> =
            crate::network_placement_utils::NetworkORFilter::with_flags(flags);
        let mut dz = z1.wrapping_sub(z0);
        let mut dx = x1.wrapping_sub(x0);
        if dx != 0 && dz != 0 {
            drop(filter);
            self.anchor_points.borrow_mut().clear();
            self.store_insert_occupant_arg(1);
            return true;
        }
        let mut rects: Vec<GridRect<i32>> = Vec::new();
        let mut occ: Option<Rc<dyn NetworkOccupantInterface>> = None;
        if dx == 0 && dz == 0 {
            let mut found = [false; 4];
            for k in 0..4 {
                occ = None;
                found[k] = h.get_network_occupant(
                    self,
                    K_NEXT_X_01G[k].wrapping_add(x0).cast_unsigned(),
                    K_NEXT_Z_01G[k].wrapping_add(z0).cast_unsigned(),
                    Some(&filter),
                    &mut occ,
                );
            }
            dx = i32::from(found[0] || found[2]);
            dz = i32::from(found[1] || found[3]);
        }

        let ok = if dx == 0 && dz == 0 {
            draw_and_place(start, end)
        } else {
            let mut dirs: Vec<(i32, i32)> = Vec::new();
            if dx != 0 {
                dirs.push((sign_01g(dx), 0));
            }
            if dz != 0 {
                dirs.push((0, sign_01g(dz)));
            }
            let mut last = true;
            for (ddx, ddz) in dirs {
                let (mut p0, mut p1) = (start, end);
                occ = None;
                let (ax, az) = ((start.x.cast_signed()).wrapping_sub(ddx), (start.y.cast_signed()).wrapping_sub(ddz));
                if !h.get_network_occupant(self, ax.cast_unsigned(), az.cast_unsigned(), Some(&filter), &mut occ) {
                    if !build {
                        let id = (az << 16).wrapping_add(ax).cast_unsigned();
                        let has =
                            self.world_cache.borrow_mut().get_cell(id).is_some_and(|c| c.network_types() & flags != 0);
                        if has {
                            p0 = GridPoint { x: ax.cast_unsigned(), y: az.cast_unsigned() };
                        }
                    }
                } else if !occ.as_ref().expect("GetNetworkOccupant true").is_of_type(NetworkManager_eNetworkType(t)) {
                    rects.push(GridRect { x1: start.x.cast_signed(), y1: start.y.cast_signed(), x2: ax, y2: az });
                } else {
                    p0 = GridPoint { x: ax.cast_unsigned(), y: az.cast_unsigned() };
                }
                occ = None;
                let (bx, bz) = (ddx.wrapping_add(end.x.cast_signed()), ddz.wrapping_add(end.y.cast_signed()));
                if !h.get_network_occupant(self, bx.cast_unsigned(), bz.cast_unsigned(), Some(&filter), &mut occ) {
                    if !build {
                        let id = (bz << 16).wrapping_add(bx).cast_unsigned();
                        let has =
                            self.world_cache.borrow_mut().get_cell(id).is_some_and(|c| c.network_types() & flags != 0);
                        if has {
                            p1 = GridPoint { x: bx.cast_unsigned(), y: bz.cast_unsigned() };
                        }
                    }
                } else if !occ.as_ref().expect("GetNetworkOccupant true").is_of_type(NetworkManager_eNetworkType(t)) {
                    rects.push(GridRect { x1: bx, y1: bz, x2: end.x.cast_signed(), y2: end.y.cast_signed() });
                } else {
                    p1 = GridPoint { x: bx.cast_unsigned(), y: bz.cast_unsigned() };
                }
                last = draw_and_place(p0, p1);
            }
            last
        };
        let no_failure = self.failure_reason() == 0;
        if let Some(o) = other
            && self.building() != 0
        {
            for r in &rects {
                o.place_network_occupants(r.x1, r.y1, r.x2, r.y2, 0, None, build, -1);
            }
        }
        let r = ok && no_failure;
        drop(rects);
        drop(occ);
        drop(filter);
        self.anchor_points.borrow_mut().clear();
        self.store_insert_occupant_arg(1);
        r
    }

    // ---- solver ----

    /// Adds the slope and smoothness constraints for this cell into the vertex height satisfier.
    pub fn insert_slope_and_smoothness_constraints_for_cell(&self, id: u32) {
        self.insert_slope_and_smoothness_constraints_for_cell_with(id, &mut |op| {
            apply_ht_op(&mut self.satisfier_228.borrow_mut(), op);
        });
    }

    /// Same as the slope-and-smoothness insertion, with each satisfier call emitted as an [`HtOp`].
    /// Adds nothing for a missing cell or one flagged as excluded. Otherwise the cell's edges decide the constraints.
    /// With not exactly one or two edges, and either several types or edge bits matching neither straight pattern (0x01030103 or 0x03010301), the four corner vertices are tied together with equalities. The corners sit at network height plus 100000.
    /// With two edges, high bits set and the type's list non-empty, the same corner tie applies.
    /// Otherwise, for each direction, the cross sections (a, b, c) get equalities inside each, slopes b-a and a-c with the type's slope parameter (the second flipped), and smoothness (b, a, c) with the tool's smoothness parameter (the second flipped) for the first type of the cell.
    /// These strict per-cell constraints sink NAM on-slope transitions into the slope and keep 45-degree curves flat
    /// (B0416).
    pub fn insert_slope_and_smoothness_constraints_for_cell_with(&self, id: u32, sat: &mut dyn FnMut(HtOp)) {
        let Some(cell) = self.copy_cell_info(id) else { return };
        if cell.byte_at(0x5a) != 0 || cell.byte_at(0x5b) != 0 {
            return;
        }
        if crate::extension_hooks::slope_constraints_hooked() {
            let query = crate::extension_hooks::SlopeCell {
                id,
                x: cell.x(),
                z: cell.z(),
                network_types: cell.network_types(),
                edges: cell.neighborhood_54.0.cast_unsigned(),
                raised: cell.byte_at(0x5e) != 0,
                vertices: [cell.vertex(0), cell.vertex(1), cell.vertex(2), cell.vertex(3)],
                heights: [cell.height(0), cell.height(1), cell.height(2), cell.height(3)],
            };
            if let Some(ops) = crate::extension_hooks::slope_constraints(&query) {
                ops.into_iter().for_each(&mut *sat);
                return;
            }
        }
        let o: i32 = if cell.byte_at(0x5e) == 0 { 0 } else { 100_000 };
        let flags = cell.network_types();
        let t = Self::get_first_network_type_from_flags(flags);
        let nb = cell.neighborhood_54.0.cast_unsigned();
        let count = EDGE_MASKS_01G.iter().filter(|&&m| nb & m != 0).count().trunc::<u32>();
        let mut ties = count.wrapping_sub(1) >= 2
            && (flags.wrapping_sub(1) & flags != 0 || (nb != 0x0103_0103 && nb != 0x0301_0301));
        let (has150, f16c, f170, f174, f178) = with_s_network_type_info(|v| {
            let ti = &v[t as usize];
            (
                !ti.vector_150.is_empty(),
                ti.tan_scaled_80,
                ti.tan_scaled_80_diag,
                ti.tan_scaled_88,
                ti.tan_scaled_88_diag,
            )
        });
        if has150 {
            let c = if count == 2 { true } else { ties };
            if nb & 0xf8f8_f8f8 != 0 {
                ties = c;
            }
        }
        if ties {
            for k in 0..3 {
                let (va, vb) = (cell.vertex(k), cell.vertex(k + 1));
                if va != vb {
                    let (a, b) = (va.wrapping_add(o), vb.wrapping_add(o));
                    if (b | a) >= 0 {
                        sat(HtOp::Equality(a, b));
                    }
                }
            }
            return;
        }
        let mut a = CrossSection { a: 0, b: 0 };
        let mut b = CrossSection { a: 0, b: 0 };
        let mut c = CrossSection { a: 0, b: 0 };
        for dir in 0..4 {
            let mut flip = false;
            if !self.get_cross_sections(&cell, t, dir, &mut a, &mut b, &mut c, &mut flip) {
                continue;
            }
            let slope = if flip { f170 } else { f16c };
            let tol = if flip { f178 } else { f174 };
            let (a0, a1) = (a.a.cast_signed(), a.b.cast_signed());
            if a0 != a1 && (a1 | a0) >= 0 {
                sat(HtOp::Equality(a0, a1));
            }
            let (b0, b1) = (b.a.cast_signed(), b.b.cast_signed());
            if b0 != b1 && (b1 | b0) >= 0 {
                sat(HtOp::Equality(b0, b1));
            }
            let (c0, c1) = (c.a.cast_signed(), c.b.cast_signed());
            if c0 != c1 && (c1 | c0) >= 0 {
                sat(HtOp::Equality(c0, c1));
            }
            if b0 != a0 && (b0 | a0) >= 0 {
                sat(HtOp::Slope(b0, a0, slope));
            }
            if a0 != c0 && (c0 | a0) >= 0 {
                sat(HtOp::Slope(a0, c0, slope));
            }
            // Only adds the smoothness constraint when no two of a, b and c are equal and none is negative.
            if !(c0 == b0 || a0 == c0 || b0 == a0 || (a0 | b0 | c0) < 0) {
                sat(HtOp::Smoothness(b0, a0, c0, tol));
            }
        }
    }

    /// Runs three passes over the set in its iteration order: range constraints per cell, slope-and-smoothness constraints per cell, then network-specific constraints per cell.
    pub fn insert_constraints_for_cells_to_be_smoothed(&self, cells: &UnorderedSet<u32>) {
        let ids: Vec<u32> = cells.iter().copied().collect();
        let h = self.hooks();
        for &id in &ids {
            h.insert_range_constraints_for_cell(self, id);
        }
        for &id in &ids {
            self.insert_slope_and_smoothness_constraints_for_cell(id);
        }
        for &id in &ids {
            h.insert_network_specific_constraints_for_cell(self, id);
        }
    }

    /// Gets the terrain altitude of the vertex. The flag is set when the lot manager gives no altitude adjustment range (zero second value), or when one of the four cells around the vertex lies inside the city, is not excluded, and holds a network occupant whose flag is set.
    pub fn get_elevation_for_reference_plane_vertex(&self, vert: i32, out: &mut f32, in_city: &mut bool) {
        let w = self.vert_count_x().cast_unsigned();
        let (z, x) = ((vert.cast_unsigned()) / w, (vert.cast_unsigned()) % w);
        *in_city = false;
        *out = self.terrain().get_altitude_by_index(vert);
        let (mut lo, mut hi) = (0f32, 0f32);
        let lm = self.lot_manager.borrow().clone().expect("cSC4NetworkTool+0x90 (lot manager)");
        lm.get_lot_vertex_altitude_adjustment_range(x.cast_signed(), z.cast_signed(), &mut lo, &mut hi);
        if hi == 0.0 {
            *in_city = true;
            return;
        }
        for k in 0..4 {
            let nx = (K_X_INCR_TO_NEIGHBOR[k].cast_unsigned()).wrapping_add(x);
            if self.cell_count_x() <= nx {
                continue;
            }
            let nz = (K_Z_INCR_TO_NEIGHBOR[k].cast_unsigned()).wrapping_add(z);
            if self.cell_count_z() <= nz {
                continue;
            }
            let id = (nz << 16).wrapping_add(nx);
            if self.smoothing_cells.borrow().contains(&id) {
                continue;
            }
            let om = self.occupant_manager.borrow().clone().expect("cSC4NetworkTool+0x88 (occupant manager)");
            let filter = self.occupant_filter.borrow().clone();
            let mut first: Option<Rc<dyn OccupantInterface>> = None;
            let mut found = false;
            if om.get_first_occupant_by_standard_city_cell_filter(
                &mut first,
                nx.cast_signed(),
                nz.cast_signed(),
                filter.as_ref(),
            ) {
                let o = first.expect("GetFirstOccupantByStandardCityCell true with a null occupant");
                // Unlike the original game, the crash is fixed (B0403, owner-approved community
                // fix). On a transit-enabled lot the `occupant_filter` lets the lot's own occupant
                // through, and its network query fails. The original then calls a method through a
                // null pointer, which crashes while a puzzle piece hovers a TE lot. It only tests
                // the pointer afterwards, for the Release. A non-network occupant has no network
                // flag, so the neighbour is skipped and placement goes on to its normal
                // accept/reject.
                let Some(n) = o.as_network_occupant() else {
                    continue;
                };
                if n.has_any_network_flag(self.network_flags()) {
                    *in_city = true;
                    found = true;
                }
            }
            if found {
                break;
            }
        }
    }

    /// Computes the reference plane through the leading edge of step a's first cell at height e0, and the trailing edge of step b's first cell at e1, in metres.
    /// The leading edge uses the vertex offsets for the drag direction, or the alternate direction when there are no straight steps. The trailing edge uses the opposite direction.
    /// A height of zero or less is taken from the edge's vertex elevations: the first unflagged vertex, or the mean of both.
    /// When a == b and b is at or past the tool's count field, the plane is y = e0. Otherwise the plane is the one through three points.
    pub fn compute_reference_plane_for_vertex_movement(
        &self,
        plane: &mut [f32; 4],
        a: i32,
        b: i32,
        mut e0: f32,
        mut e1: f32,
    ) {
        let dir =
            if self.straight_step_count() > 0 { self.drag_direction() } else { self.drag_direction_after_straight() };
        let back = dir.wrapping_add(4) % 8;
        let (ca, cb) = {
            let steps = self.dragged_steps.borrow();
            let cells = self.dragged_cells.borrow();
            let (sa, sb) = (
                steps[(a as isize).cast_unsigned()].first.cast_signed(),
                steps[(b as isize).cast_unsigned()].first.cast_signed(),
            );
            (cells[(sa as isize).cast_unsigned()], cells[(sb as isize).cast_unsigned()])
        };
        let (ax, az) = (ca.x.cast_signed(), ca.y.cast_signed());
        let (bx, bz) = (cb.x.cast_signed(), cb.y.cast_signed());
        let (d, e) = (dir.wrap::<usize>(), back.wrap::<usize>());
        let p1 = (ax.wrapping_add(K_VERT1_OFFSET[d][0]), az.wrapping_add(K_VERT1_OFFSET[d][1]));
        let p2 = (ax.wrapping_add(K_VERT2_OFFSET[d][0]), az.wrapping_add(K_VERT2_OFFSET[d][1]));
        let q1 = (bx.wrapping_add(K_VERT1_OFFSET[e][0]), bz.wrapping_add(K_VERT1_OFFSET[e][1]));
        let q2 = (bx.wrapping_add(K_VERT2_OFFSET[e][0]), bz.wrapping_add(K_VERT2_OFFSET[e][1]));
        let s = self.cell_width();
        let mut p = [
            [(p1.0.to_f32_lossy()) * s, 0.0, (p1.1.to_f32_lossy()) * s],
            [(p2.0.to_f32_lossy()) * s, 0.0, (p2.1.to_f32_lossy()) * s],
        ];
        let mut q = [
            [(q1.0.to_f32_lossy()) * s, 0.0, (q1.1.to_f32_lossy()) * s],
            [(q2.0.to_f32_lossy()) * s, 0.0, (q2.1.to_f32_lossy()) * s],
        ];
        let elevation = |vert_a: (i32, i32), vert_b: (i32, i32)| -> f32 {
            let w = self.vert_count_x();
            let (mut h0, mut h1, mut f) = (0f32, 0f32, false);
            self.get_elevation_for_reference_plane_vertex(
                vert_a.1.wrapping_mul(w).wrapping_add(vert_a.0),
                &mut h0,
                &mut f,
            );
            if f {
                return h0;
            }
            self.get_elevation_for_reference_plane_vertex(
                w.wrapping_mul(vert_b.1).wrapping_add(vert_b.0),
                &mut h1,
                &mut f,
            );
            if f { h1 } else { (h0 + h1) * 0.5 }
        };
        if e0 <= 0.0 {
            e0 = elevation(p1, p2);
        }
        if 0.0 >= e1 {
            e1 = elevation(q1, q2);
        }
        for j in 0..2 {
            p[j][1] = e0;
            q[j][1] = e1;
        }
        if a == b && self.straight_step_count() <= a {
            *plane = [0.0, 1.0, 0.0, -e0];
        } else {
            ::av_lib::geometry_utilities::GeometryUtilities::triangle_to_plane_equation(&p[0], &p[1], &q[0], plane);
        }
    }

    /// Over the valid regular steps (kind 0), takes a reference plane from the portion before (the largest last step below, with its height; none: the step itself and 0) to the portion after (the smallest first step above, with its height; none: the last valid step and 0). The plane is recomputed once past that end, and a plane with b == 0 ends the whole
    /// pass.
    /// Per cell corner, the plane height is y = (a x + c z + d) * (-1 / b). It is widened by the extra margin and stretched to the corner height bounds, with the minimum raised and the maximum lowered. A minimum above the maximum by at most 0.01 becomes both.
    /// The corner's range becomes (min, max) of y and the corner height.
    /// Unlike the original game, the search seed is never used. When no portion is found, the values are 0.
    pub fn apply_plane_constraint_to_regular_cells(&self, portions: &mut [ImmovablePortion]) {
        let mut inside = false;
        let mut step = 0i32;
        let mut end = -1i32;
        let mut plane = [0f32; 4];
        let mut inv = 0f32;
        let (mut x2, mut x5) = (0f32, 0f32);
        while step < self.valid_step_count() {
            let step_i = i64::from(step);
            let valid_count = self.valid_step_count();
            // Stops the pass when there is no step at this index.
            // Unlike the original game, when the step count exceeds the dragged list, for example when a caller sets the counts without dragging, as the underground occupant height update does before its override is wired, this ends the pass rather than
            // reading past the end.
            let Some(s) = self.dragged_steps.borrow().get(step.wrap::<usize>()).copied() else { break };
            if s.kind == 0 {
                if step_i > i64::from(end) {
                    inside = false;
                }
                if !inside {
                    let (mut prev, mut next) = (-1i32, i32::MAX);
                    let (mut last_elev1, mut last_elev0) = (x2, x5);
                    for po in portions.iter() {
                        let mut cand_last = po.last_step;
                        x5 = po.elevation0;
                        x2 = po.elevation1;
                        if !(prev < cand_last && step_i > i64::from(cand_last)) {
                            cand_last = prev;
                            x2 = last_elev1;
                        }
                        let mut cand_first = po.first_step;
                        if !(step_i < i64::from(cand_first) && next > cand_first) {
                            cand_first = next;
                            x5 = last_elev0;
                        }
                        prev = cand_last;
                        next = cand_first;
                        last_elev1 = x2;
                        last_elev0 = x5;
                    }
                    if portions.is_empty() {
                        x2 = last_elev1;
                        x5 = last_elev0;
                    }
                    if prev == -1 {
                        x2 = 0.0;
                    }
                    let first = if prev == -1 { step } else { prev };
                    if next == i32::MAX {
                        x5 = 0.0;
                    }
                    end = if next == i32::MAX { valid_count.wrapping_sub(1) } else { next };
                    self.compute_reference_plane_for_vertex_movement(&mut plane, first, end, x2, x5);
                    if plane[1] == 0.0 {
                        return;
                    }
                    inv = -1.0f32 / plane[1];
                    inside = true;
                }
                let mut i = i64::from(s.first.cast_signed());
                if s.first <= s.last {
                    loop {
                        let c = self.dragged_cells.borrow()[i.wrap::<usize>()];
                        let id = c.x.wrapping_add(c.y << 16);
                        let (pa, pc, pd) = (plane[0], plane[2], plane[3]);
                        self.get_cell_info(id, |cell| {
                            for k in 0..4 {
                                let xf = cell.x().wrapping_add(K_X_OFFSET_FOR_VERT[k]).to_f32_lossy();
                                let m = self.cell_width();
                                let zf = cell.z().wrapping_add(K_Z_OFFSET_FOR_VERT[k]).to_f32_lossy();
                                let mut y = (xf * m * pa + zf * m * pc + pd) * inv;
                                let e = self.placement_f32_01g(0x20);
                                let mut lo = y - e;
                                let mut hi = e + y;
                                let h = cell.height(k);
                                if lo > h {
                                    lo = h;
                                } else if h > hi {
                                    hi = h;
                                }
                                let mut mn = f32::from_bits(cell.word_at(0x70 + 8 * k));
                                if lo > mn {
                                    cell.set_word_at(0x70 + 8 * k, lo.to_bits());
                                    mn = lo;
                                }
                                let mx = f32::from_bits(cell.word_at(0x74 + 8 * k));
                                let mut span_lo = if hi < mx { hi } else { mx };
                                let span_hi = !(mn > span_lo) || !(mn - span_lo <= 0.01f32);
                                if mx > hi || !span_hi {
                                    if !span_hi {
                                        span_lo = mn;
                                    }
                                    cell.set_word_at(0x74 + 8 * k, span_lo.to_bits());
                                }
                                let h2 = cell.height(k);
                                if y > h2 {
                                    cell.set_word_at(0x90 + 8 * k, h2.to_bits());
                                } else {
                                    cell.set_word_at(0x90 + 8 * k, y.to_bits());
                                    y = h2;
                                }
                                cell.set_word_at(0x94 + 8 * k, y.to_bits());
                            }
                        })
                        .expect("GetCellInfo (the original dereferences the null)");
                        i += 1;
                        if (i.trunc::<u32>()) > self.dragged_steps.borrow()[step.wrap::<usize>()].last {
                            break;
                        }
                    }
                }
            }
            step += 1;
        }
    }

    /// Copies the elevation constraints of bridges into `out` as immovable portions. For each bridge, up to the first whose last step is not valid, a portion (its steps and altitude) is appended, and the cells of its steps receive the heights of the next piece and both ends of the height ranges.
    pub fn copy_bridge_elevation_constraints_into_cell_info(&self, out: &mut Vec<ImmovablePortion>) {
        let n = self.bridges.borrow().len();
        for bi in 0..n {
            let (first, last, bt, alt) = {
                let b = &self.bridges.borrow()[bi];
                (b.first_step.cast_signed(), b.last_step.cast_signed(), b.bridge_type, b.altitude)
            };
            if last >= self.valid_step_count() {
                return;
            }
            let t = self.type_info_index();
            let base = with_s_network_type_info(|v| v[t].bridge_types[(bt as isize).cast_unsigned()].floats_98[0]);
            let e = alt - base;
            out.push(ImmovablePortion { first_step: first, last_step: last, elevation0: e, elevation1: e });
            let mut st = first;
            if st > last {
                continue;
            }
            let mut piece = 0usize;
            loop {
                let s = self.dragged_steps.borrow()[(st as isize).cast_unsigned()];
                let mut i = i64::from(s.first.cast_signed());
                if s.first <= s.last {
                    loop {
                        let c = self.dragged_cells.borrow()[i.wrap::<usize>()];
                        let id = c.x.wrapping_add(c.y << 16);
                        let hs = self.bridges.borrow()[bi].pieces[piece].corner_heights;
                        self.get_cell_info(id, |cell| {
                            for (k, h) in hs.iter().enumerate() {
                                cell.set_word_at(0x74 + 8 * k, h.to_bits());
                                cell.set_word_at(0x70 + 8 * k, h.to_bits());
                                cell.set_word_at(0x60 + 4 * k, h.to_bits());
                            }
                        })
                        .expect("GetCellInfo (the original dereferences the null)");
                        piece += 1;
                        i += 1;
                        if (i.trunc::<u32>()) > self.dragged_steps.borrow()[(st as isize).cast_unsigned()].last {
                            break;
                        }
                    }
                }
                let more = st < self.bridges.borrow()[bi].last_step.cast_signed();
                st += 1;
                if !more {
                    break;
                }
            }
        }
    }

    /// Builds the cell infos for every cell of the valid steps of the current placement tiles. A cached cell is updated with the type's flag, marked as in use, given its step, marked as non-regular when the step is not regular, and its corner ranges are widened by a fixed offset around the stored height. A new cell gets its position, flag, step, kind markers, an unset marker, its four corner vertices (v, v + W, v + W + 1, v + 1, where W is the row stride), the terrain altitude per corner, and a fixed height range with a preset pair; it is then added to the cache. Kind 2 adds 0x80000 and kind 1 adds 0x40000 to the flags. Finally, the flooding altitude of each corner vertex (from the terrain and surface water) raises the minimum of its height range and the minimum of its height pair.
    pub fn create_cell_infos_for_current_placement_tiles(&self, network_type: u32) {
        let mut n = self.valid_step_count();
        if n <= 0 {
            return;
        }
        let flag = K_FLAG_FOR_NETWORK_TYPE[network_type as usize];
        let terrain = self.terrain();
        let water = ctx().surface_water();
        let mut step = 0i32;
        loop {
            let s = self.dragged_steps.borrow()[step.wrap::<usize>()];
            let mut i = i64::from(s.first.cast_signed());
            if s.first <= s.last {
                loop {
                    let c = self.dragged_cells.borrow()[i.wrap::<usize>()];
                    let (x, z) = (c.x, c.y);
                    let id = (z << 16).wrapping_add(x);
                    let kind_now = self.dragged_steps.borrow()[step.wrap::<usize>()].kind;
                    let e514 = self.placement_f32_01g(0x14);
                    let existed = self
                        .get_cell_info(id, |cell| {
                            cell.words_00[2] |= flag;
                            cell.words_18[0] = (cell.words_18[0] & !0xff) | 1;
                            cell.words_18[1] = step.cast_unsigned();
                            if kind_now != 0 {
                                cell.set_byte_at(0x5b, 1);
                            }
                            for k in 0..4 {
                                let h = cell.height(k);
                                cell.set_word_at(0x70 + 8 * k, (h - e514).to_bits());
                                let hi = h + e514;
                                cell.set_word_at(0x74 + 8 * k, hi.to_bits());
                                let h2 = cell.height(k);
                                cell.set_word_at(0x94 + 8 * k, h2.to_bits());
                                cell.set_word_at(0x90 + 8 * k, h2.to_bits());
                            }
                        })
                        .is_some();
                    if !existed {
                        let mut cell = NetworkCellInfo { words_00: [x, z, flag], ..Default::default() };
                        cell.words_18[0] = 1;
                        cell.words_18[1] = step.cast_unsigned();
                        cell.set_byte_at(0x59, 0);
                        cell.set_byte_at(0x5b, u8::from(s.kind != 0));
                        cell.set_byte_at(0x5c, 0);
                        cell.set_byte_at(0x5d, u8::from(s.kind == 3));
                        cell.set_byte_at(0x5e, 0);
                        cell.solved_cell_id = -1;
                        let w = self.vert_count_x();
                        let zw = (z.cast_signed()).wrapping_mul(w);
                        let v = zw.wrapping_add(x.cast_signed());
                        let verts = [
                            v,
                            v.wrapping_add(w),
                            w.wrapping_add(v).wrapping_add(1),
                            zw.wrapping_add(x.cast_signed()).wrapping_add(1),
                        ];
                        for (k, vv) in verts.iter().enumerate() {
                            cell.set_word_at(0xb0 + 4 * k, (*vv).cast_unsigned());
                        }
                        for (k, vv) in verts.iter().enumerate() {
                            let h = terrain.get_altitude_by_index(*vv);
                            cell.set_height(k, h);
                            let e540 = self.placement_f32_01g(0x40);
                            cell.set_word_at(0x70 + 8 * k, (h - e540).to_bits());
                            let hi = e540 + cell.height(k);
                            cell.set_word_at(0x74 + 8 * k, hi.to_bits());
                            cell.set_word_at(0x90 + 8 * k, 0xfdff_ffff);
                            cell.set_word_at(0x94 + 8 * k, 0x7dff_ffff);
                        }
                        self.store_cell_info(id, cell);
                    }
                    let kind = self.dragged_steps.borrow()[step.wrap::<usize>()].kind;
                    let extra = if kind == 2 {
                        0x8_0000
                    } else if kind == 1 {
                        0x4_0000
                    } else {
                        0
                    };
                    if extra != 0 {
                        self.world_cache.borrow_mut().get_cell(id).expect("cell").words_00[2] |= extra;
                    }
                    for k in 0..4 {
                        let v = self.world_cache.borrow_mut().get_cell(id).expect("cell").vertex(k);
                        let (mut vx, mut vz) = (0i32, 0i32);
                        terrain.get_vertex(v, &mut vx, &mut vz);
                        let wh = water.altitude_at_which_flooding_will_occur(vx, vz);
                        let mut wc = self.world_cache.borrow_mut();
                        let cell = wc.get_cell(id).expect("cell");
                        if wh > f32::from_bits(cell.word_at(0x70 + 8 * k)) {
                            cell.set_word_at(0x70 + 8 * k, wh.to_bits());
                        }
                        if wh > f32::from_bits(cell.word_at(0x90 + 8 * k)) {
                            cell.set_word_at(0x90 + 8 * k, wh.to_bits());
                        }
                    }
                    i += 1;
                    if (i.trunc::<u32>()) > self.dragged_steps.borrow()[step.wrap::<usize>()].last {
                        break;
                    }
                }
                n = self.valid_step_count();
            }
            step += 1;
            if step >= n {
                break;
            }
        }
    }

    /// Adds the intersection constraints to the satisfier `sat`.
    pub fn insert_intersection_constraints(&self, sat: &mut VertexHtConstraintSatisfier) {
        self.insert_intersection_constraints_with(&mut |op| apply_ht_op(sat, op));
    }

    /// Adds the intersection constraints as satisfier operations. For each intersection whose rule is in the intersection rules set, the cell info of its origin is looked up (result unused). Then, for each footprint cell that has a cell info, its four vertices are added to solve at their corner heights, along with the constraints from the rule's constraint map entry. Outside the map, the constraint is 0. The tool's type-info values are used for these.
    pub fn insert_intersection_constraints_with(&self, sat: &mut dyn FnMut(HtOp)) {
        let t = self.type_info_index();
        let (f16c, f170) = with_s_network_type_info(|v| (v[t].tan_scaled_80, v[t].tan_scaled_80_diag));
        let n = self.intersections.borrow().len();
        for ii in 0..n {
            let (rule, ox, oz) = {
                let it = &self.intersections.borrow()[ii];
                (it.rule, it.x, it.z)
            };
            let found = with_s_intersection_rules(|m| {
                m.get(&rule).map(|r| {
                    let fp: Vec<(i32, i32)> = r.footprint.iter().map(|p| (p.x, p.y)).collect();
                    (fp, r.constraints.clone(), r.constraint_width, r.constraint_origin.x, r.constraint_origin.y)
                })
            });
            let Some((fp, cons, w, cx, cy)) = found else { continue };
            let _ = self.get_cell_info(ox.wrapping_add(oz << 16).cast_unsigned(), |_| ());
            for (dx, dz) in fp {
                let idx = (cx.cast_unsigned()).wrapping_add(dx.cast_unsigned()).wrapping_add(
                    (w.cast_unsigned()).wrapping_mul((cy.cast_unsigned()).wrapping_add(dz.cast_unsigned())),
                );
                let kind = if (idx as usize) < cons.len() { cons[idx as usize] } else { 0 };
                let id = dx.wrapping_add(ox).wrapping_add(dz.wrapping_add(oz) << 16).cast_unsigned();
                let Some(c) = self.copy_cell_info(id) else { continue };
                for k in 0..4 {
                    sat(HtOp::AddVertex(c.vertex(k), c.height(k)));
                }
                let v = [c.vertex(0), c.vertex(1), c.vertex(2), c.vertex(3)];
                match kind {
                    1 => {
                        sat(HtOp::Equality(v[0], v[1]));
                        sat(HtOp::Equality(v[2], v[3]));
                        sat(HtOp::Slope(v[0], v[3], f16c));
                        sat(HtOp::Slope(v[1], v[2], f16c));
                    }
                    2 => {
                        sat(HtOp::Equality(v[0], v[3]));
                        sat(HtOp::Equality(v[1], v[2]));
                        sat(HtOp::Slope(v[0], v[1], f16c));
                        sat(HtOp::Slope(v[3], v[2], f16c));
                    }
                    3 => {
                        sat(HtOp::Equality(v[0], v[2]));
                        sat(HtOp::Slope(v[1], v[3], f170));
                    }
                    4 => {
                        sat(HtOp::Equality(v[1], v[3]));
                        sat(HtOp::Slope(v[0], v[2], f170));
                    }
                    5 => {
                        sat(HtOp::Equality(v[0], v[2]));
                        sat(HtOp::Slope(v[1], v[3], f170));
                        sat(HtOp::Smoothness(v[1], v[0], v[3], 0.0));
                    }
                    6 => {
                        sat(HtOp::Equality(v[1], v[3]));
                        sat(HtOp::Slope(v[0], v[2], f170));
                        sat(HtOp::Smoothness(v[0], v[1], v[2], 0.0));
                    }
                    7 => {
                        for j in 1..4 {
                            sat(HtOp::Equality(v[0], v[j]));
                        }
                    }
                    8 => {
                        sat(HtOp::Slope(v[0], v[1], f16c));
                        sat(HtOp::Slope(v[0], v[3], f16c));
                        sat(HtOp::Slope(v[1], v[2], f16c));
                        sat(HtOp::Slope(v[3], v[2], f16c));
                    }
                    _ => {}
                }
            }
        }
    }

    /// Checks whether the tiles can be supported on the terrain. The satisfier is reset with the full height range, filled, and solved. Returns false as soon as a vertex has no room.
    pub fn can_tiles_be_supported_on_terrain(&self, network_type: u32) -> bool {
        {
            let mut s = self.satisfier_328.borrow_mut();
            s.shutdown();
            s.init(-3.402_823_5e38, 3.402_823_5e38);
        }
        let ok = self.can_tiles_be_supported_on_terrain_with(
            network_type,
            &mut |op| apply_ht_op(&mut self.satisfier_328.borrow_mut(), op),
            &|v| self.satisfier_328.borrow().to_solve().contains(&v),
            &|v| self.satisfier_228.borrow().height(v),
        );
        if !ok {
            return false;
        }
        self.satisfier_328.borrow_mut().solve()
    }

    /// Fills the satisfier between init and solve. For each cell in the network-height set that has a cell info off the network height, each corner vertex gets its network height if known, otherwise its corner height, and its terrain altitude (added to solve when new). A vertex in the fixed set, or a cell marked as such, is fixed at its altitude. Otherwise the allowed range from altitude minus a minimum margin to the smaller of the height and altitude plus a maximum margin is checked. With a support structure (the solved cell's id, else the occupant's piece id), the low end is raised to the height minus a constant. Without one and without the marker, the range is just the height. An empty range fails, a single point is fixed, and otherwise the preferred value (altitude if marked, else the height) is given. Then the intersection constraints are inserted, and every vertex in the fixed set not yet to solve is fixed at its altitude.
    pub fn can_tiles_be_supported_on_terrain_with(
        &self,
        network_type: u32,
        sat: &mut dyn FnMut(HtOp),
        has_vert: &dyn Fn(i32) -> bool,
        height_228: &dyn Fn(i32) -> Option<f32>,
    ) -> bool {
        let (f8c, f90, fc8) = with_s_network_type_info(|v| {
            let ti = &v[network_type as usize];
            (ti.float_8c, ti.float_90, ti.float_c8)
        });
        let terrain = self.terrain();
        let ids: Vec<u32> = self.smoothing_cells.borrow().iter().copied().collect();
        for id in ids {
            let Some(cell) = self.copy_cell_info(id) else { continue };
            if cell.byte_at(0x5e) != 0 {
                continue;
            }
            for k in 0..4 {
                let v = cell.vertex(k);
                let l30 = height_228(v).unwrap_or_else(|| cell.height(k));
                let alt = terrain.get_altitude_by_index(v);
                if !has_vert(v) {
                    sat(HtOp::AddVertex(v, alt));
                }
                if self.smoothing_verts.borrow().contains(&(v.cast_unsigned())) {
                    sat(HtOp::Fixed(v, alt));
                    continue;
                }
                if cell.byte_at(0x5b) != 0 && cell.byte_at(0x59) != 0 {
                    sat(HtOp::Fixed(v, alt));
                    continue;
                }
                let lo = alt - f90;
                let hi = f8c + alt;
                let top = if l30 < hi { l30 } else { hi };
                let support = if cell.solved_cell_id >= 0 {
                    Some(self.solved_cells.borrow()[cell.solved_cell_id.wrap::<usize>()].id)
                } else {
                    cell.occupant.as_ref().map(|o| o.piece_id().cast_unsigned())
                };
                let info = support.and_then(|sid| self.get_support_structure_info(sid));
                let (lo2, hi2) = if info.is_some() {
                    let a = l30 - fc8;
                    let x = if a > lo { a } else { lo };
                    if x > top {
                        return false;
                    }
                    (x, top)
                } else if cell.byte_at(0x5b) == 0 {
                    if l30 > top {
                        return false;
                    }
                    (l30, l30)
                } else {
                    (lo, top)
                };
                if lo2 == hi2 {
                    sat(HtOp::Fixed(v, hi2));
                } else {
                    sat(HtOp::Range(v, lo2, hi2));
                    sat(HtOp::Preferred(v, if cell.byte_at(0x5b) != 0 { alt } else { l30 }));
                }
            }
        }
        self.insert_intersection_constraints_with(sat);
        let verts: Vec<u32> = self.smoothing_verts.borrow().iter().copied().collect();
        for v in verts {
            let v = v.cast_signed();
            if !has_vert(v) {
                let a = terrain.get_altitude_by_index(v);
                sat(HtOp::AddVertex(v, a));
                sat(HtOp::Fixed(v, a));
            }
        }
        true
    }
}

#[cfg(test)]
mod tests_puzzle_te;

/// Unit static initialization. The 24 rules keys are the `network_rules_key(n)` instances in `RELOAD_TABLE`, and the three others are the `*_RULES_RES_KEY` constants. The intersection rules set starts empty with a max load factor of 1.0, and its destructor is registered to run at exit. The 13 network type infos are created from their defaults, and their array destructor ([`global_array_dtor_s_network_type_info`]) is registered at exit. Thread-local storage starts in this state, and this resets it to that state.
pub fn global_init_network_tool_cpp() {
    with_s_intersection_rules(|m| *m = framework::libcxx::UnorderedMap::new());
    NETWORK_TYPE_INFO.with(|v| {
        let mut v = v.borrow_mut();
        v.clear();
        v.extend((0..13).map(|_| crate::network_tool_read_data::NetworkTypeInfo::new()));
    });
}

/// Destructor run at exit for the network type info array. It destroys the 13 entries from last to first, popping each. The array is left empty, and its memory is left allocated.
pub fn global_array_dtor_s_network_type_info() {
    NETWORK_TYPE_INFO.with(|v| while v.borrow_mut().pop().is_some() {});
}

thread_local! {
    /// Thread-local flag recording whether the step bound's pen direction is x. Set by `compute_dragged_cells`.
    static PEN_DIR_IS_X: Cell<bool> = const { Cell::new(false) };
}

/// Returns whether the step bound's pen direction is x.
pub fn step_bound_pen_dir_is_x() -> bool {
    PEN_DIR_IS_X.with(std::cell::Cell::get)
}

/// Step bound: the [min, max] of the minor coordinate one step covers. Resizing a vector of these value-initializes each to {0, 0}. A new step starts as {100000, -100000}.
#[derive(Clone, Copy, Default)]
struct StepBound {
    min: i32,
    max: i32,
}

const STEP_BOUND_EMPTY: StepBound = StepBound { min: 100_000, max: -100_000 };

impl StepBound {
    /// `+= d` on the min when d < 0, else on the max (the `cmovs` of the grouping widening).
    fn widen(&mut self, d: i32) {
        if d < 0 {
            self.min = self.min.wrapping_add(d);
        } else {
            self.max = self.max.wrapping_add(d);
        }
    }
}

/// The flag bits tested on an existing road or highway cell next to the drag end:
/// 4 for dx > 0, 0x40000 for dx < 0, 0x4000000 for dz < 0, 0x400 for dz > 0.
fn auto_connect_edge_mask(dx: i32, dz: i32) -> u32 {
    let mut m: u32 = ((dx.cast_unsigned()) >> 13) & 0x40000;
    if dx > 0 {
        m += 4;
    }
    if dz < 0 {
        m |= 0x0400_0000;
    }
    if dz > 0 {
        m |= 0x400;
    }
    m
}

impl NetworkTool {
    /// Returns whether the terrain is acceptable for a cell. True when the terrain has no water in the cell. Otherwise true when the cell info at `(z << 16) + x` exists and its marker byte is set.
    pub fn is_terrain_ok(&self, x: u32, z: u32) -> bool {
        if !self.terrain().cell_has_water(x, z) {
            return true;
        }
        self.get_cell_info((z << 16).wrapping_add(x), |c| c.byte_at(0x5e) != 0).unwrap_or(false)
    }

    /// Checks the starting conditions for placement. Returns true when not stopped by water. Otherwise the first dragged cell must pass `is_terrain_ok`; if it does not, `count` is set to 0 and the result is false. With no dragged cell, this panics.
    pub fn identify_starting_conditions(&self, count: &mut i32) -> bool {
        if !self.hooks().is_stopped_by_water(self) {
            return true;
        }
        let c = self.dragged_cells.borrow()[0];
        if self.is_terrain_ok(c.x, c.y) {
            return true;
        }
        *count = 0;
        false
    }

    /// Checks the terrain for placement. Returns true when not stopped by water. Otherwise, for steps 0..`count` (re-read each time) of kind 0, every cell from `first` to `last` (unsigned) must pass `is_terrain_ok`; the first failing one sets `count` to its step and returns false. Then, for each entry of the extra list whose cell passes `is_terrain_ok`, `count` is set to 0 and false is returned. This test is inverted there. Otherwise returns true.
    pub fn check_for_good_terrain(&self, count: &mut i32) -> bool {
        if !self.hooks().is_stopped_by_water(self) {
            return true;
        }
        let mut i: i64 = 0;
        while i < i64::from(*count) {
            let s = self.dragged_steps.borrow()[i.wrap::<usize>()];
            if s.kind == 0 && s.first <= s.last {
                let mut k = s.first;
                let mut idx = i64::from(s.first.cast_signed());
                loop {
                    let c = self.dragged_cells.borrow()[idx.wrap::<usize>()];
                    if !self.is_terrain_ok(c.x, c.y) {
                        *count = i.trunc::<i32>();
                        return false;
                    }
                    idx += 1;
                    k = k.wrapping_add(1);
                    if self.dragged_steps.borrow()[i.wrap::<usize>()].last < k {
                        break;
                    }
                }
            }
            i += 1;
        }
        let reserved = self.reserved_tile_checks.borrow().clone();
        for r in &reserved {
            if self.is_terrain_ok(r.x.cast_unsigned(), r.z.cast_unsigned()) {
                *count = 0;
                return false;
            }
        }
        true
    }

    /// Tests for an auto-connect occupant. Builds a filter over the placed network occupants and returns whether the first occupant at the city cell (x, z) matching that filter exists. The occupant and filter are released by dropping their reference counts.
    pub fn test_for_auto_connect_occupant(&self, x: i32, z: i32) -> bool {
        let filter: Rc<dyn OccupantFilterInterface> =
            crate::network_tool_placement::PlacedNetworkOccupantFilter::new(self.occupant_filter.borrow().as_ref());
        let om = self.occupant_manager.borrow().clone().expect("cSC4NetworkTool+0x88 (occupant manager)");
        let mut occ: Option<Rc<dyn OccupantInterface>> = None;
        om.get_first_occupant_by_standard_city_cell_filter(&mut occ, x, z, Some(&filter))
    }

    /// Places all segments of the drag. A flag is cleared while this runs and restored at the end. The reload check runs first. For types other than pipe, power line and subway, a construction crew is created, given a reference, and initialized with the type's values. Then for each consecutive pair of anchor points (the count is taken once, the points are re-read each time), the network line is drawn on copies, cell previews are cleared, and the network is placed. Last, the crew begins construction and is released. The crew's hooks come from [`NetworkToolHooks::construction_crew_hooks`].
    pub fn place_all_segments(&self, build: bool, connect_neighbors: bool, retry_neighbors: bool, network_type: u32) {
        let hooks = self.hooks();
        let saved = self.fail_on_solve_failure();
        self.store_fail_on_solve_failure(0);
        self.reload_check();
        let crew = if build && network_type <= 12 && (0x1f4f_u32 >> network_type) & 1 != 0 {
            let crew = crate::network_construction_crew::NetworkConstructionCrew::new_rc();
            let crew_hooks = hooks.construction_crew_hooks(self);
            let t = network_type as usize;
            let kind = with_s_network_type_ids(|ids| ids[t].pen_width);
            let (speed, rate, va, vb, path) = with_s_network_type_info(|v| {
                let ti = &v[t];
                (ti.float_128, ti.float_12c, ti.value_130, ti.value_134, ti.value_138)
            });
            crew.init(&*crew_hooks, kind, speed, rate, va, vb, PathInfoPathType(path));
            Some((crew, crew_hooks))
        } else {
            None
        };
        let n = (self.anchor_points.borrow().len().trunc::<i32>()).wrapping_sub(1);
        if n > 0 {
            let mut i: usize = 1;
            loop {
                let (mut p0, mut p1) = {
                    let ap = self.anchor_points.borrow();
                    (GridPoint { x: ap[i - 1].x, y: ap[i - 1].y }, GridPoint { x: ap[i].x, y: ap[i].y })
                };
                hooks.draw_network_line(self, &mut p0, &mut p1, connect_neighbors, network_type);
                hooks.clear_cell_previews(self);
                self.place_network(
                    build,
                    crew.as_ref().map(|(c, h)| (&**c, &**h)),
                    connect_neighbors,
                    retry_neighbors,
                    network_type,
                );
                if n.cast_unsigned() as usize == i {
                    break;
                }
                i += 1;
            }
        }
        if let Some((crew, crew_hooks)) = crew {
            crew.begin_construction(&*crew_hooks);
        }
        self.store_fail_on_solve_failure(saved);
    }

    /// The occupant of cell (x, z) through `filter` on `occupant_manager` and, when it answers
    /// as a network occupant, its edge types flag for the type.
    fn dragged_end_flags(
        &self,
        om: &dyn OccupantManagerInterface,
        filter: &Rc<dyn OccupantFilterInterface>,
        x: i32,
        z: i32,
        t: u32,
    ) -> (bool, Option<u32>) {
        let mut occ: Option<Rc<dyn OccupantInterface>> = None;
        let hit = om.get_first_occupant_by_standard_city_cell_filter(&mut occ, x, z, Some(filter));
        let flags = occ
            .and_then(|o| o.as_network_occupant())
            .map(|n| n.get_edge_types_flag(NetworkManager_eNetworkType(t)).cast_unsigned());
        (hit, flags)
    }

    fn cell_xz(&self, i: u32) -> (i32, i32) {
        let c = self.dragged_cells.borrow()[i as usize];
        (c.x.cast_signed(), c.y.cast_signed())
    }

    /// Computes the cells covered by a drag from `start` to `end`. The walk moves one cell per step, along z when |dx| <= |dz| unless the last move was z and |dx| == |dz|. It keeps the min and max of the minor coordinate per step: x moves start a new step unless `pen_dir_is_x`, z moves unless `a5`, up to a fixed number of steps. When the type's first parameter is 2 or more, straight steps widen toward the side given by another parameter. When the second is 2 or more, diagonal steps widen similarly (the first and last only when a single cell, or the first when straight > 0). The steps and cells are stored, with the major coordinate advancing from `start` by 1 per step. When the first parameter is 2 or more, the occupants at the ends of the first step and their edge bits (connect, and two other masks) can shift all cells by one (only when the last stays in the city), and start and end move toward the free side. When the first parameter is 1 and there are more than two steps (or two straight), at each end the cell one step out that should auto-connect, or an existing road or highway cell with the matching edge bit (at the start for roads, at the end for all but streets), causes the first or last step to be repeated one step out as a new step. A single-cell step is replaced instead. The step count increases by one, and the second count too when not 0. The occupant and filter are released by dropping their reference counts.
    pub fn compute_dragged_cells(
        &self,
        start: &mut GridPoint<u32>,
        end: &mut GridPoint<u32>,
        pen_dir_is_x: i32,
        skip_z_steps: i32,
        network_type: u32,
    ) {
        let hooks = self.hooks();
        let mut x = start.x.cast_signed();
        let mut z = start.y.cast_signed();
        let mut bounds = vec![StepBound::default(); (i64::from(self.total_step_count()) + 1).wrap::<usize>()];
        PEN_DIR_IS_X.with(|b| b.set(pen_dir_is_x != 0));
        bounds[0] = STEP_BOUND_EMPTY;
        let mut step: u32 = 0;
        let mut last_x = true;
        loop {
            let b = &mut bounds[step as usize];
            let v = if pen_dir_is_x == 0 { z } else { x };
            if b.min > v {
                b.min = v;
            }
            if b.max < v {
                b.max = v;
            }
            let dx = (end.x.cast_signed()).wrapping_sub(x);
            if dx == 0 && end.y.cast_signed() == z {
                break;
            }
            if step == self.total_step_count().cast_unsigned() {
                break;
            }
            let adx = dx.wrapping_abs().cast_unsigned();
            let dz = (end.y.cast_signed()).wrapping_sub(z);
            let adz = dz.wrapping_abs().cast_unsigned();
            if adx <= adz && (last_x || adx < adz) {
                z = z.wrapping_add(if dz > 0 { 1 } else { -1 });
                last_x = false;
                if skip_z_steps != 0 {
                    continue;
                }
            } else {
                x = x.wrapping_add(if dx <= 0 { -1 } else { 1 });
                last_x = true;
                if pen_dir_is_x != 0 {
                    continue;
                }
            }
            step = step.wrapping_add(1);
            bounds[step as usize] = STEP_BOUND_EMPTY;
        }

        // The grouping widening (from `type_info`).
        let t = network_type as usize;
        let ids = with_s_network_type_ids(|v| v[t]);
        let fe4 = self.drag_direction_after_straight();
        let side = |g: u32| -> i32 {
            let flip = if pen_dir_is_x == 0 { (fe4 | 2) == 3 } else { fe4 == 1 || fe4 == 7 };
            if flip { 1i32.wrapping_sub(g.cast_signed()) } else { (g.cast_signed()).wrapping_sub(1) }
        };
        if ids.pen_width >= 2 {
            let d = side(ids.pen_width);
            let mut i: u32 = 0;
            while i < self.straight_step_count().cast_unsigned() {
                bounds[i as usize].widen(d);
                i += 1;
            }
        }
        if ids.pen_height >= 2 {
            let d = side(ids.pen_height);
            let total = self.total_step_count();
            let straight = self.straight_step_count();
            if total > straight {
                let s = (straight as isize).cast_unsigned();
                if straight > 0 || bounds[s].min == bounds[s].max {
                    bounds[s].widen(d);
                }
                let last = total.wrapping_sub(1);
                let mut i = (straight.cast_unsigned()).wrapping_add(1);
                if i < last.cast_unsigned() {
                    let n = total.wrapping_sub(2).wrapping_sub(straight);
                    let mut k = 0;
                    loop {
                        bounds[i as usize].widen(d);
                        i = i.wrapping_add(1);
                        k += 1;
                        if k == n {
                            break;
                        }
                    }
                }
                let l = (last as isize).cast_unsigned();
                if bounds[l].min == bounds[l].max {
                    bounds[l].widen(d);
                }
            }
        }

        // The steps and their cells.
        let total = self.total_step_count();
        self.dragged_steps.borrow_mut().resize((total as isize).cast_unsigned(), DraggedStep::default());
        let (end_major, start_major) = if pen_dir_is_x == 0 { (end.x, start.x) } else { (end.y, start.y) };
        let sign: i32 = if end_major > start_major { 1 } else { -1 };
        if total != 0 {
            let mut s: u32 = 0;
            let mut cell: u32 = 0;
            loop {
                let b = bounds[s as usize];
                let span = b.max.wrapping_sub(b.min);
                self.dragged_steps.borrow_mut()[s as usize] =
                    DraggedStep { first: cell, last: (span.cast_unsigned()).wrapping_add(cell), kind: 0 };
                let major =
                    (start_major.cast_signed()).wrapping_add((s.cast_signed()).wrapping_mul(sign)).cast_unsigned();
                let mut k: i32 = -1;
                while k < span {
                    let minor = k.wrapping_add(b.min).wrapping_add(1).cast_unsigned();
                    let p = if pen_dir_is_x == 0 {
                        GridPoint { x: major, y: minor }
                    } else {
                        GridPoint { x: minor, y: major }
                    };
                    self.dragged_cells.borrow_mut().push(p);
                    k += 1;
                }
                cell = (span.cast_unsigned()).wrapping_add(cell).wrapping_add(1);
                s += 1;
                if s >= self.total_step_count().cast_unsigned() {
                    break;
                }
            }
        }
        drop(bounds);

        if ids.pen_width >= 2 {
            self.shift_dragged_cells_for_auto_connect(start, end, network_type);
        }
        if ids.pen_width == 1 {
            let total = self.total_step_count();
            if total > 2 || (total == 2 && total == self.straight_step_count()) {
                let _filter: Rc<dyn OccupantFilterInterface> =
                    crate::network_tool_placement::PlacedNetworkOccupantFilter::new(
                        self.occupant_filter.borrow().as_ref(),
                    );
                self.extend_dragged_start(&*hooks, network_type);
                self.extend_dragged_end(&*hooks, network_type);
            }
        }
    }

    /// Shifts the dragged cells for auto-connect when the first parameter is 2 or more. Occupants at the ends of the first step and their edge bits (connect, and two other masks) decide whether all cells shift by one cell, only when the last stays in the city. The start and end then move toward the free side.
    fn shift_dragged_cells_for_auto_connect(&self, start: &mut GridPoint<u32>, end: &mut GridPoint<u32>, t: u32) {
        let filter: Rc<dyn OccupantFilterInterface> =
            crate::network_tool_placement::PlacedNetworkOccupantFilter::new(self.occupant_filter.borrow().as_ref());
        let om = self.occupant_manager.borrow().clone().expect("cSC4NetworkTool+0x88 (occupant manager)");
        let s0 = self.dragged_steps.borrow()[0];
        let mut a = self.cell_xz(s0.first);
        let mut b = self.cell_xz(s0.last);
        let (mut hit_a, fa) = self.dragged_end_flags(&*om, &filter, a.0, a.1, t);
        let (mut connect, mut f17, mut any) = (false, false, false);
        if let Some(f) = fa {
            connect = f & 0x0400_0400 != 0;
            f17 = (f >> 17) & 1 != 0;
            any = f & 0x0404_0404 != 0;
        }
        let (mut hit_b, fb) = self.dragged_end_flags(&*om, &filter, b.0, b.1, t);
        if let Some(f) = fb {
            connect |= f & 0x0400_0400 != 0;
            f17 |= (f >> 17) & 1 != 0;
            any |= f & 0x0404_0404 != 0;
        }
        if !any {
            let all_straight = self.total_step_count() <= self.straight_step_count();
            hit_a &= all_straight;
            hit_b &= all_straight;
        }
        let (mut sx, mut sz) = (0i32, 0i32);
        if hit_a != hit_b {
            let get = |p: (i32, i32)| -> bool {
                let mut occ: Option<Rc<dyn OccupantInterface>> = None;
                om.get_first_occupant_by_standard_city_cell_filter(&mut occ, p.0, p.1, Some(&filter))
            };
            if connect && self.total_step_count() > self.straight_step_count() {
                let s1 = self.dragged_steps.borrow()[1];
                if f17 {
                    a = self.cell_xz(s0.last);
                    b = self.cell_xz(s1.last);
                    hit_a = get(a);
                    hit_b = get(b);
                } else {
                    b = self.cell_xz(s1.first);
                    hit_b = get(b);
                }
            }
            if hit_a != hit_b {
                let (dx, dz, from) = if hit_a {
                    (a.0.wrapping_sub(b.0), a.1.wrapping_sub(b.1), a)
                } else {
                    (b.0.wrapping_sub(a.0), b.1.wrapping_sub(a.1), b)
                };
                if get((from.0.wrapping_add(dx), from.1.wrapping_add(dz))) {
                    sx = dx;
                    sz = dz;
                }
            }
        }
        if (sx | sz) != 0 {
            {
                let mut cells = self.dragged_cells.borrow_mut();
                let n = cells.len();
                let last = cells[n.wrapping_sub(1)];
                let lx = (last.x.cast_signed()).wrapping_add(sx);
                if lx >= 0 {
                    let lz = (last.y.cast_signed()).wrapping_add(sz);
                    if lz >= 0
                        && (lx.cast_unsigned()) < self.cell_count_x()
                        && (lz.cast_unsigned()) < self.cell_count_z()
                        && n.trunc::<i32>() > 0
                    {
                        for c in cells.iter_mut() {
                            c.x = c.x.wrapping_add(sx.cast_unsigned());
                            c.y = c.y.wrapping_add(sz.cast_unsigned());
                        }
                    }
                }
            }
            start.x = start.x.wrapping_add(sx.cast_unsigned());
            start.y = start.y.wrapping_add(sz.cast_unsigned());
            end.x = end.x.wrapping_add(sx.cast_unsigned());
            end.y = end.y.wrapping_add(sz.cast_unsigned());
        }
    }

    /// Whether `ComputeDraggedCells` extends the drag into cell (x, z): `ShouldAutoConnect` and
    /// `TestForAutoConnectOccupant`, or (`check_cell`) a road/highway cell with the edge bit.
    fn auto_connect_wanted(
        &self,
        hooks: &dyn NetworkToolHooks,
        x: u32,
        z: u32,
        dx: i32,
        dz: i32,
        check_cell: bool,
    ) -> bool {
        let mut hit = hooks.should_auto_connect(self)
            && hooks.test_for_auto_connect_occupant(self, x.cast_signed(), z.cast_signed());
        if check_cell
            && let Some((types, f54)) = self
                .get_cell_info((z << 16).wrapping_add(x), |c| (c.network_types(), c.neighborhood_54.0.cast_unsigned()))
            && types & 0x1044 != 0
            && f54 & auto_connect_edge_mask(dx, dz) != 0
        {
            hit = true;
        }
        hit
    }

    /// Extends the start of a drag for auto-connect, in the case where the first parameter is 1. The first step is extended outward toward a neighboring road or occupant that should auto-connect.
    fn extend_dragged_start(&self, hooks: &dyn NetworkToolHooks, t: u32) {
        let all = self.total_step_count() == self.straight_step_count();
        let (s0, hi, lo) = {
            let st = self.dragged_steps.borrow();
            if all { (st[0].first, st[0].first, st[1].first) } else { (st[0].first, st[1].first, st[2].first) }
        };
        let (hx, hz) = self.cell_xz(hi);
        let (lx, lz) = self.cell_xz(lo);
        let dx = hx.wrapping_sub(lx);
        let (s0x, s0z) = self.cell_xz(s0);
        let nx = s0x.wrapping_add(dx).cast_unsigned();
        if self.cell_count_x() <= nx {
            return;
        }
        let dz = (hz.cast_unsigned()).wrapping_sub(lz.cast_unsigned());
        let nz = (s0z.cast_unsigned()).wrapping_add(dz);
        if self.cell_count_z() <= nz {
            return;
        }
        if !self.auto_connect_wanted(hooks, nx, nz, dx, dz.cast_signed(), t == 0) {
            return;
        }
        let straight = self.straight_step_count();
        let mut replaced: u32 = 0;
        if straight == 0 {
            let s = self.dragged_steps.borrow()[0];
            if s.first == s.last {
                self.dragged_cells.borrow_mut()[s.first as usize] = GridPoint { x: nx, y: nz };
                replaced = 1;
            }
        }
        let sv = self.dragged_steps.borrow()[replaced as usize];
        let count = sv.last.wrapping_add(1).wrapping_sub(sv.first).cast_signed();
        let mut k = 0;
        while k < count {
            let mut cells = self.dragged_cells.borrow_mut();
            let c = cells[(sv.last.cast_signed() as isize).cast_unsigned()];
            let p = GridPoint { x: (c.x.cast_signed()).wrapping_add(dx).cast_unsigned(), y: dz.wrapping_add(c.y) };
            cells.insert(replaced as usize, p);
            k += 1;
        }
        let mut i = replaced.cast_signed();
        while i < self.total_step_count() {
            let mut st = self.dragged_steps.borrow_mut();
            st[i.wrap::<usize>()].first = st[i.wrap::<usize>()].first.wrapping_add(count.cast_unsigned());
            st[i.wrap::<usize>()].last = st[i.wrap::<usize>()].last.wrapping_add(count.cast_unsigned());
            i += 1;
        }
        {
            let mut st = self.dragged_steps.borrow_mut();
            let kind = st[0].kind;
            st.insert(
                replaced as usize,
                DraggedStep {
                    first: replaced,
                    last: replaced.wrapping_add(count.cast_unsigned()).wrapping_sub(1),
                    kind,
                },
            );
        }
        if straight != 0 {
            self.store_straight_step_count(self.straight_step_count() + 1);
        }
        self.store_total_step_count(self.total_step_count() + 1);
    }

    /// Extends the end of a drag for auto-connect, in the case where the first parameter is 1. The last step is extended outward toward a neighboring road or occupant that should auto-connect.
    fn extend_dragged_end(&self, hooks: &dyn NetworkToolHooks, t: u32) {
        let all = self.total_step_count() == self.straight_step_count();
        let (sl, hi, lo) = {
            let st = self.dragged_steps.borrow();
            let n = (st.len().trunc::<u32>()).cast_signed() as isize;
            let at = |k: isize| st[(n + k).cast_unsigned()].first;
            if all { (at(-1), at(-1), at(-2)) } else { (at(-1), at(-2), at(-3)) }
        };
        let (hx, hz) = self.cell_xz(hi);
        let (lx, lz) = self.cell_xz(lo);
        let dx = hx.wrapping_sub(lx);
        let (slx, slz) = self.cell_xz(sl);
        let nx = slx.wrapping_add(dx);
        if self.cell_count_x() <= nx.cast_unsigned() {
            return;
        }
        let dz = hz.wrapping_sub(lz);
        let nz = slz.wrapping_add(dz);
        if self.cell_count_z() <= nz.cast_unsigned() {
            return;
        }
        if !self.auto_connect_wanted(hooks, nx.cast_unsigned(), nz.cast_unsigned(), dx, dz, t != 3) {
            return;
        }
        let straight = self.straight_step_count();
        let mut replaced: u32 = 0;
        if straight == 0 {
            let s = *self.dragged_steps.borrow().last().expect("steps");
            if s.first == s.last {
                self.dragged_cells.borrow_mut()[s.first as usize] =
                    GridPoint { x: nx.cast_unsigned(), y: nz.cast_unsigned() };
                replaced = 1;
            }
        }
        let total = self.total_step_count();
        let sv = self.dragged_steps.borrow()
            [(total.wrapping_sub(replaced.cast_signed()).wrapping_sub(1) as isize).cast_unsigned()];
        let count = sv.last.wrapping_add(1).wrapping_sub(sv.first).cast_signed();
        if count > 0 {
            let base = i64::from(sv.first.cast_signed());
            for m in 0..i64::from(count) {
                let mut cells = self.dragged_cells.borrow_mut();
                let c = cells[(base + m).wrap::<usize>()];
                let p = GridPoint {
                    x: (c.x.cast_signed()).wrapping_add(dx).cast_unsigned(),
                    y: (dz.cast_unsigned()).wrapping_add(c.y),
                };
                let pos = cells.len() - replaced as usize;
                cells.insert(pos, p);
            }
        }
        let mut i =
            (self.dragged_steps.borrow().len().trunc::<u32>().cast_signed()).wrapping_sub(replaced.cast_signed());
        if self.total_step_count() > i {
            loop {
                let mut st = self.dragged_steps.borrow_mut();
                st[i.wrap::<usize>()].first = st[i.wrap::<usize>()].first.wrapping_add(count.cast_unsigned());
                st[i.wrap::<usize>()].last = st[i.wrap::<usize>()].last.wrapping_add(count.cast_unsigned());
                drop(st);
                i += 1;
                if i >= self.total_step_count() {
                    break;
                }
            }
        }
        let ncells = (self.dragged_cells.borrow().len().trunc::<u32>()).wrapping_sub(replaced);
        {
            let mut st = self.dragged_steps.borrow_mut();
            let kind = st[0].kind;
            let pos = st.len() - replaced as usize;
            st.insert(
                pos,
                DraggedStep { first: ncells.wrapping_sub(count.cast_unsigned()), last: ncells.wrapping_sub(1), kind },
            );
        }
        if straight != 0 {
            self.store_straight_step_count(self.straight_step_count() + 1);
        }
        self.store_total_step_count(self.total_step_count() + 1);
    }
}

#[cfg(test)]
mod tests_dragged_cells;

/// One element of the edge-mark list (24 bytes). It holds the cell id and the edges that marking neighbor connections ORs into the tool type's neighborhood. The other fields are not read there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NeighborEdgeMark {
    pub cell: u32,
    pub edges: u32,
    pub connection_rest: [u32; 4],
}

/// Priority of each network type for resolving multi-type intersections.
pub const K_NETWORK_MULTITYPE_PRIORITY: [i32; 13] = [3, 5, 6, 2, 1, 0, 4, 1, 7, 7, 3, 0, 5];

/// The texture key `AddCellPreview` builds (the 64-bit immediate `0x1abe787d_7ab50e44`).
pub const CELL_PREVIEW_TEXTURE_TYPE: u32 = 0x7ab5_0e44;
pub const CELL_PREVIEW_TEXTURE_GROUP: u32 = 0x1abe_787d;

/// One bit per edge whose low two bits are both 3, packed into a small mask. Used when solving multi-type intersections.
fn edge_bits_01a(nb: u32) -> u32 {
    ((nb & 0x0303_0303).wrapping_add(0x0303_0303) & 0x0404_0404).wrapping_mul(12_782_640) >> 24
}

/// `((v >> 1 | v) & 0x01010101) * 3 & (v ^ w)` is 0: `w` has the same low two bits as `v` on every
/// edge `v` uses.
fn same_edges_01a(v: u32, w: u32) -> bool {
    (((v >> 1) | v) & 0x0101_0101).wrapping_mul(3) & (v ^ w) == 0
}

/// `(x + 0x0f0f0f0f >> 4 & 0x01010101) * 5 * 3`: 0xf on every edge byte of `x` with a bit set in
/// the low nibble (`ApplyNetworkRules`).
fn nibble_mask_01a(x: u32) -> u32 {
    ((x.wrapping_add(0x0f0f_0f0f) >> 4) & 0x0101_0101).wrapping_mul(5).wrapping_mul(3)
}

impl NetworkTool {
    /// Returns the first network type (0 to 11) whose flag mask shares a bit with `flag`. Returns 12 when none match; the 13th entry is never tested.
    pub fn get_network_type_from_flag(network_flags: u32) -> u32 {
        for (i, f) in K_FLAG_FOR_NETWORK_TYPE.iter().enumerate().take(12) {
            if f & network_flags != 0 {
                return i.trunc::<u32>();
            }
        }
        12
    }

    /// Appends an additional-draw record (x, z, edges, type, and two flag bytes) to the tile's list.
    pub fn add_edges_to_tile(&self, x: i32, z: i32, edges: u32, network_type: u32, f10: u8, f11: u8) {
        self.reserved_tile_checks.borrow_mut().push(ReservedTileCheck {
            x,
            z,
            edges,
            network_type,
            one_way_value: f10,
            one_way_mask: f11,
        });
    }

    /// For each mark, when an edge of the cell's neighborhood for the tool type has value 2, every edge bit at position 8k moves to 8k+1. The mark is `ORed` into that neighborhood and the cell's edge word is recomputed. The list is then emptied. The cell info is not looked up first.
    pub fn mark_neighbor_connections(&self) {
        let mut marks = std::mem::take(&mut *self.neighbor_edge_marks.borrow_mut());
        for m in &mut marks {
            let t = self.network_type() as usize;
            self.get_cell_info(m.cell, |c| {
                let edge_bits = c.neighborhoods[t].0.cast_unsigned();
                if (edge_bits & 3) == 2
                    || (edge_bits & 0x300) == 0x200
                    || (edge_bits & 0x300_0000) == 0x200_0000
                    || (edge_bits & 0x3_0000) == 0x2_0000
                {
                    let mut bit = 1u32;
                    while bit != 0 {
                        if m.edges & bit != 0 {
                            m.edges = (m.edges & !bit) | (bit << 1);
                        }
                        bit <<= 8;
                    }
                }
                c.neighborhoods[t] = TileNeighborhoodCompact((m.edges | edge_bits).cast_signed());
                recompute_edges_01f(c);
            })
            .expect("MarkNeighborConnections: GetCellInfo null (the original does not test)");
        }
        marks.clear();
        *self.neighbor_edge_marks.borrow_mut() = marks;
    }

    /// Chooses which quad triangles to draw. Without network flag 0x40000000, `SetNetworkFlag` sets 0x2000000 and 0x4000000. Otherwise the whole neighborhood word decides: it sets `0x100_0000`, sets one of 0x2000000/0x4000000 and clears the other. This is a flattened lookup. Any other word sets both 0x2000000 and 0x4000000.
    pub fn set_quad_triangles_to_draw(&self, occ: &dyn NetworkOccupantInterface, nb: &TileNeighborhoodCompact) {
        const A: u32 = 0x0100_0000;
        const B: u32 = 0x0200_0000;
        const C: u32 = 0x0400_0000;
        if !occ.has_network_flag(0x4000_0000) {
            occ.set_network_flag(B);
            occ.set_network_flag(C);
            return;
        }
        match nb.0 {
            0x9 | 0x301 | 0x309 | 0xb00 | 0xb01 => {
                occ.set_network_flag(A);
                occ.set_network_flag(B);
                occ.clear_network_flag(C);
            }
            0x900 | 0x3_0100 | 0x3_0900 | 0xb_0000 | 0xb_0100 => {
                occ.set_network_flag(C);
                occ.clear_network_flag(B);
            }
            0x9_0000 | 0x301_0000 | 0x309_0000 | 0xb00_0000 | 0xb01_0000 => {
                occ.set_network_flag(A);
                occ.set_network_flag(C);
                occ.clear_network_flag(B);
            }
            0xb | 0x100_0003 | 0x100_000b | 0x900_0000 | 0x900_0003 => {
                occ.set_network_flag(B);
                occ.clear_network_flag(C);
            }
            _ => {
                occ.set_network_flag(B);
                occ.set_network_flag(C);
            }
        }
    }

    /// Adds a preview for a cell. Does nothing when the cell's flag is 0. The preview texture comes from the network's map preview for the type id and rotation, replacing any previous one, and is colored 0xff664d00 when the cell's marker is 0, or 0xff0000ff otherwise. With one type (or no 0x304-kind type mixed with others), the lowest flag's type sets the altitude, using the solved rotation and flip and the cell's marker byte. With several types, each type that multi-type separation solves adds its own preview (flat = false).
    pub fn add_cell_preview(&self, cell: &NetworkCellInfo, solved: &SolvedCell) {
        if cell.byte18() == 0 {
            return;
        }
        let nm =
            ::av_lib::sl_accessor::network_manager().expect("SL::NetworkManager() null (the original does not test)");
        let pos = GridPoint { x: cell.x().cast_signed(), y: cell.z().cast_signed() };
        let flip0 = solved.rotation >> 7;
        let mut flip = flip0 != 0;
        let mut rotation = solved.rotation & 0x7f;
        let mut key = PersistResourceKey {
            type_id: CELL_PREVIEW_TEXTURE_TYPE,
            group_id: CELL_PREVIEW_TEXTURE_GROUP,
            instance_id: 0,
        };
        key.instance_id = nm.map_preview_texture(solved.id.wrapping_add(self.preview_tile_offset()), &mut rotation);
        let color = if cell.byte_at(0x5a) == 0 { 0xff66_4d00 } else { 0xff00_00ff };
        let heights = [cell.height(0), cell.height(1), cell.height(2), cell.height(3)];
        let hooks = self.hooks();
        hooks.preview_erase(self, &pos);
        let flags = cell.network_types();
        if (flags.trunc::<u16>()) & 0x304 == 0 || flags & 0xffff_fcfb == 0 {
            let low = flags.isolate_lowest_one();
            for i in 0..13 {
                if low == K_FLAG_FOR_NETWORK_TYPE[i] {
                    hooks.preview_add_textured_selection(
                        self,
                        &pos,
                        color,
                        &heights,
                        &key,
                        i32::from(rotation),
                        flip0 != 0,
                        cell.byte_at(0x5e) != 0,
                        K_ALTITUDE_FOR_NETWORK_TYPE[i],
                    );
                    return;
                }
            }
            return;
        }
        for t in 0..13usize {
            if K_FLAG_FOR_NETWORK_TYPE[t] & cell.network_types() != 0 {
                let mut id = 0u32;
                if self.solve_multi_type_separation(&pos, t.trunc::<u32>(), &mut id, &mut rotation, &mut flip) {
                    key.instance_id =
                        nm.map_preview_texture(id.wrapping_add(self.preview_tile_offset()), &mut rotation);
                    hooks.preview_add_textured_selection(
                        self,
                        &pos,
                        color,
                        &heights,
                        &key,
                        i32::from(rotation),
                        flip,
                        false,
                        K_ALTITUDE_FOR_NETWORK_TYPE[t],
                    );
                }
            }
        }
    }

    /// Builds the padded set. For each cell in `src`, every cell of its padded rectangle (rows, then columns) that has a cell info whose marker is 0, or is the cell itself, is inserted into `dst`.
    pub fn build_padded_network_set(&self, src: &UnorderedSet<u32>, dst: &mut UnorderedSet<u32>, pad: u32) {
        for &id in src.iter() {
            let mut r = GridRect::<u32>::default();
            self.get_padded_rect_around_cell(id & 0xffff, id >> 16, &mut r, pad);
            let mut z = r.y1;
            while z <= r.y2 {
                let mut x = r.x1;
                while x <= r.x2 {
                    let cid = x.wrapping_add(z << 16);
                    if let Some(b) = self.get_cell_info(cid, |c| c.byte_at(0x5b))
                        && (b == 0 || id == cid)
                    {
                        dst.insert(cid);
                    }
                    x = x.wrapping_add(1);
                }
                z = z.wrapping_add(1);
            }
        }
    }

    /// Marks diagonal edges that extend a neighboring diagonal. An edge with diagonal value 1 or 3 is marked, together with its partner edge, when its partner completes it to 4 and walks from the cell along both edges (turning by the value) reach a simple diagonal cell before the chain breaks. A missing cell skips the edge. Already-marked edges are skipped.
    pub fn mark_extending_diagonal_edges(&self, cell: &NetworkCellInfo, out: &mut [bool; 4], network_type: u32) {
        let tt = network_type as usize;
        *out = [false; 4];
        let mut e = 0usize;
        let mut marked = false;
        loop {
            'edge: {
                if marked {
                    break 'edge;
                }
                let nbhd_bits = cell.neighborhoods[tt].0.cast_unsigned();
                let edge_word = nbhd_bits >> (e * 8);
                let turn = match edge_word & 3 {
                    3 => 3usize,
                    1 => 1usize,
                    _ => break 'edge,
                };
                let edge_val = edge_word & 3;
                let partner = (turn + e) & 3;
                let partner_val = (nbhd_bits >> (partner * 8)) & 3;
                if partner_val + edge_val != 4 {
                    break 'edge;
                }
                let mut ok = true;
                let mut dir = 0;
                loop {
                    if ok {
                        let (mut x, mut z) = (cell.x().cast_signed(), cell.z().cast_signed());
                        let (mut walk_val, mut walk_edge) =
                            if dir == 0 { (edge_val, e) } else { (partner_val, partner) };
                        loop {
                            x = x.wrapping_add(K_NEXT_X_EDGE[walk_edge]);
                            z = z.wrapping_add(K_NEXT_Z_EDGE[walk_edge]);
                            let cid = z.wrapping_shl(16).wrapping_add(x).cast_unsigned();
                            let Some((simple, nb)) = self.get_cell_info(cid, |c| {
                                (
                                    Self::is_simple_diagonal_network(c, network_type),
                                    c.neighborhoods[tt].0.cast_unsigned(),
                                )
                            }) else {
                                break 'edge;
                            };
                            if simple {
                                break;
                            }
                            walk_edge = (((usize::from(walk_val != 3)) << 1) + walk_edge + 1) & 3;
                            let next_val = (nb >> (walk_edge * 8)) & 3;
                            let edge_sum = next_val + walk_val;
                            if edge_sum != 4 {
                                ok = false;
                            }
                            if edge_sum == 4 {
                                walk_val = next_val;
                            }
                            if !ok {
                                break;
                            }
                        }
                    }
                    if dir != 0 || !ok {
                        if ok {
                            out[e] = true;
                            out[partner] = true;
                        }
                        break;
                    }
                    dir += 1;
                }
            }
            e += 1;
            if e == 4 {
                return;
            }
            marked = out[e];
        }
    }

    /// Edge `edge` of the type's neighborhood of cache cell `id`: sets the minor edge type to
    /// simple, and when not simple sets the edge condition to byte & 0xf8 | 2; then the flag bits
    /// are recomputed.
    fn set_simple_edge_subtype_01a(&self, id: u32, network_type: usize, edge: usize, simple: bool) {
        self.get_cell_info(id, |c| {
            let nb = &mut c.neighborhoods[network_type];
            nb.set_edge_type_minor(edge.trunc::<i32>(), u8::from(simple));
            if !simple {
                let cur = ((nb.0.cast_unsigned()) >> (edge * 8)).trunc::<u8>();
                nb.set_edge_condition(edge.trunc::<i32>(), (cur & 0xf8) | 2);
            }
            recompute_edges_01f(c);
        });
    }

    /// Assigns minor subtypes for simple edges. For straight and diagonal edges, each diagonal edge not extended by a diagonal (see `mark_extending_diagonal_edges`) gets the subtype 'neighbour is a simple diagonal' on this cell (when `member`) and on the neighbour's opposite edge (when the neighbour is in `cells`). Returns false when a simple-diagonal neighbour with its marker set blocks this: of this cell when `member`, otherwise of the neighbour outside `cells`. The cell is identified by its cache id and is read and written through the cell lookup.
    pub fn assign_simple_edge_subtypes(
        &self,
        id: u32,
        network_type: u32,
        cells: &UnorderedSet<u32>,
        member: bool,
    ) -> bool {
        let tt = network_type as usize;
        let cell = self.copy_cell_info(id).expect("AssignSimpleEdgeSubtypes: the cell is not in the cache");
        let (mut straight, mut diag) = ([0i32; 4], [0i32; 4]);
        let (mut ns, mut nd) = (0i32, 0i32);
        cell.neighborhoods[tt].get_straight_and_diagonal_edges(&mut straight, &mut diag, &mut ns, &mut nd);
        if ns == 0 || nd == 0 {
            return true;
        }
        let mut ext = [false; 4];
        self.mark_extending_diagonal_edges(&cell, &mut ext, network_type);
        let mut i = 0;
        while i < nd {
            let d = diag[i.wrap::<usize>()].wrap::<usize>();
            if !ext[d] {
                let nid = (((cell.z().cast_signed()).wrapping_add(K_NEXT_Z_EDGE[d]).wrapping_shl(16))
                    .wrapping_add((cell.x().cast_signed()).wrapping_add(K_NEXT_X_EDGE[d])))
                .cast_unsigned();
                let outcome = match self
                    .get_cell_info(nid, |n| (Self::is_simple_diagonal_network(n, network_type), n.byte_at(0x5b)))
                {
                    None => 4,
                    Some((simple, n5b)) => {
                        let mut res = None;
                        if member {
                            let c5b = self.get_cell_info(id, |c| c.byte_at(0x5b)).unwrap_or(0);
                            if simple && c5b != 0 {
                                res = Some(1);
                            } else {
                                self.set_simple_edge_subtype_01a(id, tt, d, simple);
                            }
                        }
                        match res {
                            Some(r) => r,
                            None => {
                                if cells.contains(&nid) {
                                    self.set_simple_edge_subtype_01a(nid, tt, (d + 2) & 3, simple);
                                    0
                                } else {
                                    i32::from(simple && n5b != 0)
                                }
                            }
                        }
                    }
                };
                if outcome == 1 {
                    return false;
                }
            }
            i += 1;
        }
        true
    }

    /// Assigns the condition value (value | subtype << 3) to each used edge. It is derived from the edge's own value and its neighbouring edges: for straight edges the opposite, previous and next; for diagonal edges the opposite and the edge it turns toward. It is set on this cell when `member` (false if its marker is set), and on the neighbour's opposite edge when the neighbour is in `cells` (false if a neighbour outside `cells` has its marker set). The cell is identified by its cache id, as in `assign_simple_edge_subtypes`.
    pub fn assign_complex_edge_subtypes(
        &self,
        id: u32,
        network_type: u32,
        cells: &UnorderedSet<u32>,
        member: bool,
    ) -> bool {
        let tt = network_type as usize;
        for e in 0..4usize {
            let (packed, cx, cz, c5b) = self
                .get_cell_info(id, |c| (c.neighborhoods[tt].0.cast_unsigned(), c.x(), c.z(), c.byte_at(0x5b)))
                .expect("AssignComplexEdgeSubtypes: the cell is not in the cache");
            let shift = 8 * e.trunc::<u32>();
            if (packed >> shift).trailing_zeros() >= 2 {
                continue;
            }
            let opp = (e + 2) & 3;
            let edge_val = (packed >> shift) & 3;

            let subtype: u32 = if edge_val & 1 == 0 {
                if edge_val != 2 {
                    continue;
                }
                let opp_set = packed & (3u32 << (opp * 8)) != 0;
                let prev_val = (packed >> ((shift + 24) & 0x18)) & 3;
                let cand = if opp_set { 3 } else { 2 };
                let base = if prev_val == 1 { cand } else { u32::from(opp_set) };
                let next_val = (packed >> ((shift + 8) & 0x18)) & 3;
                let score = if next_val == 3 { base | 4 } else { base };
                if score < 2 {
                    continue;
                }
                score & 0xff
            } else {
                let opp_val = (packed >> (opp * 8)) & 3;
                let keep = if opp_val == 0 {
                    false
                } else if edge_val == opp_val {
                    4u32.wrapping_sub((packed >> ((shift + 24) & 0x18)) & 3) != edge_val
                } else {
                    true
                };
                let sh = ((e.trunc::<u32>() + ((u32::from(edge_val != 1)) << 1) + 1) << 3) & 0x18;
                let side_val = (packed >> sh) & 3;
                let is_two = side_val == 2;
                let sums_four = ((side_val + edge_val) & 0xff) == 4;
                if !keep {
                    continue;
                }
                u32::from(is_two | sums_four) + 1
            };
            let nid = ((cx.cast_signed())
                .wrapping_add(K_NEXT_X_EDGE[e])
                .wrapping_add((cz.cast_signed()).wrapping_add(K_NEXT_Z_EDGE[e]).wrapping_shl(16)))
            .cast_unsigned();
            let cond_val = (edge_val as u8) | ((subtype.trunc::<u8>()) << 3);
            if member {
                if c5b != 0 {
                    return false;
                }
                self.get_cell_info(id, |c| {
                    c.neighborhoods[tt].set_edge_condition(e.trunc::<i32>(), cond_val);
                    recompute_edges_01f(c);
                });
            }
            let found = cells.contains(&nid);
            let n5b = self.get_cell_info(nid, |n| n.byte_at(0x5b));
            if !found {
                if n5b.is_some_and(|b| b != 0) {
                    return false;
                }
            } else if n5b.is_some() {
                self.get_cell_info(nid, |n| {
                    n.neighborhoods[tt].set_edge_condition(opp.trunc::<i32>(), cond_val);
                    recompute_edges_01f(n);
                });
            }
        }
        true
    }

    /// Assigns edge subtypes for the cells of one type. The cells padded by one are gathered. With `reset`, the cells of that type within `cells` reset their minor edge types. Then each cell of the type runs the simple (type 1) or complex (type 2) assignment, with `member` set when it is in `cells`. A failure moves the cell from `cells` to `failed`. The cell lookup is not checked. With `reset` and no type (flags 0), this version reuses the last type found, and skips the reset while none has been found.
    pub fn assign_edge_subtypes(&self, cells: &mut UnorderedSet<u32>, failed: &mut UnorderedSet<u32>, reset: bool) {
        let mut padded: UnorderedSet<u32> = UnorderedSet::new();
        self.build_padded_network_set(cells, &mut padded, 1);
        if reset {
            let mut last: Option<usize> = None;
            for &id in padded.iter() {
                let found = cells.contains(&id);
                let flags =
                    self.get_cell_info(id, |c| c.network_types()).expect("AssignEdgeSubtypes: GetCellInfo null");
                if flags & flags.wrapping_sub(1) == 0 {
                    if let Some(i) = (0..13).find(|&i| K_FLAG_FOR_NETWORK_TYPE[i] & flags != 0) {
                        last = Some(i);
                    }
                    if let (true, Some(i)) = (found, last) {
                        self.get_cell_info(id, |c| {
                            c.neighborhoods[i].reset_edge_minor_types();
                            recompute_edges_01f(c);
                        });
                    }
                }
            }
        }
        for &id in padded.iter() {
            let found = cells.contains(&id);
            let flags = self.get_cell_info(id, |c| c.network_types()).expect("AssignEdgeSubtypes: GetCellInfo null");
            if flags & flags.wrapping_sub(1) != 0 {
                continue;
            }
            for t in 0..13usize {
                if K_FLAG_FOR_NETWORK_TYPE[t] & flags == 0 {
                    continue;
                }
                let kind = with_s_network_type_info(|v| v[t].value_0);
                let ok = match kind {
                    1 => self.assign_simple_edge_subtypes(id, t.trunc::<u32>(), cells, found),
                    2 => self.assign_complex_edge_subtypes(id, t.trunc::<u32>(), cells, found),
                    _ => break,
                };
                if !ok {
                    cells.remove(&id);
                    failed.insert(id);
                }
                break;
            }
        }
    }

    /// Solves cells that have several types. For each such cell, with two types (and marker 0), the types are ordered by priority, with ties going to `preferred`. When they agree on edges, the override matrix may drop the lower one. Otherwise, when both or neither are of the 0x304 kind, the shared edges leave the lower one. The edge bits of types {0, 3, 6, 11} are dropped. A solution for the two neighbourhoods, keyed by the pair, becomes a solved cell whose index is recorded. It goes to `out` and to the cell's list, with x, z, and the flags as they were before any drop. With three or more types, the first type that loses to a compatible other (by priority, or `preferred` on ties, with the same edges and the same 0x304 kind) is dropped, and the cell is checked again. The cell lookup is not checked.
    pub fn solve_multi_type_intersections(&self, cells: &UnorderedSet<u32>, out: &mut Vec<u32>, preferred: i32) {
        let p = &K_NETWORK_MULTITYPE_PRIORITY;
        for &id in cells.iter() {
            self.get_cell_info(id, |c| {
                let mask = c.network_types();
                let mut rest = mask.wrapping_sub(1) & mask;
                let mut low_bit = rest ^ mask;
                loop {
                    if rest == 0 {
                        return;
                    }
                    let mut low_flags = low_bit & 0xffff;
                    let mut ty_a = Self::get_network_type_from_flag(low_bit) as usize;
                    let next_rest = rest.wrapping_sub(1) & rest;
                    let mut high_bit = rest ^ next_rest;
                    let high_flags = high_bit & 0xffff;
                    let mut ty_b = Self::get_network_type_from_flag(high_bit) as usize;
                    if next_rest == 0 {
                        if c.byte_at(0x5e) != 0 {
                            return;
                        }
                        if p[ty_a] >= p[ty_b]
                            && (ty_b.trunc::<i32>() != preferred
                                || ty_a.trunc::<i32>() == preferred
                                || p[ty_a] != p[ty_b])
                        {
                            std::mem::swap(&mut ty_a, &mut ty_b);
                            low_flags = high_flags;
                            high_bit = low_bit;
                        }
                        let lo_flags = high_bit & 0xffff;
                        let nbr_b = c.neighborhoods[ty_b].0.cast_unsigned();
                        let mut nbr_a = c.neighborhoods[ty_a].0.cast_unsigned();
                        if same_edges_01a(nbr_a, nbr_b) {
                            if (with_s_override_matrix(|m| m[ty_b]) >> ty_a) & 1 != 0 {
                                c.neighborhoods[ty_a] = TileNeighborhoodCompact(0);
                                recompute_edges_01f(c);
                                c.words_00[2] = high_bit;
                                if ty_a == 10 {
                                    c.byte_58 = 0;
                                }
                            }
                            return;
                        }
                        if ((lo_flags & 0x304) == 0) == ((low_flags & 0x304) == 0) {
                            for k in 0..4 {
                                let m = 3u32 << (8 * k);
                                if nbr_b & m == nbr_a & m && nbr_a & m != 0 {
                                    nbr_a &= !(0xffu32 << (8 * k));
                                }
                            }
                            c.neighborhoods[ty_a] = TileNeighborhoodCompact(nbr_a.cast_signed());
                            recompute_edges_01f(c);
                            if ty_a == 10 {
                                c.byte_58 &= edge_bits_01a(nbr_a).trunc::<u8>();
                            }
                        }
                        let mut all_edges = 0u32;
                        for k in 0..13 {
                            if (2121u32 >> k) & 1 != 0 {
                                all_edges |= c.neighborhoods[k].0.cast_unsigned();
                            }
                        }
                        c.byte_58 &= !(edge_bits_01a(all_edges).trunc::<u8>());
                        let (key, pt) = if ty_b < ty_a {
                            ((ty_b.trunc::<u32>(), ty_a.trunc::<u32>()), GridPoint { x: nbr_b, y: nbr_a })
                        } else {
                            ((ty_a.trunc::<u32>(), ty_b.trunc::<u32>()), GridPoint { x: nbr_a, y: nbr_b })
                        };
                        let sol = with_s_all_mixed_type_solutions(|m| m.get(&key).and_then(|s| s.get(&pt).copied()));
                        if let Some(sol) = sol {
                            let mut sc = self.solved_cells.borrow_mut();
                            c.solved_cell_id = sc.len().trunc::<i32>();
                            sc.push(SolvedCell { id: sol.solution, rotation: sol.rotation_flags, cell: id });
                            drop(sc);
                            out.push(id);
                            self.potential_intersections.borrow_mut().push(PotentialIntersection {
                                x: (id & 0xffff).cast_signed(),
                                z: (id >> 16).cast_signed(),
                                // Uses the flags read once before the loop, not those read after a drop.
                                network_type: mask,
                            });
                        }
                        return;
                    }
                    let types = [ty_a, ty_b, Self::get_network_type_from_flag(next_rest) as usize];
                    let l88 = types.map(|t| c.neighborhoods[t].0.cast_unsigned());
                    let mut sol_idx = 0usize;
                    let mut cur = ty_a;
                    let removed = 'search: loop {
                        let sol_key = p[cur];
                        let edge_acc = 0x304u32 >> cur;
                        for j in 0..3 {
                            let tj = types[j];
                            if (sol_key < p[tj]
                                || (tj.trunc::<i32>() == preferred
                                    && cur.trunc::<i32>() != preferred
                                    && sol_key == p[tj]))
                                && same_edges_01a(l88[sol_idx], l88[j])
                                && ((0x304u32 >> tj) ^ edge_acc) & 1 == 0
                            {
                                break 'search cur;
                            }
                        }
                        if sol_idx > 1 {
                            return;
                        }
                        cur = types[sol_idx + 1];
                        sol_idx += 1;
                    };
                    c.words_00[2] &= !K_FLAG_FOR_NETWORK_TYPE[removed];
                    c.neighborhoods[removed] = TileNeighborhoodCompact(0);
                    recompute_edges_01f(c);
                    if removed == 10 {
                        c.byte_58 = 0;
                    }
                    let f = c.network_types();
                    rest = f.wrapping_sub(1) & f;
                    low_bit = rest ^ f;
                }
            })
            .expect("SolveMultiTypeIntersections: GetCellInfo null (the original does not test)");
        }
    }

    /// Applies the network rules. While `targets` and `to_solve` are both non-empty, the first cell of `to_solve` is looked up in the evaluator with a type-only neighborhood, built before the checks. The lookup happens when its flags are just the type, and either its marker is 0 or its occupant's network flag equals those flags and gives no connection node edges, or edges compatible with the cell's. Each tile of the solution leaves `to_solve` or `failed`, and if it was in `targets` it becomes a solved cell whose index is recorded. With no cell, no solution, or no tile on the cell, the cell moves from `to_solve` to `failed`. The occupant manager is not used.
    pub fn apply_network_rules(
        &self,
        to_solve: &mut UnorderedSet<u32>,
        targets: &mut UnorderedSet<u32>,
        failed: &mut UnorderedSet<u32>,
        evaluator: &crate::network_rules::TileEvaluator,
        _occupant_manager: Option<&Rc<dyn OccupantManagerInterface>>,
        network_type: u32,
    ) {
        let tt = network_type as usize;
        if targets.is_empty() {
            return;
        }
        loop {
            let Some(&id) = to_solve.iter().next() else {
                return;
            };
            let (x, z) = (id & 0xffff, id >> 16);
            let mut tiles: Option<&Vec<crate::network_rules::TileInfo>> = None;
            let mut looked_up = false;
            if self.get_cell_info(id, |_| ()).is_some() {
                let mut nb = NetworkTileNeighborhood::new(x.cast_signed(), z.cast_signed(), self, network_type, false);
                let (flags, f5e, occ, nbt) = self
                    .get_cell_info(id, |c| {
                        (c.network_types(), c.byte_at(0x5e), c.occupant.clone(), c.neighborhoods[tt].0.cast_unsigned())
                    })
                    .expect("ApplyNetworkRules: the cell left the cache");
                let lookup = if flags & 0x1fff != K_FLAG_FOR_NETWORK_TYPE[tt] {
                    false
                } else if f5e == 0 {
                    true
                } else {
                    let occ = occ.expect("ApplyNetworkRules: +0x5e with no occupant (the original does not test)");
                    if occ.get_network_flag() & 0x1fff == flags {
                        let (mut e1, mut e2) = (0u32, 0u32);
                        if occ.get_connection_node_edge_types(&mut e1, &mut e2) {
                            nbt & 0xf8f8_f8f8 == 0
                                && nibble_mask_01a(e1) & (e1 ^ nbt) == 0
                                && nibble_mask_01a(nbt) & (e2 ^ nbt) == 0
                        } else {
                            true
                        }
                    } else {
                        false
                    }
                };
                if lookup {
                    tiles = evaluator.lookup(&mut nb);
                    looked_up = tiles.is_some();
                }
            }
            if looked_up {
                let list = tiles.map_or(&[][..], std::vec::Vec::as_slice);
                let mut hit = false;
                for tile in list {
                    let (mut cx, mut cz) = (0u32, 0u32);
                    tile.get_cell(x, z, &mut cx, &mut cz);
                    if x == cx && z == cz {
                        hit = true;
                    }
                    let cid = (cz << 16).wrapping_add(cx);
                    if (to_solve.remove(&cid) || failed.remove(&cid)) && targets.remove(&cid) {
                        let n = self.solved_cells.borrow().len().trunc::<i32>();
                        self.get_cell_info(cid, |c| c.solved_cell_id = n);
                        self.solved_cells.borrow_mut().push(SolvedCell {
                            id: tile.id,
                            rotation: tile.rotation,
                            cell: cid,
                        });
                    }
                }
                if !hit {
                    to_solve.remove(&id);
                    failed.insert(id);
                }
            } else {
                failed.insert(id);
                to_solve.remove(&id);
            }
            if targets.is_empty() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests_rules_and_edges;

#[cfg(test)]
mod tests_slope_b0416;

// ---- NetworkTool as a COM object (M-av_networks-02) ----

/// Text returned when a failure reason string is missing.
pub const MISSING_FAILURE_REASON: &str = "## Missing failure reason string ##";
/// Group ID of the failure reason strings.
pub const FAILURE_REASON_STRING_GROUP: u32 = 0x2a59_2fd1;

impl NetworkTool {
    /// Clears `s`; a reason of 0 stops there. Otherwise looks up the failure reason string for `reason` in the string table, and if that lookup fails, `s` becomes "## Missing failure reason string ##".
    /// The lookup's return value is ignored, so this is void.
    pub fn get_failure_reason_string_by(&self, reason: i32, s: &mut EngineString) {
        *s = EngineString::new();
        if reason == 0 {
            return;
        }
        if ::av_lib::sl_string::load_string(s, FAILURE_REASON_STRING_GROUP, reason.cast_unsigned(), None) {
            return;
        }
        *s = EngineString::from_str(MISSING_FAILURE_REASON);
    }

    /// Fills a local string via the reason lookup for the stored failure reason, then copies it into `out`.
    /// A derived tool that overrides the lookup (the power line tool) has its own copy of this body.
    pub fn get_failure_reason_string(&self, out: &mut EngineString) {
        let mut tmp = EngineString::new();
        self.get_failure_reason_string_by(self.failure_reason().cast_signed(), &mut tmp);
        *out = tmp;
    }
}

impl NetworkTool {
    /// Places rule `rule` with its origin at (x, z) as a one-step drag, clearing the previous drag state, the world cache, and the intersection, bridge and tunnel lists. `build` selects building (true) rather than previewing.
    /// The network type is the rule's type at the origin; if the rule is missing, that lookup runs on a null node.
    /// The cells the rule moves to (x, z) go through demolition-region computation with cleared buffers and a filter; its occupant set is dropped, and a failure returns false.
    /// Reserved-tile checking uses the valid step count; a smaller count sets the failure reason to `0xf0000002`.
    /// Cell infos are created for the current placement tiles, additional draws run, and the rule's test at (x, z) runs; failure sets the reason to `0xf0000007`.
    /// Highway intersection pieces are marked, the set of cells to solve is built, and SolveNetwork(type, false) runs; failure sets `0xf0000007`.
    /// Smoothing runs `SmoothenNetwork` with levels 0..=2, each followed by a terrain-support check for the type, until both hold. Otherwise SmoothenNetwork(3) runs (failure `0xf0000006`) followed by a terrain-support check with the stored value (failure `0xf0000008`).
    /// Building: start placing, destroy highlighted occupants, update terrain heights into a vector, mark the position changed, and mark terrain-changed existing occupants as newly solved.
    /// Finally, insert occupants for solved cells (not as a build), insert highway intersection pieces, mark the construction crew's occupants usable, and return true.
    pub fn insert_isolated_highway_intersection(&self, x: i32, z: i32, rule: u32, build: bool) -> bool {
        // Unlike the original game, the off-map origin takes the function's 'no placement' path
        // (false).
        // The original does not test the cell against the map, so a drag off the city edge
        // indexes out of bounds.
        // Skipped while the map size is not yet read (0).
        let (cx, cz) = (self.cell_count_x().cast_signed(), self.cell_count_z().cast_signed());
        if cx != 0 && cz != 0 && (x < 0 || z < 0 || x >= cx || z >= cz) {
            return false;
        }
        // A rule id missing from the table (custom rule sets) cannot be placed.
        if with_s_intersection_rules(|m| m.get(&rule).is_none()) {
            return false;
        }
        let hooks = self.hooks();
        self.cells_to_solve.borrow_mut().clear();
        self.solved_cells.borrow_mut().clear();
        self.world_cache.borrow_mut().clear();
        self.intersections.borrow_mut().clear();
        self.bridges.borrow_mut().clear();
        self.tunnels.borrow_mut().clear();
        self.store_building(u8::from(build));
        let (network_type, offsets, dragged) = with_s_intersection_rules(|m| {
            let r = m.get_mut(&rule).expect("rule presence checked above");
            let origin = GridPoint { x: x.cast_unsigned(), y: z.cast_unsigned() };
            if let Some(placed) = crate::extension_hooks::puzzle_piece_placement(
                r,
                crate::extension_hooks::PuzzleOrigin {
                    x: origin.x,
                    z: origin.y,
                    cells_x: self.cell_count_x(),
                    cells_z: self.cell_count_z(),
                },
            ) {
                (placed.network_type, r.network_cells.clone(), placed.dragged)
            } else {
                (r.get_type_at_origin(), r.network_cells.clone(), origin)
            }
        });
        self.intersections.borrow_mut().push(Intersection {
            rule,
            x,
            z,
            first_step: 0,
            step_plus_rule_offset: 0,
            step: 0,
            ..Default::default()
        });
        {
            let mut steps = self.dragged_steps.borrow_mut();
            steps.clear();
            steps.push(DraggedStep::default());
        }
        {
            let mut cells = self.dragged_cells.borrow_mut();
            cells.clear();
            cells.push(dragged);
        }
        self.store_straight_step_count(1);
        self.store_valid_step_count(1);
        self.store_drag_direction(0);
        let cells: Vec<GridPoint<i32>> =
            offsets.iter().map(|p| GridPoint { x: p.x.wrapping_add(x), y: p.y.wrapping_add(z) }).collect();
        // B0412: the rule's other cells off the map take the same no-placement path.
        if cx != 0 && cz != 0 && cells.iter().any(|c| c.x < 0 || c.y < 0 || c.x >= cx || c.y >= cz) {
            return false;
        }
        *self.demolition_region.borrow_mut() = None;
        let mut set = std::collections::BTreeSet::new();
        self.store_cost_base(0);
        self.store_cost_base_high(0);
        let mut cost: i64 = 0;
        let filter = self.occupant_filter.borrow().clone();
        let mut region = None;
        let ok = crate::network_placement_utils::compute_demolition_region_for_placement_cells(
            &cells,
            &mut region,
            &mut cost,
            &mut set,
            filter.as_ref(),
        );
        *self.demolition_region.borrow_mut() = region;
        self.store_cost_base(cost.trunc::<u32>());
        self.store_cost_base_high((cost >> 32).trunc::<u32>());
        drop(set);
        if !ok {
            return false;
        }
        let ty = network_type.cast_unsigned();
        let mut count = self.valid_step_count();
        hooks.check_for_reserved_tiles(self, &mut count, ty, true);
        if count < self.valid_step_count() {
            self.store_failure_reason(0xf000_0002);
            return false;
        }
        hooks.create_cell_infos_for_current_placement_tiles(self, ty);
        self.do_additional_draws();
        if hooks.int_rule_test(self, rule, x, z) != 0 {
            self.store_failure_reason(0xf000_0007);
            return false;
        }
        hooks.mark_highway_intersection_pieces(self, true);
        hooks.build_set_of_cells_to_be_solved(self);
        if hooks.solve_network(self, network_type, false) <= 0 {
            self.store_failure_reason(0xf000_0007);
            return false;
        }
        let mut supported = false;
        for pass in 0..=2 {
            supported = hooks.smoothen_network(self, pass) && hooks.can_tiles_be_supported_on_terrain(self, ty);
            if supported {
                break;
            }
        }
        if !supported {
            if !hooks.smoothen_network(self, 3) {
                self.store_failure_reason(0xf000_0006);
                return false;
            }
            if !hooks.can_tiles_be_supported_on_terrain(self, self.network_type()) {
                self.store_failure_reason(0xf000_0008);
                return false;
            }
        }
        if self.building() != 0 {
            let mut changed: Vec<u32> = Vec::new();
            hooks.start_placing(self);
            hooks.destroy_hilighted_occupants(self);
            hooks.update_terrain_heights(self, &mut changed);
            hooks.mark_position_changed_existing_occupants_as_newly_solved(self);
            hooks.mark_terrain_changed_existing_occupants_as_newly_solved(self, &changed);
        }
        let mut list: Vec<Rc<dyn NetworkOccupantInterface>> = Vec::new();
        let mut solved = std::mem::take(&mut *self.solved_cells.borrow_mut());
        hooks.insert_occupants_for_solved_cells(self, &mut solved, Some(&mut list), false);
        *self.solved_cells.borrow_mut() = solved;
        hooks.insert_highway_intersection_pieces(self, Some(&mut list));
        crate::network_construction_crew::mark_occupants_usable(Some(&mut list), true);
        list.clear();
        true
    }
}

/// The unknown interface of every network tool. Querying the base unknown or network tool interface returns `this`; querying the message target interface returns its subobject.
/// `this` is the most derived tool, kept as [`NetworkTool::com_this`]; the message target is the one Init subscribes.
/// Reference counting is handled by the base; the count is not behaviour (teardown is the tool's `Drop`), so the unknown interface uses defaults.
macro_rules! network_tool_unknown {
    ($t:ty, |$o:ident| $base:expr $(, underground $u:ident)?) => {
        impl crate::network_tool::NetworkToolClass for $t {
            fn tool_base(&self) -> &crate::network_tool::NetworkTool {
                let $o = self;
                $base
            }
            $(
            fn underground(
                &self,
            ) -> Option<(&crate::underground_network_tool::UndergroundNetworkTool, &dyn crate::underground_network_tool::UndergroundNetworkToolVirtuals)> {
                Some((&self.$u, self))
            }
            )?
        }
        impl framework::Object for $t {
            // The faces come from the tool base's self handle (`com_this`).
            framework::interfaces! { $t {
                dyn framework::Object => |o| crate::network_tool::NetworkToolClass::tool_base(&**o)
                    .com_this()
                    .map(|t| t as std::rc::Rc<dyn framework::Object>),
                dyn av_iface::NetworkToolInterface => |o| crate::network_tool::NetworkToolClass::tool_base(&**o).com_this(),
                dyn framework::message2::MessageTarget2Interface => |o| crate::network_tool::NetworkToolClass::tool_base(&**o).message_target(),
                dyn crate::network_tool::NetworkToolClass => |o| crate::network_tool::NetworkToolClass::tool_base(&**o).class_face(),
            } }
        }
    };
}
use crate::thread_state::THREAD_STATE;
use framework::cast::*;
pub(crate) use network_tool_unknown;

/// The concrete face of a network tool (pattern C): the original's `static_cast<NetworkTool*>`
/// of a NetworkToolInterface* (NetworkManager's slot 76 call, IntersectionTool), here the
/// NetworkTool inside the tool class (the base itself or the derived tool's base); its virtual
/// slots are the base's [`NetworkToolHooks`].
pub trait NetworkToolClass {
    fn tool_base(&self) -> &NetworkTool;
    /// The UndergroundNetworkTool of the pipe and subway tools (with the tool's virtual
    /// slots), None for the others.
    fn underground(
        &self,
    ) -> Option<(
        &crate::underground_network_tool::UndergroundNetworkTool,
        &dyn crate::underground_network_tool::UndergroundNetworkToolVirtuals,
    )> {
        None
    }
}

// This port keys the concrete tool interface by a fixed identifier, as the riot manager's is keyed by its class ID. No game caller requests it.
framework::interface_id!(dyn NetworkToolClass = 0x00a7_a928);

network_tool_unknown!(NetworkTool, |o| o);

thread_local! {
    /// The network tools of this crate that live in an `Rc`, by the address of the object, each with
    /// its concrete class. Entries are weak and pruned whenever a new tool is recorded; the list is
    /// only searched by address.
    static TOOL_CLASSES: RefCell<Vec<(usize, std::rc::Weak<dyn NetworkToolClass>)>> = const { RefCell::new(Vec::new()) };
}

/// The concrete class of the network tool behind `tool`, or None when the tool is not one this
/// crate built with its own identity ([`NetworkTool::set_com_identity`]).
pub fn tool_class_of<I: ?Sized>(tool: &Rc<I>) -> Option<Rc<dyn NetworkToolClass>> {
    let identity = Rc::as_ptr(tool).cast::<()>() as usize;
    TOOL_CLASSES.with(|t| t.borrow().iter().find(|(id, _)| *id == identity).and_then(|(_, w)| w.upgrade()))
}

impl NetworkTool {
    /// The concrete face ([`NetworkToolClass`]) of the most derived tool.
    pub fn class_face(&self) -> Option<Rc<dyn NetworkToolClass>> {
        self.class_self.borrow().as_ref().and_then(std::rc::Weak::upgrade)
    }

    /// The COM identity of the tool class `rc` (the base or a derived tool): its network tool
    /// interface, its message target interface, and its concrete faces.
    pub fn set_com_identity<T>(&self, rc: &Rc<T>)
    where
        T: NetworkToolInterface + framework::message2::MessageTarget2Interface + NetworkToolClass + 'static,
    {
        let me: Rc<dyn NetworkToolInterface> = rc.clone();
        *self.com_this.borrow_mut() = Some(Rc::downgrade(&me));
        let mt: Rc<dyn framework::message2::MessageTarget2Interface> = rc.clone();
        self.set_message_target(Rc::downgrade(&mt));
        let class: Rc<dyn NetworkToolClass> = rc.clone();
        *self.class_self.borrow_mut() = Some(Rc::downgrade(&class));
        let identity = Rc::as_ptr(rc).cast::<()>() as usize;
        TOOL_CLASSES.with(|t| {
            let mut live = t.borrow_mut();
            live.retain(|(_, w)| w.strong_count() > 0);
            live.push((identity, Rc::downgrade(&class)));
        });
    }

    /// The message target interface, the most derived tool's.
    pub fn message_target(&self) -> Option<framework::message2::TargetRef> {
        self.message_target_self.borrow().as_ref().and_then(std::rc::Weak::upgrade)
    }
}

/// Implements the network tool interface methods in this file. `DrawNetworkLine` goes through the [`NetworkToolHooks`] seam that the base's own callers use.
impl NetworkToolInterface for NetworkTool {
    fn self_tool(&self) -> Option<Rc<dyn NetworkToolInterface>> {
        crate::network_tool::NetworkToolClass::tool_base(self).com_this()
    }
    fn init(&self) -> bool {
        NetworkTool::init(self)
    }
    fn shutdown(&self) -> bool {
        NetworkTool::shutdown(self)
    }
    fn reset(&self) {
        NetworkTool::reset(self);
    }
    fn get_ui_tool(&self) -> Option<Rc<dyn NetworkToolUIInterface>> {
        Some(network_tool_get_ui_tool(self))
    }
    fn place_network_occupants(
        &self,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        flags: u32,
        network_tool: Option<&Rc<dyn NetworkToolInterface>>,
        build: bool,
        step: i32,
    ) -> i32 {
        i32::from(NetworkTool::place_network_occupants(self, x1, y1, x2, y2, flags, network_tool, build, step))
    }
    fn place_network_occupant_by_id(
        &self,
        x: i32,
        y: i32,
        occupant_id: u32,
        connect: bool,
        network_type: NetworkManager_eNetworkType,
    ) {
        NetworkTool::place_network_occupant_by_id(self, x, y, occupant_id, connect, network_type.0);
    }
    fn occupant_exists(&self, x: i32, y: i32, occupant_id: u32, out_occupant_value: &mut u32) -> bool {
        NetworkTool::occupant_exists(self, x, y, occupant_id, out_occupant_value)
    }
    fn update_on_zone_change(&self, rect: GridRect<i32>, flags: u32) {
        NetworkTool::update_on_zone_change(self, rect, flags);
    }
    fn force_reload(&self) {
        NetworkTool::force_reload(self);
    }
    fn set_trace_final(&self, trace_final: bool) {
        NetworkTool::set_trace_final(self, trace_final);
    }
    fn clear_failure_reason(&self) {
        NetworkTool::clear_failure_reason(self);
    }
    fn get_failure_state(&self) -> bool {
        NetworkTool::get_failure_state(self)
    }
    fn get_failure_reason_string(&self, out_reason: &mut EngineString) {
        NetworkTool::get_failure_reason_string(self, out_reason);
    }
    fn clear_cell_previews(&self) {
        NetworkTool::clear_cell_previews(self);
    }
    fn clear_occupant_highlights(&self) {
        NetworkTool::clear_occupant_highlights(self);
    }
    fn draw_network_line(
        &self,
        out_point1: &mut GridPoint<u32>,
        out_point2: &mut GridPoint<u32>,
        connect: bool,
        network_type: NetworkManager_eNetworkType,
    ) -> bool {
        self.hooks().draw_network_line(self, out_point1, out_point2, connect, network_type.0)
    }
    fn place_all_segments(
        &self,
        connect: bool,
        draw_line: bool,
        made: bool,
        network_type: NetworkManager_eNetworkType,
    ) {
        NetworkTool::place_all_segments(self, connect, draw_line, made, network_type.0);
    }
    fn get_cost_of_solution(&self) -> u32 {
        NetworkTool::get_cost_of_solution(self)
    }
    fn enable_preview_update(&self, preview_update: bool) {
        NetworkTool::enable_preview_update(self, preview_update);
    }
    fn set_anchor_points(&self, points: &[GridPoint<u32>]) {
        NetworkTool::set_anchor_points(self, points);
    }
    fn get_dragged_cells(&self, out_points: &mut Vec<GridPoint<u32>>) {
        NetworkTool::get_dragged_cells(self, out_points);
    }
    fn set_valid_step_count(&self, valid_step_count: i32) {
        NetworkTool::set_valid_step_count(self, valid_step_count);
    }
    fn get_valid_step_count(&self) -> i32 {
        NetworkTool::get_valid_step_count(self)
    }
    fn get_straight_step_count(&self) -> i32 {
        NetworkTool::get_straight_step_count(self)
    }
    fn get_total_step_count(&self) -> i32 {
        NetworkTool::get_total_step_count(self)
    }
    fn is_regular_step(&self, regular_step: i32) -> bool {
        NetworkTool::is_regular_step(self, regular_step)
    }
    fn get_last_valid_point(&self, out_point: &mut GridPoint<u32>) {
        NetworkTool::get_last_valid_point(self, out_point);
    }
    fn get_possible_bridges(&self, out_bridges: &mut Vec<i32>) -> bool {
        NetworkTool::get_possible_bridges(self, out_bridges)
    }
    fn get_preferred_bridge(&self) -> i32 {
        NetworkTool::get_preferred_bridge(self)
    }
    fn set_preferred_bridge(&self, preferred_bridge: i32) {
        NetworkTool::set_preferred_bridge(self, preferred_bridge);
    }
    fn get_bridge_altitude_override(&self) -> f32 {
        NetworkTool::get_bridge_altitude_override(self)
    }
    fn set_bridge_altitude_override(&self, bridge_altitude_override: f32) {
        NetworkTool::set_bridge_altitude_override(self, bridge_altitude_override);
    }
    fn get_bridge_name(&self, out_name: &mut EngineString, bridge_id: i32) {
        NetworkTool::get_bridge_name(self, out_name, bridge_id);
    }
    fn get_major_bridge(&self) -> i32 {
        NetworkTool::get_major_bridge(self)
    }
    fn get_major_bridge_altitude(&self, out_altitude: &mut f32) -> bool {
        NetworkTool::get_major_bridge_altitude(self, out_altitude)
    }
    fn get_major_bridge_reference_altitude(&self, out_reference_altitude: &mut f32) -> bool {
        NetworkTool::get_major_bridge_reference_altitude(self, out_reference_altitude)
    }
    fn is_major_bridge_land_bridge(&self) -> bool {
        NetworkTool::is_major_bridge_land_bridge(self)
    }
    fn get_bridge_bitmap_key(&self, bridge_id: i32, out_group: &mut u32, out_instance: &mut u32) -> bool {
        NetworkTool::get_bridge_bitmap_key(self, bridge_id, out_group, out_instance)
    }
    fn get_possible_neighbor_connection(&self, out_connection_info: &mut NetworkTool_NeighborConnectionInfo) -> bool {
        NetworkTool::get_possible_neighbor_connection(self, out_connection_info)
    }
    fn view_input_control_id(&self) -> i32 {
        NetworkTool::view_input_control_id(self)
    }
    fn cursor_id(&self) -> i32 {
        NetworkTool::cursor_id(self)
    }
    fn directional_cursor_base(&self) -> i32 {
        NetworkTool::directional_cursor_base(self)
    }
    fn pen_width(&self, out_width: &mut i32, out_height: &mut i32) {
        NetworkTool::pen_width(self, out_width, out_height);
    }
    fn stop_pick_at_water(&self) -> bool {
        NetworkTool::stop_pick_at_water(self)
    }
    fn get_tool_view_id(&self) -> i32 {
        NetworkTool::get_tool_view_id(self)
    }
    fn get_placement_params(&self, out_placement_params: &mut NetworkToolPlacementParams) {
        NetworkTool::get_placement_params(self, out_placement_params);
    }
    fn query_user_for_potential_intersections(&self) {
        NetworkTool::query_user_for_potential_intersections(self);
    }
    fn destroy_occupants_and_resolve(&self, occupants: &[Rc<dyn NetworkOccupantInterface>]) {
        NetworkTool::destroy_occupants_and_resolve(self, occupants);
    }
}

/// Returns the tool's UI, with the tool's COM identity as the UI's tool and the UI as its interface.
pub fn network_tool_get_ui_tool(base: &NetworkTool) -> Rc<dyn NetworkToolUIInterface> {
    base.get_ui_tool(base.com_this())
}

#[cfg(test)]
mod tests_plot_bridge_cable;

#[cfg(test)]
mod tests_attempt_neighbor_connections;

#[cfg(test)]
mod tests_large_city;

#[cfg(test)]
mod tests_insert_network_occupant;

#[cfg(test)]
mod tests_bridges;

#[cfg(test)]
mod tests_bridge_rules;

#[cfg(test)]
#[path = "network_tool_behaviour_tests.rs"]
mod behaviour_tests;

#[cfg(test)]
mod tests_stuck_state_guards;

#[cfg(test)]
mod tests_plain_state;

#[cfg(test)]
mod tests_giant_replay_skip_smooth {
    use super::*;

    use crate::fakes::FakeTerrainInterface;

    /// Hooks with no cell info of their own; every cell to be smoothed fixes vertex [`FIXED_VERT`] at
    /// [`FIXED_HEIGHT`], so a solve that ran leaves that height in the solver.
    struct FixOneVertex;
    const FIXED_VERT: i32 = 7;
    const FIXED_HEIGHT: f32 = 10.0;
    impl NetworkToolHooks for FixOneVertex {
        fn compute_and_store_cell_info(&self, _t: &NetworkTool, _id: u32) -> bool {
            false
        }
        fn insert_range_constraints_for_cell(&self, tool: &NetworkTool, _cell: u32) {
            tool.satisfier_228.borrow_mut().insert_fixed_vertex(FIXED_VERT, FIXED_HEIGHT);
        }
        fn insert_network_specific_constraints_for_cell(&self, _t: &NetworkTool, _cell: u32) {}
        fn apply_plane_constraint_to_regular_cells(&self, _t: &NetworkTool, _portions: &mut Vec<ImmovablePortion>) {}
    }

    /// A tool on an 8 x 8 city holding a one-cell straight drag at (2, 2), solved, whose cells around it are
    /// stored (flagged so no slope constraint applies), and a stale height from an earlier drag in the solver.
    fn tool_with_a_solved_one_cell_drag() -> NetworkTool {
        let t = NetworkTool::blank();
        t.set_hooks(Rc::new(FixOneVertex));
        t.store_cell_count_x(8);
        t.store_cell_count_z(8);
        t.store_vert_count_x(9);
        t.store_vert_count_z(9);
        t.store_type_info(Some(0));
        *t.terrain.borrow_mut() = Some(FakeTerrainInterface::new("ter"));
        for z in 0..8u32 {
            for x in 0..8u32 {
                let mut c = NetworkCellInfo { words_00: [x, z, 1], ..NetworkCellInfo::default() };
                c.set_byte_at(0x5a, 1);
                *t.world_cache.borrow_mut().create_cell(x | z << 16) = c;
            }
        }
        t.dragged_steps.borrow_mut().push(DraggedStep { first: 0, last: 0, kind: 0 });
        t.dragged_cells.borrow_mut().push(GridPoint { x: 2, y: 2 });
        t.store_total_step_count(1);
        t.store_straight_step_count(1);
        t.store_valid_step_count(1);
        t.solved_cells.borrow_mut().push(SolvedCell { id: 0, rotation: 0, cell: 2 | 2 << 16 });
        let mut sat = t.satisfier_228.borrow_mut();
        sat.init(0.0, 100.0);
        sat.insert_fixed_vertex(99, 5.0);
        assert!(sat.solve() && sat.height(99) == Some(5.0), "the stale height is in the solver");
        drop(sat);
        t
    }

    /// Behaviour: the giant city replay switch is on only inside [`with_giant_replay_skip_smooth`], and goes off
    /// again when the replay inside it panics.
    /// Why: the switch is per thread and outlives the replay; left on, every drag the player makes in the next
    /// city would skip the terrain smoothing the original always runs.
    #[test]
    fn the_switch_is_on_only_inside_the_replay_and_off_after_a_panic() {
        let _mode = framework::clock::deterministic_on_this_thread(false);
        assert!(!giant_replay_skip_smooth(), "off outside a replay");
        assert!(with_giant_replay_skip_smooth(giant_replay_skip_smooth), "on inside a replay");
        assert!(with_giant_replay_skip_smooth(
            || with_giant_replay_skip_smooth(|| 1) == 1 && giant_replay_skip_smooth()
        ));
        assert!(!giant_replay_skip_smooth(), "off after a replay");
        let unwound = std::panic::catch_unwind(|| with_giant_replay_skip_smooth(|| panic!("a replay that panics")));
        assert!(unwound.is_err());
        assert!(!giant_replay_skip_smooth(), "off after a replay that panicked");
    }

    /// Behaviour: in a deterministic run the switch stays off, even inside [`with_giant_replay_skip_smooth`].
    /// Why: deterministic runs must build exactly what the original builds, which smooths every drag.
    #[test]
    fn the_switch_is_never_on_in_deterministic_runs() {
        let _mode = framework::clock::deterministic_on_this_thread(true);
        assert!(!with_giant_replay_skip_smooth(giant_replay_skip_smooth));
    }

    /// Behaviour: outside a giant city replay, smoothing a drag solves its cells' constraints, as the original does.
    /// Why: the switch must leave every normal drag exactly as it was.
    #[test]
    fn a_normal_drag_is_solved() {
        let _mode = framework::clock::deterministic_on_this_thread(false);
        let t = tool_with_a_solved_one_cell_drag();
        assert!(t.smoothen_network(1));
        let sat = t.satisfier_228.borrow();
        assert_eq!(sat.height(FIXED_VERT), Some(FIXED_HEIGHT), "the cells to be smoothed were solved");
        assert_eq!(sat.height(99), None, "the stale height is gone");
    }

    /// Behaviour: inside a giant city replay, smoothing a plain drag (no bridge, no tunnel) solves nothing and
    /// keeps no height from an earlier drag: the drag's pieces sit on the terrain as it is. The smoothing set is
    /// still computed, for the support check that follows.
    /// Why: the replay lays every network of its source cities on their own graded terrain again; the solve took
    /// 93% of a converted 1024 x 768 city's first opening (4.5 minutes), and a stale height would move ground the
    /// drag never touched.
    #[test]
    fn a_giant_replay_drag_keeps_the_terrain_as_it_is() {
        let _mode = framework::clock::deterministic_on_this_thread(false);
        let t = tool_with_a_solved_one_cell_drag();
        assert!(with_giant_replay_skip_smooth(|| t.smoothen_network(1)));
        let sat = t.satisfier_228.borrow();
        assert_eq!(sat.height(FIXED_VERT), None, "nothing solved");
        assert_eq!(sat.height(99), None, "the stale height is gone");
        assert!(t.smoothing_cells.borrow().contains(&(2 | 2 << 16)), "the smoothing set is computed");
    }

    /// Behaviour: inside a giant city replay, a drag with a bridge is still solved.
    /// Why: a bridge's deck heights come from the solve; skipped, the deck would lie on the ground under the water.
    #[test]
    fn a_giant_replay_bridge_is_still_solved() {
        let _mode = framework::clock::deterministic_on_this_thread(false);
        let t = tool_with_a_solved_one_cell_drag();
        // A bridge past the valid steps adds no elevation constraint of its own.
        t.bridges.borrow_mut().push(Bridge { first_step: 4, last_step: 5, ..Bridge::default() });
        assert!(with_giant_replay_skip_smooth(|| t.smoothen_network(1)));
        assert_eq!(t.satisfier_228.borrow().height(FIXED_VERT), Some(FIXED_HEIGHT));
    }
}
