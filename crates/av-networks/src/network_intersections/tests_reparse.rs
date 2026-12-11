//! A rule whose cell art is read twice, as NAM 50's intersection rules do when two section names give the same rule id.

use super::IntRule;

/// Behaviour: a second cell art read into the same rule does not panic; the footprint keeps the cells of both reads
/// (the lists are never cleared), the tile map is sized by the second art's bounds only, and every footprint cell of
/// the second art gets its key in the map.
/// Why: the game's cell art parser appends to the rule's lists and resets only the bounds, so the first art's cells,
/// shifted again by the second origin, fall outside the second map; its byte writes for them land outside the map's
/// buffer and leave the map's own bytes as the in-range writes made them. The port skips those writes.
#[test]
fn a_second_cell_art_with_another_origin_keeps_the_map_of_the_second() {
    let mut rule = IntRule::default();
    rule.parse_cells_from_ascii_art(&["......", "......", "....+^", "....+<"]);
    rule.parse_cells_from_ascii_art(&["+^", "+<"]);
    assert_eq!(rule.footprint.len(), 4, "the footprint keeps the cells of both reads");
    let b = rule.bounds;
    assert_eq!((b.x1, b.y1, b.x2, b.y2), (-1, -1, -1, 0), "the bounds are the second art's");
    assert_eq!(rule.tile_map_width, 1);
    assert_eq!(rule.tile_map.len(), 2);
    // The second art's cells (-1, -1) and (-1, 0) at map (0, 0) and (0, 1): keys x + (y << 4) + 1 of the map cell.
    assert_eq!(rule.tile_map, vec![1, 17]);
}
