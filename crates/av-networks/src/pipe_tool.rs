//! Occupant filter of the water pipe tool.

use av_iface::prelude::ctx;
use std::rc::Rc;

use ::av_lib::occupant_filter::OccupantFilter;
use av_iface::*;

use crate::network_tool_placement::{
    FILTER_NETWORK_FLAGS, get_property_value_bool, holder_ref, network_filter_unknown, occ_ref,
};

/// Properties whose presence (checked via `GetProperty`) includes a holder.
pub const PROP_WATER_FILTER_1: u32 = 0x88ed3303;
pub const PROP_WATER_FILTER_2: u32 = 0x49512a09;
/// Bool property that includes a holder.
pub const PROP_WATER_FILTER_BOOL: u32 = 0xcaa45672;

/// Filter struct, 24 bytes. Its constructor is inlined at the callers.
/// Has no Drop impl; nothing needs releasing.
pub struct WaterOccupantFilter {
    /// The occupant filter that this water filter builds on, as `OccupantFilter`.
    pub base: OccupantFilter,
}

impl WaterOccupantFilter {
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OccupantFilter::new() })
    }
}

network_filter_unknown!(WaterOccupantFilter);

impl OccupantFilterInterface for WaterOccupantFilter {
    /// Returns whether the occupant is included, and the first matching check wins.
    /// If the occupant is a network occupant, its network flag is read and released, and the result is whether `flag & 0x1f4f` is set.
    /// Otherwise, if the occupant is a pipe connection, the occupant is included.
    /// Otherwise the result of `is_property_holder_included` on the occupant's property-holder view is returned.
    fn is_occupant_included(&self, maybe_occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ_ref(maybe_occupant);
        if let Some(net) = occ.as_network_occupant() {
            let flags = net.get_network_flag();
            drop(net);
            if flags & FILTER_NETWORK_FLAGS != 0 {
                return true;
            }
        }
        if occ.as_pipe_connection_occupant().is_some() {
            return true;
        }
        let holder = occ.as_property_holder();
        self.is_property_holder_included(holder.as_ref())
    }
    /// The base's `IsOccupantTypeIncluded` (true).
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        self.base.is_occupant_type_included(occupant_type)
    }
    /// Included if either property is present; otherwise falls back to the bool property, which is false when absent.
    fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        let h = holder_ref(holder);
        if h.get_property(PROP_WATER_FILTER_1).is_some() {
            return true;
        }
        if h.get_property(PROP_WATER_FILTER_2).is_some() {
            return true;
        }
        let mut b = false;
        get_property_value_bool(&**h, PROP_WATER_FILTER_BOOL, &mut b);
        b
    }
}

// ---- R-O2-01: PipeTool ----

use std::cell::Cell;

use crate::network_tool::CellInfoFields;
use crate::network_world_cache::NetworkCellInfo;
use crate::underground_connection_occupant::UndergroundOccupantVirtuals;
use crate::underground_network_tool::{
    UndergroundNetworkTool, UndergroundNetworkToolVirtuals, UndergroundToolOccupant,
};
use framework::cast::*;

/// The pipe occupant's IID.
pub const PIPE_TOOL_NETWORK_GZIID: u32 = 0x49c0_5b9f;
/// Network type passed to the base tool: 4.
pub const PIPE_TOOL_NETWORK_TYPE: u32 = 4;
/// The IID asked of each occupant of the cell when finding the pipe occupant.
pub const IID_FIND_PIPE_OCCUPANT: u32 = 0x49c0_5b9f;
/// The IID asked when finding the pipe connection occupant: the connection occupant interface.
pub const IID_FIND_PIPE_CONNECTION_OCCUPANT: u32 = 0xea0a_5acf;

/// What `CreateNetworkOccupant` reads of the terrain held by the network tool: the cell width
/// (`CellWidth`) and the altitude lookup by index (GetAltitude(int)) of the terrain map. A seam so
/// the test can give
/// a terrain without the 80 methods of the full terrain interface.
pub trait OccupantTerrain {
    fn occ_cell_width(&self) -> f32;
    fn occ_altitude_by_index(&self, vert: i32) -> f32;
}

impl<T: TerrainMapInterface + ?Sized> OccupantTerrain for T {
    fn occ_cell_width(&self) -> f32 {
        self.cell_width()
    }
    fn occ_altitude_by_index(&self, vert: i32) -> f32 {
        self.get_altitude_by_index(vert)
    }
}

/// Casts the occupant to the tool's view of it.
type AsToolFn = fn(&Rc<dyn UndergroundOccupantVirtuals>) -> Option<Rc<dyn UndergroundToolOccupant>>;

/// `new PipeOccupant` / `new SubwayOccupant` and the cast back of what
/// `FindUndergroundOccupant` finds. The concrete occupants as COM objects are R-O1-03's
/// (`underground_occupant.rs` / `pipe_occupant.rs` / `subway_occupant.rs)`: whoever builds them installs
/// the hooks with [`set_pipe_occupant_hooks`] / `subway_tool::set_subway_occupant_hooks`.
#[derive(Clone, Copy)]
pub struct UndergroundOccupantHooks {
    /// `operator new` + C1 ctor (the object comes out with the ctor's reference, before the `AddRef`
    /// `CreateNetworkOccupant` does).
    pub new: fn() -> Rc<dyn UndergroundToolOccupant>,
    /// The same object seen by the tool's slots (in the original it is the same pointer).
    pub as_tool: AsToolFn,
}

#[cfg(test)]
thread_local! {
    static PIPE_OCCUPANT_HOOKS: Cell<Option<UndergroundOccupantHooks>> = const { Cell::new(None) };
}

/// Test seam: replaces the pipe occupant allocation.
#[cfg(test)]
pub fn set_pipe_occupant_hooks(h: Option<UndergroundOccupantHooks>) {
    PIPE_OCCUPANT_HOOKS.with(|c| c.set(h));
}

/// Allocates the pipe occupant COM object, via [`crate::underground_occupant_com::UndergroundOccupantCom::new_pipe`].
fn pipe_occupant_hooks() -> UndergroundOccupantHooks {
    #[cfg(test)]
    if let Some(h) = PIPE_OCCUPANT_HOOKS.with(Cell::get) {
        return h;
    }
    UndergroundOccupantHooks {
        new: crate::underground_occupant_com::new_pipe_tool_occupant,
        as_tool: crate::underground_occupant_com::underground_tool_occupant_of,
    }
}

/// Builds the underground occupant for a cell. The pipe and subway tools share this logic, differing only in the type they allocate.
/// - s is the terrain cell width; the corners are (x*s, h0, z*s), (x*s, h1, z*s+s), (x*s+s, h2, z*s+s), (x*s+s, h3, z*s), where x and z are the cell coordinates read as unsigned and the heights are the raw height words stored in the cell.
/// - A new occupant is created. If the cell already holds one, it is replaced: the new one gains a reference and the old one is released.
/// - The network flag is set from the cell's network value, the occupant is initialised with the corners, and the tuning params are set from the tool's tuning values via [`crate::underground_occupant::set_tuning_params`], since that call only writes the
///   three statics.
/// - Terrain heights are set from the terrain altitudes of the four vertex indices stored in the cell. The edge types flag is set from the tool's edge type value with cell + 0x20 + 4 * type, and the cost of demolition is set from the tool's demolition
///   cost read as unsigned.
/// - The occupant is written to the out parameter. Returns nothing.
pub fn create_underground_tool_occupant<T: OccupantTerrain + ?Sized>(
    tool: &UndergroundNetworkTool,
    terrain: &T,
    cell: &mut NetworkCellInfo,
    out: &mut Option<Rc<dyn UndergroundToolOccupant>>,
    corners: &mut [[f32; 3]; 4],
    new: fn() -> Rc<dyn UndergroundToolOccupant>,
) {
    let s = terrain.occ_cell_width();
    let x0 = cell.x().to_f32_lossy() * s;
    let z0 = cell.z().to_f32_lossy() * s;
    let x1 = x0 + s;
    let z1 = s + z0;
    *corners = [[x0, cell.height(0), z0], [x0, cell.height(1), z1], [x1, cell.height(2), z1], [x1, cell.height(3), z0]];
    let occ = new();
    let as_net = occ.clone() as Rc<dyn NetworkOccupantInterface>;
    let same = cell.occupant.as_ref().is_some_and(|o| std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(&as_net)));
    if !same {
        // AddRef of the new, the store, Release of the old.
        cell.occupant = Some(as_net);
    }
    occ.set_network_flag(cell.network_types());
    occ.init(corners);
    crate::underground_occupant::set_tuning_params(
        tool.clearance_640.get(),
        tool.flag_644.get(),
        tool.clearance_648.get(),
    );
    let mut h = [0f32; 4];
    for (k, v) in h.iter_mut().enumerate() {
        *v = terrain.occ_altitude_by_index(cell.vertex(k));
    }
    occ.set_terrain_heights(&h);
    let ty = tool.base.network_type();
    occ.set_edge_types_flag(NetworkManager_eNetworkType(ty), cell.neighborhoods[ty as usize].0.cast_unsigned());
    occ.set_cost_of_demolition(i64::from(placement_u32(tool, 0x5cc)));
    *out = Some(occ);
}

/// The u32 at `abs` within the placement parameters (`placement_params`, the `mida8` block).
fn placement_u32(tool: &UndergroundNetworkTool, abs: usize) -> u32 {
    let p = tool.base.placement_params.borrow();
    let i = abs - 0x5a8;
    u32::from_le_bytes([p.mida8[i], p.mida8[i + 1], p.mida8[i + 2], p.mida8[i + 3]])
}

/// Finds the occupants of cell (x, z) from the occupant manager, using no filter and all types, with the cell passed twice.
/// The last occupant that `pick` accepts is returned.
fn find_cell_occupant<T: ?Sized>(
    x: i32,
    z: i32,
    pick: impl Fn(&dyn OccupantInterface) -> Option<Rc<T>>,
) -> Option<Rc<T>> {
    let mut list = Vec::new();
    let cell = [x, z];
    let mgr = ctx().occupant_manager();
    mgr.get_occupants_by_standard_city_cells_filter(&mut list, Some(&cell), Some(&cell), None, 0xffff_ffff);
    list.into_iter().filter_map(|occ| pick(&*occ)).last()
}

/// The pipe tool: the underground network tool (`base`) and the byte `byte_690`.
pub struct PipeTool {
    pub base: UndergroundNetworkTool,
    /// Set to 0 by the constructor; nothing else reads or writes it.
    /// pub `byte_690`: Cell<u8>,
    pub byte_690: Cell<u8>,
}

impl Default for PipeTool {
    fn default() -> Self {
        Self::new()
    }
}

impl PipeTool {
    /// Creates the pipe tool with network type 4 and the trailing byte set to 0.
    pub fn new() -> Self {
        Self { base: UndergroundNetworkTool::new(PIPE_TOOL_NETWORK_TYPE), byte_690: Cell::new(0) }
    }

    /// Clears the two lists and tears down the base network tool; here this is just drop glue.
    pub fn drop_d1(&mut self) {}

    /// Returns the pipe occupant's IID.
    pub fn network_gziid(&self) -> u32 {
        PIPE_TOOL_NETWORK_GZIID
    }

    /// Creates a new pipe occupant (0x360 bytes), set up by [`create_underground_tool_occupant`]. The `unsigned` argument is not read.
    pub fn create_network_occupant(
        &self,
        cell: &mut NetworkCellInfo,
        out: &mut Option<Rc<dyn UndergroundToolOccupant>>,
        corners: &mut [[f32; 3]; 4],
        _flags: u32,
    ) {
        let terrain = self.base.base.terrain.borrow().clone().expect("cSC4NetworkTool+0x80 (terreno)");
        create_underground_tool_occupant(&self.base, &*terrain, cell, out, corners, pipe_occupant_hooks().new);
    }

    /// Associated function: returns the last occupant of the cell that answers the pipe occupant IID.
    pub fn find_pipe_occupant(x: i32, z: i32) -> Option<Rc<av_iface::PipeOccupant>> {
        find_cell_occupant(x, z, av_iface::OccupantInterface::as_pipe_occupant)
    }

    /// Same as the pipe occupant lookup, but for the pipe connection occupant IID.
    pub fn find_pipe_connection_occupant(x: i32, z: i32) -> Option<Rc<av_iface::PipeConnectionOccupant>> {
        find_cell_occupant(x, z, av_iface::OccupantInterface::as_pipe_connection_occupant)
    }
}

impl crate::underground_network_tool::UndergroundToolObject for PipeTool {
    fn underground(&self) -> &UndergroundNetworkTool {
        &self.base
    }
}

impl UndergroundNetworkToolVirtuals for PipeTool {
    /// Returns the pipe occupant's IID.
    fn network_gziid(&self) -> u32 {
        PIPE_TOOL_NETWORK_GZIID
    }
    /// Creates the underground occupant for this tool.
    fn create_underground_occupant(
        &self,
        cell: &mut NetworkCellInfo,
        out: &mut Option<Rc<dyn UndergroundToolOccupant>>,
        corners: &mut [[f32; 3]; 4],
        flags: u32,
    ) {
        self.create_network_occupant(cell, out, corners, flags);
    }
    fn tool_occupant_of(&self, occ: &Rc<dyn UndergroundOccupantVirtuals>) -> Option<Rc<dyn UndergroundToolOccupant>> {
        (pipe_occupant_hooks().as_tool)(occ)
    }
}

impl PipeTool {
    /// Creates the tool inside an Rc. This Rc serves as the tool's COM identity, i.e. the base network tool's `com_this`.
    pub fn new_rc() -> Rc<Self> {
        let rc = Rc::new(Self::new());
        rc.base.base.set_com_identity(&rc);
        // The vtable store of the constructor: the base's bodies reach the slots
        // UndergroundNetworkTool overrides through `this`.
        let me: Rc<dyn crate::underground_network_tool::UndergroundToolObject> = rc.clone();
        rc.base.base.set_hooks(Rc::new(crate::underground_network_tool::UndergroundNetworkToolHooks {
            tool: Rc::downgrade(&me),
        }));
        rc
    }
}

// The interface lookup is inherited from the base network tool and not overridden; the pipe tool is `this`.
crate::network_tool::network_tool_unknown!(PipeTool, |o| &o.base.base, underground base);

/// The network tool interface: Init, Shutdown, `ClearCellPreviews`, `ClearOccupantHighlights` and `StopPickAtWater` come from the underground network tool. The rest come from the base network tool.
impl NetworkToolInterface for PipeTool {
    fn self_tool(&self) -> Option<Rc<dyn NetworkToolInterface>> {
        crate::network_tool::NetworkToolClass::tool_base(self).com_this()
    }
    fn init(&self) -> bool {
        self.base.init()
    }
    fn shutdown(&self) -> bool {
        self.base.shutdown()
    }
    fn reset(&self) {
        NetworkToolInterface::reset(&self.base.base);
    }
    fn get_ui_tool(&self) -> Option<Rc<dyn NetworkToolUIInterface>> {
        NetworkToolInterface::get_ui_tool(&self.base.base)
    }
    fn place_network_occupants(
        &self,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        occupant_type: u32,
        tool: Option<&Rc<dyn NetworkToolInterface>>,
        build: bool,
        limit: i32,
    ) -> i32 {
        NetworkToolInterface::place_network_occupants(
            &self.base.base,
            x1,
            y1,
            x2,
            y2,
            occupant_type,
            tool,
            build,
            limit,
        )
    }
    fn place_network_occupant_by_id(
        &self,
        x: i32,
        y: i32,
        occupant_id: u32,
        build: bool,
        network_type: NetworkManager_eNetworkType,
    ) {
        NetworkToolInterface::place_network_occupant_by_id(&self.base.base, x, y, occupant_id, build, network_type);
    }
    fn occupant_exists(&self, x: i32, y: i32, occupant_id: u32, out_id: &mut u32) -> bool {
        NetworkToolInterface::occupant_exists(&self.base.base, x, y, occupant_id, out_id)
    }
    fn update_on_zone_change(&self, rect: GridRect<i32>, zone_flags: u32) {
        NetworkToolInterface::update_on_zone_change(&self.base.base, rect, zone_flags);
    }
    fn force_reload(&self) {
        NetworkToolInterface::force_reload(&self.base.base);
    }
    fn set_trace_final(&self, trace_final: bool) {
        NetworkToolInterface::set_trace_final(&self.base.base, trace_final);
    }
    fn clear_failure_reason(&self) {
        NetworkToolInterface::clear_failure_reason(&self.base.base);
    }
    fn get_failure_state(&self) -> bool {
        NetworkToolInterface::get_failure_state(&self.base.base)
    }
    fn get_failure_reason_string(&self, out_string: &mut EngineString) {
        NetworkToolInterface::get_failure_reason_string(&self.base.base, out_string);
    }
    fn clear_cell_previews(&self) {
        self.base.clear_cell_previews();
    }
    fn clear_occupant_highlights(&self) {
        self.base.clear_occupant_highlights();
    }
    fn draw_network_line(
        &self,
        out_start: &mut GridPoint<u32>,
        out_end: &mut GridPoint<u32>,
        connect: bool,
        network_type: NetworkManager_eNetworkType,
    ) -> bool {
        NetworkToolInterface::draw_network_line(&self.base.base, out_start, out_end, connect, network_type)
    }
    fn place_all_segments(&self, connect: bool, build: bool, preview: bool, network_type: NetworkManager_eNetworkType) {
        NetworkToolInterface::place_all_segments(&self.base.base, connect, build, preview, network_type);
    }
    fn get_cost_of_solution(&self) -> u32 {
        NetworkToolInterface::get_cost_of_solution(&self.base.base)
    }
    fn enable_preview_update(&self, enabled: bool) {
        NetworkToolInterface::enable_preview_update(&self.base.base, enabled);
    }
    fn set_anchor_points(&self, points: &[GridPoint<u32>]) {
        NetworkToolInterface::set_anchor_points(&self.base.base, points);
    }
    fn get_dragged_cells(&self, out_cells: &mut Vec<GridPoint<u32>>) {
        NetworkToolInterface::get_dragged_cells(&self.base.base, out_cells);
    }
    fn set_valid_step_count(&self, count: i32) {
        NetworkToolInterface::set_valid_step_count(&self.base.base, count);
    }
    fn get_valid_step_count(&self) -> i32 {
        NetworkToolInterface::get_valid_step_count(&self.base.base)
    }
    fn get_straight_step_count(&self) -> i32 {
        NetworkToolInterface::get_straight_step_count(&self.base.base)
    }
    fn get_total_step_count(&self) -> i32 {
        NetworkToolInterface::get_total_step_count(&self.base.base)
    }
    fn is_regular_step(&self, step: i32) -> bool {
        NetworkToolInterface::is_regular_step(&self.base.base, step)
    }
    fn get_last_valid_point(&self, out_point: &mut GridPoint<u32>) {
        NetworkToolInterface::get_last_valid_point(&self.base.base, out_point);
    }
    fn get_possible_bridges(&self, out_bridges: &mut Vec<i32>) -> bool {
        NetworkToolInterface::get_possible_bridges(&self.base.base, out_bridges)
    }
    fn get_preferred_bridge(&self) -> i32 {
        NetworkToolInterface::get_preferred_bridge(&self.base.base)
    }
    fn set_preferred_bridge(&self, bridge_index: i32) {
        NetworkToolInterface::set_preferred_bridge(&self.base.base, bridge_index);
    }
    fn get_bridge_altitude_override(&self) -> f32 {
        NetworkToolInterface::get_bridge_altitude_override(&self.base.base)
    }
    fn set_bridge_altitude_override(&self, altitude: f32) {
        NetworkToolInterface::set_bridge_altitude_override(&self.base.base, altitude);
    }
    fn get_bridge_name(&self, out_name: &mut EngineString, bridge_id: i32) {
        NetworkToolInterface::get_bridge_name(&self.base.base, out_name, bridge_id);
    }
    fn get_major_bridge(&self) -> i32 {
        NetworkToolInterface::get_major_bridge(&self.base.base)
    }
    fn get_major_bridge_altitude(&self, out_altitude: &mut f32) -> bool {
        NetworkToolInterface::get_major_bridge_altitude(&self.base.base, out_altitude)
    }
    fn get_major_bridge_reference_altitude(&self, out_reference_altitude: &mut f32) -> bool {
        NetworkToolInterface::get_major_bridge_reference_altitude(&self.base.base, out_reference_altitude)
    }
    fn is_major_bridge_land_bridge(&self) -> bool {
        NetworkToolInterface::is_major_bridge_land_bridge(&self.base.base)
    }
    fn get_bridge_bitmap_key(&self, bridge_id: i32, out_group: &mut u32, out_instance: &mut u32) -> bool {
        NetworkToolInterface::get_bridge_bitmap_key(&self.base.base, bridge_id, out_group, out_instance)
    }
    fn get_possible_neighbor_connection(
        &self,
        neighbor_connection_info: &mut NetworkTool_NeighborConnectionInfo,
    ) -> bool {
        NetworkToolInterface::get_possible_neighbor_connection(&self.base.base, neighbor_connection_info)
    }
    fn view_input_control_id(&self) -> i32 {
        NetworkToolInterface::view_input_control_id(&self.base.base)
    }
    fn cursor_id(&self) -> i32 {
        NetworkToolInterface::cursor_id(&self.base.base)
    }
    fn directional_cursor_base(&self) -> i32 {
        NetworkToolInterface::directional_cursor_base(&self.base.base)
    }
    fn pen_width(&self, out_width: &mut i32, out_height: &mut i32) {
        NetworkToolInterface::pen_width(&self.base.base, out_width, out_height);
    }
    fn stop_pick_at_water(&self) -> bool {
        self.base.stop_pick_at_water()
    }
    fn get_tool_view_id(&self) -> i32 {
        NetworkToolInterface::get_tool_view_id(&self.base.base)
    }
    fn get_placement_params(&self, out_placement_params: &mut NetworkToolPlacementParams) {
        NetworkToolInterface::get_placement_params(&self.base.base, out_placement_params);
    }
    fn query_user_for_potential_intersections(&self) {
        NetworkToolInterface::query_user_for_potential_intersections(&self.base.base);
    }
    fn destroy_occupants_and_resolve(&self, occupants: &[Rc<dyn NetworkOccupantInterface>]) {
        NetworkToolInterface::destroy_occupants_and_resolve(&self.base.base, occupants);
    }
}

/// `DoMessage` is inherited from the base network tool and not overridden. The message target is the one the base registers in Init.
impl framework::message2::MessageTarget2Interface for PipeTool {
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        self.base.base.do_message_2(msg)
    }
}

#[cfg(test)]
mod tests_find_pipe;
#[cfg(test)]
mod tests_pipe_tool;
