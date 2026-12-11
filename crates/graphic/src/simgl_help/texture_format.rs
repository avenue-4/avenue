//! Texture format bit-count lookup.

/// The four counts written by `find_bit_counts`, in its parameter order.
/// For the 5-6-5 formats it reports (5, 5, 6, 0), so the third count is green's; the fourth is alpha (the internal texture format is chosen from it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BitCounts {
    pub c0: u32,
    pub c1: u32,
    pub c2: u32,
    pub alpha: u32,
}

impl BitCounts {
    const fn new(c0: u32, c1: u32, c2: u32, alpha: u32) -> Self {
        Self { c0, c1, c2, alpha }
    }
}

/// `find_bit_counts(format, data_type)`: returns `None` where the lookup fails, and any outputs are then left untouched.
pub fn find_bit_counts(format: u32, data_type: u32) -> Option<BitCounts> {
    match data_type {
        0 | 1 => match format {
            0 | 2 => Some(BitCounts::new(8, 8, 8, 0)),
            1 | 3 => Some(BitCounts::new(8, 8, 8, 8)),
            7 => Some(BitCounts::new(5, 5, 6, 0)),
            8 => Some(BitCounts::new(5, 5, 5, 1)),
            9 | 10 => Some(BitCounts::new(5, 5, 6, 4)),
            _ => None,
        },
        14 if format | 2 == 2 => Some(BitCounts::new(5, 5, 6, 0)),
        10 if format | 2 == 3 => Some(BitCounts::new(5, 5, 5, 1)),
        13 if format | 2 == 3 => Some(BitCounts::new(4, 4, 4, 4)),
        _ => None,
    }
}
