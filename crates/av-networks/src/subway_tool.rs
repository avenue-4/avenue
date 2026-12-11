//! Occupant filter of the subway tool.

use std::rc::Rc;

use ::av_lib::occupant_filter::OccupantFilter;
use av_iface::*;

use crate::network_tool_placement::{
    FILTER_NETWORK_FLAGS, get_property_value_bool, get_property_value_u8s, holder_ref, network_filter_unknown, occ_ref,
};

/// u8 list property in which the value 6 marks a subway station.
pub const PROP_SUBWAY_STATION_TYPES: u32 = 0xe90e25a1;
/// The byte of `PROP_SUBWAY_STATION_TYPES` that marks a subway station (`cmpb $6`).
pub const SUBWAY_STATION_TYPE: u8 = 6;
/// Bool property that includes a holder.
pub const PROP_SUBWAY_FILTER_BOOL: u32 = 0xcaa45671;
/// Occupant type whose two groups are included.
pub const TYPE_SUBWAY_GROUPED: u32 = 0xc7cc75f1;
/// The groups (`IsOccupantGroup`) included for that type, in test order (16919, 16904).
pub const SUBWAY_GROUPS: [u32; 2] = [0x4217, 0x4208];

/// The filter is 24 bytes and its constructor is inlined at callers.
/// Teardown only restores the base's vtable and frees the allocation; the type has no Drop impl.
pub struct SubwayOccupantFilter {
    pub base: OccupantFilter,
}

impl SubwayOccupantFilter {
    pub fn new() -> Rc<Self> {
        Rc::new(Self { base: OccupantFilter::new() })
    }

    /// Static: the u8 list `PROP_SUBWAY_STATION_TYPES` of the occupant's property holder contains 6.
    pub fn is_occupant_subway_station(occ: &Rc<dyn OccupantInterface>) -> bool {
        let holder = occ.as_property_holder();
        let mut v = Vec::new();
        get_property_value_u8s(&**holder_ref(holder.as_ref()), PROP_SUBWAY_STATION_TYPES, &mut v)
            && v.contains(&SUBWAY_STATION_TYPE)
    }
}

network_filter_unknown!(SubwayOccupantFilter);

impl OccupantFilterInterface for SubwayOccupantFilter {
    /// Checks in order and the first hit wins: for a network occupant, its network flag masked with 0x1f4f is the answer; an occupant answering the subway filter IID is included at once; a subway station is included; an occupant of type 0xc7cc75f1 whose group is 0x4217 or 0x4208 is included; otherwise the property holder's inclusion check decides.
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ_ref(occupant);
        if let Some(net) = occ.as_network_occupant() {
            let flags = net.get_network_flag();
            drop(net);
            if flags & FILTER_NETWORK_FLAGS != 0 {
                return true;
            }
        }
        if occ.underground_piece_kind() == Some(av_iface::UndergroundPieceKind::SubwayConnection) {
            return true;
        }
        if Self::is_occupant_subway_station(occ) {
            return true;
        }
        if occ.get_type() == TYPE_SUBWAY_GROUPED {
            for g in SUBWAY_GROUPS {
                if occ.is_occupant_group(g) {
                    return true;
                }
            }
        }
        let holder = occ.as_property_holder();
        self.is_property_holder_included(holder.as_ref())
    }
    /// The base's `IsOccupantTypeIncluded` (true).
    fn is_occupant_type_included(&self, occupant_type: u32) -> bool {
        self.base.is_occupant_type_included(occupant_type)
    }
    /// Included if the u8 list `PROP_SUBWAY_STATION_TYPES` contains 6; otherwise the bool property `PROP_SUBWAY_FILTER_BOOL` decides, defaulting to false when it is absent.
    fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        let h = holder_ref(holder);
        let mut v = Vec::new();
        if get_property_value_u8s(&**h, PROP_SUBWAY_STATION_TYPES, &mut v) && v.contains(&SUBWAY_STATION_TYPE) {
            return true;
        }
        let mut b = false;
        get_property_value_bool(&**h, PROP_SUBWAY_FILTER_BOOL, &mut b);
        b
    }
}

impl SubwayTool {
    /// Built as a reference-counted tool whose Rc is the tool's COM identity (the `com_this` of the network tool base).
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

// The interface lookup is inherited from the network tool base unchanged; `this` is the SubwayTool.
crate::network_tool::network_tool_unknown!(SubwayTool, |o| &o.base.base, underground base);

/// The interface methods Init, Shutdown, `ClearCellPreviews`, `ClearOccupantHighlights` and `StopPickAtWater` come from the underground tool base; the rest come from the network tool base.
impl NetworkToolInterface for SubwayTool {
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
        z1: i32,
        x2: i32,
        z2: i32,
        zone_type: u32,
        network_tool: Option<&Rc<dyn NetworkToolInterface>>,
        build: bool,
        altitude: i32,
    ) -> i32 {
        NetworkToolInterface::place_network_occupants(
            &self.base.base,
            x1,
            z1,
            x2,
            z2,
            zone_type,
            network_tool,
            build,
            altitude,
        )
    }
    fn place_network_occupant_by_id(
        &self,
        x: i32,
        y: i32,
        occupant_id: u32,
        preview: bool,
        network_type: NetworkManager_eNetworkType,
    ) {
        NetworkToolInterface::place_network_occupant_by_id(&self.base.base, x, y, occupant_id, preview, network_type);
    }
    fn occupant_exists(&self, x: i32, y: i32, occupant_id: u32, out_occupant_value: &mut u32) -> bool {
        NetworkToolInterface::occupant_exists(&self.base.base, x, y, occupant_id, out_occupant_value)
    }
    fn update_on_zone_change(&self, rect: GridRect<i32>, zone_type: u32) {
        NetworkToolInterface::update_on_zone_change(&self.base.base, rect, zone_type);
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
        out_point: &mut GridPoint<u32>,
        out_point2: &mut GridPoint<u32>,
        connect: bool,
        network_type: NetworkManager_eNetworkType,
    ) -> bool {
        NetworkToolInterface::draw_network_line(&self.base.base, out_point, out_point2, connect, network_type)
    }
    fn place_all_segments(
        &self,
        include_bridges: bool,
        draw_line: bool,
        is_made: bool,
        network_kind: NetworkManager_eNetworkType,
    ) {
        NetworkToolInterface::place_all_segments(&self.base.base, include_bridges, draw_line, is_made, network_kind);
    }
    fn get_cost_of_solution(&self) -> u32 {
        NetworkToolInterface::get_cost_of_solution(&self.base.base)
    }
    fn enable_preview_update(&self, preview_update: bool) {
        NetworkToolInterface::enable_preview_update(&self.base.base, preview_update);
    }
    fn set_anchor_points(&self, anchor_points: &[GridPoint<u32>]) {
        NetworkToolInterface::set_anchor_points(&self.base.base, anchor_points);
    }
    fn get_dragged_cells(&self, out_points: &mut Vec<GridPoint<u32>>) {
        NetworkToolInterface::get_dragged_cells(&self.base.base, out_points);
    }
    fn set_valid_step_count(&self, valid_step_count: i32) {
        NetworkToolInterface::set_valid_step_count(&self.base.base, valid_step_count);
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
    fn is_regular_step(&self, regular_step: i32) -> bool {
        NetworkToolInterface::is_regular_step(&self.base.base, regular_step)
    }
    fn get_last_valid_point(&self, out_point: &mut GridPoint<u32>) {
        NetworkToolInterface::get_last_valid_point(&self.base.base, out_point);
    }
    fn get_possible_bridges(&self, out_values: &mut Vec<i32>) -> bool {
        NetworkToolInterface::get_possible_bridges(&self.base.base, out_values)
    }
    fn get_preferred_bridge(&self) -> i32 {
        NetworkToolInterface::get_preferred_bridge(&self.base.base)
    }
    fn set_preferred_bridge(&self, preferred_bridge: i32) {
        NetworkToolInterface::set_preferred_bridge(&self.base.base, preferred_bridge);
    }
    fn get_bridge_altitude_override(&self) -> f32 {
        NetworkToolInterface::get_bridge_altitude_override(&self.base.base)
    }
    fn set_bridge_altitude_override(&self, bridge_altitude_override: f32) {
        NetworkToolInterface::set_bridge_altitude_override(&self.base.base, bridge_altitude_override);
    }
    fn get_bridge_name(&self, out_string: &mut EngineString, bridge_id: i32) {
        NetworkToolInterface::get_bridge_name(&self.base.base, out_string, bridge_id);
    }
    fn get_major_bridge(&self) -> i32 {
        NetworkToolInterface::get_major_bridge(&self.base.base)
    }
    fn get_major_bridge_altitude(&self, out_major_bridge_altitude: &mut f32) -> bool {
        NetworkToolInterface::get_major_bridge_altitude(&self.base.base, out_major_bridge_altitude)
    }
    fn get_major_bridge_reference_altitude(&self, out_major_bridge_reference_altitude: &mut f32) -> bool {
        NetworkToolInterface::get_major_bridge_reference_altitude(&self.base.base, out_major_bridge_reference_altitude)
    }
    fn is_major_bridge_land_bridge(&self) -> bool {
        NetworkToolInterface::is_major_bridge_land_bridge(&self.base.base)
    }
    fn get_bridge_bitmap_key(&self, id: i32, out_group: &mut u32, out_instance: &mut u32) -> bool {
        NetworkToolInterface::get_bridge_bitmap_key(&self.base.base, id, out_group, out_instance)
    }
    fn get_possible_neighbor_connection(
        &self,
        out_neighbor_connection_info: &mut NetworkTool_NeighborConnectionInfo,
    ) -> bool {
        NetworkToolInterface::get_possible_neighbor_connection(&self.base.base, out_neighbor_connection_info)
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

// ---- R-O2-01: SubwayTool ----

use std::cell::Cell;

use crate::network_world_cache::NetworkCellInfo;
use crate::pipe_tool::{UndergroundOccupantHooks, create_underground_tool_occupant};
use crate::underground_connection_occupant::UndergroundOccupantVirtuals;
use crate::underground_network_tool::{
    UndergroundNetworkTool, UndergroundNetworkToolVirtuals, UndergroundToolOccupant,
};

/// Network IID of the subway tool: 0xca16374f.
pub const SUBWAY_TOOL_NETWORK_GZIID: u32 = 0xca16_374f;
/// Network type passed to the base: 7.
pub const SUBWAY_TOOL_NETWORK_TYPE: u32 = 7;

#[cfg(test)]
thread_local! {
    static SUBWAY_OCCUPANT_HOOKS: Cell<Option<UndergroundOccupantHooks>> = const { Cell::new(None) };
}

/// Test seam: replaces the subway occupant constructor (allocation of 0x3b8 bytes).
#[cfg(test)]
pub fn set_subway_occupant_hooks(h: Option<UndergroundOccupantHooks>) {
    SUBWAY_OCCUPANT_HOOKS.with(|c| c.set(h));
}

/// Creates the subway occupant as the port's COM object [`crate::underground_occupant_com::UndergroundOccupantCom::new_subway`].
fn subway_occupant_hooks() -> UndergroundOccupantHooks {
    #[cfg(test)]
    if let Some(h) = SUBWAY_OCCUPANT_HOOKS.with(Cell::get) {
        return h;
    }
    UndergroundOccupantHooks {
        new: crate::underground_occupant_com::new_subway_tool_occupant,
        as_tool: crate::underground_occupant_com::underground_tool_occupant_of,
    }
}

/// `SubwayTool` is built on the underground network tool and adds the byte `f690`.
pub struct SubwayTool {
    pub base: UndergroundNetworkTool,
    /// Set to 0 in the constructor; nothing else reads or writes it.
    pub f690: Cell<u8>,
}

impl Default for SubwayTool {
    fn default() -> Self {
        Self::new()
    }
}

impl SubwayTool {
    /// Constructs the base with network type 7 and zero-initialises the extra field.
    pub fn new() -> Self {
        Self { base: UndergroundNetworkTool::new(SUBWAY_TOOL_NETWORK_TYPE), f690: Cell::new(0) }
    }

    /// Clears the tool's two internal lists, then runs the base teardown; in Rust the drop glue handles this, so the body is empty.
    pub fn drop_d1(&mut self) {}

    /// Returns the IID identifying the subway network.
    pub fn network_gziid(&self) -> u32 {
        SUBWAY_TOOL_NETWORK_GZIID
    }

    /// Creates a subway occupant for a network cell (allocated at 0x3b8 bytes) and sets it up with the same routine the pipe tool uses.
    pub fn create_network_occupant(
        &self,
        cell: &mut NetworkCellInfo,
        out: &mut Option<Rc<dyn UndergroundToolOccupant>>,
        corners: &mut [[f32; 3]; 4],
        _flags: u32,
    ) {
        let terrain = self.base.base.terrain.borrow().clone().expect("cSC4NetworkTool+0x80 (terreno)");
        create_underground_tool_occupant(&self.base, &*terrain, cell, out, corners, subway_occupant_hooks().new);
    }
}

impl crate::underground_network_tool::UndergroundToolObject for SubwayTool {
    fn underground(&self) -> &UndergroundNetworkTool {
        &self.base
    }
}

impl UndergroundNetworkToolVirtuals for SubwayTool {
    /// Returns the subway network IID.
    fn network_gziid(&self) -> u32 {
        SUBWAY_TOOL_NETWORK_GZIID
    }
    /// Creates the underground occupant for a network cell.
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
        (subway_occupant_hooks().as_tool)(occ)
    }
}

/// Message handling is inherited from the network tool base; the message target is the one the base registers during init.
impl framework::message2::MessageTarget2Interface for SubwayTool {
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        self.base.base.do_message_2(msg)
    }
}

#[cfg(test)]
mod tests_subway_tool;
