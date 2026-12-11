//! The cells whose occupants' models the loader already built for one zoom and rotation.
//! A pan restarts the load around the new focus; the cells the view still shares with the previous
//! one need nothing, so the loader skips them instead of querying their occupants again.

/// Cells per row of the bit set; cells outside `0..STRIDE` on either axis are never recorded.
const STRIDE: i32 = 1024;

/// A set of city cells built for one `(zoom, rotation)`.
#[derive(Debug, Default)]
pub struct PortBuiltCells {
    key: Option<(i32, u32)>,
    words: Vec<u64>,
}

impl PortBuiltCells {
    /// Points the set at `(zoom, rotation)`: another zoom or rotation starts it empty.
    pub fn retarget(&mut self, zoom: i32, rotation: u32) {
        if self.key != Some((zoom, rotation)) {
            self.key = Some((zoom, rotation));
            self.words.clear();
        }
    }

    /// Forgets every cell (the models they hold may have been unloaded).
    pub fn clear(&mut self) {
        self.words.clear();
    }

    /// Whether the set is for `(zoom, rotation)`.
    pub fn is_for(&self, zoom: i32, rotation: u32) -> bool {
        self.key == Some((zoom, rotation))
    }

    fn index(x: i32, z: i32) -> Option<usize> {
        ((0..STRIDE).contains(&x) && (0..STRIDE).contains(&z)).then(|| (z * STRIDE + x) as usize)
    }

    /// Records cell `(x, z)` as built.
    pub fn insert(&mut self, x: i32, z: i32) {
        let Some(i) = Self::index(x, z) else { return };
        let w = i / 64;
        if self.words.len() <= w {
            self.words.resize(w + 1, 0);
        }
        self.words[w] |= 1 << (i % 64);
    }

    /// Whether cell `(x, z)` was built.
    pub fn contains(&self, x: i32, z: i32) -> bool {
        Self::index(x, z).is_some_and(|i| self.words.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 != 0))
    }

    /// Whether every cell of the rectangle `x1..=x2` by `z1..=z2` was built (an empty rectangle
    /// counts as built).
    pub fn covers(&self, x1: i32, z1: i32, x2: i32, z2: i32) -> bool {
        (z1..=z2).all(|z| (x1..=x2).all(|x| self.contains(x, z)))
    }

    /// How many cells are recorded.
    pub fn len(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }

    /// Whether no cell is recorded.
    pub fn is_empty(&self) -> bool {
        self.words.iter().all(|&w| w == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_zoom_or_rotation_starts_empty_and_the_same_one_keeps_its_cells() {
        let mut s = PortBuiltCells::default();
        s.retarget(2, 0);
        s.insert(5, 7);
        assert!(s.contains(5, 7) && !s.contains(7, 5));
        s.retarget(2, 0);
        assert!(s.contains(5, 7), "same zoom and rotation");
        s.retarget(3, 0);
        assert!(s.is_empty() && s.is_for(3, 0));
        s.insert(1, 1);
        s.retarget(3, 1);
        assert!(!s.contains(1, 1), "another rotation");
    }

    #[test]
    fn covers_needs_every_cell_and_ignores_cells_off_the_set() {
        let mut s = PortBuiltCells::default();
        s.retarget(0, 0);
        for z in 10..=12 {
            for x in 20..=23 {
                s.insert(x, z);
            }
        }
        assert_eq!(s.len(), 12);
        assert!(s.covers(20, 10, 23, 12));
        assert!(!s.covers(20, 10, 24, 12), "one cell missing");
        s.insert(-1, 5);
        s.insert(5000, 5);
        assert_eq!(s.len(), 12, "out of range cells are never recorded");
        assert!(!s.contains(-1, 5));
    }
}
