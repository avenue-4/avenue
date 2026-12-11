//! The adaptive split picks the diagonal with the smaller altitude difference, the same way for slopes facing any of the four directions. The deterministic mode and cells flagged in `PINNED_FLAGS` keep the fixed (0,0)-(1,1) split, and a free cell is flipped only when the drawn surface stays at or below that fixed split, which `GetAltitude` and every network, lot and foundation mesh laid on the terrain follow.

use super::{CellDiagonal, PINNED_FLAGS, adaptive_flip_with, anti_stays_below_main, choose_cell_diagonal};
use framework::cast::*;

/// (h00, h10, h01, h11) turned 90 degrees around the cell centre: corner 00 -> 10 -> 11 -> 01 -> 00.
fn rotate([h00, h10, h01, h11]: [f32; 4]) -> [f32; 4] {
    [h01, h00, h11, h10]
}

fn choose(h: [f32; 4]) -> CellDiagonal {
    choose_cell_diagonal(h[0], h[1], h[2], h[3])
}

fn flips(flags: u16, h: [f32; 4]) -> bool {
    adaptive_flip_with(flags, || h)
}

/// The corners each diagonal joins, by index into [h00, h10, h01, h11].
fn ends(d: CellDiagonal) -> [usize; 2] {
    match d {
        CellDiagonal::Main => [0, 3],
        CellDiagonal::Anti => [1, 2],
    }
}

/// The height of the cell's surface at (fx, fz) in [0, 1]^2 when split along `d`. `Main` is what `GetAltitude` returns with the flip bits clear: triangle (00, 10, 11) when fz < fx, (00, 01, 11) otherwise.
fn surface(d: CellDiagonal, [h00, h10, h01, h11]: [f32; 4], fx: f32, fz: f32) -> f32 {
    match d {
        CellDiagonal::Main if fz < fx => h00 + fx * (h10 - h00) + fz * (h11 - h10),
        CellDiagonal::Main => h00 + fz * (h01 - h00) + fx * (h11 - h01),
        CellDiagonal::Anti if fx + fz <= 1.0 => h00 + fx * (h10 - h00) + fz * (h01 - h00),
        CellDiagonal::Anti => h11 + (1.0 - fx) * (h01 - h11) + (1.0 - fz) * (h10 - h11),
    }
}

/// A spread of cells: flat, planar, peaks, dips, ridges, saddles and steep mixes.
fn sample_cells() -> Vec<[f32; 4]> {
    let levels = [-60.0f32, -7.5, 0.0, 3.0, 12.0, 40.0, 250.0];
    let mut out = Vec::new();
    for &a in &levels {
        for &b in &levels {
            for &c in &levels {
                for &d in &levels {
                    out.push([a, b, c, d]);
                }
            }
        }
    }
    out
}

#[test]
fn flat_and_axis_slopes_keep_the_original_split() {
    // Ties keep the original: flat cells and planar slopes along x or z, which both splits draw
    // the same, never change.
    assert_eq!(choose([0.0; 4]), CellDiagonal::Main);
    assert_eq!(choose([0.0, 30.0, 0.0, 30.0]), CellDiagonal::Main, "slope up in x");
    assert_eq!(choose([30.0, 0.0, 30.0, 0.0]), CellDiagonal::Main, "slope down in x");
    assert_eq!(choose([0.0, 0.0, 30.0, 30.0]), CellDiagonal::Main, "slope up in z");
    assert_eq!(choose([30.0, 30.0, 0.0, 0.0]), CellDiagonal::Main, "slope down in z");
}

#[test]
fn a_raised_or_lowered_corner_is_never_on_the_split_in_any_direction() {
    // NW/NE/SW/SE: one corner 40 m off the other three. The minimum-delta choice keeps that corner
    // alone in its triangle (a clean crease between its two neighbours), whichever corner it is;
    // the fixed split draws two of the four cases as a saw-tooth.
    for corner in 0..4 {
        for off in [40.0f32, -40.0] {
            let mut h = [10.0f32; 4];
            h[corner] += off;
            let d = choose(h);
            assert!(!ends(d).contains(&corner), "corner {corner} off by {off}: {d:?}");
        }
    }
    assert_eq!(choose([50.0, 10.0, 10.0, 10.0]), CellDiagonal::Anti, "raised (0,0)");
    assert_eq!(choose([10.0, 50.0, 10.0, 10.0]), CellDiagonal::Main, "raised (1,0)");
    assert_eq!(choose([10.0, 10.0, 50.0, 10.0]), CellDiagonal::Main, "raised (0,1)");
    assert_eq!(choose([10.0, 10.0, 10.0, 50.0]), CellDiagonal::Anti, "raised (1,1)");
}

#[test]
fn turning_the_cell_turns_the_split() {
    // Symmetry in all four directions: a cell turned by 90 degrees picks the other diagonal (the
    // diagonals swap under the turn), unless the two differences tie.
    let cases: [[f32; 4]; 4] =
        [[0.0, 12.0, 3.0, 40.0], [7.5, 0.0, 22.0, 1.0], [100.0, 60.0, 80.0, 0.0], [5.0, 6.0, 9.0, 1.0]];
    for h in cases {
        let mut cur = h;
        let mut d = choose(cur);
        for _ in 0..4 {
            let next = rotate(cur);
            let dn = choose(next);
            assert_ne!(d, dn, "{cur:?} -> {next:?}");
            cur = next;
            d = dn;
        }
    }
}

#[test]
fn natural_peaks_and_ridges_split_smoothly_in_every_direction() {
    // A free natural cell (no flag, or only the natural/transient bits 0x1, 0x2, 0x4 shore cliff,
    // 0x8 cliff vertex, 0x10 mark, 0x400 volcanic ash) with a raised corner, turned to face all
    // four directions: the drawn split always leaves the peak alone, so the hill looks the same
    // from every side.
    for benign in [0u16, 0x1, 0x2, 0x4, 0x8, 0x10, 0x400, 0x41f] {
        assert_eq!(benign & PINNED_FLAGS, 0, "{benign:#x} is natural");
        let mut h = [50.0f32, 10.0, 10.0, 10.0];
        for _ in 0..4 {
            let drawn = if flips(benign, h) { CellDiagonal::Anti } else { CellDiagonal::Main };
            let peak = (0..4).max_by(|&a, &b| h[a].total_cmp(&h[b])).unwrap();
            assert!(!ends(drawn).contains(&peak), "flags {benign:#x}, {h:?}: {drawn:?}");
            assert_eq!(drawn, choose(h), "flags {benign:#x}, {h:?}: the minimum-delta diagonal");
            h = rotate(h);
        }
    }
    // A valley floor running (1,0)-(0,1) below two unequal banks keeps its floor line on the anti
    // split (the fixed split would cut across it).
    assert!(flips(0, [30.0, 0.0, 0.0, 5.0]), "valley along the anti diagonal");
    // A ridge running (1,0)-(0,1) would rise above the fixed split: kept on it.
    assert!(!flips(0, [0.0, 30.0, 30.0, 5.0]), "ridge along the anti diagonal");
}

#[test]
fn the_flipped_surface_never_rises_above_the_fixed_split() {
    // Roads, rails, bridge ends, lot foundations, lot base textures and props are laid at
    // `GetAltitude` (fixed split) and a surface road sets no terrain flag. Whatever cell the rule
    // flips, the drawn terrain stays at or below that surface at every point, so it can never
    // poke through the asphalt or a yard, occupied or not.
    let mut flipped = 0;
    for h in sample_cells() {
        if !flips(0, h) {
            continue;
        }
        flipped += 1;
        for i in 0..=16 {
            for j in 0..=16 {
                let (fx, fz) = (i.to_f32_lossy() / 16.0, j.to_f32_lossy() / 16.0);
                let drawn = surface(CellDiagonal::Anti, h, fx, fz);
                let laid = surface(CellDiagonal::Main, h, fx, fz);
                let eps = 1e-4 * (1.0 + laid.abs());
                assert!(drawn <= laid + eps, "{h:?} at ({fx}, {fz}): terrain {drawn} above the road {laid}");
            }
        }
    }
    assert!(flipped > 100, "the rule still flips plenty of cells ({flipped})");
}

#[test]
fn dips_keep_the_fixed_split_because_the_flip_would_rise_above_it() {
    // A lowered (0,0) or (1,1) corner: the minimum-delta diagonal is Anti, but its centre
    // (h10 + h01) / 2 is above the fixed split's (h00 + h11) / 2, i.e. above a road laid there.
    for h in [[-30.0f32, 10.0, 10.0, 10.0], [10.0, 10.0, 10.0, -30.0]] {
        assert_eq!(choose(h), CellDiagonal::Anti);
        assert!(!anti_stays_below_main(h[0], h[1], h[2], h[3]));
        assert!(!flips(0, h), "{h:?}: kept on the main split");
        let centre_anti = surface(CellDiagonal::Anti, h, 0.5, 0.5);
        let centre_main = surface(CellDiagonal::Main, h, 0.5, 0.5);
        assert!(centre_anti > centre_main, "{h:?}: the flip would have poked through");
    }
    // Equal centres (a planar slope along the cell's diagonal): both splits draw the same plane, so
    // the flip is harmless and allowed.
    assert!(anti_stays_below_main(0.0, 10.0, 10.0, 20.0));
    assert!(flips(0, [0.0, 10.0, 10.0, 20.0]));
}

#[test]
fn pinned_cells_keep_the_fixed_split() {
    let peak = || [50.0, 10.0, 10.0, 10.0];
    assert!(adaptive_flip_with(0, peak), "free cell: flipped");
    // Every flag the game marks a road, network, lot, foundation, cliff or locked cell with turns
    // the rule off for the cell: 0x20/0x40 hidden triangles (networks, lots, foundations), 0x200
    // lot base texture, 0x800 cliff flip, 0x1000/0x2000 flips, 0x4000 locked altitude.
    for bit in [0x20u16, 0x40, 0x200, 0x800, 0x1000, 0x2000, 0x4000] {
        assert_eq!(bit & PINNED_FLAGS, bit);
        assert!(!adaptive_flip_with(bit, || unreachable!("heights read for a pinned cell")));
        assert!(!adaptive_flip_with(bit | 0x8, || unreachable!("heights read for a pinned cell")));
    }
    // Every combination with any pinned bit stays pinned.
    for flags in 0..=u16::MAX {
        if flags & PINNED_FLAGS != 0 {
            assert!(!adaptive_flip_with(flags, peak), "{flags:#x}");
        }
    }
    // The natural bits alone do not pin (0x8 cliff vertex next to a peak).
    assert!(adaptive_flip_with(0x8, peak));
}

#[test]
fn a_road_or_lot_flag_on_a_flipped_cell_brings_back_the_fixed_split() {
    // The rule is read from the cell's current flags each time the cell is split, by `set_triangle_indices_for_cell`, which the flag setters call right after writing the flag, and each time an overlay queries whether triangulation is flipped. So the flag alone turns the flip off, with nothing cached.
    let h = [50.0f32, 10.0, 10.0, 10.0];
    let mut flags = 0u16;
    assert!(flips(flags, h), "natural peak: flipped");
    for (what, cell_flags) in [("hide both (lot)", 3u32), ("lot base texture", 4), ("network flip", 8)] {
        // Packs the cell flags into the vertex flags: bits 0-1 go to bits 5-6, bit 2 goes to bit 9, and bit 3 goes to bit 13.
        let packed = ((cell_flags << 5) & 0x60 | (cell_flags & 4) << 7 | (cell_flags & 8) << 10).trunc::<u16>();
        flags |= packed;
        assert!(!flips(flags, h), "{what}: back to the fixed split");
        flags &= !packed;
        assert!(flips(flags, h), "{what} removed: flipped again");
    }
}
