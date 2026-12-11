use super::sserver::{sndsys_entercritical, sndsys_leavecritical};
use crate::Snd;
use crate::globals::{SNDGS, sndgs};
use framework::cast::*;

/// Appends the function address `f` to the 100 Hz client list when the library is initialized.
/// There is no bounds check and no lock.
pub fn sndsys_add100hzclient(s: &mut Snd, f: u64) {
    if s.r8(SNDGS + sndgs::INITED) == 0 {
        return;
    }
    let n = s.ri8(SNDGS + sndgs::NCLIENTS);
    s.w64(SNDGS.wrapping_add(sndgs::CLIENTS).wrapping_add((i64::from(n) * 8).cast_unsigned()), f);
    s.wi8(SNDGS + sndgs::NCLIENTS, n.wrapping_add(1));
}

/// Under the critical section, removes the first entry equal to `f`, shifting later entries down.
pub fn sndsys_remove100hzclient(s: &mut Snd, f: u64) {
    if s.r8(SNDGS + sndgs::INITED) == 0 {
        return;
    }
    sndsys_entercritical(s);
    let n = i64::from(s.ri8(SNDGS + sndgs::NCLIENTS));
    let at = |i: i64| SNDGS + sndgs::CLIENTS + 8 * i.cast_unsigned();
    if n > 0 {
        let last = i64::from((n.trunc::<i8>()).wrapping_sub(1));
        let mut i = 0i64;
        while i < n {
            if s.r64(at(i)) == f {
                let nn = (n.trunc::<i8>()).wrapping_sub(1);
                s.wi8(SNDGS + sndgs::NCLIENTS, nn);
                if i < i64::from(nn) {
                    for k in i..last {
                        let v = s.r64(at(k + 1));
                        s.w64(at(k), v);
                    }
                }
                break;
            }
            i += 1;
        }
    }
    sndsys_leavecritical(s);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn add_remove() {
        let mut s = Snd::new();
        sndsys_add100hzclient(&mut s, 0x10);
        assert_eq!(s.r8(SNDGS + sndgs::NCLIENTS), 0, "not initialized: ignored");
        s.w8(SNDGS + sndgs::INITED, 1);
        for f in [0x10, 0x20, 0x30, 0x20] {
            sndsys_add100hzclient(&mut s, f);
        }
        assert_eq!(s.r8(SNDGS + sndgs::NCLIENTS), 4);
        sndsys_remove100hzclient(&mut s, 0x20);
        let list = |s: &Snd| {
            (0..u64::from(s.r8(SNDGS + sndgs::NCLIENTS)))
                .map(|i| s.r64(SNDGS + sndgs::CLIENTS + 8 * i))
                .collect::<Vec<_>>()
        };
        assert_eq!(list(&s), vec![0x10, 0x30, 0x20]);
        sndsys_remove100hzclient(&mut s, 0x99);
        assert_eq!(list(&s), vec![0x10, 0x30, 0x20]);
        sndsys_remove100hzclient(&mut s, 0x20);
        assert_eq!(list(&s), vec![0x10, 0x30]);
        assert_eq!(s.r64(SNDGS + sndgs::CLIENTS + 16), 0x20, "the stale slot stays");
        sndsys_remove100hzclient(&mut s, 0x10);
        sndsys_remove100hzclient(&mut s, 0x30);
        assert_eq!(list(&s), Vec::<u64>::new());
        assert_eq!(s.r8(SNDGS + sndgs::CRITDEPTH), 0);
    }
}
