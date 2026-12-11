//! Hash containers with a fixed hasher, for the port's internal tables.
//! `std::collections::HashMap` seeds its `SipHash` keys per process (`RandomState`). Slot placement, the points where a table with removed entries rehashes or grows (hashbrown's `reserve_rehash` counts tombstones, and which slots become tombstones depends on the hashes), and iteration order all change from run to run. That made allocation sequences differ between runs of the same case: a notification table grew at a different point during city loading, every later object moved to another arena address, and tick buckets hashed by `address >> 3` ticked two occupants in a different order.
//! These aliases keep the std containers and their API with SipHash-1-3 under zero keys (`DefaultHasher::new()`), so every run hashes, grows and iterates the same way. Build them with `default()`, `with_capacity_and_hasher(n, Default::default())` or `from_iter`/`collect()` (`new()` and `with_capacity()` exist only for `RandomState`).
//! Where iteration order must match the game's own, use [`crate::libcxx::UnorderedMap`] instead; these serve internal tables below the game's interfaces.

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

    /// Two builders hash a key the same way (a `RandomState` is seeded per process and per
    /// builder), so two runs of the game fill, grow and iterate a table the same way.
    #[test]
    fn two_builders_hash_alike() {
        let h = |s: &FixedState| s.hash_one(0x02a5_a1e5_u32);
        assert_eq!(h(&FixedState::default()), h(&FixedState::default()));
        let a: HashMap<u32, u32> = (0..64).map(|i| (i * 7919, i)).collect();
        let b: HashMap<u32, u32> = (0..64).map(|i| (i * 7919, i)).collect();
        assert!(a.keys().eq(b.keys()), "the same inserts iterate in the same order");
    }
}
