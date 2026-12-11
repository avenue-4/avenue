//! Reference counts that are game behaviour.
//!
//! Every shared object lives in an `Rc`, which is what keeps it alive. A few classes also keep a
//! count of their own because the game acts on it: the last release of such an object runs its
//! Shutdown or final release, and some code reads the count. Those classes are listed in
//! [`COUNTED_CLASSES`], keep a [`RefCount`] field and answer [`Object::count_op`] (written by the
//! counted form of [`interfaces!`](crate::interfaces) or by [`count_op!`](crate::count_op)).
//!
//! The free functions [`add_ref`], [`release`] and [`get`] act on any object: a counted one
//! answers from its count, any other answers 1 and changes nothing, so generic code can make the
//! call on objects of both kinds.
use std::cell::Cell;

use crate::object::Object;
use crate::thread_state::THREAD_STATE;

/// The operation an [`Object::count_op`] call stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Add a reference: answers the new count.
    AddRef,
    /// Drop a reference: answers the new count, 0 on the last release (which runs the class's action).
    Release,
    /// Read the count.
    Get,
}

/// What [`Object::count_op`]'s default answers (1) for a class without a count of its own (its
/// count is the `Rc`), telling the call that asked it. A flag, not a sentinel value: every `u32`
/// is a count a counted class can hold.
#[doc(hidden)]
pub fn uncounted() -> u32 {
    THREAD_STATE.with(|tls| tls.uncounted_hit.set(true));
    1
}

/// The class's answer and whether the class has no count of its own (nested calls, a forward to
/// a base, keep their own answer).
fn ask<T: Object + ?Sized>(obj: &T, op: Op) -> (u32, bool) {
    let outer = THREAD_STATE.with(|tls| tls.uncounted_hit.replace(false));
    let n = obj.count_op(op);
    let uncounted = THREAD_STATE.with(|tls| tls.uncounted_hit.replace(outer));
    (n, uncounted)
}

/// An interface lookup counted as the original counts it: a hit adds a reference to `obj`.
/// For the counted classes, whose count is behaviour; answers whether the lookup hit.
pub fn lookup<T: Object + ?Sized>(obj: &std::rc::Rc<T>, id: u32) -> bool {
    let hit = std::rc::Rc::clone(obj).by_id(id).is_some();
    if hit {
        add_ref(&**obj);
    }
    hit
}

/// Adds a reference to `obj`; answers the new count, or 1 for an object without a count.
pub fn add_ref<T: Object + ?Sized>(obj: &T) -> u32 {
    let (n, uncounted) = ask(obj, Op::AddRef);
    if uncounted { 1 } else { n }
}

/// Drops a reference to `obj`: on a counted object the last release runs its action and answers 0.
/// An object without a count answers 1.
pub fn release<T: Object + ?Sized>(obj: &T) -> u32 {
    let (n, uncounted) = ask(obj, Op::Release);
    if uncounted { 1 } else { n }
}

/// The count of `obj`. An object without a count has none to read: debug builds (every test)
/// panic, naming the caller, since an assertion on that answer could never fail; a release build
/// answers 1.
#[track_caller]
// The assertion on `cfg!(debug_assertions)` is deliberate: debug builds stop, release builds answer 1.
#[allow(clippy::assertions_on_constants)]
pub fn get<T: Object + ?Sized>(obj: &T) -> u32 {
    let (n, uncounted) = ask(obj, Op::Get);
    if !uncounted {
        return n;
    }
    // Deliberate: the answer depends on the build profile, and debug builds must stop here.
    assert!(
        !cfg!(debug_assertions),
        "refcount: count read on an object without a count at {}",
        std::panic::Location::caller()
    );
    1
}

/// The count field of a counted class.
#[derive(Debug, Default)]
pub struct RefCount(Cell<u32>);

impl RefCount {
    /// A count starting at `n`. New objects start at 0.
    pub const fn new(n: u32) -> Self {
        RefCount(Cell::new(n))
    }

    /// The current count.
    pub fn get(&self) -> u32 {
        self.0.get()
    }

    /// Overwrites the count (the classes whose constructor or Shutdown stores it).
    pub fn set(&self, n: u32) {
        self.0.set(n);
    }

    /// Increments the count and returns the new count.
    pub fn add_ref(&self) -> u32 {
        let n = self.0.get().wrapping_add(1);
        self.0.set(n);
        n
    }

    /// A count of 2 or more is decremented and returned. Below 2 the object's last release runs
    /// `last` (its Shutdown or final release, or nothing) and 0 is returned; the count is left as
    /// it was, and the `Rc` frees the object.
    pub fn release(&self, last: impl FnOnce()) -> u32 {
        let n = self.0.get();
        if n >= 2 {
            self.0.set(n - 1);
            return n - 1;
        }
        last();
        0
    }

    /// [`release`](Self::release) for the classes whose release compares the count as signed: a
    /// negative count is a last release too.
    pub fn release_signed(&self, last: impl FnOnce()) -> u32 {
        let n = self.0.get().cast_signed();
        if n >= 2 {
            self.0.set((n - 1).cast_unsigned());
            return (n - 1).cast_unsigned();
        }
        last();
        0
    }

    /// Decrements a non-zero count without running any action.
    pub fn remove_ref(&self) -> u32 {
        let n = self.0.get();
        if n == 0 {
            return 0;
        }
        self.0.set(n - 1);
        n - 1
    }
}

/// The classes whose count is behaviour, the only ones the counted form of
/// [`interfaces!`](crate::interfaces) accepts: the production classes whose release has a
/// last-release action, and the simulation grid (Shutdown on the last release, signed
/// comparison). Any other class keeps the [`Object`] default. Names are the struct names, as
/// given to `interfaces!`.
pub const COUNTED_CLASSES: &[&str] = &[
    "FontSysImpl",
    "Font",
    "MySimAgentSimulator",
    "City",
    "Demolition",
    "DispatchManager",
    "FeatureManager",
    "HistoryWarehouse",
    "LotConfigurationManager",
    "OccupantManager",
    "PropManager",
    "NationImpl",
    "RegionImpl",
    "RegionalCity",
    "TwentyFourHourClock",
    "Render3D",
    "ZoneManager",
    "AutomataScriptSystem",
    "CitySituationManager",
    "Demand",
    "PlaceableObject3D",
    "AuraSimulator",
    "BudgetSimulator",
    "CommercialSimulator",
    "CrimeSimulator",
    "DemandSimulator",
    "LineItem",
    "FirePlaneDispatchSource",
    "FireProtectionSimulator",
    "FlammabilitySimulator",
    "FloraSimulator",
    "GrowthDeveloper",
    "IndustrialSimulator",
    "LandValueSimulator",
    "LandfillDeveloper",
    "LotImpl",
    "LotDeveloper",
    "NeighborsSimulator",
    "OrdinanceSimulator",
    "ParkManager",
    "PathFinder",
    "PlumbingSimulator",
    "PoliceHelicopterDispatchSource",
    "PoliceSimulator",
    "PollutionSimulator",
    "PowerSimulator",
    "ResidentialSimulator",
    "TractDeveloper",
    "TrafficSimulator",
    "WaterPathFinder",
    "WeatherSimulator",
    "ZoneDeveloper",
    "SimGrid",
    // The disaster instances (step-4 pilot, B0301): the deleting destructor of each runs Shutdown when the instance is started (Effect, Volcano, Earthquake, PipeBurst, Riot, Toxic). Their Release uses the default counted release: below 2, the deleting destructor runs. Fire's Release runs Shutdown itself when the count is 1.
    "DisasterInstanceEffect",
    "DisasterInstanceVolcano",
    "DisasterInstanceEarthquake",
    "DisasterInstancePipeBurst",
    "DisasterInstanceRiot",
    "DisasterInstanceToxic",
    "DisasterInstanceFire",
];

/// Whether the last path segment of `ty` (generic arguments ignored) is one of [`COUNTED_CLASSES`].
pub const fn is_counted_class(ty: &str) -> bool {
    let b = ty.as_bytes();
    // the last path segment: after the last ':' (paths stringify as `a :: b`), up to '<' or ' '
    let mut start = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b':' {
            start = i + 1;
        }
        if b[i] == b'<' {
            break;
        }
        i += 1;
    }
    while start < b.len() && b[start] == b' ' {
        start += 1;
    }
    let mut end = start;
    while end < b.len() && b[end] != b'<' && b[end] != b' ' {
        end += 1;
    }
    let mut k = 0;
    while k < COUNTED_CLASSES.len() {
        let c = COUNTED_CLASSES[k].as_bytes();
        if c.len() == end - start {
            let mut j = 0;
            while j < c.len() && c[j] == b[start + j] {
                j += 1;
            }
            if j == c.len() {
                return true;
            }
        }
        k += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    struct Sim {
        ref_count: RefCount,
        shut: Cell<u32>,
    }
    impl Object for Sim {
        crate::count_op!(ref_count => |o: &Sim| o.shut.set(o.shut.get() + 1));
    }
    struct Plain;
    impl Object for Plain {}

    /// A counted object's count is reached from any handle to it, and its last release runs the
    /// class's action; an object without a count answers 1 and changes nothing.
    #[test]
    fn a_counted_object_counts_and_a_plain_one_does_not() {
        let s = Rc::new(Sim { ref_count: RefCount::new(0), shut: Cell::new(0) });
        let handle: Rc<dyn Object> = s.clone();
        assert_eq!(add_ref(&*handle), 1);
        assert_eq!(add_ref(&*s), 2);
        assert_eq!(get(&*handle), 2);
        assert_eq!(release(&*handle), 1);
        assert_eq!(s.shut.get(), 0);
        assert_eq!(release(&*s), 0, "the last release");
        assert_eq!(s.shut.get(), 1, "ran the action");
        let plain = Rc::new(Plain);
        assert_eq!(add_ref(&*plain), 1);
        assert_eq!(release(&*plain), 1);
    }

    /// Reading the count of an object without one is a mistake that debug builds report (a debug
    /// assertion, so release test runs have nothing to check).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "without a count")]
    fn reading_a_missing_count_panics_in_debug() {
        let plain = Rc::new(Plain);
        let _ = get(&*plain);
    }

    #[test]
    fn counted_class_names_match_their_last_path_segment() {
        assert!(is_counted_class("City"));
        assert!(is_counted_class("crate :: sim_grid :: SimGrid < T >"));
        assert!(!is_counted_class("Cityscape"));
    }
}
