//! Shifting world-positioned objects, used when a city tile is transplanted into a larger city.

/// Side of one city cell, in metres.
pub const CELL_METERS: f32 = 16.0;

/// Converts a shift in whole cells to metres, as `(dx_metres, dz_metres)`.
pub fn cells_to_meters(dx: i32, dz: i32) -> (f32, f32) {
    // Cell offsets stay far below 2^24, so the conversion to `f32` is exact.
    (dx as f32 * CELL_METERS, dz as f32 * CELL_METERS)
}

/// Shifts a deserialized world object by `(dx_cells, dz_cells)` (where 1 cell = 16.0 metres)
/// when transplanting a city tile into a 512x512 giant city.
///
/// The shift only rewrites the object's own data. It does not touch any manager or renderer, so it
/// is meant for objects that have been read from a save and not yet inserted into a city. Cached
/// state derived from the position (such as the occupant manager's cell box) is reset so that
/// insertion computes it again.
pub trait WorldTranslate {
    fn translate_world(&self, dx_cells: i32, dz_cells: i32);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_is_sixteen_metres() {
        assert_eq!(CELL_METERS, 16.0);
    }

    #[test]
    fn cells_convert_to_metres() {
        assert_eq!(cells_to_meters(0, 0), (0.0, 0.0));
        assert_eq!(cells_to_meters(1, -1), (16.0, -16.0));
        assert_eq!(cells_to_meters(64, 128), (1024.0, 2048.0));
        assert_eq!(cells_to_meters(-448, 448), (-7168.0, 7168.0));
    }
}
