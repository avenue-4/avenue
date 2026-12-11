//! Registered key configs: their keys are added after the city KEYCFG entries, and the lookup reads modifier bits as
//! Shift 1, Control 2, Alt 4. A key already bound by the shipped KEYCFG keeps its existing binding.

use av_win::key_accelerator::{WinKeyAccelerator, WinKeyAcceleratorInterface, WinKeyAcceleratorRes};

/// Parses KEYCFG text the way the game does and registers it on a fresh accelerator.
fn accelerator_from_keycfg(text: &str) -> std::rc::Rc<WinKeyAccelerator> {
    let res = WinKeyAcceleratorRes::new();
    let mut bytes = text.bytes();
    assert!(res.serial_read(&mut |b: &mut u8| bytes.next().map(|c| *b = c).is_some()));
    let acc = WinKeyAccelerator::new();
    res.register_resources(&*acc);
    acc
}

/// A key config as a resource: the text parsed by the game's KEYCFG parser.
struct KeyConfig(WinKeyAcceleratorRes);
impl av_win::key_accelerator::WinKeyAcceleratorResInterface for KeyConfig {
    fn register_resources(&self, acc: &dyn WinKeyAcceleratorInterface) -> bool {
        self.0.register_resources(acc)
    }
}
fn key_config(text: &str) -> KeyConfig {
    let res = WinKeyAcceleratorRes::new();
    let mut bytes = text.bytes();
    assert!(res.serial_read(&mut |b: &mut u8| bytes.next().map(|c| *b = c).is_some()));
    KeyConfig(res)
}

/// Behaviour: a registered key config is loaded by its key and registered after the shipped config (a key the shipped
/// config binds keeps its command), and the view then listens for the network tool commands. With no key config
/// registered nothing is loaded and the view does not listen.
/// Why: the original's city key config binds none of the four network tool commands, so the original view never
/// receives them; a mod supplies its keys as a key config resource instead of the engine knowing its key.
#[test]
fn registered_key_configs_add_their_keys_and_vanilla_stays_inert() {
    use crate::extension_seams::{register_key_config, register_key_configs_with};
    use framework::extension::rules::Tgi;
    use persist::iface::PersistResourceKey;
    use std::rc::Rc;

    const CONFIG: Tgi = Tgi { type_id: 0xa2e3_d533, group_id: 0x1234_5678, instance_id: 0x9abc_def0 };
    let _lock = crate::extension_seams::test_lock::hold();
    let asked = std::cell::RefCell::new(Vec::new());
    let load = |key: &PersistResourceKey| -> Option<Rc<dyn av_win::key_accelerator::WinKeyAcceleratorResInterface>> {
        asked.borrow_mut().push((key.type_id, key.group_id, key.instance_id));
        let found =
            (key.type_id, key.group_id, key.instance_id) == (CONFIG.type_id, CONFIG.group_id, CONFIG.instance_id);
        found.then(|| Rc::new(key_config("Control M = 0x8be098f4\nE = 0x1\n")) as Rc<_>)
    };
    let shipped = "E = 0x6a935d0e\n";

    let vanilla = accelerator_from_keycfg(shipped);
    assert_eq!(register_key_configs_with(&*vanilla, load), 0);
    assert!(asked.borrow().is_empty(), "no key config is loaded in the original game");
    assert!(!super::network_tool_commands_wanted(), "the original view does not listen for the network tool commands");
    assert_eq!(vanilla.test_for_accelerator_key_cmd(u32::from(b'M'), 2, true), None);

    register_key_config(Tgi { instance_id: 1, ..CONFIG });
    register_key_config(CONFIG);
    let acc = accelerator_from_keycfg(shipped);
    assert_eq!(register_key_configs_with(&*acc, load), 1, "only the config the resources hold is registered");
    assert_eq!(
        *asked.borrow(),
        [(CONFIG.type_id, CONFIG.group_id, 1), (CONFIG.type_id, CONFIG.group_id, CONFIG.instance_id)],
        "every registered key is looked up, in order"
    );
    assert!(super::network_tool_commands_wanted());
    let cmd = |vk: u8, mods: u32| acc.test_for_accelerator_key_cmd(u32::from(vk), mods, true);
    assert_eq!(cmd(b'M', 2), Some(0x8be0_98f4), "the registered config's key");
    assert_eq!(cmd(b'E', 0), Some(0x6a93_5d0e), "the shipped binding of E is kept");
}
