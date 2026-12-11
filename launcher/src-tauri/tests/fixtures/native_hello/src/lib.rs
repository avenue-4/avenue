//! The smallest native mod: it only answers which native ABI it speaks.

/// The native ABI this library was built for.
#[unsafe(no_mangle)]
pub extern "C" fn avenue_native_abi() -> u32 {
    1
}
