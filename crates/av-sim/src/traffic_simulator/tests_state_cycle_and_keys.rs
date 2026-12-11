use super::*;

/// The state cycle 0 → 16 → 17 → 18 → 15 → 2 → 4 → 5 → 11 → 3 → 7 → 6 → 10 → 12 → 13 → 19 → 8 → 0 visits every state that has work to do.
#[test]
fn r_o0_11h_next_state_cycle() {
    let mut s = 0usize;
    let mut seen = vec![];
    loop {
        s = K_NEXT_STATE[s] as usize;
        seen.push(s);
        if s == 0 {
            break;
        }
    }
    assert_eq!(seen, vec![16, 17, 18, 15, 2, 4, 5, 11, 3, 7, 6, 10, 12, 13, 19, 8, 0]);
}

/// Packs the edge density key as `(u8)rev << 24 | tipo << 16 & 0xff0000 | x << 8 | z`: `rev` goes in the top byte, the type in bits 16–23, `x` in bits 8–15, and `z` in the low byte.
#[test]
fn r_o0_11h_edge_density_key() {
    assert_eq!(edge_density_key(0x12, 0x34, 0x1_05, true), 0x0105_1234);
    assert_eq!(edge_density_key(0xff, 0, 8, false), 0x0008_ff00);
}

/// Masking the rule constant 4512412917105153 with 115 gives, for destination networks 2 through 8, the bits 1, 2, none, none, 4, 8, and 0x10.
#[test]
fn r_o0_11h_transit_switch_dest_bits() {
    let bits: Vec<u8> = (2u16..=8)
        .map(|d| {
            let v = (d.trunc::<u8>()).wrapping_add(254);
            if (TRANSIT_SWITCH_DEST_MASK >> v) & 1 != 0 {
                (TRANSIT_SWITCH_DEST_BITS >> (u64::from(v) * 8)).trunc::<u8>()
            } else {
                0
            }
        })
        .collect();
    assert_eq!(bits, vec![1, 2, 0, 0, 4, 8, 0x10]);
}
