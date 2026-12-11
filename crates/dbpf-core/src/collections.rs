//! Hash containers with a fixed hasher. `std::collections::HashMap` seeds its hasher per process, so growth and
//! iteration order change from run to run; these aliases hash with SipHash-1-3 under zero keys
//! (`DefaultHasher::new()`), so every run behaves the same and the writer lays a file out identically each time.

use std::hash::{BuildHasherDefault, DefaultHasher};

/// The fixed-key hasher builder of [`HashMap`] and [`HashSet`].
pub type FixedState = BuildHasherDefault<DefaultHasher>;

/// `std::collections::HashMap` with [`FixedState`].
pub type HashMap<K, V> = std::collections::HashMap<K, V, FixedState>;

/// `std::collections::HashSet` with [`FixedState`].
pub type HashSet<T> = std::collections::HashSet<T, FixedState>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::BuildHasher;

    /// Behaviour: two builders hash a key the same way and two tables filled alike iterate alike.
    /// Why: a `RandomState` is seeded per process, which would make the writer's layout differ between runs.
    #[test]
    fn two_builders_hash_alike() {
        let h = |s: &FixedState| s.hash_one(0x02a5_a1e5_u32);
        assert_eq!(h(&FixedState::default()), h(&FixedState::default()));
        let a: HashMap<u32, u32> = (0..64).map(|i| (i * 7919, i)).collect();
        let b: HashMap<u32, u32> = (0..64).map(|i| (i * 7919, i)).collect();
        assert!(a.keys().eq(b.keys()), "the same inserts iterate in the same order");
    }
}
