//! Host-registered seams of the network tools: points where a host (the mod runtime) may take over a step of the
//! game's own algorithm, or hear about a change, without the engine naming any mod.
//!
//! Each seam is one function slot. With nothing registered (the original game, every deterministic suite) a seam
//! costs one relaxed atomic load and the game's own code runs, bit for bit. A registered function answers `None`
//! to leave the game's answer, so a host may take over only the cases it knows.
//!
//! - [`register_bridge_far_abutment_hook`]: the far side of a bridge, from per-step facts the engine computes.
//! - [`register_rul2_observer`] and [`register_adjust_tile_subsets_hook`]: the RUL2 override rules as they load,
//!   and the tile-subset adjustment of a drag solve.
//! - [`register_slope_constraints_hook`]: the slope and smoothness constraints of one network cell.
//! - [`register_puzzle_piece_placement_hook`]: the placement of a puzzle piece (an intersection rule).
//! - [`register_network_changed_hook`]: a notice after the networks in a rectangle changed.
//! - [`register_map_palette_hook`]: the colours of the extra networks of the transport map.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{PoisonError, RwLock};

use av_iface::GridPoint;

use crate::network_intersections::IntRule;
use crate::network_tool::{HtOp, NetworkTool, SolvedCell};
use crate::network_tool_read_data::NetworkTileConflictRule;

/// One registered function: a flag read on every use, and the function read only when the flag is up.
pub struct HookSlot<F: Copy + 'static> {
    on: AtomicBool,
    hook: RwLock<Option<F>>,
}

impl<F: Copy + 'static> HookSlot<F> {
    /// An empty slot.
    #[must_use]
    pub const fn new() -> HookSlot<F> {
        HookSlot { on: AtomicBool::new(false), hook: RwLock::new(None) }
    }

    /// Registers `hook`, replacing any function before it.
    pub fn set(&self, hook: F) {
        *self.hook.write().unwrap_or_else(PoisonError::into_inner) = Some(hook);
        self.on.store(true, Ordering::Release);
    }

    /// Empties the slot.
    pub fn clear(&self) {
        self.on.store(false, Ordering::Release);
        *self.hook.write().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Whether a function is registered: one relaxed load.
    #[inline]
    #[must_use]
    pub fn is_set(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    /// The registered function, copied out so it runs with no lock held.
    #[inline]
    #[must_use]
    pub fn get(&self) -> Option<F> {
        if !self.is_set() {
            return None;
        }
        *self.hook.read().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<F: Copy + 'static> Default for HookSlot<F> {
    fn default() -> HookSlot<F> {
        HookSlot::new()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The far abutment of a bridge.

/// What the engine knows of one dragged step when it looks for the far abutment of a bridge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BridgeStepFacts {
    /// The step is a regular (straight) one.
    pub regular: bool,
    /// The occupant query around the step finds nothing in the way (asked only of a regular step).
    pub good_for_bridge: bool,
    /// The step's cells pass the bridge edge-type test (asked only of a regular step).
    pub edge_types_ok: bool,
    /// A cell of the step has water.
    pub water: bool,
}

/// The far-abutment question: the walk starts at step `start`; `steps[i]` describes step `start + i`, up to the
/// last valid dragged step.
#[derive(Clone, Copy, Debug)]
pub struct FarAbutmentQuery<'a> {
    /// The first step the walk tests.
    pub start: u32,
    /// The network type of the bridge.
    pub network_type: u32,
    /// The facts of the steps from `start` to the last valid one.
    pub steps: &'a [BridgeStepFacts],
}

/// The far-abutment hook: `None` leaves the game's walk; `Some(None)` places no bridge; `Some(Some(step))` puts the
/// far abutment at `step`.
pub type BridgeFarAbutmentHook = fn(&FarAbutmentQuery<'_>) -> Option<Option<u32>>;

static BRIDGE_FAR_ABUTMENT: HookSlot<BridgeFarAbutmentHook> = HookSlot::new();

/// Registers the far-abutment hook.
pub fn register_bridge_far_abutment_hook(hook: BridgeFarAbutmentHook) {
    BRIDGE_FAR_ABUTMENT.set(hook);
}

/// Removes the far-abutment hook.
pub fn unregister_bridge_far_abutment_hook() {
    BRIDGE_FAR_ABUTMENT.clear();
}

/// Whether a far-abutment hook is registered.
#[must_use]
pub fn bridge_far_abutment_hooked() -> bool {
    BRIDGE_FAR_ABUTMENT.is_set()
}

/// The hook's answer to `query`; `None` with no hook or when it leaves the game's walk.
#[must_use]
pub fn bridge_far_abutment(query: &FarAbutmentQuery<'_>) -> Option<Option<u32>> {
    BRIDGE_FAR_ABUTMENT.get().and_then(|hook| hook(query))
}

// ---------------------------------------------------------------------------------------------------------------
// RUL2 override rules.

/// What the RUL2 observer hears while the override rules load.
#[derive(Clone, Copy, Debug)]
pub enum Rul2Event<'a> {
    /// The override rules are read again from the start.
    Cleared,
    /// One override rule was read, in file order.
    Rule(&'a NetworkTileConflictRule),
}

/// The RUL2 observer.
pub type Rul2Observer = fn(Rul2Event<'_>);

static RUL2_OBSERVER: HookSlot<Rul2Observer> = HookSlot::new();

/// Registers the RUL2 observer.
pub fn register_rul2_observer(observer: Rul2Observer) {
    RUL2_OBSERVER.set(observer);
}

/// Removes the RUL2 observer.
pub fn unregister_rul2_observer() {
    RUL2_OBSERVER.clear();
}

/// Tells the observer, if any, about `event`.
pub fn notify_rul2(event: Rul2Event<'_>) {
    if let Some(observer) = RUL2_OBSERVER.get() {
        observer(event);
    }
}

/// The tile-subset adjustment of a drag solve (`buf[..len]` the solved cells): `None` leaves the game's own;
/// `Some(ok)` is the answer, with `len` the queue's new length.
pub type AdjustTileSubsetsHook = fn(&NetworkTool, &mut Vec<SolvedCell>, &mut usize) -> Option<bool>;

static ADJUST_TILE_SUBSETS: HookSlot<AdjustTileSubsetsHook> = HookSlot::new();

/// Registers the tile-subset adjustment hook.
pub fn register_adjust_tile_subsets_hook(hook: AdjustTileSubsetsHook) {
    ADJUST_TILE_SUBSETS.set(hook);
}

/// Removes the tile-subset adjustment hook.
pub fn unregister_adjust_tile_subsets_hook() {
    ADJUST_TILE_SUBSETS.clear();
}

/// The hook's adjustment; `None` with no hook or when it leaves the game's.
pub fn adjust_tile_subsets(tool: &NetworkTool, buf: &mut Vec<SolvedCell>, len: &mut usize) -> Option<bool> {
    ADJUST_TILE_SUBSETS.get().and_then(|hook| hook(tool, buf, len))
}

// ---------------------------------------------------------------------------------------------------------------
// Slope constraints.

/// One network cell whose slope and smoothness constraints are asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SlopeCell {
    /// The cell's id in the tool's cell cache.
    pub id: u32,
    /// The cell's x.
    pub x: u32,
    /// The cell's z.
    pub z: u32,
    /// The network type flags of the cell.
    pub network_types: u32,
    /// The cell's edge (neighbourhood) bits.
    pub edges: u32,
    /// Whether the cell's vertices are the raised (+100000) ones.
    pub raised: bool,
    /// The four corner vertex indices.
    pub vertices: [i32; 4],
    /// The four corner heights.
    pub heights: [f32; 4],
}

/// The slope-constraints hook: `None` leaves the game's constraints; `Some(ops)` are the cell's constraints.
pub type SlopeConstraintsHook = fn(&SlopeCell) -> Option<Vec<HtOp>>;

static SLOPE_CONSTRAINTS: HookSlot<SlopeConstraintsHook> = HookSlot::new();

/// Registers the slope-constraints hook.
pub fn register_slope_constraints_hook(hook: SlopeConstraintsHook) {
    SLOPE_CONSTRAINTS.set(hook);
}

/// Removes the slope-constraints hook.
pub fn unregister_slope_constraints_hook() {
    SLOPE_CONSTRAINTS.clear();
}

/// Whether a slope-constraints hook is registered.
#[must_use]
pub fn slope_constraints_hooked() -> bool {
    SLOPE_CONSTRAINTS.is_set()
}

/// The hook's constraints for `cell`; `None` with no hook or when it leaves the game's.
#[must_use]
pub fn slope_constraints(cell: &SlopeCell) -> Option<Vec<HtOp>> {
    SLOPE_CONSTRAINTS.get().and_then(|hook| hook(cell))
}

// ---------------------------------------------------------------------------------------------------------------
// Puzzle pieces.

/// Where a puzzle piece is placed: the origin cell and the map size in cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PuzzleOrigin {
    /// The origin cell.
    pub x: u32,
    /// The origin cell.
    pub z: u32,
    /// The map's cells along x.
    pub cells_x: u32,
    /// The map's cells along z.
    pub cells_z: u32,
}

/// A hook's placement of a puzzle piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PuzzlePlacement {
    /// The network type at the origin.
    pub network_type: i32,
    /// The cell the drag runs on.
    pub dragged: GridPoint<u32>,
}

/// The puzzle-piece hook: it may prepare the rule; `None` leaves the game's placement.
pub type PuzzlePiecePlacementHook = fn(&mut IntRule, PuzzleOrigin) -> Option<PuzzlePlacement>;

static PUZZLE_PIECE_PLACEMENT: HookSlot<PuzzlePiecePlacementHook> = HookSlot::new();

/// Registers the puzzle-piece hook.
pub fn register_puzzle_piece_placement_hook(hook: PuzzlePiecePlacementHook) {
    PUZZLE_PIECE_PLACEMENT.set(hook);
}

/// Removes the puzzle-piece hook.
pub fn unregister_puzzle_piece_placement_hook() {
    PUZZLE_PIECE_PLACEMENT.clear();
}

/// The hook's placement of `rule` at `origin`; `None` with no hook or when it leaves the game's.
pub fn puzzle_piece_placement(rule: &mut IntRule, origin: PuzzleOrigin) -> Option<PuzzlePlacement> {
    PUZZLE_PIECE_PLACEMENT.get().and_then(|hook| hook(rule, origin))
}

// ---------------------------------------------------------------------------------------------------------------
// Network changes.

/// The bit of the power line network type in [`NetworkChange::kinds`].
pub const POWER_LINE_KIND: u32 = 1 << 5;

/// The networks of some kinds changed in a rectangle of cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetworkChange {
    /// The first cell x of the rectangle.
    pub x1: i32,
    /// The first cell z of the rectangle.
    pub z1: i32,
    /// The last cell x of the rectangle.
    pub x2: i32,
    /// The last cell z of the rectangle.
    pub z2: i32,
    /// One bit per network type that changed.
    pub kinds: u32,
}

/// The network-changed hook.
pub type NetworkChangedHook = fn(&NetworkChange);

static NETWORK_CHANGED: HookSlot<NetworkChangedHook> = HookSlot::new();

/// Registers the network-changed hook.
pub fn register_network_changed_hook(hook: NetworkChangedHook) {
    NETWORK_CHANGED.set(hook);
}

/// Removes the network-changed hook.
pub fn unregister_network_changed_hook() {
    NETWORK_CHANGED.clear();
}

/// Tells the hook, if any, about `change`.
pub fn notify_network_changed(change: &NetworkChange) {
    if let Some(hook) = NETWORK_CHANGED.get() {
        hook(change);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The palette of the transport map.

/// What the transport map knows when it builds the colours of its extra networks.
#[derive(Clone, Copy, Debug)]
pub struct MapPaletteInput<'a> {
    /// The map's own colours (ARGB), by map index: the nine networks, then the zone and lot colours.
    pub base: &'a [u32; 14],
    /// The extra networks the map draws, one bit per network type.
    pub extra_networks: u32,
    /// A number that changes whenever an input of the palette changed.
    pub revision: u64,
}

/// One network's colour on the transport map (ARGB); an alpha of 0 hides the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapColour {
    pub network_type: u8,
    pub argb: u32,
}

/// The palette hook: `None` leaves the game's colours; `Some(colours)` styles the extra networks, and a network
/// without a colour in it is not drawn. When a network has several colours the last one wins.
pub type MapPaletteHook = fn(&MapPaletteInput<'_>) -> Option<Vec<MapColour>>;

static MAP_PALETTE: HookSlot<MapPaletteHook> = HookSlot::new();

/// Moves whenever what the palette hook answers may have changed: the hook registered or removed, or the host
/// telling of a change ([`bump_map_palette_revision`]).
static MAP_PALETTE_REVISION: AtomicU64 = AtomicU64::new(0);

/// Registers the palette hook.
pub fn register_map_palette_hook(hook: MapPaletteHook) {
    MAP_PALETTE.set(hook);
    bump_map_palette_revision();
}

/// Removes the palette hook.
pub fn unregister_map_palette_hook() {
    MAP_PALETTE.clear();
    bump_map_palette_revision();
}

/// Tells the map that what the palette hook answers may have changed (mods enabled, disabled or reloaded, a
/// setting written): the next build of the map asks the hook again.
pub fn bump_map_palette_revision() {
    MAP_PALETTE_REVISION.fetch_add(1, Ordering::Relaxed);
}

/// The number [`bump_map_palette_revision`] moves.
#[must_use]
pub fn map_palette_revision() -> u64 {
    MAP_PALETTE_REVISION.load(Ordering::Relaxed)
}

/// Whether a palette hook is registered.
#[must_use]
pub fn map_palette_hooked() -> bool {
    MAP_PALETTE.is_set()
}

/// The hook's colours for `input`; `None` with no hook or when it leaves the game's colours.
#[must_use]
pub fn map_palette(input: &MapPaletteInput<'_>) -> Option<Vec<MapColour>> {
    MAP_PALETTE.get().and_then(|hook| hook(input))
}

/// Serialises the tests of this crate that publish rules, install a decision handler or register a seam: all are
/// one per process.
#[cfg(test)]
pub(crate) mod test_lock {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    static LOCK: Mutex<()> = Mutex::new(());

    /// Holds the lock; puts the original rules back, removes the decision handler and empties every seam when
    /// dropped.
    pub(crate) struct Held {
        _guard: MutexGuard<'static, ()>,
    }

    fn original() {
        framework::extension::rules::reset();
        framework::extension::decide::uninstall();
        super::unregister_bridge_far_abutment_hook();
        super::unregister_rul2_observer();
        super::unregister_adjust_tile_subsets_hook();
        super::unregister_slope_constraints_hook();
        super::unregister_puzzle_piece_placement_hook();
        super::unregister_network_changed_hook();
        super::unregister_map_palette_hook();
    }

    impl Drop for Held {
        fn drop(&mut self) {
            original();
        }
    }

    /// Holds the lock with the original rules, no decision handler and no seam.
    pub(crate) fn hold() -> Held {
        let guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        original();
        Held { _guard: guard }
    }

    /// Holds the lock with `rules` published.
    pub(crate) fn publish(rules: framework::extension::rules::RuleSet) -> Held {
        let held = hold();
        framework::extension::rules::publish(rules);
        held
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    static SEEN: AtomicU32 = AtomicU32::new(0);

    fn far_at_seven(query: &FarAbutmentQuery<'_>) -> Option<Option<u32>> {
        SEEN.store(query.start * 100 + query.steps.len() as u32, Ordering::SeqCst);
        Some(Some(7))
    }

    fn heard(change: &NetworkChange) {
        SEEN.store(change.kinds + change.x1.cast_unsigned(), Ordering::SeqCst);
    }

    fn rule_heard(event: Rul2Event<'_>) {
        let add = match event {
            Rul2Event::Cleared => 1000,
            Rul2Event::Rule(rule) => rule.first.id,
        };
        SEEN.fetch_add(add, Ordering::SeqCst);
    }

    /// Behaviour: an empty seam answers `None` and calls nothing; a registered one is asked with the query and its
    /// answer comes back; clearing it empties it again.
    /// Why: port-only; unregistered, the game's own algorithm runs; registered, a host takes it over.
    #[test]
    fn a_seam_answers_only_while_registered() {
        let _lock = test_lock::hold();
        SEEN.store(0, Ordering::SeqCst);
        let steps = [BridgeStepFacts::default(); 3];
        let query = FarAbutmentQuery { start: 4, network_type: 0, steps: &steps };
        assert!(!bridge_far_abutment_hooked());
        assert_eq!(bridge_far_abutment(&query), None);
        assert_eq!(SEEN.load(Ordering::SeqCst), 0);
        register_bridge_far_abutment_hook(far_at_seven);
        assert!(bridge_far_abutment_hooked());
        assert_eq!(bridge_far_abutment(&query), Some(Some(7)));
        assert_eq!(SEEN.load(Ordering::SeqCst), 403);
        unregister_bridge_far_abutment_hook();
        assert_eq!(bridge_far_abutment(&query), None);
    }

    /// Behaviour: the notices reach their hook only while it is registered.
    #[test]
    fn notices_reach_only_a_registered_hook() {
        let _lock = test_lock::hold();
        SEEN.store(0, Ordering::SeqCst);
        let change = NetworkChange { x1: 3, z1: 4, x2: 5, z2: 6, kinds: POWER_LINE_KIND };
        notify_network_changed(&change);
        assert_eq!(SEEN.load(Ordering::SeqCst), 0);
        register_network_changed_hook(heard);
        notify_network_changed(&change);
        assert_eq!(SEEN.load(Ordering::SeqCst), POWER_LINE_KIND + 3);
        SEEN.store(0, Ordering::SeqCst);
        notify_rul2(Rul2Event::Cleared);
        assert_eq!(SEEN.load(Ordering::SeqCst), 0);
        register_rul2_observer(rule_heard);
        notify_rul2(Rul2Event::Cleared);
        assert_eq!(SEEN.load(Ordering::SeqCst), 1000);
    }
}
