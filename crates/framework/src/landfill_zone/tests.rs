use super::*;
use std::fmt::Write as _;

/// Bit pattern written into the source maps.
fn pattern(x: u32, z: u32) -> bool {
    (x * 7 + z * 3).is_multiple_of(5)
}

fn dump(out: &mut String, tag: &str, m: &BoolCellMap) {
    write!(out, "{tag} x={} z={} w={}", m.size_x, m.size_z, m.words).unwrap();
    for col in &m.cells {
        out.push_str(" |");
        for w in col {
            write!(out, " {w:08x}").unwrap();
        }
    }
    out.push('\n');
}

const SIZES: [(u32, u32); 7] = [(0, 5), (1, 0), (1, 1), (2, 32), (3, 33), (4, 70), (5, 64)];

/// Exercises the constructor and assignment operator across a set of sizes, dumping the results as text.
fn port_output() -> String {
    let mut out = String::new();
    for &(x, z) in &SIZES {
        for v in [false, true] {
            let m = BoolCellMap::new(x, z, v);
            dump(&mut out, &format!("ctor {}", u8::from(v)), &m);
        }
    }
    for &(x, z) in &SIZES {
        // Source with a tail at 1 (built with true) and the pattern in the valid bits.
        let mut src = BoolCellMap::new(x, z, true);
        for i in 0..x {
            for j in 0..z {
                src.set(i, j, pattern(i, j));
            }
        }
        // Destination already with content (columns to free) and an empty destination.
        let mut dst = BoolCellMap::new(3, 40, true);
        dst.assign(&src);
        dump(&mut out, "assign", &dst);
        let mut dst = BoolCellMap::new(0, 0, false);
        dst.assign(&src);
        dump(&mut out, "assign0", &dst);
        assert!((0..x).all(|i| (0..z).all(|j| dst.get(i, j) == pattern(i, j))));
    }
    out
}

/// Covers the cell map constructor (width rounded up to whole 32-bit words; columns filled with zeros or all ones, tail bits included) and assignment (columns rebuilt to match the source's size, valid bits copied, both into an empty destination and into one that already has columns).
#[test]
fn cell_map_ctor_and_assign_match_the_original() {
    let out = port_output();
    let lines: Vec<&str> = out.lines().collect();
    let expected = [
        "ctor 1 x=0 z=5 w=1",
        "ctor 0 x=1 z=1 w=1 | 00000000",
        "ctor 1 x=3 z=33 w=2 | ffffffff ffffffff | ffffffff ffffffff | ffffffff ffffffff",
        "assign x=0 z=5 w=1",
        "assign x=1 z=0 w=0 |",
        "assign x=1 z=1 w=1 | 00000001",
        "assign x=2 z=32 w=1 | 42108421 | 84210842",
        "assign0 x=3 z=33 w=2 | 42108421 00000000 | 84210842 00000000 | 08421084 00000001",
        "assign x=4 z=70 w=3 | 42108421 10842108 00000002 | 84210842 21084210 00000004 | 08421084 42108421 00000008 | 10842108 84210842 00000010",
        "assign0 x=5 z=64 w=2 | 42108421 10842108 | 84210842 21084210 | 08421084 42108421 | 10842108 84210842 | 21084210 08421084",
    ];
    for want in expected {
        assert!(lines.contains(&want), "missing line {want:?} in:\n{out}");
    }
}
