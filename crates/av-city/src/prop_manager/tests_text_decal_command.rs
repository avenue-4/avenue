use super::*;
use av_testkit::{FakeCommandServer, World};

/// Init registers the "`TextDecal`" cheat command and Shutdown unregisters it.
/// The command server only runs registered commands, so without this registration the Lua `sc4app.TextDecal` is missing (B0259).
#[test]
fn init_registers_text_decal_and_shutdown_unregisters_it() {
    let cs = Rc::new(FakeCommandServer::default());
    let _w = World::builder().command_server(cs.clone()).build();
    let pm = PropManager::new();
    assert!(PropManagerInterface::init(&*pm));
    assert_eq!(*cs.registered.borrow(), vec![(0x0bea_f1a2, "TextDecal".to_string())]);
    assert!(cs.unregistered.borrow().is_empty());
    assert!(PropManagerInterface::shutdown(&*pm));
    assert_eq!(*cs.unregistered.borrow(), vec![0x0bea_f1a2]);
}
