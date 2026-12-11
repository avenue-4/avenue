//! Host-registered seams of the city view: the key configs registered besides the game's own.
//!
//! A host (the mod runtime) registers the key of a key-config resource ([`register_key_config`]); when the city view
//! sets up its key accelerator it registers every one of them that the resources hold, after the game's own config,
//! so a key the game binds keeps its binding. With none registered (the original game) nothing is added and the
//! view does not listen for the network tool commands no key sends.

use std::sync::{Mutex, PoisonError};

use framework::extension::rules::Tgi;
use persist::iface::PersistResourceKey;

/// The registered key configs, in registration order.
static KEY_CONFIGS: Mutex<Vec<Tgi>> = Mutex::new(Vec::new());

/// Registers the key config `key`; registering it twice keeps one.
pub fn register_key_config(key: Tgi) {
    let mut configs = KEY_CONFIGS.lock().unwrap_or_else(PoisonError::into_inner);
    if !configs.contains(&key) {
        configs.push(key);
    }
}

/// Removes the key config `key`.
pub fn unregister_key_config(key: Tgi) {
    KEY_CONFIGS.lock().unwrap_or_else(PoisonError::into_inner).retain(|k| *k != key);
}

/// Removes every registered key config.
pub fn clear_key_configs() {
    KEY_CONFIGS.lock().unwrap_or_else(PoisonError::into_inner).clear();
}

/// The registered key configs, in registration order.
#[must_use]
pub fn registered_key_configs() -> Vec<Tgi> {
    KEY_CONFIGS.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Whether any key config is registered.
#[must_use]
pub fn any_key_config() -> bool {
    !KEY_CONFIGS.lock().unwrap_or_else(PoisonError::into_inner).is_empty()
}

/// Registers on `acc` every registered key config that `load` finds, in registration order. Returns how many were
/// registered.
pub fn register_key_configs_with(
    acc: &dyn av_win::key_accelerator::WinKeyAcceleratorInterface,
    load: impl Fn(&PersistResourceKey) -> Option<std::rc::Rc<dyn av_win::key_accelerator::WinKeyAcceleratorResInterface>>,
) -> usize {
    let mut registered = 0;
    for tgi in registered_key_configs() {
        let key = PersistResourceKey { type_id: tgi.type_id, group_id: tgi.group_id, instance_id: tgi.instance_id };
        if let Some(config) = load(&key) {
            config.register_resources(acc);
            registered += 1;
        }
    }
    registered
}

/// Serialises the tests of this crate that publish rules or register key configs: both are one per process.
#[cfg(test)]
pub(crate) mod test_lock {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    static LOCK: Mutex<()> = Mutex::new(());

    /// Holds the lock; puts the original rules back and removes every key config when dropped.
    pub(crate) struct Held {
        _guard: MutexGuard<'static, ()>,
    }

    impl Drop for Held {
        fn drop(&mut self) {
            framework::extension::rules::reset();
            super::clear_key_configs();
        }
    }

    /// Holds the lock with the original rules and no key config.
    pub(crate) fn hold() -> Held {
        let guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        framework::extension::rules::reset();
        super::clear_key_configs();
        Held { _guard: guard }
    }

    /// Holds the lock with `rules` published.
    pub(crate) fn publish(rules: framework::extension::rules::RuleSet) -> Held {
        let held = hold();
        framework::extension::rules::publish(rules);
        held
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Tgi = Tgi { type_id: 0xa2e3_d533, group_id: 1, instance_id: 2 };
    const B: Tgi = Tgi { type_id: 0xa2e3_d533, group_id: 3, instance_id: 4 };

    /// Behaviour: key configs are kept once each, in registration order, until removed.
    #[test]
    fn key_configs_are_kept_once_in_order() {
        let _lock = test_lock::hold();
        assert!(!any_key_config());
        register_key_config(B);
        register_key_config(A);
        register_key_config(B);
        assert_eq!(registered_key_configs(), [B, A]);
        unregister_key_config(B);
        assert_eq!(registered_key_configs(), [A]);
        assert!(any_key_config());
    }
}
