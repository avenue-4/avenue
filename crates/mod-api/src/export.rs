//! The entry point of a mod: what the game loads.

use crate::hooks::Hooks;
use crate::version::ApiLine;

/// What a natively linked mod offers the game.
pub struct NativeMod {
    /// The API line the mod was built against.
    pub api: ApiLine,
    /// Makes the mod's instance.
    pub create: fn() -> Box<dyn Hooks>,
}

/// `avenue_mod_api::export!(Type);` with `Type: Hooks + Default`.
///
/// Native: `pub fn mod_entry() -> NativeMod`. wasm32: the exports `mod_api`, `mod_alloc`,
/// `mod_free`, `mod_register`, `mod_call(hook, pointer, length)`, the ABI v2 trio `mod_abi`, `mod_inbox` and
/// `mod_call2(hook, length)` (see [`crate::abi`]), `mod_job(kind, pointer, length)` and
/// `avenue_describe_settings()`, which answers `Hooks::settings_schema` of a fresh instance as JSON without
/// registering it or calling the host, and (API 1.1) `avenue_decide(site, a0, a1, a2, a3, current)`, which answers
/// `Hooks::decide` of the registered instance (see [`crate::abi::EXPORT_DECIDE`]).
///
/// The `#[unsafe(no_mangle)]` exports are required for wasm symbols in edition 2024. Their names are
/// global, so call `export!` once per wasm module.
#[macro_export]
macro_rules! export {
    ($t:ty) => {
        /// Mod entry point exported for the Avenue host.
        #[cfg(not(target_arch = "wasm32"))]
        pub fn mod_entry() -> $crate::NativeMod {
            $crate::NativeMod {
                api: $crate::API,
                create: || -> ::std::boxed::Box<dyn $crate::Hooks> {
                    ::std::boxed::Box::new(<$t as ::std::default::Default>::default())
                },
            }
        }

        /// The API line this mod was built against, packed as `(major << 16) | minor`.
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn mod_api() -> u32 {
            $crate::guest::api()
        }

        /// Allocates `length` bytes in the guest's memory for the host to write into; answers the pointer.
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn mod_alloc(length: u32) -> u32 {
            $crate::guest::alloc(length)
        }

        /// Frees a block the guest handed out (`mod_alloc`, or an answer the host has read).
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn mod_free(pointer: u32, length: u32) {
            $crate::guest::free(pointer, length)
        }

        /// Makes the mod's instance and lets it register its subscriptions with the host.
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn mod_register() {
            $crate::guest::register(|| ::std::boxed::Box::new(<$t as ::std::default::Default>::default()))
        }

        /// Runs one hook with its encoded event and answers the encoded result.
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn mod_call(hook: u32, pointer: u32, length: u32) -> u64 {
            $crate::guest::call(hook, pointer, length)
        }

        /// ABI v2: the calling convention this guest speaks (revision and flags).
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn mod_abi() -> u32 {
            $crate::guest::abi_v2::abi()
        }

        /// ABI v2: `(pointer << 32) | capacity` of the inbox the host writes events into.
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn mod_inbox() -> u64 {
            $crate::guest::abi_v2::inbox()
        }

        /// ABI v2: runs one hook on the first `length` bytes of the inbox and answers the borrowed result.
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn mod_call2(hook: u32, length: u32) -> u64 {
            $crate::guest::abi_v2::call2(hook, length)
        }

        /// Runs one background job of the mod with its encoded input.
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn mod_job(kind: u32, pointer: u32, length: u32) {
            $crate::guest::job(kind, pointer, length)
        }

        /// Answers the settings schema of a fresh instance as JSON, without calling the host.
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn avenue_describe_settings() -> u64 {
            $crate::guest::describe_settings(|| ::std::boxed::Box::new(<$t as ::std::default::Default>::default()))
        }

        /// Answers a numeric decision site the mod declared: its arguments and the answer so far go in, the
        /// mod's answer comes out. A site the mod does not know keeps `current`.
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn avenue_decide(site: u32, a0: i64, a1: i64, a2: i64, a3: i64, current: i64) -> i64 {
            $crate::guest::decide(site, a0, a1, a2, a3, current)
        }
    };
}
