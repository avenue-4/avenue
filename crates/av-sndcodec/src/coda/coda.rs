//! The allocator hooks used by the coda decoders.

use crate::globals::{CODADELETE, CODANEW};
use crate::mem::{Mem, SndPtr};

/// Stores the allocator function pointer, which takes an unsigned long size and returns a void pointer. It is called through [`crate::dispatch::CODA_NEW`].
pub fn coda_set_new(m: &mut Mem, f: SndPtr) {
    m.w64(CODANEW, f);
}

/// Stores the deallocator function pointer, which takes a single void pointer.
pub fn coda_set_delete(m: &mut Mem, f: SndPtr) {
    m.w64(CODADELETE, f);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hooks_land_in_the_globals() {
        let mut s = crate::Snd::new();
        coda_set_new(&mut s, 0x1234);
        coda_set_delete(&mut s, 0x5678);
        assert_eq!(s.r64(CODANEW), 0x1234);
        assert_eq!(s.r64(CODADELETE), 0x5678);
        assert_eq!(s.r64(CODANEW + 0x10), 0, "nothing else written");
    }
}
