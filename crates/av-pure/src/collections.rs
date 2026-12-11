//! Hash containers with a fixed hasher.
//! `std::collections::HashMap` seeds its hasher per process, so growth and iteration order change from run to run.
//! These aliases hash with SipHash-1-3 under zero keys (`DefaultHasher::new()`), so every run behaves the same.
//! Build them with `default()`, `with_capacity_and_hasher(n, Default::default())` or `collect()`.

use std::hash::{BuildHasherDefault, DefaultHasher};

/// The fixed-key hasher builder of [`HashMap`] and [`HashSet`].
pub type FixedState = BuildHasherDefault<DefaultHasher>;

/// `std::collections::HashMap` with [`FixedState`].
pub type HashMap<K, V> = std::collections::HashMap<K, V, FixedState>;

/// `std::collections::HashSet` with [`FixedState`].
pub type HashSet<T> = std::collections::HashSet<T, FixedState>;
