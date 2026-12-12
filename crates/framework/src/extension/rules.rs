//! Rule values: typed knobs whose defaults are the original game's behaviour.
//!
//! The host merges the rules of every running mod (the last one in load order wins per kind), builds a [`RuleSet`]
//! with every kind no mod set left at its default, and [`publish`]es it at a tick boundary, at boot and when
//! settings change. Every site reads the published snapshot with [`with_current`] or [`current`]: one relaxed
//! generation compare against a thread-local copy, so hot loops and off-thread readers (the traffic worker, the
//! texture loaders) pay a few nanoseconds and never take a lock after the first read of a generation. A site that
//! reads in a loop hoists the read, and may keep its copy until [`generation`] moves.
//!
//! With no mod running (the original game, every deterministic suite) nothing is published and the snapshot is
//! [`RuleSet::default`]; [`reset`] puts it back when the mods go. Rules are never saved.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

/// The destination edges every start edge may use for a neighbour commute: all four.
pub const ORIGINAL_NEIGHBOR_COMMUTE_EDGES: [u8; 4] = [0b1111; 4];
/// The travel types whose prior is checked before a path search.
pub const ORIGINAL_PATH_PRIOR_CHECK_TRAVEL_TYPES: u64 = 0x16;
/// The path types mirrored for left-hand traffic: 1 and 5 (`(type | 4) == 5`).
pub const ORIGINAL_LEFT_HAND_MIRRORED_PATH_TYPES: u32 = (1 << 1) | (1 << 5);
/// The networks whose stubs connect on their own when zoning: Road (0), Street (3), One-Way Road (10) and Dirt
/// Road (11).
pub const ORIGINAL_AUTO_CONNECT_STUB_NETWORKS: u32 = (1 << 0) | (1 << 3) | (1 << 10) | (1 << 11);
/// The network types routed through tunnels, in the order they are tried.
pub const ORIGINAL_TUNNEL_ROUTED_NETWORK_TYPES: [u32; 7] = [2, 6, 0, 1, 10, 12, 9];
/// The least clearance a ferry needs under a bridge, in metres.
pub const ORIGINAL_FERRY_MIN_CLEARANCE: f32 = 30.0;
/// The networks that give a lot road access.
pub const ORIGINAL_LOT_ROAD_ACCESS_NETWORKS: u32 = 0x449;
/// The networks a lot may face.
pub const ORIGINAL_LOT_FACING_MASK: u32 = 0x449;
/// The facing networks counted only when nothing else is there.
pub const ORIGINAL_LOT_FACING_LOW_PRIORITY: u32 = 0x408;
/// The transit network bits of each of the thirteen network types.
pub const ORIGINAL_TRANSIT_NETWORK_TYPES: [u32; 13] = [3, 4, 2, 3, 0, 0, 3, 8, 16, 32, 3, 3, 2];
/// The cells left free beside each bridge step.
pub const ORIGINAL_BRIDGE_STEP_LATERAL_PADDING: u8 = 1;
/// The widest city side, in cells.
pub const ORIGINAL_MAX_CITY_SIDE: u32 = 256;
/// The most region units a city spans per side.
pub const ORIGINAL_MAX_REGION_UNITS: u32 = 4;

/// How the plugin scan picks the files it reads.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum PluginScan {
    /// Opens every file of the plugin folders (the original).
    #[default]
    OpenEveryFile,
    /// Opens only the files whose extension and magic bytes say they are packages.
    ExtensionAndMagic,
}

/// Which building styles the growth check accepts.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum StyleCheck {
    /// The current style only (the original).
    #[default]
    CurrentStyle,
    /// Every active style, as the lot-configuration check does.
    ActiveStyles,
}

/// How a night texture is looked up.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum NightLookup {
    /// By instance id only (the original).
    #[default]
    IdOnly,
    /// In the model's group first, then by instance id.
    ModelGroupThenId,
}

/// A resource key: type, group and instance.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Tgi {
    pub type_id: u32,
    pub group_id: u32,
    pub instance_id: u32,
}

/// The travel strategy an ordinance falls back to when its own does not apply.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OrdinanceTravelFallback {
    pub ordinance: u32,
    pub strategy: [i32; 9],
}

/// Whether one ordinance cuts car volume.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OrdinanceCarVolumeCut {
    pub ordinance: u32,
    pub applies: bool,
}

/// When a building type's `property` reads `when_value`, it reads as `read_as` instead.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PropertyReadOverride {
    pub building_type: u32,
    pub property: u32,
    pub when_value: u32,
    pub read_as: u32,
}

/// An extra group of the transport build menu.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MenuGroup {
    pub id: u32,
    pub label: String,
    pub icon: Option<Tgi>,
    /// The menu items the group holds.
    pub items: Vec<u32>,
}

/// The networks a lot may face, and those among them it faces only when nothing else is there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LotFacingNetworks {
    pub mask: u32,
    pub low_priority: u32,
}

impl Default for LotFacingNetworks {
    fn default() -> Self {
        LotFacingNetworks { mask: ORIGINAL_LOT_FACING_MASK, low_priority: ORIGINAL_LOT_FACING_LOW_PRIORITY }
    }
}

/// The networks a travel type may use, one bit per network type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TravelTypeFlags {
    pub travel_type: u8,
    pub networks: u32,
}

/// One row of a previous-connection group table: travel type `travel_type` reads and writes the words of group
/// `group`, and, when `rebuild_source`, its paths rebuild that group's words.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PriorGroupRow {
    pub travel_type: u8,
    pub group: u8,
    pub rebuild_source: bool,
}

/// Every rule value in force. [`RuleSet::default`] is the original game, field by field.
#[derive(Clone, PartialEq, Debug)]
pub struct RuleSet {
    /// Per start edge (west, north, east, south), the destination edges a neighbour commute may use, one bit per
    /// edge in the same order.
    pub neighbor_commute_edges: [u8; 4],
    /// The travel types whose prior is checked before a path search, one bit each.
    pub path_prior_check_travel_types: u64,
    /// For each wealth (low, medium, high), the wealth whose trip capacity it reads (each 0..=2).
    pub trip_capacity_wealth_source: [u8; 3],
    pub plugin_scan: PluginScan,
    /// The strategies ordinances fall back to; empty: none (the original).
    pub ordinance_travel_strategy_fallback: Vec<OrdinanceTravelFallback>,
    /// One ordinance's car volume cut; `None` keeps the original for every ordinance.
    pub ordinance_car_volume_cut: Option<OrdinanceCarVolumeCut>,
    /// Property reads answered differently; empty: none (the original).
    pub property_read_overrides: Vec<PropertyReadOverride>,
    /// The path types mirrored for left-hand traffic, one bit each.
    pub left_hand_mirrored_path_types: u32,
    /// The order the two seaport trip factors are applied in: a permutation of `[0, 1]`.
    pub seaport_trip_factor_order: [u8; 2],
    pub building_style_check: StyleCheck,
    pub night_texture_lookup: NightLookup,
    /// The icon instance a menu item without one shows; `None` shows none (the original).
    pub missing_menu_icon: Option<u32>,
    /// Whether an opaque overlay marks the cells under it as covered.
    pub opaque_overlay_marks_covered: bool,
    /// Whether the exemplar patch cohorts of the plugins are applied as exemplars load.
    pub exemplar_patching: bool,
    /// Whether a mod's network rule overrides replace the game's for the rules it claims.
    pub claim_rul2_overrides: bool,
    /// The networks that may only be dragged straight, one bit per network type; `None` adds no rule of its own
    /// (the networks' placement data decides, the original).
    pub straight_only_networks: Option<u32>,
    /// The networks whose stubs connect on their own, one bit per network type.
    pub auto_connect_stub_networks: u32,
    /// The network types routed through tunnels, in the order they are tried.
    pub tunnel_routed_network_types: Vec<u32>,
    /// The least clearance a ferry needs under a bridge, in metres.
    pub ferry_min_clearance: f32,
    /// Extra groups of the transport build menu; empty: none (the original).
    pub transport_menu_extra_groups: Vec<MenuGroup>,
    /// The extra networks the transport map shows, one bit per network type.
    pub transport_map_extra_networks: u32,
    /// The networks that give a lot road access, one bit per network type.
    pub lot_road_access_networks: u32,
    pub lot_facing_networks: LotFacingNetworks,
    /// The transit network bits of each of the thirteen network types.
    pub transit_network_types: [u32; 13],
    /// Travel types whose networks are replaced; empty: none (the original).
    pub travel_type_network_flags: Vec<TravelTypeFlags>,
    /// The cells left free beside each bridge step.
    pub bridge_step_lateral_padding: u8,
    /// The widest city side, in cells.
    pub max_city_side: u32,
    /// The most region units a city spans per side.
    pub max_region_units: u32,
    /// Whether the terrain draws walls at its edge.
    pub region_edge_walls: bool,
    /// Whether a backdrop is drawn around the city.
    pub city_backdrop: bool,
    /// Whether an apron is drawn over the seams between cities.
    pub seam_apron: bool,
    /// Which travel types share previous-connection words, and which one rebuilds each group; `None` maps
    /// [`RuleSet::path_prior_check_travel_types`] to the legacy grouping (a mod older than the table).
    pub path_prior_groups: Option<Vec<PriorGroupRow>>,
}

impl Default for RuleSet {
    /// The original game.
    fn default() -> Self {
        RuleSet {
            neighbor_commute_edges: ORIGINAL_NEIGHBOR_COMMUTE_EDGES,
            path_prior_check_travel_types: ORIGINAL_PATH_PRIOR_CHECK_TRAVEL_TYPES,
            trip_capacity_wealth_source: [0, 0, 0],
            plugin_scan: PluginScan::OpenEveryFile,
            ordinance_travel_strategy_fallback: Vec::new(),
            ordinance_car_volume_cut: None,
            property_read_overrides: Vec::new(),
            left_hand_mirrored_path_types: ORIGINAL_LEFT_HAND_MIRRORED_PATH_TYPES,
            seaport_trip_factor_order: [0, 1],
            building_style_check: StyleCheck::CurrentStyle,
            night_texture_lookup: NightLookup::IdOnly,
            missing_menu_icon: None,
            opaque_overlay_marks_covered: true,
            exemplar_patching: false,
            claim_rul2_overrides: false,
            straight_only_networks: None,
            auto_connect_stub_networks: ORIGINAL_AUTO_CONNECT_STUB_NETWORKS,
            tunnel_routed_network_types: ORIGINAL_TUNNEL_ROUTED_NETWORK_TYPES.to_vec(),
            ferry_min_clearance: ORIGINAL_FERRY_MIN_CLEARANCE,
            transport_menu_extra_groups: Vec::new(),
            transport_map_extra_networks: 0,
            lot_road_access_networks: ORIGINAL_LOT_ROAD_ACCESS_NETWORKS,
            lot_facing_networks: LotFacingNetworks::default(),
            transit_network_types: ORIGINAL_TRANSIT_NETWORK_TYPES,
            travel_type_network_flags: Vec::new(),
            bridge_step_lateral_padding: ORIGINAL_BRIDGE_STEP_LATERAL_PADDING,
            max_city_side: ORIGINAL_MAX_CITY_SIDE,
            max_region_units: ORIGINAL_MAX_REGION_UNITS,
            region_edge_walls: true,
            city_backdrop: false,
            seam_apron: false,
            path_prior_groups: None,
        }
    }
}

impl RuleSet {
    /// Whether every rule is the original game's.
    #[must_use]
    pub fn is_original(&self) -> bool {
        *self == RuleSet::default()
    }

    /// The fallback strategy of `ordinance`; `None` (the original) when no rule names it.
    #[must_use]
    pub fn ordinance_travel_fallback(&self, ordinance: u32) -> Option<[i32; 9]> {
        self.ordinance_travel_strategy_fallback
            .iter()
            .find(|entry| entry.ordinance == ordinance)
            .map(|entry| entry.strategy)
    }

    /// Whether `ordinance` cuts car volume, given the game's own answer `original`.
    #[must_use]
    pub fn ordinance_cuts_car_volume(&self, ordinance: u32, original: bool) -> bool {
        match self.ordinance_car_volume_cut {
            Some(cut) if cut.ordinance == ordinance => cut.applies,
            _ => original,
        }
    }

    /// The value a building type's property reads as: `value`, unless an override matches.
    #[must_use]
    pub fn read_property(&self, building_type: u32, property: u32, value: u32) -> u32 {
        self.property_read_overrides
            .iter()
            .find(|o| o.building_type == building_type && o.property == property && o.when_value == value)
            .map_or(value, |o| o.read_as)
    }

    /// The networks travel type `travel_type` may use, given the game's own `original`.
    #[must_use]
    pub fn travel_type_networks(&self, travel_type: u8, original: u32) -> u32 {
        self.travel_type_network_flags.iter().find(|f| f.travel_type == travel_type).map_or(original, |f| f.networks)
    }
}

/// Goes up by one on every [`publish`].
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// The published snapshot; created at the first read or publish.
static CURRENT: OnceLock<RwLock<Arc<RuleSet>>> = OnceLock::new();

thread_local! {
    /// This thread's copy of the snapshot and the generation it was read at.
    static CACHED: Cached = const { RefCell::new(None) };
}

/// The generation of the published snapshot: a site that keeps its own copy reads again when it moves.
#[must_use]
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

/// The published snapshot's lock, made at the first use.
fn slot() -> &'static RwLock<Arc<RuleSet>> {
    CURRENT.get_or_init(|| RwLock::new(Arc::new(RuleSet::default())))
}

/// The published snapshot, read under the lock.
fn read_published() -> Arc<RuleSet> {
    #[cfg(test)]
    LOCK_READS.set(LOCK_READS.get() + 1);
    Arc::clone(&slot().read().unwrap_or_else(PoisonError::into_inner))
}

#[cfg(test)]
thread_local! {
    /// How many times this thread read the snapshot under the lock.
    static LOCK_READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// This thread's copy of the snapshot, as it was at the first read of a generation.
type Cached = RefCell<Option<(u64, Arc<RuleSet>)>>;

/// Makes this thread's copy the one of `generation`. A read nested in a read on this thread leaves the copy alone.
fn refresh(cached: &Cached, generation: u64) {
    let stale = !matches!(&*cached.borrow(), Some((seen, _)) if *seen == generation);
    // The lock is written before the generation moves, so the set read is this generation's or a newer one.
    if stale && let Ok(mut copy) = cached.try_borrow_mut() {
        *copy = Some((generation, read_published()));
    }
}

/// Calls `read` with the published snapshot: this thread's copy, read again only when the generation moved.
pub fn with_current<R>(read: impl FnOnce(&RuleSet) -> R) -> R {
    let generation = generation();
    CACHED.with(|cached| {
        refresh(cached, generation);
        match &*cached.borrow() {
            Some((seen, rules)) if *seen == generation => read(rules),
            _ => read(&read_published()),
        }
    })
}

/// The published snapshot, for a site that keeps it (until [`generation`] moves).
#[must_use]
pub fn current() -> Arc<RuleSet> {
    let generation = generation();
    CACHED.with(|cached| {
        refresh(cached, generation);
        match &*cached.borrow() {
            Some((seen, rules)) if *seen == generation => Arc::clone(rules),
            _ => read_published(),
        }
    })
}

/// Makes `rules` the snapshot every reader sees from its next read on.
pub fn publish(rules: RuleSet) {
    let mut published = slot().write().unwrap_or_else(PoisonError::into_inner);
    *published = Arc::new(rules);
    // Moved while the lock is held, so two publishers leave the generation on the set that stays.
    GENERATION.fetch_add(1, Ordering::AcqRel);
}

/// Puts the original game back (the mods went away).
pub fn reset() {
    publish(RuleSet::default());
}

/// Whether the published rules are the original game's: always so with no mod running, which is what every
/// deterministic suite runs.
#[must_use]
pub fn is_original() -> bool {
    with_current(RuleSet::is_original)
}

/// Serialises the tests that publish: the snapshot is one per process. Every test of this crate that publishes holds
/// it and leaves the original behind.
#[cfg(test)]
pub(crate) fn exclusive() -> ExclusiveGuard {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    reset();
    ExclusiveGuard { _guard: guard }
}

/// Holds [`exclusive`] and puts the original back when dropped.
#[cfg(test)]
pub(crate) struct ExclusiveGuard {
    _guard: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl Drop for ExclusiveGuard {
    fn drop(&mut self) {
        reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A set with every rule moved off the original.
    fn every_rule_changed() -> RuleSet {
        RuleSet {
            neighbor_commute_edges: [0b0101, 0b1010, 0b0101, 0b1010],
            path_prior_check_travel_types: 0x196,
            trip_capacity_wealth_source: [0, 1, 2],
            plugin_scan: PluginScan::ExtensionAndMagic,
            ordinance_travel_strategy_fallback: vec![OrdinanceTravelFallback {
                ordinance: 0xa2bf_1ddc,
                strategy: [5, -5, 0, 5, 0, -5, 5, -5, 0],
            }],
            ordinance_car_volume_cut: Some(OrdinanceCarVolumeCut { ordinance: 0xa2bf_1ddc, applies: false }),
            property_read_overrides: vec![PropertyReadOverride {
                building_type: 7,
                property: 9,
                when_value: 100,
                read_as: 1500,
            }],
            left_hand_mirrored_path_types: 0xfa,
            seaport_trip_factor_order: [1, 0],
            building_style_check: StyleCheck::ActiveStyles,
            night_texture_lookup: NightLookup::ModelGroupThenId,
            missing_menu_icon: Some(0x1234),
            opaque_overlay_marks_covered: false,
            exemplar_patching: true,
            claim_rul2_overrides: true,
            straight_only_networks: Some(0),
            auto_connect_stub_networks: 0,
            tunnel_routed_network_types: vec![2, 6, 0, 1, 10, 12, 9, 11, 3, 8],
            ferry_min_clearance: 12.5,
            transport_menu_extra_groups: vec![MenuGroup {
                id: 1,
                label: "Extra".to_owned(),
                icon: Some(Tgi { type_id: 1, group_id: 2, instance_id: 3 }),
                items: vec![4],
            }],
            transport_map_extra_networks: 1 << 11,
            lot_road_access_networks: 0x449 | (1 << 11),
            lot_facing_networks: LotFacingNetworks { mask: 0x449 | (1 << 11), low_priority: 0x408 | (1 << 11) },
            transit_network_types: [3 | 16, 4 | 32, 2, 3 | 16, 0, 0, 3 | 16, 8, 16, 32, 3, 3, 2],
            travel_type_network_flags: vec![TravelTypeFlags { travel_type: 7, networks: 0x349 }],
            bridge_step_lateral_padding: 0,
            max_city_side: 1024,
            max_region_units: 16,
            region_edge_walls: false,
            city_backdrop: true,
            seam_apron: true,
            path_prior_groups: Some(vec![PriorGroupRow { travel_type: 7, group: 0, rebuild_source: true }]),
        }
    }

    /// Behaviour: with no mod, every one of the 32 rules is the original game's value.
    /// Why: a kind no mod set keeps the original behaviour; the deterministic suites run with no mod.
    #[test]
    fn no_mod_means_every_rule_is_the_original() {
        let _only = exclusive();
        let rules = current();
        assert_eq!(rules.neighbor_commute_edges, [0b1111; 4]);
        assert_eq!(rules.path_prior_check_travel_types, 0x16);
        assert_eq!(rules.trip_capacity_wealth_source, [0, 0, 0]);
        assert_eq!(rules.plugin_scan, PluginScan::OpenEveryFile);
        assert!(rules.ordinance_travel_strategy_fallback.is_empty());
        assert_eq!(rules.ordinance_car_volume_cut, None);
        assert!(rules.property_read_overrides.is_empty());
        assert_eq!(rules.left_hand_mirrored_path_types, 0x22, "path types 1 and 5");
        assert_eq!(rules.seaport_trip_factor_order, [0, 1]);
        assert_eq!(rules.building_style_check, StyleCheck::CurrentStyle);
        assert_eq!(rules.night_texture_lookup, NightLookup::IdOnly);
        assert_eq!(rules.missing_menu_icon, None);
        assert!(rules.opaque_overlay_marks_covered);
        assert!(!rules.exemplar_patching);
        assert!(!rules.claim_rul2_overrides);
        assert_eq!(rules.straight_only_networks, None);
        assert_eq!(rules.auto_connect_stub_networks, 0xc09, "Road, Street, One-Way Road and Dirt Road");
        assert_eq!(rules.tunnel_routed_network_types, [2, 6, 0, 1, 10, 12, 9]);
        assert_eq!(rules.ferry_min_clearance.to_bits(), 30.0f32.to_bits());
        assert!(rules.transport_menu_extra_groups.is_empty());
        assert_eq!(rules.transport_map_extra_networks, 0);
        assert_eq!(rules.lot_road_access_networks, 0x449);
        assert_eq!(rules.lot_facing_networks, LotFacingNetworks { mask: 0x449, low_priority: 0x408 });
        assert_eq!(rules.transit_network_types, [3, 4, 2, 3, 0, 0, 3, 8, 16, 32, 3, 3, 2]);
        assert!(rules.travel_type_network_flags.is_empty());
        assert_eq!(rules.bridge_step_lateral_padding, 1);
        assert_eq!(rules.max_city_side, 256);
        assert_eq!(rules.max_region_units, 4);
        assert!(rules.region_edge_walls);
        assert!(!rules.city_backdrop);
        assert!(!rules.seam_apron);
        assert_eq!(*rules, RuleSet::default());
        assert!(rules.is_original());
        assert!(is_original());
    }

    /// Behaviour: publishing moves the generation and this thread's next read sees the new set; a set equal to the
    /// original is original whatever its history.
    /// Why: sites hoist their reads and read again when the generation moves.
    #[test]
    fn publish_updates_generation_and_thread_local_snapshot() {
        let _only = exclusive();
        assert_eq!(with_current(|r| r.max_city_side), 256, "the cached copy is filled");
        let reads = LOCK_READS.get();
        assert_eq!(with_current(|r| r.max_city_side), 256);
        assert!(is_original());
        assert_eq!(LOCK_READS.get(), reads, "a read of the same generation takes no lock");
        let before = generation();
        let changed = every_rule_changed();
        publish(changed.clone());
        assert_eq!(generation(), before + 1);
        assert_eq!(with_current(|r| r.max_city_side), 1024, "the cached copy is read again");
        assert_eq!(LOCK_READS.get(), reads + 1, "once per generation");
        assert_eq!(*current(), changed);
        assert_eq!(LOCK_READS.get(), reads + 1);
        assert!(!is_original());
        let mut one = RuleSet::default();
        one.seam_apron = true;
        publish(one);
        assert_eq!(generation(), before + 2);
        assert!(with_current(|r| r.seam_apron));
        assert_eq!(with_current(|r| r.max_city_side), 256);
        assert!(!is_original());
        publish(RuleSet::default());
        assert!(is_original());
    }

    /// Behaviour: a thread that never read the snapshot sees the published one, and sees a later publish too.
    /// Why: the traffic worker and the texture loaders read rules off the main thread.
    #[test]
    fn snapshot_is_readable_from_worker_threads() {
        let _only = exclusive();
        let mut changed = RuleSet::default();
        changed.neighbor_commute_edges = [0b0101, 0b1010, 0b0101, 0b1010];
        publish(changed);
        let (to_worker, from_main) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::spawn(move || {
            let first = with_current(|r| r.neighbor_commute_edges);
            from_main.recv().expect("the main thread publishes");
            (first, with_current(|r| r.neighbor_commute_edges), current().night_texture_lookup)
        });
        // The worker may read before or after this publish only for its second read, which follows the message.
        let mut later = RuleSet::default();
        later.neighbor_commute_edges = [1, 2, 4, 8];
        later.night_texture_lookup = NightLookup::ModelGroupThenId;
        publish(later);
        to_worker.send(()).expect("the worker waits");
        let (first, second, lookup) = worker.join().expect("the worker reads");
        assert!(first == [0b0101, 0b1010, 0b0101, 0b1010] || first == [1, 2, 4, 8], "{first:?}");
        assert_eq!(second, [1, 2, 4, 8]);
        assert_eq!(lookup, NightLookup::ModelGroupThenId);
    }

    /// Behaviour: reset brings every rule back to the original, on this thread and on others.
    /// Why: when the mods go (unload, a deterministic run) the original game must come back whole.
    #[test]
    fn reset_restores_every_default() {
        let _only = exclusive();
        publish(every_rule_changed());
        assert!(!with_current(RuleSet::is_original));
        let before = generation();
        reset();
        assert!(generation() > before);
        assert!(with_current(RuleSet::is_original));
        assert_eq!(*current(), RuleSet::default());
        let other = std::thread::spawn(|| with_current(Clone::clone)).join().expect("reads");
        assert_eq!(other, RuleSet::default());
    }

    /// Behaviour: each rule moved alone makes the set not original.
    /// Why: `is_original` must not miss a field, or a mod's rule could pass as the original.
    #[test]
    fn every_field_counts_for_is_original() {
        let changed = every_rule_changed();
        let original = RuleSet::default();
        assert!(!changed.is_original());
        let fields: [fn(&mut RuleSet, &RuleSet); 32] = [
            |r, c| r.neighbor_commute_edges = c.neighbor_commute_edges,
            |r, c| r.path_prior_check_travel_types = c.path_prior_check_travel_types,
            |r, c| r.trip_capacity_wealth_source = c.trip_capacity_wealth_source,
            |r, c| r.plugin_scan = c.plugin_scan,
            |r, c| r.ordinance_travel_strategy_fallback = c.ordinance_travel_strategy_fallback.clone(),
            |r, c| r.ordinance_car_volume_cut = c.ordinance_car_volume_cut,
            |r, c| r.property_read_overrides = c.property_read_overrides.clone(),
            |r, c| r.left_hand_mirrored_path_types = c.left_hand_mirrored_path_types,
            |r, c| r.seaport_trip_factor_order = c.seaport_trip_factor_order,
            |r, c| r.building_style_check = c.building_style_check,
            |r, c| r.night_texture_lookup = c.night_texture_lookup,
            |r, c| r.missing_menu_icon = c.missing_menu_icon,
            |r, c| r.opaque_overlay_marks_covered = c.opaque_overlay_marks_covered,
            |r, c| r.exemplar_patching = c.exemplar_patching,
            |r, c| r.claim_rul2_overrides = c.claim_rul2_overrides,
            |r, c| r.straight_only_networks = c.straight_only_networks,
            |r, c| r.auto_connect_stub_networks = c.auto_connect_stub_networks,
            |r, c| r.tunnel_routed_network_types = c.tunnel_routed_network_types.clone(),
            |r, c| r.ferry_min_clearance = c.ferry_min_clearance,
            |r, c| r.transport_menu_extra_groups = c.transport_menu_extra_groups.clone(),
            |r, c| r.transport_map_extra_networks = c.transport_map_extra_networks,
            |r, c| r.lot_road_access_networks = c.lot_road_access_networks,
            |r, c| r.lot_facing_networks = c.lot_facing_networks,
            |r, c| r.transit_network_types = c.transit_network_types,
            |r, c| r.travel_type_network_flags = c.travel_type_network_flags.clone(),
            |r, c| r.bridge_step_lateral_padding = c.bridge_step_lateral_padding,
            |r, c| r.max_city_side = c.max_city_side,
            |r, c| r.max_region_units = c.max_region_units,
            |r, c| r.region_edge_walls = c.region_edge_walls,
            |r, c| r.city_backdrop = c.city_backdrop,
            |r, c| r.seam_apron = c.seam_apron,
            |r, c| r.path_prior_groups = c.path_prior_groups.clone(),
        ];
        for (index, set) in fields.iter().enumerate() {
            let mut one = original.clone();
            set(&mut one, &changed);
            assert!(!one.is_original(), "field {index}");
        }
    }

    /// Behaviour: the table rules answer the game's own value unless an entry names the case.
    /// Why: an empty table is the original; sites pass the game's answer in.
    #[test]
    fn table_rules_fall_back_to_the_game() {
        let original = RuleSet::default();
        assert_eq!(original.ordinance_travel_fallback(0xa2bf_1ddc), None);
        assert!(original.ordinance_cuts_car_volume(0xa2bf_1ddc, true));
        assert!(!original.ordinance_cuts_car_volume(0xa2bf_1ddc, false));
        assert_eq!(original.read_property(7, 9, 100), 100);
        assert_eq!(original.travel_type_networks(7, 0x300), 0x300);

        let changed = every_rule_changed();
        assert_eq!(changed.ordinance_travel_fallback(0xa2bf_1ddc), Some([5, -5, 0, 5, 0, -5, 5, -5, 0]));
        assert_eq!(changed.ordinance_travel_fallback(0xa2bf_1ddd), None);
        assert!(!changed.ordinance_cuts_car_volume(0xa2bf_1ddc, true));
        assert!(changed.ordinance_cuts_car_volume(0xa2bf_1ddd, true), "another ordinance keeps the game's");
        assert!(!changed.ordinance_cuts_car_volume(0xa2bf_1ddd, false));
        assert_eq!(changed.read_property(7, 9, 100), 1500);
        assert_eq!(changed.read_property(7, 9, 101), 101, "another value");
        assert_eq!(changed.read_property(8, 9, 100), 100, "another building type");
        assert_eq!(changed.read_property(7, 10, 100), 100, "another property");
        assert_eq!(changed.travel_type_networks(7, 0x300), 0x349);
        assert_eq!(changed.travel_type_networks(8, 0x300), 0x300);
    }
}
