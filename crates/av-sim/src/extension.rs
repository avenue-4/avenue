//! The simulators' reads of the generic extension points: rule values ([`framework::extension::rules`]) and
//! decision sites ([`framework::extension::decide`]).
//!
//! Each site resolves its answer in one place here, from the rules in force, the decision handler, and the legacy
//! switch it started from, in this order:
//! - a rule a mod moved off the original's value drives the site;
//! - a decision site some mod subscribed to drives the site: the handler folds the original game's answer;
//! - otherwise the legacy switch decides, as before, and with it off the site is the original game.
//!
//! So with no mod running every site is the original game, bit for bit; a mod that sets the rule (or answers the
//! decision site) the way the legacy switch would gets exactly the legacy switch's behaviour.
//!
//! The resolvers take the rules and the legacy switch as arguments, so they are pure; the sites read the rules
//! through [`with_rules`] and ask the decision sites through [`subscribed`] and [`decide`].

use framework::extension::decide::{self as framework_decide, Site};
use framework::extension::rules::{
    self as framework_rules, LotFacingNetworks, ORIGINAL_AUTO_CONNECT_STUB_NETWORKS, ORIGINAL_LOT_FACING_LOW_PRIORITY,
    ORIGINAL_LOT_FACING_MASK, ORIGINAL_LOT_ROAD_ACCESS_NETWORKS, ORIGINAL_NEIGHBOR_COMMUTE_EDGES,
    ORIGINAL_PATH_PRIOR_CHECK_TRAVEL_TYPES, ORIGINAL_TRANSIT_NETWORK_TYPES, ORIGINAL_TUNNEL_ROUTED_NETWORK_TYPES,
    RuleSet, StyleCheck,
};

/// One bit per map edge, in the order of [`RuleSet::neighbor_commute_edges`]: west, north, east, south.
pub const EDGE_WEST: u8 = 1 << 0;
pub const EDGE_NORTH: u8 = 1 << 1;
pub const EDGE_EAST: u8 = 1 << 2;
pub const EDGE_SOUTH: u8 = 1 << 3;

/// The neighbour commute edges of community fix B0401: a west or east start ends on the west or east edge only, a
/// north or south start on the north or south edge only (no commute through a map corner).
pub const B0401_NEIGHBOR_COMMUTE_EDGES: [u8; 4] =
    [EDGE_WEST | EDGE_EAST, EDGE_NORTH | EDGE_SOUTH, EDGE_WEST | EDGE_EAST, EDGE_NORTH | EDGE_SOUTH];

/// The travel types whose prior is checked with community fix B0409: the original's road types 1, 2 and 4, plus
/// train 3, freight train 5, light rail 7 and monorail 8.
pub const B0409_PATH_PRIOR_CHECK_TRAVEL_TYPES: u64 = crate::path_finder::B0409_PRIOR_CHECK_TYPES;

/// The network types the `nam` mod's tunnels (N6) add after the original's: Dirt Road, Street and Light Rail.
pub const N6_EXTRA_TUNNEL_NETWORK_TYPES: [u32; 3] = [11, 3, 8];

/// The Dirt Road network type's bit, which the `nam` mod's lot access (N13) adds.
pub const DIRT_ROAD_NETWORK_BIT: u32 = 1 << 11;

/// The seaport trip factor order of community fix B0430: the two factors swapped.
pub const B0430_SEAPORT_TRIP_FACTOR_ORDER: [u8; 2] = [1, 0];

/// The trip capacity wealth sources of community fix B0414: each wealth reads its own.
pub const B0414_TRIP_CAPACITY_WEALTH_SOURCE: [u8; 3] = [0, 1, 2];

// --- Reading the rules and the decision sites ---

/// Calls `read` with the rules in force.
pub fn with_rules<R>(read: impl FnOnce(&RuleSet) -> R) -> R {
    #[cfg(test)]
    if let Some(rules) = test_support::thread_rules() {
        return read(&rules);
    }
    framework_rules::with_current(read)
}

/// Whether some mod answers `site`.
#[must_use]
pub fn subscribed(site: Site) -> bool {
    #[cfg(test)]
    if let Some(mask) = test_support::thread_decider_mask() {
        return mask & site.bit() != 0;
    }
    framework_decide::has_subscriber(site)
}

/// The answer at `site`: `current` (the original game's) folded by the subscribed handler.
#[must_use]
pub fn decide(site: Site, args: [i64; 4], current: i64) -> i64 {
    #[cfg(test)]
    if let Some(answer) = test_support::thread_decide(site, args, current) {
        return answer;
    }
    framework_decide::decide(site, args, current)
}

/// [`decide`] for a yes/no site: the original's `current` travels as 0 or 1, and any answer but 0 is yes.
#[must_use]
pub fn decide_bool(site: Site, args: [i64; 4], current: bool) -> bool {
    decide(site, args, i64::from(current)) != 0
}

/// [`decide`] for a site whose answer is an `f32`, travelling as its bits.
#[must_use]
pub fn decide_f32(site: Site, args: [i64; 4], current: f32) -> f32 {
    let answer = decide(site, args, i64::from(current.to_bits()));
    // An answer that is no `f32`'s bits leaves the original's value.
    u32::try_from(answer).map_or(current, f32::from_bits)
}

/// The bits of an `f32` as a decision argument.
#[must_use]
pub fn f32_arg(value: f32) -> i64 {
    i64::from(value.to_bits())
}

// --- Rule values (E1) ---

/// The destination edges a neighbour commute may use, per start edge: the rule when a mod set it, else B0401's
/// matrix when its legacy switch is on, else every edge (the original).
#[must_use]
pub fn neighbor_commute_edges(rules: &RuleSet, legacy_b0401: bool) -> [u8; 4] {
    if rules.neighbor_commute_edges != ORIGINAL_NEIGHBOR_COMMUTE_EDGES {
        rules.neighbor_commute_edges
    } else if legacy_b0401 {
        B0401_NEIGHBOR_COMMUTE_EDGES
    } else {
        ORIGINAL_NEIGHBOR_COMMUTE_EDGES
    }
}

/// The edges a rectangle `x1..=x2`, `y1..=y2` lies on, for a map of `cell_count_x` by `cell_count_z` cells: west
/// when it starts left of the map, east when it ends on the column past it, north above, south past the last row.
#[must_use]
pub fn start_edges(x1: i32, y1: i32, x2: i32, y2: i32, cell_count_x: i32, cell_count_z: i32) -> u8 {
    let mut edges = 0;
    if x1 < 0 {
        edges |= EDGE_WEST;
    }
    if y1 < 0 {
        edges |= EDGE_NORTH;
    }
    if x2 == cell_count_x {
        edges |= EDGE_EAST;
    }
    if y2 == cell_count_z {
        edges |= EDGE_SOUTH;
    }
    edges
}

/// The edges the cell `(x, z)` lies on, outside a map of `cell_count_x` by `cell_count_z` cells.
#[must_use]
pub fn cell_edges(x: i32, z: i32, cell_count_x: i32, cell_count_z: i32) -> u8 {
    let mut edges = 0;
    if x < 0 {
        edges |= EDGE_WEST;
    }
    if z < 0 {
        edges |= EDGE_NORTH;
    }
    if x >= cell_count_x {
        edges |= EDGE_EAST;
    }
    if z >= cell_count_z {
        edges |= EDGE_SOUTH;
    }
    edges
}

/// Whether a commute that starts on the edges `start` may end on the edges `dest`: every pair of a start edge and a
/// destination edge must be allowed by `matrix` (per start edge, the destination edges it may use).
#[must_use]
pub fn edge_pair_allowed(matrix: &[u8; 4], start: u8, dest: u8) -> bool {
    (0..4).all(|edge| start & (1 << edge) == 0 || dest & !matrix[edge] == 0)
}

/// The travel types whose prior is checked before a path search: the rule when a mod set it, else B0409's set when
/// its legacy switch is on, else the original's `0x16`.
#[must_use]
pub fn path_prior_check_travel_types(rules: &RuleSet, legacy_b0409: bool) -> u64 {
    if rules.path_prior_check_travel_types != ORIGINAL_PATH_PRIOR_CHECK_TRAVEL_TYPES {
        rules.path_prior_check_travel_types
    } else if legacy_b0409 {
        B0409_PATH_PRIOR_CHECK_TRAVEL_TYPES
    } else {
        ORIGINAL_PATH_PRIOR_CHECK_TRAVEL_TYPES
    }
}

/// The strategy `ordinance` falls back to when its exemplar has none: the rule's table when a mod set one, else
/// B0422's Carpool Incentive strategy when its legacy switch is on, else none (the original).
#[must_use]
pub fn ordinance_travel_fallback(rules: &RuleSet, ordinance: u32, legacy_b0422: bool) -> Option<[i32; 9]> {
    use crate::traffic_simulator::{CARPOOL_INCENTIVE_TRAVEL_STRATEGY, ORDINANCE_CARPOOL_INCENTIVE};
    if !rules.ordinance_travel_strategy_fallback.is_empty() {
        rules.ordinance_travel_fallback(ordinance)
    } else {
        (legacy_b0422 && ordinance == ORDINANCE_CARPOOL_INCENTIVE).then_some(CARPOOL_INCENTIVE_TRAVEL_STRATEGY)
    }
}

/// Whether an enacted Carpool Incentive cuts car volume: the rule when a mod set one, else not with B0422's legacy
/// switch on, else yes (the original).
#[must_use]
pub fn carpool_cuts_car_volume(rules: &RuleSet, legacy_b0422: bool) -> bool {
    if rules.ordinance_car_volume_cut.is_some() {
        rules.ordinance_cuts_car_volume(crate::traffic_simulator::ORDINANCE_CARPOOL_INCENTIVE, true)
    } else {
        !legacy_b0422
    }
}

/// For each wealth, the wealth whose trip capacity it reads: the rule when a mod set it, else B0414's own wealth when
/// its legacy switch is on, else wealth 0 for all (the original).
#[must_use]
pub fn trip_capacity_wealth_source(rules: &RuleSet, legacy_b0414: bool) -> [u8; 3] {
    if rules.trip_capacity_wealth_source != [0, 0, 0] {
        rules.trip_capacity_wealth_source
    } else if legacy_b0414 {
        B0414_TRIP_CAPACITY_WEALTH_SOURCE
    } else {
        [0, 0, 0]
    }
}

/// The value a building type's property reads as: the rule's overrides when a mod set some, else the Opera House
/// school capacity of B0426 when its legacy switch is on, else `value` (the original).
#[must_use]
pub fn read_property(rules: &RuleSet, legacy_b0426: bool, building_type: u32, property: u32, value: u32) -> u32 {
    use crate::residential_simulator::{
        OPERA_HOUSE_BUILDING_TYPE, OPERA_HOUSE_FIXED_CAPACITY, OPERA_HOUSE_SHIPPED_CAPACITY, PROP_SCHOOL_CAPACITY,
    };
    if !rules.property_read_overrides.is_empty() {
        rules.read_property(building_type, property, value)
    } else if legacy_b0426
        && building_type == OPERA_HOUSE_BUILDING_TYPE
        && property == PROP_SCHOOL_CAPACITY
        && value == OPERA_HOUSE_SHIPPED_CAPACITY
    {
        OPERA_HOUSE_FIXED_CAPACITY
    } else {
        value
    }
}

/// Whether any property read may be answered differently from its stored value (a quick test before the building
/// type is looked up).
#[must_use]
pub fn property_reads_overridden(rules: &RuleSet, legacy_b0426: bool) -> bool {
    !rules.property_read_overrides.is_empty() || legacy_b0426
}

/// The order the two seaport trip factors apply in: the rule when a mod set it, else B0430's swap when its legacy
/// switch is on, else `[0, 1]` (the original).
#[must_use]
pub fn seaport_trip_factor_order(rules: &RuleSet, legacy_b0430: bool) -> [u8; 2] {
    if rules.seaport_trip_factor_order != [0, 1] {
        rules.seaport_trip_factor_order
    } else if legacy_b0430 {
        B0430_SEAPORT_TRIP_FACTOR_ORDER
    } else {
        [0, 1]
    }
}

/// Picks the two factors in `order` (a permutation of `[0, 1]`; any other index reads the first factor).
#[must_use]
pub fn ordered_pair(factors: (f32, f32), order: [u8; 2]) -> (f32, f32) {
    let pick = |index: u8| if index == 1 { factors.1 } else { factors.0 };
    (pick(order[0]), pick(order[1]))
}

/// The styles the growth check accepts: the rule when a mod set it, else every active style with B0431's legacy
/// switch on, else the current style (the original).
#[must_use]
pub fn building_style_check(rules: &RuleSet, legacy_b0431: bool) -> StyleCheck {
    if rules.building_style_check != StyleCheck::CurrentStyle {
        rules.building_style_check
    } else if legacy_b0431 {
        StyleCheck::ActiveStyles
    } else {
        StyleCheck::CurrentStyle
    }
}

/// The networks whose stubs connect on their own: the rule when a mod set it, else none with the `nam` mod's N5 on,
/// else Road, Street, One-Way Road and Dirt Road (the original).
#[must_use]
pub fn auto_connect_stub_networks(rules: &RuleSet, legacy_n5: bool) -> u32 {
    if rules.auto_connect_stub_networks != ORIGINAL_AUTO_CONNECT_STUB_NETWORKS {
        rules.auto_connect_stub_networks
    } else if legacy_n5 {
        0
    } else {
        ORIGINAL_AUTO_CONNECT_STUB_NETWORKS
    }
}

/// The network types routed through tunnels, in the order they are tried: the rule when a mod set it, else the
/// original's followed by the `nam` mod's N6 types when its legacy switch is on, else the original's.
#[must_use]
pub fn tunnel_routed_network_types(rules: &RuleSet, legacy_n6: bool) -> Vec<u32> {
    if rules.tunnel_routed_network_types != ORIGINAL_TUNNEL_ROUTED_NETWORK_TYPES {
        rules.tunnel_routed_network_types.clone()
    } else if legacy_n6 {
        ORIGINAL_TUNNEL_ROUTED_NETWORK_TYPES.into_iter().chain(N6_EXTRA_TUNNEL_NETWORK_TYPES).collect()
    } else {
        ORIGINAL_TUNNEL_ROUTED_NETWORK_TYPES.to_vec()
    }
}

/// The networks that give a lot road access: the rule when a mod set it, else the original's plus Dirt Road with
/// the `nam` mod's N13 on, else the original's.
#[must_use]
pub fn lot_road_access_networks(rules: &RuleSet, legacy_n13: bool) -> u32 {
    if rules.lot_road_access_networks != ORIGINAL_LOT_ROAD_ACCESS_NETWORKS {
        rules.lot_road_access_networks
    } else if legacy_n13 {
        ORIGINAL_LOT_ROAD_ACCESS_NETWORKS | DIRT_ROAD_NETWORK_BIT
    } else {
        ORIGINAL_LOT_ROAD_ACCESS_NETWORKS
    }
}

/// The networks a lot may face: the rule when a mod set it, else the original's plus Dirt Road with the `nam` mod's
/// N13 on, else the original's.
#[must_use]
pub fn lot_facing_networks(rules: &RuleSet, legacy_n13: bool) -> LotFacingNetworks {
    if rules.lot_facing_networks != LotFacingNetworks::default() {
        rules.lot_facing_networks
    } else if legacy_n13 {
        LotFacingNetworks {
            mask: ORIGINAL_LOT_FACING_MASK | DIRT_ROAD_NETWORK_BIT,
            low_priority: ORIGINAL_LOT_FACING_LOW_PRIORITY | DIRT_ROAD_NETWORK_BIT,
        }
    } else {
        LotFacingNetworks::default()
    }
}

/// The transit network bits of each network type: the rule when a mod set it, else the `nam` mod's dual network
/// transit table with N14 on, else the original's.
#[must_use]
pub fn transit_network_types(rules: &RuleSet, legacy_n14: bool) -> [u32; 13] {
    use crate::traffic_simulator::K_NETWORK_MANAGER_TYPE_TO_TRANSIT_NETWORK_TYPE_NAM;
    if rules.transit_network_types != ORIGINAL_TRANSIT_NETWORK_TYPES {
        rules.transit_network_types
    } else if legacy_n14 {
        K_NETWORK_MANAGER_TYPE_TO_TRANSIT_NETWORK_TYPE_NAM
    } else {
        ORIGINAL_TRANSIT_NETWORK_TYPES
    }
}

/// The network types the transit network `mode` runs on, one bit per network type: those whose entry of `transit`
/// holds the mode's bit, unless a rule replaces the networks of a travel type of that mode (each travel type of
/// the mode adds its own).
#[must_use]
pub fn transit_mode_networks(rules: &RuleSet, transit: &[u32; 13], mode: u32) -> u32 {
    let mode_bit = 1u32.checked_shl(mode).unwrap_or(0);
    let original = (0..13u32).filter(|&t| transit[t as usize] & mode_bit != 0).fold(0u32, |mask, t| mask | 1 << t);
    if rules.travel_type_network_flags.is_empty() {
        return original;
    }
    let mut travel_types = crate::path_finder::K_TRAVEL_MODE_TO_TRANSIT_NETWORK
        .iter()
        .enumerate()
        .filter(|&(_, &m)| m == mode)
        .map(|(travel_type, _)| travel_type)
        .peekable();
    if travel_types.peek().is_none() {
        return original;
    }
    travel_types.fold(0u32, |mask, travel_type| {
        let travel_type = u8::try_from(travel_type).unwrap_or(u8::MAX);
        mask | rules.travel_type_networks(travel_type, original)
    })
}

// --- Decision sites (E2) ---

/// Whether a port's stage swap retires the old stage's demand effect first: the handler's fold of the original's
/// no when a mod answers [`Site::PortStageSwap`], else B0402's legacy switch.
#[must_use]
pub fn port_stage_swap_retires(old_building_type: u32, new_lot_config: u32, stage: u32, legacy_b0402: bool) -> bool {
    if subscribed(Site::PortStageSwap) {
        let args = [i64::from(old_building_type), i64::from(new_lot_config), i64::from(stage), 0];
        decide_bool(Site::PortStageSwap, args, false)
    } else {
        legacy_b0402
    }
}

/// Whether the candidate lots of a developer get their side scores: the handler's fold of the original's answer (a
/// rail weight) when a mod answers [`Site::GrowthSideBonus`], else any side weight with B0406's legacy switch on,
/// else the rail weight (the original).
#[must_use]
pub fn growth_side_bonus(dev_type: i32, rail: f32, avenue: f32, road: f32, legacy_b0406: bool) -> bool {
    let original = rail != 0.0;
    if subscribed(Site::GrowthSideBonus) {
        let args = [i64::from(dev_type), f32_arg(rail), f32_arg(avenue), f32_arg(road)];
        decide_bool(Site::GrowthSideBonus, args, original)
    } else if legacy_b0406 {
        original || avenue != 0.0 || road != 0.0
    } else {
        original
    }
}

/// Whether a lot occupied by buildings of the wealths `occupied_wealth_mask` may be replaced by a configuration
/// taking the wealths `cfg_wealth_mask()`: the handler's fold of the original's yes when a mod answers
/// [`Site::GrowthReplaceOccupied`], else not when No Kick Out's legacy switch is on and an occupant's wealth is not
/// taken, else yes (the original). `cfg_wealth_mask` is computed only when needed.
#[must_use]
pub fn growth_replace_occupied(
    occupied_wealth_mask: u32,
    cfg_wealth_mask: impl FnOnce() -> u32,
    legacy_no_kick_out: bool,
) -> bool {
    if occupied_wealth_mask == 0 {
        return true;
    }
    if subscribed(Site::GrowthReplaceOccupied) {
        let args = [i64::from(occupied_wealth_mask), i64::from(cfg_wealth_mask()), 0, 0];
        decide_bool(Site::GrowthReplaceOccupied, args, true)
    } else {
        !(legacy_no_kick_out && occupied_wealth_mask & !cfg_wealth_mask() != 0)
    }
}

/// Whether the rail prior rebuild runs at the tunnel cell `(x, z)` for the rail travel type `travel_type`: the
/// handler's fold of the original's yes when a mod answers [`Site::PriorRebuildCell`], else not with B0593's legacy
/// switch on.
#[must_use]
pub fn prior_rebuild_tunnel_cell(x: i32, z: i32, travel_type: u32, legacy_b0593: bool) -> bool {
    if subscribed(Site::PriorRebuildCell) {
        decide_bool(Site::PriorRebuildCell, [i64::from(x), i64::from(z), i64::from(travel_type), 1], true)
    } else {
        !legacy_b0593
    }
}

/// Whether the first accident check after a load only arms the cooldown: the handler's fold of the original's no
/// when a mod answers [`Site::AccidentFirstCheck`], else `legacy_live` (B0576's live-play switch). `viewport` gives
/// the viewport's size, read only when a mod answers.
#[must_use]
pub fn accident_first_check_arms(legacy_live: bool, viewport: impl FnOnce() -> (i32, i32)) -> bool {
    if subscribed(Site::AccidentFirstCheck) {
        let (width, height) = viewport();
        decide_bool(Site::AccidentFirstCheck, [0, i64::from(width), i64::from(height), 0], false)
    } else {
        legacy_live
    }
}

/// The chance of a potential accident of stored probability `probability`, in a viewport of `width` by `height`:
/// the handler's fold of the original's value when a mod answers [`Site::AccidentProbability`], else `legacy` (the
/// legacy switch's normalised value, or the original's).
#[must_use]
pub fn accident_probability(probability: f32, width: i32, height: i32, legacy: impl FnOnce() -> f32) -> f32 {
    if subscribed(Site::AccidentProbability) {
        let args = [f32_arg(probability), i64::from(width), i64::from(height), 0];
        decide_f32(Site::AccidentProbability, args, probability)
    } else {
        legacy()
    }
}

/// Test seams: rules and a decision handler held by one test thread, so a test never leaks them into the tests
/// running beside it (the published rules and the installed handler are one per process).
#[cfg(test)]
pub(crate) mod test_support {
    use std::cell::{Cell, RefCell};
    use std::sync::Arc;

    use framework::extension::decide::{DecideFn, Site};
    use framework::extension::rules::RuleSet;

    thread_local! {
        static RULES: RefCell<Option<Arc<RuleSet>>> = const { RefCell::new(None) };
        static DECIDER: Cell<Option<(DecideFn, u64)>> = const { Cell::new(None) };
    }

    pub(super) fn thread_rules() -> Option<Arc<RuleSet>> {
        RULES.with(|r| r.borrow().clone())
    }

    pub(super) fn thread_decider_mask() -> Option<u64> {
        DECIDER.with(Cell::get).map(|(_, mask)| mask)
    }

    pub(super) fn thread_decide(site: Site, args: [i64; 4], current: i64) -> Option<i64> {
        let (handler, mask) = DECIDER.with(Cell::get)?;
        Some(if mask & site.bit() != 0 { handler(site, args, current) } else { current })
    }

    /// The rules in force on this thread until the guard drops.
    #[must_use = "the rules hold only while the guard is alive"]
    pub(crate) struct RulesGuard {
        prev: Option<Arc<RuleSet>>,
    }

    impl Drop for RulesGuard {
        fn drop(&mut self) {
            let prev = self.prev.take();
            RULES.with(|r| *r.borrow_mut() = prev);
        }
    }

    /// Puts `rules` in force on this thread (as if a mod had published them) until the guard drops.
    pub(crate) fn rules(rules: RuleSet) -> RulesGuard {
        let prev = RULES.with(|r| r.borrow_mut().replace(Arc::new(rules)));
        RulesGuard { prev }
    }

    /// The decision handler on this thread until the guard drops.
    #[must_use = "the handler answers only while the guard is alive"]
    pub(crate) struct DeciderGuard {
        prev: Option<(DecideFn, u64)>,
    }

    impl Drop for DeciderGuard {
        fn drop(&mut self) {
            DECIDER.with(|d| d.set(self.prev));
        }
    }

    /// Installs `handler` for the sites of `mask` on this thread (as if a mod had subscribed) until the guard drops.
    pub(crate) fn decider(handler: DecideFn, mask: u64) -> DeciderGuard {
        let prev = DECIDER.with(|d| d.replace(Some((handler, mask))));
        DeciderGuard { prev }
    }
}
