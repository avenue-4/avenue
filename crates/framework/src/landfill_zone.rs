//! Bit grid of `bool` cells, the only element type it is used with. It stores `size_x` columns, each holding `size_z` bits packed into `ceil(size_z / 32)` 32-bit words, with one allocation per column.
//! Callers pass `xmax + 1 - xmin` as the first argument and `zmax + 1 - zmin` as the second.
//! Assignment keeps the bits past `size_z` in each column's last word at zero.

use crate::cast::*;
/// `BoolCellMap<bool>` (sizeof 0x20).
#[derive(Debug, PartialEq, Eq)]
pub struct BoolCellMap {
    /// The number of columns (the first argument of the constructor).
    pub size_x: u32,
    /// Bits per column (the second argument of the constructor).
    pub size_z: u32,
    /// 32-bit words per column, `ceil(size_z / 32)`.
    pub words: u32,
    /// The columns; bit `z` of column `x` is `cells[x][z >> 5] >> (z & 31) & 1`.
    pub cells: Vec<Vec<u32>>,
}

impl BoolCellMap {
    /// Creates a grid of `size_x` columns, each holding `size_z` bits. Each column uses `size_z / 32` rounded up words. Every word, including the unused tail of the last word, is set to all ones when `value` is true and to all zeros otherwise.
    pub fn new(size_x: u32, size_z: u32, value: bool) -> Self {
        let words = (size_z >> 5) + u32::from(size_z & 0x1f != 0);
        let fill = if value { 0xffff_ffff } else { 0 };
        let cells = (0..size_x).map(|_| vec![fill; words as usize]).collect();
        Self { size_x, size_z, words, cells }
    }

    /// Copies `other` into `self`. The existing columns are freed, the dimensions and word count are copied, and the first `size_z` bits of each column are copied. Aliasing cannot occur because `self` is mutably borrowed. Copying whole words under a mask gives the same result as a bit-by-bit copy, and the tail bits stay at zero.
    pub fn assign(&mut self, other: &Self) {
        self.size_x = other.size_x;
        self.size_z = other.size_z;
        self.words = other.words;
        let size_z = other.size_z;
        self.cells = other
            .cells
            .iter()
            .take(other.size_x as usize)
            .map(|src| {
                let mut col = vec![0u32; other.words as usize];
                for (w, dst) in col.iter_mut().enumerate() {
                    let first = (w.trunc::<u32>()) << 5;
                    if first >= size_z {
                        break;
                    }
                    let n = size_z - first;
                    let mask = if n >= 32 { u32::MAX } else { (1u32 << n) - 1 };
                    *dst = src[w] & mask;
                }
                col
            })
            .collect();
    }

    /// Reads a single bit.
    #[inline]
    pub fn get(&self, x: u32, z: u32) -> bool {
        (self.cells[x as usize][(z >> 5) as usize] >> (z & 0x1f)) & 1 != 0
    }

    /// Writes a single bit by setting or clearing it. Only the low 5 bits of the index select the bit within the word.
    #[inline]
    pub fn set(&mut self, x: u32, z: u32, value: bool) {
        let word = &mut self.cells[x as usize][(z >> 5) as usize];
        let bit = 1u32 << (z & 0x1f);
        if value {
            *word |= bit;
        } else {
            *word &= !bit;
        }
    }
}

impl Drop for BoolCellMap {
    /// Frees each column and then the column vector. The `Vec` drops do this automatically. A null column or vector cannot occur, since every column is allocated in `new`.
    /// Releasing the grid is the drop of the owning `Box`, so nothing extra is needed here.
    fn drop(&mut self) {}
}

#[cfg(test)]
mod tests;
