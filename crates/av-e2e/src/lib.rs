//! End-to-end tests of the game in Rust, in the spirit of Flutter's `integration_test`.
//!
//! A `#[test]` boots the REAL game in-process, headless (the `av_test` kernel: null GPU, virtual
//! clock, no window), and plays it like a player: window events go through the platform input
//! path (winit translation -> av_win hit test -> menus, catalogs, view input controls). The test
//! then asserts with Rust. The Lua scenarios (`scenarios/`) stay the differential runs against
//! the original; this crate is the separate Rust system. See README.md.
//!
//! ```ignore
//! av_e2e::e2e_test!(fn pause_and_run(g) {
//!     g.enter_new_city()?;
//!     g.tap(av_e2e::ids::speed::FAST)?;
//!     g.run_days(2)?;
//!     g.check_invariants()
//! });
//! ```

pub mod child;
pub mod crawl;
pub mod game;
#[cfg(feature = "blitz-ui")]
pub mod hud;
pub mod ids;
pub mod input;
pub mod qa;
pub mod read;
pub mod region;
pub mod state;
pub mod templates;
pub mod time;

pub use av_test::ui::{Btn, Op};
pub use av_testkit::{Original, original};
pub use child::out_dir;
pub use game::Game;
pub use ids::{Menu, Net};
pub use templates::Template;

/// Declares a `#[test]` that runs its body on a booted game in a child process. The body is a
/// block returning `Result<(), String>`; `g` is the `&mut Game`. A test skips (passes with a
/// "skip" line) when the machine has no game data.
#[macro_export]
macro_rules! e2e_test {
    ($(#[$m:meta])* fn $name:ident($g:ident) $body:block) => {
        #[test]
        $(#[$m])*
        fn $name() {
            $crate::child::run(concat!(module_path!(), "::", stringify!($name)), |$g: &mut $crate::Game| -> ::std::result::Result<(), ::std::string::String> { $body });
        }
    };
}

/// [`e2e_test!`] for a game with the HTML HUD of the theme over it (`blitz-ui` feature): the body gets a game
/// booted with `Game::boot_with_ui(theme)`'s options.
#[cfg(feature = "blitz-ui")]
#[macro_export]
macro_rules! e2e_hud_test {
    ($(#[$m:meta])* fn $name:ident($g:ident) $body:block) => {
        #[test]
        $(#[$m])*
        fn $name() {
            $crate::child::run_ui(concat!(module_path!(), "::", stringify!($name)), "default", |$g: &mut $crate::Game| -> ::std::result::Result<(), ::std::string::String> { $body });
        }
    };
}

/// Declares a `#[test]` that runs its body once per variant, each in a fresh child process, and
/// fails when the texts the runs return differ (`child::run_variants`). `v` is the variant name.
///
/// ```ignore
/// av_e2e::e2e_compare!(fn same_with_and_without_x(g, v) ["with", "without"] {
///     ...;
///     Ok(format!("{:#?}", g.snapshot()?))
/// });
/// ```
///
/// `within <table>,` after the variant list lets named numeric fields differ by a fraction
/// (`child::run_variants_within`); every other line must still be equal.
#[macro_export]
macro_rules! e2e_compare {
    ($(#[$m:meta])* fn $name:ident($g:ident, $v:ident) [$($var:literal),+ $(,)?] $body:block) => {
        #[test]
        $(#[$m])*
        fn $name() {
            $crate::child::run_variants(concat!(module_path!(), "::", stringify!($name)), &[$($var),+], |$g: &mut $crate::Game, $v: &str| -> ::std::result::Result<::std::string::String, ::std::string::String> { $body });
        }
    };
    ($(#[$m:meta])* fn $name:ident($g:ident, $v:ident) [$($var:literal),+ $(,)?] within $within:expr, $body:block) => {
        #[test]
        $(#[$m])*
        fn $name() {
            $crate::child::run_variants_within(concat!(module_path!(), "::", stringify!($name)), &[$($var),+], $within, |$g: &mut $crate::Game, $v: &str| -> ::std::result::Result<::std::string::String, ::std::string::String> { $body });
        }
    };
}
