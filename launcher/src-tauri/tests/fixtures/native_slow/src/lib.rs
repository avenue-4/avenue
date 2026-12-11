//! A native mod whose build script is slow.

/// The native ABI this library was built for.
#[unsafe(no_mangle)]
pub extern "C" fn avenue_native_abi() -> u32 {
    1
}
