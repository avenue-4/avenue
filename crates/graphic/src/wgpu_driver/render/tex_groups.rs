//! Exists only in Avenue: the renderer's cache of texture bind groups, one per distinct (textures, samplers) key.
//!
//! The cache is bounded, but it is never cleared whole for size. Past its limit, a sweep drops only groups that no
//! resident retained scene uses and that no draw asked for in the last [`TEX_GROUP_KEEP_FRAMES`] frames. A resident
//! scene's groups therefore survive every sweep, and its recorded draw bundles stay valid. After a sweep the limit is
//! raised above what stayed, so a city whose resident scenes alone need more groups than the cap is not swept again
//! every frame.

use std::collections::hash_map::Entry;
use std::hash::Hash;

use super::HashMap;

/// The fewest groups kept before a sweep runs.
pub const TEX_GROUP_CAP: usize = 4096;

/// A group asked for by a draw within this many frames survives a sweep, so the groups of the draws a frame repeats
/// (the dynamic view, the UI) are not rebuilt every frame.
pub const TEX_GROUP_KEEP_FRAMES: u64 = 2;

/// The cached groups `V` by key `K`, each with the frame it was last asked for.
pub struct TexGroups<K, V> {
    map: HashMap<K, (V, u64)>,
    frame: u64,
    limit: usize,
}

impl<K, V> Default for TexGroups<K, V> {
    fn default() -> Self {
        Self { map: HashMap::default(), frame: 0, limit: TEX_GROUP_CAP }
    }
}

impl<K: Copy + Eq + Hash, V> TexGroups<K, V> {
    /// How many groups are cached.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Whether no group is cached.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Drops every group (a lost device, new texture copies everywhere); the limit goes back to the cap.
    pub fn clear(&mut self) {
        self.map.clear();
        self.limit = TEX_GROUP_CAP;
    }

    /// The group of `key`, if cached.
    pub fn get(&self, key: &K) -> Option<&V> {
        self.map.get(key).map(|(v, _)| v)
    }

    /// Whether `key` has a group; when it has, the group counts as asked for in this frame.
    pub fn touch(&mut self, key: &K) -> bool {
        let frame = self.frame;
        self.map.get_mut(key).map(|(_, used)| *used = frame).is_some()
    }

    /// Caches `group` for `key`, asked for in this frame.
    pub fn insert(&mut self, key: K, group: V) {
        match self.map.entry(key) {
            Entry::Occupied(mut e) => *e.get_mut() = (group, self.frame),
            Entry::Vacant(e) => {
                e.insert((group, self.frame));
            }
        }
    }

    /// Keeps only the groups whose key passes `keep`.
    pub fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        // order-free: retain by a per-entry predicate; which entries stay does not depend on the visit order.
        self.map.retain(|k, _| keep(k));
    }

    /// One frame went out.
    pub fn next_frame(&mut self) {
        self.frame += 1;
    }

    /// Whether the cache holds more groups than its limit (a sweep is due).
    pub fn over_limit(&self) -> bool {
        self.map.len() > self.limit
    }

    /// Drops the groups no resident scene uses (`resident` false) that were not asked for in the last
    /// [`TEX_GROUP_KEEP_FRAMES`] frames, then raises the limit to half the cap above what stayed (never below the
    /// cap). Answers how many groups were dropped.
    pub fn sweep(&mut self, mut resident: impl FnMut(&K) -> bool) -> usize {
        let before = self.map.len();
        let frame = self.frame;
        // order-free: retain by a per-entry predicate; which entries stay does not depend on the visit order.
        self.map.retain(|k, (_, used)| frame.saturating_sub(*used) <= TEX_GROUP_KEEP_FRAMES || resident(k));
        self.limit = TEX_GROUP_CAP.max(self.map.len() + TEX_GROUP_CAP / 2);
        before - self.map.len()
    }
}

impl<K: Copy + Eq + Hash, V> std::ops::Index<&K> for TexGroups<K, V> {
    type Output = V;

    /// The group of `key`; it must be cached (ensured before the draws that bind it).
    fn index(&self, key: &K) -> &V {
        self.get(key).expect("texture group ensured before its draws")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: a sweep keeps every group of a resident scene and every group asked for in the last frames, drops
    /// the others, and raises the limit above what stayed so the next sweep waits for half a cap of new groups.
    /// Why: the cache used to be cleared whole past 4096 groups, which also dropped the groups every resident scene's
    /// recorded bundles were built from.
    #[test]
    fn a_sweep_keeps_resident_and_recent_groups_and_raises_the_limit() {
        let mut g: TexGroups<u32, u32> = TexGroups::default();
        for k in 0..5000 {
            g.insert(k, k);
        }
        assert!(g.over_limit());
        for _ in 0..=TEX_GROUP_KEEP_FRAMES {
            g.next_frame();
        }
        for k in 4900..5000 {
            assert!(g.touch(&k), "cached");
        }
        assert!(!g.touch(&9999), "never cached");
        let dropped = g.sweep(|&k| k < 3000);
        assert_eq!(dropped, 1900, "neither resident nor recent");
        assert_eq!(g.len(), 3100);
        assert!((0..3000).chain(4900..5000).all(|k| g.get(&k) == Some(&k)));
        assert!(!g.over_limit(), "below the cap");

        // Resident scenes needing more than the cap: nothing of theirs goes, and the limit follows them.
        for k in 10_000..16_000 {
            g.insert(k, k);
        }
        g.next_frame();
        for _ in 0..=TEX_GROUP_KEEP_FRAMES {
            g.next_frame();
        }
        assert!(g.over_limit());
        assert_eq!(g.sweep(|&k| !(3000..10_000).contains(&k)), 100, "only the stale live groups");
        assert_eq!(g.len(), 9000);
        assert!(!g.over_limit(), "the limit is above what stayed");
        let half_cap = u32::try_from(TEX_GROUP_CAP / 2).expect("small");
        for k in 20_000..20_000 + half_cap {
            g.insert(k, k);
        }
        assert!(!g.over_limit(), "half a cap of new groups fits before the next sweep");
        g.insert(99_999, 0);
        assert!(g.over_limit());
        g.clear();
        assert!(g.is_empty() && !g.over_limit());
    }
}
