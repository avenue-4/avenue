use crate::globals::SNDSINTBL;
use crate::mem::Mem;

/// Sine over 1024 steps per turn, looked up from the quarter-wave table `SNDSINTBL`.
/// Bits 8..9 of the angle select the quadrant; quadrants 1 and 3 read the table at `256 - (a & 0xff)`.
pub fn isnd_sin(m: &Mem, a: u32) -> i32 {
    let i = a & 0xff;
    let t = |k: u32| i32::from(m.r16(SNDSINTBL + 2 * u64::from(k)));
    match (a >> 8) & 3 {
        0 => t(i),
        1 => t(256 - i),
        2 => -t(i),
        _ => -t(256 - i),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quadrants() {
        let s = crate::Snd::new();
        let tb = crate::tables::SNDSINTBL;
        assert_eq!(isnd_sin(&s, 0), 0);
        assert_eq!(isnd_sin(&s, 5), i32::from(tb[5]));
        assert_eq!(isnd_sin(&s, 256), i32::from(tb[256]));
        assert_eq!(isnd_sin(&s, 256 + 5), i32::from(tb[251]));
        assert_eq!(isnd_sin(&s, 512 + 5), -i32::from(tb[5]));
        assert_eq!(isnd_sin(&s, 768 + 5), -i32::from(tb[251]));
        assert_eq!(isnd_sin(&s, 1024 + 5), i32::from(tb[5]));
    }
}
