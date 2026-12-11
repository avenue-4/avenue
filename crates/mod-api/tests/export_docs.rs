//! `export!` generates documented items: a mod crate that denies `missing_docs` must compile with it.
#![deny(missing_docs)]

use avenue_mod_api::testing::TestRegistrar;
use avenue_mod_api::{Hook, Hooks, Registrar};

/// A mod that subscribes to one hook.
#[derive(Default)]
pub struct Quiet;

impl Hooks for Quiet {
    fn register(&self, registrar: &mut dyn Registrar) {
        registrar.subscribe(Hook::Enabled);
    }
}

avenue_mod_api::export!(Quiet);

/// Behaviour: the entry point `export!` generates names the API line the crate was built against and makes a
/// working instance of the exported type. Why: the game links the mod through that function alone, and this crate
/// denies `missing_docs`, so a generated item without a doc comment would stop it from compiling.
#[test]
fn the_generated_entry_point_is_documented_and_makes_the_mod() {
    let entry = mod_entry();
    assert_eq!(entry.api, avenue_mod_api::API);
    let instance = (entry.create)();
    let mut registrar = TestRegistrar::default();
    instance.register(&mut registrar);
    assert_eq!(registrar.hooks(), [Hook::Enabled]);
}
