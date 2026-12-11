//! The `PlaceBuilding` cheat command is registered with the command server when the simulator initializes and unregistered when it shuts down, so it is available only while the simulator is initialized. The two helpers below are the register and unregister calls made by `init_impl` and `shutdown_impl`.
use super::*;
use av_iface::prelude::ctx;
use av_testkit::api::FakeCommandServer;

#[test]
fn place_building_is_registered_by_init_and_unregistered_by_shutdown() {
    let cs = Rc::new(FakeCommandServer::default());
    ctx().set_command_server(Some(cs.clone()));

    register_place_building_command();
    assert_eq!(*cs.registered.borrow(), vec![(0x0b99_ae81, "PlaceBuilding".to_string())]);
    assert!(cs.unregistered.borrow().is_empty());

    unregister_place_building_command();
    assert_eq!(*cs.unregistered.borrow(), vec![0x0b99_ae81]);
}
