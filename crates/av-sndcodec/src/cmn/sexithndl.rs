//! source/snd/dev/cmn/sexithndl.c

use crate::Snd;

/// Exit handler that runs at process shutdown and hands off to the sound-system restore routine.
pub fn sndreal_exithandler(s: &mut Snd) -> i32 {
    super::ssysinit::sndsys_restore(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restores_or_reports_not_inited() {
        let mut s = Snd::new();
        assert_eq!(sndreal_exithandler(&mut s), -14);
    }
}
