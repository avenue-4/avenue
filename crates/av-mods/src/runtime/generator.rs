//! The random generator each mod owns. It is never the game's, and its state is saved with the city so a reload
//! continues the same sequence.

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Generator {
    state: [u32; 2],
}

impl Generator {
    /// The generator of a mod whose record key is `key`.
    pub fn seeded(key: u32) -> Generator {
        Generator { state: [key | 1, 0x9e37_79b9] }
    }

    pub fn from_state(state: [u32; 2]) -> Generator {
        Generator { state }
    }

    pub fn state(&self) -> [u32; 2] {
        self.state
    }

    pub fn draw(&mut self) -> u32 {
        let [s0, mut s1] = self.state;
        let result = s0.wrapping_mul(0x9e37_79bb);
        s1 ^= s0;
        let next0 = s0.rotate_left(26) ^ s1 ^ (s1 << 9);
        self.state = [next0, s1.rotate_left(13)];
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_is_forced_odd_and_paired_with_the_fixed_word() {
        assert_eq!(Generator::seeded(4).state(), [5, 0x9e37_79b9]);
    }

    #[test]
    fn the_first_draw_is_the_old_first_word_times_the_multiplier() {
        let mut generator = Generator::from_state([1, 0]);
        assert_eq!(generator.draw(), 0x9e37_79bb);
        assert_eq!(generator.state(), [0x0400_0201, 0x2000]);
    }
}
