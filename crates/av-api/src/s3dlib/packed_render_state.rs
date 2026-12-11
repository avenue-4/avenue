//! The render state of a draw, packed into two words: the state bits, and a mask of which fields are set (a cleared field means keep the current one). Occupies 8 bytes.

/// `PackedRenderStateBits`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct PackedRenderStateBits {
    /// The packed state.
    pub state: u32,
    /// Which bits of `state` count: all ones, minus every field passed as -1.
    pub mask: u32,
}

impl PackedRenderStateBits {
    /// Packs the render state into the two words, one field at a time:
    /// `PackRenderState(bool, bool, bool, bool, bool, int, bool, int, int, int, int, float, int, int)`
    /// Bits: 0 `b0`, 1 `b1`, 2 `b2`, 3 `b3`, 4 `b4`, 5 and 28 from `i5` (0 clears both, 1 or negative sets bit 5, 2 and up sets both), 6 `b6`, 7..9 `a7`, 13..16 `a8`, 17..20 `a9`, 10..12 `a10`, 21..24 the float `f` times 15 rounded by the `+ 12582912.0f` trick (the low 4 bits of the sum), 25..27 `a12`, 29..31 `a13`. An int field of -1, or `f == -1.0f`, clears its bits in the mask instead. NaN is not treated as -1 and is packed normally. Bit 0 comes from the bool's byte, and bit 1 is added on top of it (`+2`).
    #[allow(clippy::too_many_arguments)]
    pub fn pack_render_state(
        &mut self,
        b0: bool,
        b1: bool,
        b2: bool,
        b3: bool,
        b4: bool,
        i5: i32,
        b6: bool,
        a7: i32,
        a8: i32,
        a9: i32,
        a10: i32,
        f: f32,
        a12: i32,
        a13: i32,
    ) -> &mut Self {
        self.mask = 0xFFFF_FFFF;
        let base = u32::from(b0);
        let after_b1 = if b1 { base.wrapping_add(2) } else { base };
        let after_b2 = if b2 { after_b1 | 4 } else { after_b1 };
        let after_b3 = if b3 { after_b2 | 8 } else { after_b2 };
        let after_b4 = if b4 { after_b3 | 0x10 } else { after_b3 & 0xFFFF_FFEF };
        self.state = after_b4;
        let after_i5 = if i5 <= 1 {
            (if i5 == 0 { after_b4 & 0xEFFF_FFDF } else { after_b4 | 0x20 }) & 0xEFFF_FFFF
        } else {
            after_b4 | 0x1000_0020
        };
        let after_b6 = if b6 { after_i5 | 0x40 } else { after_i5 & 0xFFFF_FFBF };
        self.state = after_b6;
        if a7 == -1 {
            self.mask = 0xFFFF_FC7F;
        } else {
            self.state = (after_b6 & 0xFFFF_FC7F) | ((a7.cast_unsigned() & 7) << 7);
        }
        if a8 == -1 {
            self.mask &= 0xFFFE_1FFF;
        } else {
            self.state = (self.state & 0xFFFE_1FFF) | ((a8.cast_unsigned() & 0xF) << 13);
        }
        if a9 == -1 {
            self.mask &= 0xFFE1_FFFF;
        } else {
            self.state = (self.state & 0xFFE1_FFFF) | ((a9.cast_unsigned() & 0xF) << 17);
        }
        if a10 == -1 {
            self.mask &= 0xFFFF_E3FF;
        } else {
            self.state = (self.state & 0xFFFF_E3FF) | ((a10.cast_unsigned() & 7) << 10);
        }
        if f == -1.0 {
            self.mask &= 0xFE1F_FFFF;
        } else {
            let bits = (f * 15.0f32 + 12_582_912.0f32).to_bits();
            self.state = (self.state & 0xFE1F_FFFF) | ((bits & 0xF) << 21);
        }
        if a12 == -1 {
            self.mask &= 0xF1FF_FFFF;
        } else {
            self.state = (self.state & 0xF1FF_FFFF) | ((a12.cast_unsigned() & 7) << 25);
        }
        if a13 != -1 {
            self.state = (self.state & 0x1FFF_FFFF) | (a13.cast_unsigned()).wrapping_shl(29);
            return self;
        }
        self.mask &= 0x1FFF_FFFF;
        self
    }
}
