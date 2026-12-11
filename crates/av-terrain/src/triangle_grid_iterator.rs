//! Iterator over the triangle grid; occupies 8 bytes.

/// TriangleGridIterator (8 B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TriangleGridIterator {
    /// The index, stored as a single byte.
    pub index: u8,
    /// Unlike the original game, the constructor sets this to 0 instead of leaving it
    /// uninitialized.
    pub init_value_4: i32,
}

impl Default for TriangleGridIterator {
    fn default() -> Self {
        Self::new()
    }
}

impl TriangleGridIterator {
    /// Constructs the iterator with its first field set to 1.
    pub fn new() -> Self {
        Self { index: 1, init_value_4: 0 }
    }

    pub fn init(&mut self, a: i32) -> bool {
        self.init_value_4 = a;
        self.index = 1;
        true
    }
}
