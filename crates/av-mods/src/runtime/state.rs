//! What a loaded mod's run looks like from outside: its level, why it was switched off or refused, its counters
//! and the set of hooks it listens to.

use avenue_mod_api::Hook;

use crate::id::ModId;

/// Why a running mod was switched off for the rest of the session.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum Disabled {
    #[error("it kept going over its share of the step")]
    Overrun,
    #[error("{cuts} calls were cut within {ticks} ticks")]
    TooManyCuts { cuts: usize, ticks: u64 },
    #[error("its instance could not be rebuilt after a cut call")]
    RebuildFailed,
    #[error("a hook panicked: {0}")]
    Panicked(String),
    #[error("a job failed: {0}")]
    JobFailed(String),
    #[error("a decision failed: {0}")]
    DecideFailed(String),
    /// A light slot call to the mod failed (`Mods::slot_call`): a trap, a cut, a refused reply or an answer the
    /// slot's rules refuse. The mod keeps its claim on the slot, so the game's algorithm does not resume.
    #[error("its slot {slot} failed: {why}")]
    SlotFailed { slot: String, why: String },
}

/// The level of a mod that is running. An overrun moves it one level up; [`STEP_DOWN_CLEAN_STEPS`] clean steps in
/// a row move a throttled mod one level back down. `Disabled` is for the rest of the session.
///
/// [`STEP_DOWN_CLEAN_STEPS`]: super::limits::STEP_DOWN_CLEAN_STEPS
#[derive(Clone, Debug, PartialEq)]
pub enum RunState {
    Running,
    /// Notices reach the mod one step in 2 or 4.
    Throttled(u8),
    Disabled(Disabled),
}

/// Why a mod that was asked to load did not.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum Refused {
    #[error("its share of {asked} does not fit in what is left")]
    ShareNotAdmitted { asked: f32 },
    #[error("the system {name} is already replaced by {by}")]
    SystemTaken { name: String, by: ModId },
    #[error("the game has no system named {name}")]
    UnknownSystem { name: String },
    #[error("native code needs the player's trust")]
    NeedsTrust,
    #[error("no linked code for it in this build")]
    NotBuilt,
    #[error("built for {wanted}, not this build")]
    BuildMismatch { wanted: String },
    /// Two mods whose ids hash to the same save-record key cannot both keep records in one save; the one later in
    /// the load order is refused.
    #[error("its save-record key {key:#010x} is already taken by {with}")]
    RecordKeyCollision { key: u32, with: ModId },
    /// One registration names the same system, or claims the same game system, twice.
    #[error("the system {name} is declared twice")]
    DuplicateSystem { name: String },
    /// The numeric id derived for a system the mod adds is already a game system's or another mod's system's.
    #[error("the system {name}'s id {id:#010x} is already used by {with}")]
    SystemIdCollision { name: String, id: u32, with: String },
    /// A replacement of a game system needs its own grant in the manifest's `capabilities`.
    #[error("replacing {name} needs the capability \"{needed}\"")]
    MissingSystemGrant { name: String, needed: String },
    /// The manifest's `[[providers]]` and the module's registered replacements do not match one to one.
    #[error("the provider {name} for {replaces} is not declared in both the manifest and the module")]
    ProviderMismatch { name: String, replaces: String },
    /// At cold start more than one mod replaces the same game system: every claimant is refused, each naming the
    /// others in load order, and the game keeps its own system. No order or priority picks a winner.
    #[error("the system {name} is also replaced by {}; none of them takes it over", join_ids(.with))]
    SystemContested { name: String, with: Vec<ModId> },
    /// A mod listening to the synchronous `TripGoalCost` hook and a mod replacing the game's route search cannot run
    /// together: the provider's search would have to call the subscriber back on the game thread. At boot the
    /// replacement is refused (the game keeps its own search and the hook keeps working); live, the mod being enabled
    /// is refused. Both are named.
    #[error(
        "{subscriber} listens to trip_goal_cost and {provider} replaces traffic.routes@1; they cannot run together \
         (use a route cost transform instead of trip_goal_cost)"
    )]
    TripGoalCostWithRouteProvider { subscriber: ModId, provider: ModId },
    /// A mod it needs (not optionally) was refused when the systems were bound.
    #[error("it needs {dep}, which was refused: {why}")]
    DependencyRefused { dep: ModId, why: String },
    /// Its `[ruleset]` pins the game system `slot` to `wanted`, which does not own it once the systems are bound:
    /// `bound` does, or nobody. Host-only, never on the wire.
    #[error(
        "its ruleset pins {slot} to {wanted}, but {} owns it",
        .bound.as_ref().map_or("no mod", ModId::as_str)
    )]
    RulesetProviderMissing { slot: String, wanted: ModId, bound: Option<ModId> },
    /// More than one package with a `[ruleset]` runs: every one is refused, each naming its ruleset and the other
    /// packages in load order. Host-only, never on the wire.
    #[error("its ruleset {ruleset} cannot run next to the ruleset of {}; only one ruleset runs", join_ids(.with))]
    RulesetConflict { ruleset: String, with: Vec<ModId> },
}

/// The ids, comma separated, for a reason text.
fn join_ids(ids: &[ModId]) -> String {
    ids.iter().map(ModId::as_str).collect::<Vec<_>>().join(", ")
}

/// Counters of one mod.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModStats {
    pub calls: u64,
    pub time_us: u64,
    pub max_call_us: u32,
    pub last_step_us: u32,
    pub overruns: u32,
    pub cuts: u32,
    pub late_jobs: u32,
    pub late_ticks: u32,
}

/// What the dispatch loops did since the counters were last reset: plain sums, no allocation, cheap enough to keep in a
/// release build. A benchmark or a test reads them to tell the cost of walking the subscribers from the cost of the
/// calls themselves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DispatchCounters {
    /// Loads a dispatch loop looked at (a key that still named a live load), whatever the hook or decision site.
    pub visited: u64,
    /// Hook calls that ran (finished, panicked or were cut); a batch of notices delivered in one go counts once.
    pub calls: u64,
    /// Numeric decisions that ran, kept apart from `calls`.
    pub decide_calls: u64,
    /// Bytes written into guests: encoded events and batches.
    pub bytes_in: u64,
    /// Bytes the guests answered with; a zero-length reply adds nothing.
    pub bytes_out: u64,
    /// Loads the budget settlement at the start of a tick looked at: the ones charged since the previous one, the
    /// throttled ones and the ones with a last step to clear, never the idle rest.
    pub settled: u64,
}

/// A set of hooks, one bit each: bit `n` is the hook whose wire id is `n`, so ids 0..=127 fit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HookSet(u128);

/// The bit of a hook. Every wire id is below 128 (`avenue_mod_api::hooks::tests::wire_ids`).
const fn bit(hook: Hook) -> u128 {
    1u128 << hook.wire_id()
}

impl HookSet {
    #[must_use]
    pub fn contains(self, hook: Hook) -> bool {
        self.0 & bit(hook) != 0
    }

    pub fn insert(&mut self, hook: Hook) {
        self.0 |= bit(hook);
    }

    pub fn remove(&mut self, hook: Hook) {
        self.0 &= !bit(hook);
    }

    #[must_use]
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[must_use]
    pub fn union(self, other: HookSet) -> HookSet {
        HookSet(self.0 | other.0)
    }

    /// The set as bits: bit `n` is the hook whose wire id is `n`.
    #[must_use]
    pub const fn bits(self) -> u128 {
        self.0
    }

    /// The set whose bits are `bits`, wire id `n` at bit `n`.
    #[must_use]
    pub const fn from_bits(bits: u128) -> HookSet {
        HookSet(bits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_set_holds_the_hooks_inserted_and_no_other() {
        let mut set = HookSet::default();
        assert!(set.is_empty());
        set.insert(Hook::Month);
        assert!(set.contains(Hook::Month));
        assert!(!set.contains(Hook::Tick));
        assert!(!set.is_empty());
    }

    #[test]
    fn a_union_holds_both_sides() {
        let mut a = HookSet::default();
        let mut b = HookSet::default();
        a.insert(Hook::Tick);
        b.insert(Hook::TrafficDraw);
        let both = a.union(b);
        assert!(both.contains(Hook::Tick) && both.contains(Hook::TrafficDraw));
        assert!(!both.contains(Hook::Month));
    }

    /// The hooks past bit 31 (wire ids 20..=27 and later) get their own bit, with no overlap.
    #[test]
    fn every_hook_has_its_own_bit_including_the_ones_past_twenty() {
        for hook in Hook::ALL {
            let mut set = HookSet::default();
            set.insert(hook);
            for other in Hook::ALL {
                assert_eq!(set.contains(other), other == hook, "{hook:?} vs {other:?}");
            }
            set.remove(hook);
            assert!(set.is_empty());
        }
        let mut late = HookSet::default();
        late.insert(Hook::UiAction);
        late.insert(Hook::CameraInput);
        assert!(late.contains(Hook::UiAction) && late.contains(Hook::CameraInput) && !late.contains(Hook::Tick));
    }

    /// Behaviour: the set has room for wire ids up to 127, not 63.
    /// Why: mod API 1.1 brings the ids to 61, so the next hooks would not fit a 64-bit set; ids are host-internal,
    /// so the width is no ABI change.
    #[test]
    fn hook_set_holds_ids_above_63() {
        let mut set = HookSet::default();
        set.insert(Hook::LocaleChanged);
        assert!(set.contains(Hook::LocaleChanged));
        assert_eq!(set.bits(), 1 << 60);
        let wide = HookSet::from_bits(1 << 70 | 1 << 127);
        assert_eq!(wide.bits(), 1 << 70 | 1 << 127);
        assert!(!wide.is_empty());
        assert!(!wide.contains(Hook::LocaleChanged));
        assert_eq!(set.union(wide).bits(), 1 << 60 | 1 << 70 | 1 << 127);
    }
}
