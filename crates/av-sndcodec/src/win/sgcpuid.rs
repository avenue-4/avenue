//! source/snd/dev/win/sgcpuid.c

/// `sndi_detectcpu()` always returns 0 on the Mac build.
pub fn sndi_detectcpu() -> i32 {
    0
}

#[cfg(test)]
mod tests {
    #[test]
    fn zero() {
        assert_eq!(super::sndi_detectcpu(), 0);
    }
}
