//! B0604: a loaded lot keeps its lot configuration however many times it is initialised.
//! Reading a lot stores only the configuration id; the first `init` resolves it through the lot
//! configuration manager and clears the id. The lot manager initialises lots by walking every city
//! cell, so a lot covering several cells is initialised once per cell, and later passes may call
//! `init` again. The original keeps every loaded lot's configuration across these calls.
use super::*;
use av_iface::prelude::{Ctx, enter};
use av_testkit::api::{FakeLotConfigurationInterface, FakeLotConfigurationManagerInterface};

const CONFIG_ID: u32 = 0x3000_0b30;

/// A lot configuration that only reports its id.
struct Config;
impl Object for Config {}
impl FakeLotConfigurationInterface for Config {
    fn get_id(&self) -> i32 {
        CONFIG_ID.cast_signed()
    }
}

/// A manager that knows the one configuration above.
struct Manager(Rc<dyn LotConfigurationInterface>);
impl Object for Manager {}
impl FakeLotConfigurationManagerInterface for Manager {
    fn get_lot_configuration(&self, id: u32) -> Option<Rc<dyn LotConfigurationInterface>> {
        (id == CONFIG_ID).then(|| self.0.clone())
    }
}

/// A lot in the state a save read leaves it: initialised, with only the configuration id stored.
fn loaded_lot() -> Rc<LotImpl> {
    let lot = LotImpl::new_default();
    lot.put_initialized(1);
    lot.put_traffic_random(0);
    lot.put_lot_configuration_id(CONFIG_ID);
    lot
}

fn config_id(lot: &LotImpl) -> u32 {
    lot.get_lot_configuration().map_or(0, |c| c.get_id().cast_unsigned())
}

/// Behaviour: the first `init` after a load resolves the stored id into the configuration.
/// Why: the original lot's Init looks the id up in the lot configuration manager.
#[test]
fn init_resolves_the_loaded_configuration_id() {
    let _ctx = enter(Rc::new(Ctx::new()));
    ctx().set_lot_configuration_manager(Some(Rc::new(Manager(Rc::new(Config)))));
    let lot = loaded_lot();
    assert!(LotInterface::init(&*lot));
    assert_eq!(config_id(&lot), CONFIG_ID);
}

/// Behaviour: initialising a loaded lot again (once per covered cell, then by later passes) keeps its
/// configuration and saves the same id.
/// Why: the original keeps every loaded developed lot's configuration across the first month change
/// (London/Kensington: 0 lots without a configuration, against 439 in the port before the fix).
#[test]
fn repeated_init_keeps_the_loaded_configuration() {
    let _ctx = enter(Rc::new(Ctx::new()));
    ctx().set_lot_configuration_manager(Some(Rc::new(Manager(Rc::new(Config)))));
    let lot = loaded_lot();
    for _ in 0..4 {
        assert!(LotInterface::init(&*lot));
    }
    assert_eq!(config_id(&lot), CONFIG_ID, "configuration dropped by a repeated init");
    assert_eq!(lot.lot_configuration_id(), 0);
}
