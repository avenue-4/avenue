//! The base texture of an empty landfill cell in a giant city (wider than 256 cells).
use super::*;

/// Behaviour: an empty landfill cell at (400, 450) of a 512 cell city, or (1000, 1020) of a 1024 cell city, gets its
/// texture on exactly that cell. Why: the cell was stored in a byte, so the landfill's ground texture of a giant city
/// was drawn 256 cells away from the landfill.
#[test]
fn empty_landfill_texture_lies_on_the_giant_cell() {
    assert_eq!(empty_cell_texture_spec(400, 450, 0x80).cell(), (400, 450));
    assert_eq!(empty_cell_texture_spec(60, 450, 0x80).cell(), (60, 450));
    assert_eq!(empty_cell_texture_spec(1000, 1020, 0x80).cell(), (1000, 1020));
}

/// Behaviour: in a 256 cell city the texture is the original's: cell bytes with zero high bytes, texture 0x1005,
/// white with the zone display alpha. Why: standard cities stay bit-identical.
#[test]
fn empty_landfill_texture_of_a_standard_city_is_unchanged() {
    let s = empty_cell_texture_spec(255, 3, 0x80);
    assert_eq!((s.flag_44, s.flag_45, s.cell_hi), (255, 3, [0, 0]));
    assert_eq!((s.texture_id, s.field_48, s.field_4c), (0x1005, [0xff, 0xff, 0xff, 0x80], [1, 0]));
}
