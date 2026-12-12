//! Decision sites: points where the game computes its own answer and lets an installed handler fold it.
//!
//! The host installs one handler ([`install`]) with the mask of the sites some running mod subscribed to and the
//! mask of the sites declared pure. A site calls [`decide`] with four `i64` arguments (a float travels as its bits)
//! and the game's answer as `current`; the handler returns the folded answer, or `current` to leave it.
//!
//! An unsubscribed site costs one relaxed atomic load and a bit test: no lock and no thread-local. A pure site's
//! answers are memoised per thread in a 256-entry direct-mapped cache keyed by `(site, args, current)`; a pure
//! answer depends only on its inputs, so the memo changes no outcome. Installing, changing the masks,
//! [`invalidate_memo`] and [`uninstall`] drop every memoised answer.
//!
//! Sites run on the simulation and main threads only.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{PoisonError, RwLock};

/// A point where the game asks for a decision. The number is the site's stable id; a new site takes the next free
/// number, and no number is ever reused or moved.
#[repr(u16)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Site {
    /// Args `(old_building_type, new_lot_config, stage, 0)`, `current = 0`; 1 retires the old stage's effect first.
    PortStageSwap = 0,
    /// Args `(dev_type, rail_width bits, avenue_width bits, road_width bits)`, `current` is 1 when the rail width
    /// is not zero.
    GrowthSideBonus = 1,
    /// Args `(row, width, start, 0)`, `current` is the game's end of the row.
    ThumbnailRowEnd = 2,
    /// Args `(x, z, network_type, is_tunnel)`, `current = 1`; asked at tunnel cells only.
    PriorRebuildCell = 3,
    /// Args `(deck_altitude bits, sea_level bits, gap, deck_obstructs)`, `current` is the game's answer.
    FerryCanPass = 4,
    /// Args `(tab_count, index, key, 0)`, `current` is the game's next index.
    IntersectionTabStep = 5,
    /// Args `(has_property, value, 0, 0)`, `current` is the game's answer.
    BridgeObstruction = 6,
    /// Args `(probability bits, viewport_width, viewport_height, 0)`, `current` is the game's answer.
    AccidentFirstCheck = 7,
    /// Args `(probability bits, viewport_width, viewport_height, 0)`, `current` is the game's probability bits.
    AccidentProbability = 8,
    /// Args `(occupied_wealth_mask, candidate_wealth_mask, 0, 0)`, `current = 1`; 0 keeps the occupant.
    GrowthReplaceOccupied = 9,
    /// Args `(command-line cursor type or -1, 0, 0, 0)`, `current` is the game's cursor type.
    CursorType = 10,
    /// A byte site: the host answers it through its own byte path, never through [`decide`].
    AdvicesKeptOnLoad = 11,
}

impl Site {
    /// The number of sites: the ids are `0..COUNT`.
    pub const COUNT: usize = 12;

    /// Every site once, in id order: `ALL[id]` is the site of id `id`.
    pub const ALL: [Site; Site::COUNT] = [
        Site::PortStageSwap,
        Site::GrowthSideBonus,
        Site::ThumbnailRowEnd,
        Site::PriorRebuildCell,
        Site::FerryCanPass,
        Site::IntersectionTabStep,
        Site::BridgeObstruction,
        Site::AccidentFirstCheck,
        Site::AccidentProbability,
        Site::GrowthReplaceOccupied,
        Site::CursorType,
        Site::AdvicesKeptOnLoad,
    ];

    /// The site's stable id.
    #[must_use]
    pub const fn id(self) -> u16 {
        self as u16
    }

    /// The site of id `id`; `None` for a number no site has.
    #[must_use]
    pub const fn from_id(id: u32) -> Option<Site> {
        let index = id as usize;
        if index < Site::COUNT { Some(Site::ALL[index]) } else { None }
    }

    /// The site's bit in a mask.
    #[must_use]
    pub const fn bit(self) -> u64 {
        1 << self as u16
    }
}

/// The handler the host installs: `(site, args, current) -> answer`.
pub type DecideFn = fn(Site, [i64; 4], i64) -> i64;

/// The sites some handler subscribed to, one bit per site id.
static MASK: AtomicU64 = AtomicU64::new(0);
/// The subscribed sites whose answers are memoised.
static PURE_MASK: AtomicU64 = AtomicU64::new(0);
/// Goes up whenever memoised answers may be stale; a thread's memo of an older generation is dropped.
static MEMO_GEN: AtomicU64 = AtomicU64::new(0);
/// The installed handler.
static HANDLER: RwLock<Option<DecideFn>> = RwLock::new(None);

/// The memo's slots.
const MEMO_SLOTS: usize = 256;

/// One memoised answer.
#[derive(Clone, Copy)]
struct MemoEntry {
    site: Site,
    args: [i64; 4],
    current: i64,
    answer: i64,
}

/// A thread's memo of pure answers, valid for one [`MEMO_GEN`].
struct Memo {
    generation: u64,
    slots: [Option<MemoEntry>; MEMO_SLOTS],
}

thread_local! {
    static MEMO: RefCell<Memo> = const { RefCell::new(Memo { generation: 0, slots: [None; MEMO_SLOTS] }) };
}

/// Goes up whenever the handler, its subscribed sites or its answers may have changed: a site that keeps its own
/// copy of an answer reads it again when this moves.
#[must_use]
pub fn generation() -> u64 {
    MEMO_GEN.load(Ordering::Acquire)
}

/// Installs `handler` for the sites of `mask`, memoising those of `pure_mask` (only subscribed sites are memoised).
pub fn install(handler: DecideFn, mask: u64, pure_mask: u64) {
    *HANDLER.write().unwrap_or_else(PoisonError::into_inner) = Some(handler);
    set_masks(mask, pure_mask);
}

/// Changes the subscribed and pure sites of the installed handler (a mod loaded, unloaded or changed settings).
pub fn set_masks(mask: u64, pure_mask: u64) {
    PURE_MASK.store(pure_mask, Ordering::Relaxed);
    MASK.store(mask, Ordering::Relaxed);
    invalidate_memo();
}

/// Drops every memoised answer (a mod's settings changed what its pure answers are).
pub fn invalidate_memo() {
    MEMO_GEN.fetch_add(1, Ordering::AcqRel);
}

/// Removes the handler: every site answers the game's own value again.
pub fn uninstall() {
    MASK.store(0, Ordering::Relaxed);
    PURE_MASK.store(0, Ordering::Relaxed);
    *HANDLER.write().unwrap_or_else(PoisonError::into_inner) = None;
    invalidate_memo();
}

/// Whether a handler subscribed to `site`: one relaxed load and a bit test.
#[inline]
#[must_use]
pub fn has_subscriber(site: Site) -> bool {
    MASK.load(Ordering::Relaxed) & site.bit() != 0
}

/// The answer at `site`: `current` when nothing subscribed to it, else the handler's fold of it.
#[inline]
#[must_use]
pub fn decide(site: Site, args: [i64; 4], current: i64) -> i64 {
    if !has_subscriber(site) {
        return current;
    }
    if PURE_MASK.load(Ordering::Relaxed) & site.bit() != 0 {
        memoised(site, args, current)
    } else {
        ask(site, args, current)
    }
}

/// The installed handler's answer; `current` with none.
fn ask(site: Site, args: [i64; 4], current: i64) -> i64 {
    // Copied out, so the handler runs with no lock held.
    let handler = *HANDLER.read().unwrap_or_else(PoisonError::into_inner);
    handler.map_or(current, |handler| handler(site, args, current))
}

/// The memo slot of a key: the top byte of a multiplicative hash of the site, the arguments and `current`.
fn slot_of(site: Site, args: [i64; 4], current: i64) -> usize {
    const MIX: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut hash = u64::from(site.id()).wrapping_mul(MIX);
    for value in args.into_iter().chain([current]) {
        hash = (hash ^ value.cast_unsigned()).wrapping_mul(MIX);
    }
    usize::from(hash.to_be_bytes()[0])
}

/// A pure site's answer: from this thread's memo, else asked and kept.
fn memoised(site: Site, args: [i64; 4], current: i64) -> i64 {
    let generation = MEMO_GEN.load(Ordering::Acquire);
    let slot = slot_of(site, args, current);
    let held = MEMO.with_borrow_mut(|memo| {
        if memo.generation != generation {
            memo.slots = [None; MEMO_SLOTS];
            memo.generation = generation;
        }
        memo.slots[slot].filter(|e| e.site == site && e.args == args && e.current == current).map(|e| e.answer)
    });
    if let Some(answer) = held {
        return answer;
    }
    // Asked with the memo released: the handler may reach another pure site.
    let answer = ask(site, args, current);
    MEMO.with_borrow_mut(|memo| {
        if memo.generation == generation {
            memo.slots[slot] = Some(MemoEntry { site, args, current, answer });
        }
    });
    answer
}

/// [`decide`] for a yes/no site: the game's `current` travels as 0 or 1, and any answer but 0 is yes.
#[inline]
#[must_use]
pub fn decide_bool(site: Site, args: [i64; 4], current: bool) -> bool {
    decide(site, args, i64::from(current)) != 0
}

/// [`decide`] for a site whose answer is an `f32`, travelling as its bits.
#[inline]
#[must_use]
pub fn decide_f32(site: Site, args: [i64; 4], current: f32) -> f32 {
    let answer = decide(site, args, i64::from(current.to_bits()));
    // An answer that is no `f32`'s bits leaves the game's value.
    u32::try_from(answer).map_or(current, f32::from_bits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;

    /// The handler is one per process: the tests that install one run one at a time and leave none behind.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    /// How many times a test handler ran.
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    /// What [`shifting`] adds to its answer, so a test can tell a fresh answer from a memoised one.
    static SHIFT: AtomicU64 = AtomicU64::new(0);

    /// Holds the lock and uninstalls on drop.
    struct Exclusive {
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    impl Drop for Exclusive {
        fn drop(&mut self) {
            uninstall();
        }
    }

    fn exclusive() -> Exclusive {
        let guard = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        uninstall();
        CALLS.store(0, Ordering::SeqCst);
        SHIFT.store(0, Ordering::SeqCst);
        Exclusive { _guard: guard }
    }

    /// Counts the call and answers `current + args[0] + 10 * site + SHIFT`.
    fn shifting(site: Site, args: [i64; 4], current: i64) -> i64 {
        CALLS.fetch_add(1, Ordering::SeqCst);
        let shift = i64::try_from(SHIFT.load(Ordering::SeqCst)).expect("small");
        current + args[0] + 10 * i64::from(site.id()) + shift
    }

    fn calls() -> usize {
        CALLS.load(Ordering::SeqCst)
    }

    /// Behaviour: the generation moves when the handler is installed, its masks change, its memo is invalidated or
    /// it is removed, and stays put while sites are only asked.
    /// Why: a site that keeps its own copy of an answer (the traffic prior policy) reads it again only when the
    /// generation moved.
    #[test]
    fn the_generation_moves_with_every_change_of_the_handler() {
        let _only = exclusive();
        let start = generation();
        install(shifting, Site::PriorRebuildCell.bit(), 0);
        let installed = generation();
        assert_ne!(installed, start, "install");
        let _ = decide(Site::PriorRebuildCell, [0; 4], 1);
        assert_eq!(generation(), installed, "asking a site changes nothing");
        set_masks(0, 0);
        let masked = generation();
        assert_ne!(masked, installed, "masks");
        invalidate_memo();
        let invalidated = generation();
        assert_ne!(invalidated, masked, "settings");
        uninstall();
        assert_ne!(generation(), invalidated, "uninstall");
    }

    /// Behaviour: a site nobody subscribed to answers the game's own value and the handler is not called, also
    /// for the typed helpers.
    /// Why: an unsubscribed site must cost one bit test and change nothing.
    #[test]
    fn unsubscribed_site_returns_current_without_calling_handler() {
        let _only = exclusive();
        assert_eq!(decide(Site::FerryCanPass, [1, 2, 3, 4], 7), 7, "no handler at all");
        install(shifting, Site::CursorType.bit(), Site::CursorType.bit());
        assert!(!has_subscriber(Site::FerryCanPass));
        assert!(has_subscriber(Site::CursorType));
        assert_eq!(decide(Site::FerryCanPass, [1, 2, 3, 4], 7), 7);
        assert!(decide_bool(Site::BridgeObstruction, [1, 0, 0, 0], true));
        assert!(!decide_bool(Site::BridgeObstruction, [1, 0, 0, 0], false));
        assert_eq!(decide_f32(Site::AccidentProbability, [1, 0, 0, 0], 0.25).to_bits(), 0.25f32.to_bits());
        assert_eq!(calls(), 0);
    }

    /// Behaviour: a subscribed site calls the handler every time and answers what it returns; the typed helpers
    /// carry booleans and floats through.
    /// Why: the fold is the handler's; a site that is not pure is never memoised.
    #[test]
    fn subscribed_site_invokes_handler_and_returns_answer() {
        let _only = exclusive();
        let mask = Site::GrowthSideBonus.bit() | Site::BridgeObstruction.bit() | Site::AccidentProbability.bit();
        install(shifting, mask, 0);
        assert!(has_subscriber(Site::GrowthSideBonus));
        assert_eq!(decide(Site::GrowthSideBonus, [5, 0, 0, 0], 1), 1 + 5 + 10);
        assert_eq!(decide(Site::GrowthSideBonus, [5, 0, 0, 0], 1), 16);
        assert_eq!(calls(), 2, "not pure: called each time");
        // 0 + (-60) + 60 = 0: the handler says no.
        assert!(!decide_bool(Site::BridgeObstruction, [-60, 0, 0, 0], false), "0 + -60 + 60");
        assert!(decide_bool(Site::BridgeObstruction, [-59, 0, 0, 0], false));
        // The handler adds 80 to the bits: the answer is a different float.
        let answer = decide_f32(Site::AccidentProbability, [0, 0, 0, 0], 0.5);
        assert_eq!(answer.to_bits(), 0.5f32.to_bits() + 80);
        assert_eq!(calls(), 5);
    }

    /// Behaviour: a pure site calls the handler once per distinct `(site, args, current)` and answers from the
    /// memo after that; changing the masks or invalidating drops the memo; a site leaving the pure mask is called
    /// every time again.
    /// Why: the memo must not outlive a change of what the mods answer.
    #[test]
    fn pure_site_memoizes_and_invalidates_on_mask_change() {
        let _only = exclusive();
        let site = Site::GrowthReplaceOccupied;
        install(shifting, site.bit(), site.bit());
        assert_eq!(decide(site, [3, 4, 0, 0], 1), 1 + 3 + 90);
        assert_eq!(decide(site, [3, 4, 0, 0], 1), 94);
        assert_eq!(calls(), 1, "memoised");
        assert_eq!(decide(site, [3, 5, 0, 0], 1), 94, "another args[1] is another key");
        assert_eq!(decide(site, [3, 4, 0, 1], 1), 94, "another args[3] is another key");
        assert_eq!(decide(site, [3, 4, 0, 0], 2), 95, "another current is another key");
        assert_eq!(calls(), 4);
        assert_eq!(decide(site, [3, 4, 0, 0], 1), 94);
        assert_eq!(calls(), 4, "still memoised");

        SHIFT.store(100, Ordering::SeqCst);
        assert_eq!(decide(site, [3, 4, 0, 0], 1), 94, "stale until invalidated");
        set_masks(site.bit(), site.bit());
        assert_eq!(decide(site, [3, 4, 0, 0], 1), 194, "the masks changed: asked again");
        assert_eq!(calls(), 5);
        SHIFT.store(200, Ordering::SeqCst);
        invalidate_memo();
        assert_eq!(decide(site, [3, 4, 0, 0], 1), 294);
        assert_eq!(calls(), 6);

        set_masks(site.bit(), 0);
        assert_eq!(decide(site, [3, 4, 0, 0], 1), 294);
        assert_eq!(decide(site, [3, 4, 0, 0], 1), 294);
        assert_eq!(calls(), 8, "no longer pure: called each time");

        // A site that is pure but not subscribed is not asked at all.
        set_masks(0, site.bit());
        assert_eq!(decide(site, [3, 4, 0, 0], 1), 1);
        assert_eq!(calls(), 8);

        // Two pure sites with the same arguments keep apart.
        let other = Site::CursorType;
        set_masks(site.bit() | other.bit(), site.bit() | other.bit());
        assert_eq!(decide(site, [3, 4, 0, 0], 1), 294);
        assert_eq!(decide(other, [3, 4, 0, 0], 1), 1 + 3 + 100 + 200);
        assert_eq!(decide(site, [3, 4, 0, 0], 1), 294);
        assert_eq!(decide(other, [3, 4, 0, 0], 1), 304);
        assert_eq!(calls(), 10);
    }

    /// The first `(args, current)` from `candidates` whose slot at `b` is the slot of `a`.
    fn colliding(a: (Site, [i64; 4], i64), b: impl Fn(i64) -> (Site, [i64; 4], i64)) -> (Site, [i64; 4], i64) {
        let target = slot_of(a.0, a.1, a.2);
        (1..100_000).map(b).find(|k| *k != a && slot_of(k.0, k.1, k.2) == target).expect("a colliding key")
    }

    /// Behaviour: two keys that share a memo slot never answer for each other, whether they differ in the site, in
    /// an argument past the first or in `current`; each is asked once and answers its own value.
    /// Why: the memo is direct-mapped, so a slot holds whichever key came last; only the full key may hit.
    #[test]
    fn memo_collisions_never_answer_another_key() {
        let _only = exclusive();
        let (one, two) = (Site::GrowthReplaceOccupied, Site::CursorType);
        install(shifting, one.bit() | two.bit(), one.bit() | two.bit());
        let base = (one, [3, 4, 5, 6], 1);
        let same_args = (1..100_000)
            .map(|n| (one, [3, 4, 5, n], 1))
            .find(|k| slot_of(k.0, k.1, k.2) == slot_of(two, k.1, k.2))
            .expect("the same arguments in the same slot at both sites");
        let pairs = [
            (same_args, (two, same_args.1, same_args.2)),
            (base, colliding(base, |n| (one, [3, n, 5, 6], 1))),
            (base, colliding(base, |n| (one, [3, 4, 5, 6], n))),
        ];
        for (index, (a, b)) in pairs.into_iter().enumerate() {
            invalidate_memo();
            let calls_before = calls();
            assert_eq!(decide(a.0, a.1, a.2), shifting(a.0, a.1, a.2), "case {index}");
            assert_eq!(decide(b.0, b.1, b.2), shifting(b.0, b.1, b.2), "case {index}");
            // Two asks and the two direct calls above.
            assert_eq!(calls(), calls_before + 4, "case {index}: the second key was asked, not read from the slot");
        }
    }

    /// Behaviour: a memo on another thread is that thread's own, and is dropped there too when the masks change.
    /// Why: the memo is thread-local; invalidation is by generation, which every thread compares.
    #[test]
    fn memo_invalidation_reaches_other_threads() {
        let _only = exclusive();
        let site = Site::GrowthReplaceOccupied;
        install(shifting, site.bit(), site.bit());
        let ask = move || std::thread::spawn(move || decide(site, [1, 0, 0, 0], 0)).join().expect("asks");
        assert_eq!(decide(site, [1, 0, 0, 0], 0), 91);
        assert_eq!(ask(), 91);
        assert_eq!(calls(), 2, "each thread asks once");
        SHIFT.store(5, Ordering::SeqCst);
        invalidate_memo();
        assert_eq!(decide(site, [1, 0, 0, 0], 0), 96);
    }

    /// Behaviour: the site ids are 0 through 11 in declaration order, each its own bit, and no other number is a
    /// site.
    /// Why: the ids mirror the mod API's decision sites one to one; the host converts by id.
    #[test]
    fn site_ids_match_0_through_11() {
        let names = [
            (Site::PortStageSwap, 0),
            (Site::GrowthSideBonus, 1),
            (Site::ThumbnailRowEnd, 2),
            (Site::PriorRebuildCell, 3),
            (Site::FerryCanPass, 4),
            (Site::IntersectionTabStep, 5),
            (Site::BridgeObstruction, 6),
            (Site::AccidentFirstCheck, 7),
            (Site::AccidentProbability, 8),
            (Site::GrowthReplaceOccupied, 9),
            (Site::CursorType, 10),
            (Site::AdvicesKeptOnLoad, 11),
        ];
        assert_eq!(Site::COUNT, 12);
        for (index, (site, id)) in names.into_iter().enumerate() {
            assert_eq!(site.id(), id);
            assert_eq!(usize::from(id), index);
            assert_eq!(Site::ALL[index], site);
            assert_eq!(Site::from_id(u32::from(id)), Some(site));
            assert_eq!(site.bit(), 1u64 << id);
        }
        assert_eq!(Site::from_id(12), None);
        assert_eq!(Site::from_id(u32::MAX), None);
    }

    /// Behaviour: after uninstall no site has a subscriber and every site answers its current value without the
    /// handler, even a pure one that was memoised.
    /// Why: when the mods go the original game comes back whole.
    #[test]
    fn uninstall_resets_mask_and_returns_current() {
        let _only = exclusive();
        let site = Site::GrowthReplaceOccupied;
        install(shifting, u64::MAX, u64::MAX);
        assert_eq!(decide(site, [2, 0, 0, 0], 1), 93);
        assert_eq!(calls(), 1);
        uninstall();
        for every in Site::ALL {
            assert!(!has_subscriber(every), "{every:?}");
        }
        assert_eq!(decide(site, [2, 0, 0, 0], 1), 1);
        assert_eq!(decide(Site::CursorType, [2, 0, 0, 0], 4), 4);
        assert_eq!(calls(), 1);
        // A mask with no handler answers `current` too.
        set_masks(site.bit(), 0);
        assert!(has_subscriber(site));
        assert_eq!(decide(site, [2, 0, 0, 0], 1), 1);
        assert_eq!(calls(), 1);
    }
}
