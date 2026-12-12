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
/// `avenue_mod_api::export!(Type, provider = Routes);` (API 1.3) adds the route provider `Routes: TrafficRoutes +
/// Default` of the slot `traffic.routes@1` to the same module: `mod_register` registers the mod, then the replacement
/// system (below), then declares the provider (declaration kind 6) and keeps its maker for the provider instance, which the host drives through
/// `mod_call2` with the provider hook. Natively, `pub fn provider_entry()` answers the maker, for
/// [`crate::provider::testing::Harness`]. The package still has one module.
///
/// `avenue_mod_api::export!(Type, economy = Model);` (API 1.3) adds instead the demand model `Model: DemandModel +
/// Default` of the slot `economy.demand@1`: `mod_register` registers the mod, then declares the provider (declaration
/// kind 6, slot `economy.demand`, major 1) after the replacement system (below) and keeps its maker; the host calls it through the provider hook of the
/// mod's own instance. Natively, `pub fn economy_entry()` answers the maker, for
/// [`crate::provider::economy::DemandHarness`]. The manifest of such a module (`mod.toml` in the package, next to
/// `mod.wasm`) names the slot and holds its grant:
///
/// ```toml
/// id = "flat-demand"            # the mod's durable id
/// name = "Flat demand"
/// version = "0.0.1"
/// api = "1.3"                   # providers need API 1.3
/// kind = "wasm"
/// capabilities = ["replace-economy-demand"]
///
/// [[providers]]
/// name = "flat_demand"          # the system `export!` registers: the crate name, or its `name = "..."`
/// replaces = "economy.demand@1" # needs the grant above; `sim-read` and `sim-write` do not stand in for it
/// ```
///
/// **The replacement system.** The host takes a provider declaration only after the module registered a system
/// replacing its slot, named as the manifest's `[[providers]]` row. Both provider forms register it for the mod: a
/// `SystemSpec { name, replaces: Some("traffic.routes@1") }` (or `"economy.demand@1"`) whose name is the crate's name
/// (`CARGO_CRATE_NAME`, the package name with `-` as `_`; `flat-demand` gives `flat_demand`). Write that name in
/// `[[providers]] name`, or pick another with `export!(Type, economy = Model, name = "my_model")` (also after
/// `provider = Routes`). A mod whose `Hooks::register` already registers a system replacing the slot keeps its own
/// registration and name; the SDK then registers nothing, so the system is never declared twice.
///
/// The values the model answers and the rules they keep are in [`crate::provider::economy`]. A crate that is not
/// part of the game workspace builds with `crate-type = ["cdylib", "rlib"]` (the `cdylib` is the `.wasm`, the `rlib`
/// is what native tests link), an empty `[workspace]` table, and `cargo build --release --target
/// wasm32-unknown-unknown`; see the recipe in `docs/WASM-PROVIDER-CONTRACT.md`.
///
/// The `#[unsafe(no_mangle)]` exports are required for wasm symbols in edition 2024. Their names are
/// global, so call `export!` once per wasm module.
///
/// ```
/// use avenue_mod_api::provider::sdk::{ProviderError, RouteWriter, Route, TrafficRoutes, TrafficWorld, Trip};
/// use avenue_mod_api::{Hooks, Registrar};
///
/// #[derive(Default)]
/// struct Plain;
/// impl Hooks for Plain {
///     fn register(&self, _r: &mut dyn Registrar) {}
/// }
///
/// #[derive(Default)]
/// struct Delegates;
/// impl TrafficRoutes for Delegates {
///     fn solve(&mut self, _w: &dyn TrafficWorld, trips: &[Trip], out: &mut dyn RouteWriter) -> Result<(), ProviderError> {
///         trips.iter().try_for_each(|trip| out.push(trip.id, Route::Delegate))
///     }
/// }
///
/// mod one_type {
///     avenue_mod_api::export!(super::Plain);
/// }
/// mod with_provider {
///     avenue_mod_api::export!(super::Plain, provider = super::Delegates);
/// }
/// mod named_provider {
///     avenue_mod_api::export!(super::Plain, provider = super::Delegates, name = "router");
/// }
///
/// fn main() {
///     assert_eq!(one_type::mod_entry().api, avenue_mod_api::API);
///     let hooks: Box<dyn Hooks> = (with_provider::mod_entry().create)();
///     assert!(hooks.settings_schema().is_empty());
///     assert_eq!((with_provider::provider_entry())().workspace_bytes(), 4 << 20);
///     assert_eq!((named_provider::provider_entry())().columns(), avenue_mod_api::provider::schema::COLUMNS_V1);
/// }
/// ```
#[macro_export]
macro_rules! export {
    (@common $t:ty) => {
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
    ($t:ty, provider = $p:ty) => {
        $crate::export!($t, provider = $p, name = ::core::env!("CARGO_CRATE_NAME"));
    };
    ($t:ty, provider = $p:ty, name = $name:expr) => {
        $crate::export!(@common $t);

        /// Makes the mod's instance and lets it register with the host, then registers the replacement of the route
        /// slot (unless the mod registered it) and its route provider (declared after the replacement it implements).
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn mod_register() {
            $crate::guest::register(|| ::std::boxed::Box::new(<$t as ::std::default::Default>::default()));
            $crate::provider::guest::claim_slot($name, $crate::provider::guest::ROUTES_TARGET);
            $crate::provider::guest::install(|| ::std::boxed::Box::new(<$p as ::std::default::Default>::default()));
        }

        /// Makes the mod's route provider, for native harnesses ([`$crate::provider::testing::Harness`]).
        #[cfg(not(target_arch = "wasm32"))]
        pub fn provider_entry() -> $crate::provider::guest::MakeRoutes {
            || -> ::std::boxed::Box<dyn $crate::provider::sdk::TrafficRoutes> {
                ::std::boxed::Box::new(<$p as ::std::default::Default>::default())
            }
        }
    };
    ($t:ty, economy = $e:ty) => {
        $crate::export!($t, economy = $e, name = ::core::env!("CARGO_CRATE_NAME"));
    };
    ($t:ty, economy = $e:ty, name = $name:expr) => {
        $crate::export!(@common $t);

        /// Makes the mod's instance and lets it register with the host, then registers the replacement of the demand
        /// slot (unless the mod registered it) and its demand model (declared after the replacement it implements).
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn mod_register() {
            $crate::guest::register(|| ::std::boxed::Box::new(<$t as ::std::default::Default>::default()));
            $crate::provider::guest::claim_slot($name, $crate::provider::guest::ECONOMY_TARGET);
            $crate::provider::guest::install_economy(|| ::std::boxed::Box::new(<$e as ::std::default::Default>::default()));
        }

        /// Makes the mod's demand model, for native harnesses ([`$crate::provider::economy::DemandHarness`]).
        #[cfg(not(target_arch = "wasm32"))]
        pub fn economy_entry() -> $crate::provider::economy::MakeDemand {
            || -> ::std::boxed::Box<dyn $crate::provider::economy::DemandModel> {
                ::std::boxed::Box::new(<$e as ::std::default::Default>::default())
            }
        }
    };
    ($t:ty) => {
        $crate::export!(@common $t);

        /// Makes the mod's instance and lets it register its subscriptions with the host.
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn mod_register() {
            $crate::guest::register(|| ::std::boxed::Box::new(<$t as ::std::default::Default>::default()))
        }

    };
}
