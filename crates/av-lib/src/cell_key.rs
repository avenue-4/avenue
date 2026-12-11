//! A city cell `(x, z)` packed into one integer key, for sets and maps keyed by cell.
//!
//! The key is `(x << shift) | z`. A city up to 256 cells wide uses shift 8, so its keys are exactly the original's
//! `x << 8 | z` and every ordered set of keys iterates in the same order, which keeps vanilla saves and
//! deterministic runs bit-identical. A wider city uses the fewest bits per axis that hold its cell count (9 up
//! to 512 cells, 10 up to 1024, and so on up to 16 bits, enough for the largest region coordinate, 65 472).

/// The widest city, in cells, that packs with shift 8.
pub const VANILLA_MAX_CELLS: u32 = 256;

/// A packed city cell. Compare and sort by the raw key: it orders by `x`, then by `z`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CellKey(u32);

impl CellKey {
    /// The widest shift: 16 bits per axis, so a key still fits a `u32`.
    pub const MAX_SHIFT: u32 = 16;

    /// The shift of a city `size` cells wide: 8 up to 256 cells, then the bit length of `size - 1` (9 up to 512,
    /// 10 up to 1024, ...), capped at [`Self::MAX_SHIFT`].
    #[must_use]
    pub const fn shift_for(size: u32) -> u32 {
        if size <= VANILLA_MAX_CELLS {
            return 8;
        }
        let bits = 32 - (size - 1).leading_zeros();
        if bits > Self::MAX_SHIFT { Self::MAX_SHIFT } else { bits }
    }

    /// The raw key of cell `(x, z)` in a city `size` cells wide.
    #[must_use]
    pub const fn pack(x: u32, z: u32, size: u32) -> u32 {
        (x << Self::shift_for(size)) | z
    }

    /// The cell `(x, z)` of a raw key in a city `size` cells wide.
    #[must_use]
    pub const fn unpack(key: u32, size: u32) -> (u32, u32) {
        let shift = Self::shift_for(size);
        (key >> shift, key & ((1 << shift) - 1))
    }

    /// The key of cell `(x, z)` in a city `size` cells wide.
    #[must_use]
    pub const fn new(x: u32, z: u32, size: u32) -> CellKey {
        CellKey(Self::pack(x, z, size))
    }

    /// The raw key.
    #[must_use]
    pub const fn raw(self) -> u32 {
        self.0
    }

    /// A key from its raw value.
    #[must_use]
    pub const fn from_raw(key: u32) -> CellKey {
        CellKey(key)
    }

    /// The cell `(x, z)` of this key in a city `size` cells wide.
    #[must_use]
    pub const fn cell(self, size: u32) -> (u32, u32) {
        Self::unpack(self.0, size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Behaviour: up to 256 cells the key is `x << 8 | z`, the original's packing. Why: vanilla saves and the
    /// iteration order of every set of keys must stay as they are.
    #[test]
    fn at_256_the_key_is_the_vanilla_packing() {
        for size in [64, 128, 256] {
            for (x, z) in [(0, 0), (1, 0), (0, 1), (17, 200), (255, 255)] {
                assert_eq!(CellKey::pack(x, z, size), (x << 8) | z);
                assert_eq!(CellKey::new(x, z, size).raw(), (x << 8) | z);
                assert_eq!(CellKey::unpack((x << 8) | z, size), (x, z));
            }
        }
        assert_eq!(CellKey::shift_for(256), 8);
    }

    /// Behaviour: a 512-cell city packs with shift 9 and every cell round-trips. Why: shift 8 would alias cell
    /// (300, 300) with another cell.
    #[test]
    fn at_512_cells_round_trip() {
        assert_eq!(CellKey::shift_for(257), 9);
        assert_eq!(CellKey::shift_for(512), 9);
        let key = CellKey::new(300, 300, 512);
        assert_eq!(key.raw(), (300 << 9) | 300);
        assert_eq!(key.cell(512), (300, 300));
        for x in (0..512).step_by(37).chain([511]) {
            for z in (0..512).step_by(41).chain([511]) {
                assert_eq!(CellKey::new(x, z, 512).cell(512), (x, z));
            }
        }
    }

    /// Behaviour: cells that alias under shift 8 stay distinct above 256 cells.
    #[test]
    fn big_cities_do_not_alias() {
        assert_eq!(CellKey::pack(1, 0, 256), CellKey::pack(0, 256, 256), "the vanilla packing overlaps");
        assert_ne!(CellKey::pack(1, 0, 512), CellKey::pack(0, 256, 512));
        assert_ne!(CellKey::new(256, 0, 512), CellKey::new(0, 0, 512));
    }

    /// Behaviour: a set of keys iterates by `x`, then `z`, at both widths.
    #[test]
    fn keys_order_by_x_then_z() {
        for size in [256, 512] {
            let cells = [(5, 9), (5, 2), (3, 200), (0, 255), (4, 0)];
            let set: BTreeSet<CellKey> = cells.iter().map(|&(x, z)| CellKey::new(x, z, size)).collect();
            let order: Vec<_> = set.iter().map(|k| k.cell(size)).collect();
            assert_eq!(order, [(0, 255), (3, 200), (4, 0), (5, 2), (5, 9)]);
        }
    }

    /// Behaviour: the shift grows with the city and keys never collide for cities beyond 512 cells. Why: a
    /// 768x768 or 1024x1024 giant city would otherwise alias cells.
    #[test]
    fn giant_cities_never_collide() {
        assert_eq!(CellKey::shift_for(513), 10);
        assert_eq!(CellKey::shift_for(1024), 10);
        assert_eq!(CellKey::shift_for(1025), 11);
        assert_eq!(CellKey::shift_for(65_472), 16);
        assert_eq!(CellKey::shift_for(u32::MAX), 16);
        let mut seen = std::collections::HashSet::new();
        for x in 0..=1024 {
            for z in 0..=1024 {
                assert!(seen.insert(CellKey::pack(x, z, 1025)), "collision at ({x}, {z})");
            }
        }
    }

    /// Behaviour: the largest coordinates pack and unpack at every shift.
    #[test]
    fn largest_coordinates_round_trip() {
        let size = 65_472;
        let key = CellKey::new(65_471, 65_471, size);
        assert_eq!(key.cell(size), (65_471, 65_471));
        assert_ne!(key, CellKey::new(65_471, 65_470, size));
        assert_ne!(key, CellKey::new(65_470, 65_471, size));
        for size in [768, 1024, 1025, 4096, 65_472] {
            for (x, z) in [(0, 0), (size - 1, size - 1), (size - 1, 0), (0, size - 1), (513, 700)] {
                assert_eq!(CellKey::new(x, z, size).cell(size), (x, z));
            }
        }
    }
}
