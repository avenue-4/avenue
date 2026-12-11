//! A native mod that does not compile: the builder must report the compiler's error.

/// The native ABI this library was built for, with a type error on purpose (E0308).
#[unsafe(no_mangle)]
pub extern "C" fn avenue_native_abi() -> u32 {
    "one"
}
