//! Typed reads of the running city (layer A of the e2e plan): `g.city()` and one module per area.
//!
//! Every read wraps the game's OWN interfaces (`ctx()` -> CityInterface -> the area's simulator or
//! manager), the same objects the UI and the save read; nothing parses dump text. A read never
//! changes the game: the setters a test needs as a precondition live apart in [`setup`]
//! (`g.setup()`), so a test that changes the city through the UI asserts with reads only.
//!
//! Shape of an area module (`budget`, `power`, ...):
//! - fine-grained reads as methods of [`City`] (`g.city().tax_rate(Zone...)`), each citing the
//!   original's method and address it calls;
//! - one snapshot struct of the area (`BudgetState`, ...) declared with [`snapshot!`]
//!   (Debug + Clone + PartialEq + a field diff) and `City::<area>()` returning it.
//!
//! [`CitySnapshot`] holds every area's snapshot; `Game::snapshot()` takes it and
//! [`Diff::diff`] lists the fields that changed between two snapshots.
//!
//! Errors: a read answers `Err(reason)` when there is no city or the object is missing, never a
//! default value (pitfall 11 of the plan: a default hides a broken read).

use std::rc::Rc;

use av_iface::CityInterface;
use av_iface::prelude::ctx;

pub mod budget;
pub mod disasters;
pub mod lots;
pub mod mayor;
pub mod neighbors;
pub mod ordinances;
pub mod pollution;
pub mod power;
pub mod services;
pub mod setup;
pub mod sim;
pub mod terrain;
pub mod traffic;
pub mod types;
pub mod water;

pub use types::*;

/// A read error: the reason as text (what the test prints).
pub type R<T> = Result<T, String>;

/// The field diff of two snapshots: one line `path: old -> new` per changed leaf field.
pub trait Diff {
    fn diff_into(&self, other: &Self, path: &str, out: &mut Vec<String>);
    /// The changed fields of `self` -> `other`, one line each.
    fn diff(&self, other: &Self) -> Vec<String> {
        let mut out = Vec::new();
        self.diff_into(other, "", &mut out);
        out
    }
}

/// Leaf diff by `PartialEq` + `Debug` (numbers, strings, enums, vectors, maps: a changed vector
/// is one line with both values).
#[macro_export]
macro_rules! leaf_diff {
    ($($t:ty),* $(,)?) => {$(
        impl $crate::state::Diff for $t {
            fn diff_into(&self, other: &Self, path: &str, out: &mut Vec<String>) {
                if self != other {
                    out.push(format!("{path}: {self:?} -> {other:?}"));
                }
            }
        }
    )*};
}

leaf_diff!(bool, u8, u16, u32, u64, i8, i16, i32, i64, f32, f64, usize, String);

impl<T: std::fmt::Debug + PartialEq> Diff for Vec<T> {
    fn diff_into(&self, other: &Self, path: &str, out: &mut Vec<String>) {
        if self == other {
            return;
        }
        if self.len() != other.len() {
            out.push(format!("{path}: {} items -> {} items", self.len(), other.len()));
        }
        for (i, (a, b)) in self.iter().zip(other).enumerate() {
            if a != b {
                out.push(format!("{path}[{i}]: {a:?} -> {b:?}"));
            }
        }
    }
}

impl<K: std::fmt::Debug + Ord, V: std::fmt::Debug + PartialEq> Diff for std::collections::BTreeMap<K, V> {
    fn diff_into(&self, other: &Self, path: &str, out: &mut Vec<String>) {
        for (k, a) in self {
            match other.get(k) {
                Some(b) if a == b => {}
                Some(b) => out.push(format!("{path}[{k:?}]: {a:?} -> {b:?}")),
                None => out.push(format!("{path}[{k:?}]: {a:?} -> (gone)")),
            }
        }
        for (k, b) in other {
            if !self.contains_key(k) {
                out.push(format!("{path}[{k:?}]: (none) -> {b:?}"));
            }
        }
    }
}

impl<T: std::fmt::Debug + PartialEq> Diff for Option<T> {
    fn diff_into(&self, other: &Self, path: &str, out: &mut Vec<String>) {
        if self != other {
            out.push(format!("{path}: {self:?} -> {other:?}"));
        }
    }
}

/// Declares a snapshot struct: `#[derive(Debug, Clone, PartialEq)]`, public fields, and a
/// [`Diff`] that recurses into every field (each field's type must implement `Diff`: the
/// primitives, `String`, `Vec`, `BTreeMap`, `Option` and the types of [`types`] do, other
/// snapshot structs do, and a plain enum gets one with `leaf_diff!`).
///
/// ```ignore
/// snapshot! {
///     /// The city's money.
///     pub struct BudgetState {
///         /// Current treasury balance.
///         pub funds: i64,
///     }
/// }
/// ```
#[macro_export]
macro_rules! snapshot {
    ($(#[$m:meta])* pub struct $name:ident { $($(#[$fm:meta])* pub $f:ident : $t:ty),* $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq)]
        pub struct $name { $($(#[$fm])* pub $f: $t),* }
        impl $crate::state::Diff for $name {
            fn diff_into(&self, other: &Self, path: &str, out: &mut Vec<String>) {
                $(
                    $crate::state::Diff::diff_into(&self.$f, &other.$f,
                        &if path.is_empty() { stringify!($f).to_string() } else { format!("{}.{}", path, stringify!($f)) }, out);
                )*
            }
        }
    };
}

/// The current city (`g.city()`): a handle with no state of its own; every read goes to the
/// live objects through `ctx()`.
#[derive(Clone, Copy, Debug, Default)]
pub struct City;

impl City {
    /// CityInterface of the open city (`spCity`, av_api services), or an error without one.
    pub fn raw(&self) -> R<Rc<dyn CityInterface>> {
        ctx().try_city().ok_or_else(|| "no city is open".to_string())
    }

    /// Unwraps one of CityInterface's getters (`GetBudgetSimulator`, ...) with a readable error.
    pub fn get<T: ?Sized>(&self, what: &str, f: impl FnOnce(&dyn CityInterface) -> Option<Rc<T>>) -> R<Rc<T>> {
        let c = self.raw()?;
        f(&*c).ok_or_else(|| format!("the city has no {what}"))
    }

    /// Every area's snapshot.
    pub fn snapshot(&self) -> R<CitySnapshot> {
        Ok(CitySnapshot {
            sim: self.sim()?,
            budget: self.budget()?,
            ordinances: self.ordinances()?,
            power: self.power()?,
            water: self.water()?,
            pollution: self.pollution()?,
            services: self.services()?,
            lots: self.lots_state()?,
            traffic: self.traffic()?,
            neighbors: self.neighbors()?,
            terrain: self.terrain()?,
            disasters: self.disasters()?,
            mayor: self.mayor()?,
        })
    }
}

snapshot! {
    /// Every area of the city at one moment (`Game::snapshot`). Compare two with `==` or list the
    /// changes with [`Diff::diff`].
    pub struct CitySnapshot {
        pub sim: sim::SimState,
        pub budget: budget::BudgetState,
        pub ordinances: ordinances::OrdinanceState,
        pub power: power::PowerState,
        pub water: water::WaterState,
        pub pollution: pollution::PollutionState,
        pub services: services::ServicesState,
        pub lots: lots::LotsState,
        pub traffic: traffic::TrafficState,
        pub neighbors: neighbors::NeighborsState,
        pub terrain: terrain::TerrainState,
        pub disasters: disasters::DisasterState,
        pub mayor: mayor::MayorState,
    }
}

impl crate::Game {
    /// The typed reads of the open city.
    pub fn city(&self) -> City {
        City
    }

    /// Every area's snapshot of the open city.
    pub fn snapshot(&self) -> R<CitySnapshot> {
        City.snapshot()
    }

    /// The only setters of the e2e tests: preconditions a test cannot (yet) reach through the UI.
    pub fn setup(&self) -> setup::Setup<'_> {
        setup::Setup { g: self }
    }
}
