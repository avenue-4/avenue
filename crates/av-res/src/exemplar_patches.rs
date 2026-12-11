//! Exemplar patching: cohorts in a reserved group carry properties that are merged into other exemplars as those
//! exemplars load, so a plugin can change a few properties of an exemplar without replacing the whole file.
//!
//! Ported from sc4-resource-loading-hooks `src/resource-factory-proxies/Exemplar/ExemplarPatcher.cpp` and
//! `ExemplarResourceFactoryProxy.cpp` (<https://github.com/0xC0000054/sc4-resource-loading-hooks>),
//! Copyright (C) 2024, 2025 Nicholas Hayes, LGPL-3.0-or-later. The Exemplar Patching design there is based on
//! submenus-dll by memo33 (LGPL-3.0). Modified for Avenue.
//!
//! The original game has no such feature: the Windows Resource Loading Hooks DLL adds it, and the Network Addon
//! Mod relies on it (NAM 50 patches the RRW, MHO and Street tunnel portals). Avenue keeps it here as a shared
//! mechanism that a mod turns on: the published `exemplar_patching` rule
//! ([`framework::extension::rules::RuleSet::exemplar_patching`]), or `[resources] patches = true` in any mod's manifest ([`set_mod_opt_in`]).
//! With it off, and in every deterministic run (where no mod publishes rules), nothing here runs and exemplars load
//! exactly as in the original.
//!
//! - **Index.** After the app has initialised (when every plugin file is registered), every cohort of group
//!   [`PATCH_GROUP`] is read. Its [`PATCH_TARGETS`] property, an array of uint32 (group, instance) pairs, names
//!   the exemplars it patches. The index maps each target key to its patches in the resource list's order.
//! - **Apply.** When an exemplar is read from a record, each patch for its key copies its own properties into the
//!   exemplar, in index order, so a later patch overwrites an earlier one. The target list and the exemplar name
//!   are never copied.
//! - **Load order.** The resource list follows the resource manager's segments; within a Plugins folder, files
//!   load in order and a later file's patches come later. Two cohorts with the same key: only the one the resource
//!   manager returns (the one loaded last) counts.
//!
//! Exemplars read before the index exists stay unpatched until they are read again, as with the DLL. Changing the
//! setting applies after a restart.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::fmt;
use std::rc::Rc;

use av_iface::*;
use framework::object::RoleLookup;
use framework::variant::{ARRAY_FLAG, VariantTypeId};
use persist::iface::IID_IGZ_PERSIST_RESOURCE;

use crate::exemplar_cache::{PersistResourceManagerSlots, TYPE_COHORT, TYPE_EXEMPLAR, rm_get, rm_slots};

/// Group ID of the cohorts that are exemplar patches.
pub const PATCH_GROUP: u32 = 0xb036_97d1;
/// Property listing the exemplars a patch targets: (group, instance) pairs, as a uint32 array.
pub const PATCH_TARGETS: u32 = 0x0062_e78a;
/// The exemplar name property; a patch never copies it.
pub const EXEMPLAR_NAME: u32 = 0x20;
/// The variant type of a uint32 array, the only type a target list may have.
const UINT32_ARRAY: u32 = (ARRAY_FLAG | VariantTypeId::Uint32 as u16) as u32;

thread_local! {
    /// Set when a running mod's manifest asks for exemplar patching.
    static MOD_OPT_IN: Cell<bool> = const { Cell::new(false) };
}

/// Records whether any running mod says `[resources] patches = true`. The app calls it on the game thread before
/// [`load`].
pub fn set_mod_opt_in(on: bool) {
    MOD_OPT_IN.set(on);
}

/// Whether exemplar patching applies: a mod published the `exemplar_patching` rule, or a mod opted in ([`set_mod_opt_in`]; never in a deterministic run).
#[must_use]
pub fn enabled() -> bool {
    framework::extension::rules::with_current(|rules| rules.exemplar_patching)
        || (MOD_OPT_IN.get() && !framework::clock::deterministic())
}

/// Serialises the tests that publish rules or read [`enabled`]: the published rules are one per process.
#[cfg(test)]
pub(crate) mod rules_lock {
    use std::sync::{Mutex, MutexGuard, PoisonError};

    static LOCK: Mutex<()> = Mutex::new(());

    /// Holds the lock and puts the original rules back when dropped.
    pub(crate) struct Held {
        _guard: MutexGuard<'static, ()>,
    }

    impl Drop for Held {
        fn drop(&mut self) {
            framework::extension::rules::reset();
        }
    }

    /// Holds the lock with the original rules published.
    pub(crate) fn hold() -> Held {
        let guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        framework::extension::rules::reset();
        Held { _guard: guard }
    }

    /// Holds the lock with `rules` published.
    pub(crate) fn publish(rules: framework::extension::rules::RuleSet) -> Held {
        let held = hold();
        framework::extension::rules::publish(rules);
        held
    }
}

/// Why a patch cohort's target list adds no target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetsError {
    /// The property is not a uint32 array; the variant type it has.
    NotUint32Array(u32),
    /// The array has an odd number of values; the count.
    OddCount(u32),
}

impl fmt::Display for TargetsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TargetsError::NotUint32Array(kind) => {
                write!(f, "the target list must be a uint32 array, not variant type 0x{kind:04x}")
            }
            TargetsError::OddCount(count) => {
                write!(f, "the target list must hold (group, instance) pairs, not {count} values")
            }
        }
    }
}

/// The patch index: for each target exemplar key, the patch cohorts' property holders in the order they apply.
#[derive(Default)]
pub struct ExemplarPatches {
    targets: HashMap<PersistResourceKey, Vec<Rc<dyn PropertyHolderInterface>>>,
}

impl ExemplarPatches {
    /// Builds the index from every cohort of group [`PATCH_GROUP`] the resource manager lists, in list order. A
    /// cohort whose target list is malformed is logged and skipped.
    pub fn scan<R: PersistResourceManagerSlots + ?Sized>(rm: &R) -> Self {
        let mut patches = Self::default();
        let keys = rm.get_available_resource_list_for_type(TYPE_COHORT).unwrap_or_default();
        for key in keys.into_iter().filter(|k| k.group_id == PATCH_GROUP) {
            let Some(holder) =
                rm_get::<dyn ResExemplarCohortInterface, R>(rm, &key).and_then(|c| c.as_isc_property_holder())
            else {
                continue;
            };
            if let Err(error) = patches.add_patch(&holder) {
                eprintln!(
                    "[exemplar patches] T:0x{:08X} G:0x{:08X} I:0x{:08X}: {error}",
                    key.type_id, key.group_id, key.instance_id
                );
            }
        }
        patches
    }

    /// Adds one patch cohort: one entry per (group, instance) pair of its [`PATCH_TARGETS`] property, appended to
    /// that target's patches. Returns how many targets it named (0 without the property or with an empty list).
    ///
    /// # Errors
    /// A target list that is not a uint32 array, or that has an odd number of values, adds nothing.
    pub fn add_patch(&mut self, patch: &Rc<dyn PropertyHolderInterface>) -> Result<usize, TargetsError> {
        let Some(property) = patch.get_property(PATCH_TARGETS) else { return Ok(0) };
        let value = property.get_property_value();
        if value.get_type() != UINT32_ARRAY {
            return Err(TargetsError::NotUint32Array(value.get_type()));
        }
        if !value.get_count().is_multiple_of(2) {
            return Err(TargetsError::OddCount(value.get_count()));
        }
        let values = value.uint32_values();
        let pairs = values.as_chunks::<2>().0;
        for &[group_id, instance_id] in pairs {
            let key = PersistResourceKey { type_id: TYPE_EXEMPLAR, group_id, instance_id };
            self.targets.entry(key).or_default().push(Rc::clone(patch));
        }
        Ok(pairs.len())
    }

    /// The number of exemplars that have at least one patch.
    #[must_use]
    pub fn target_count(&self) -> usize {
        self.targets.len()
    }

    /// Applies the patches for the exemplar's key; returns how many applied (0: no patch targets it). Each patch's
    /// own properties, except the target list and the exemplar name, are added to the exemplar without a change
    /// message, replacing a property with the same ID.
    pub fn apply(&self, exemplar: &dyn ResExemplarInterface) -> usize {
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        exemplar.get_key(&mut key);
        let Some(patches) = self.targets.get(&key) else { return 0 };
        let Some(target) = exemplar.as_isc_property_holder() else { return 0 };
        for patch in patches {
            for property in own_properties(&**patch) {
                let id = property.get_property_id();
                if id != PATCH_TARGETS && id != EXEMPLAR_NAME {
                    target.add_property(Some(&property), false);
                }
            }
        }
        patches.len()
    }
}

/// A holder's own properties, in its enumeration order (a cohort's own, not its parent's).
fn own_properties(holder: &dyn PropertyHolderInterface) -> Vec<Rc<dyn PropertyInterface>> {
    fn push(property: &Rc<dyn PropertyInterface>, data: *mut c_void) {
        // SAFETY: `data` is the `Vec` of the caller below, alive and borrowed by nothing else during the enumeration.
        let out = unsafe { &mut *data.cast::<Vec<Rc<dyn PropertyInterface>>>() };
        out.push(Rc::clone(property));
    }
    let mut out: Vec<Rc<dyn PropertyInterface>> = Vec::new();
    holder.enum_properties(push, (&raw mut out).cast());
    out
}

thread_local! {
    /// The index the exemplar reads use; built once, after app init.
    static INSTALLED: RefCell<Option<Rc<ExemplarPatches>>> = const { RefCell::new(None) };
}

/// Makes `patches` the index exemplar reads apply.
pub fn install(patches: ExemplarPatches) {
    INSTALLED.with(|i| *i.borrow_mut() = Some(Rc::new(patches)));
}

/// Drops the installed index.
pub fn uninstall() {
    INSTALLED.with(|i| i.borrow_mut().take());
}

/// Builds and installs the index from the resource manager service, when exemplar patching is on. Called once
/// after app init, when the plugin files are registered.
pub fn load() {
    if !enabled() {
        return;
    }
    let Some(rm) = av_iface::prelude::ctx().try_rm_service() else { return };
    let patches = ExemplarPatches::scan(&*rm_slots(rm));
    eprintln!("[exemplar patches] {} exemplars have patches", patches.target_count());
    install(patches);
}

/// A resource was just read from a record and handed out through `iid`: when exemplar patching is on and it is an
/// exemplar read for the persist-resource interface (the resource manager's read), applies the installed patches
/// for its key.
pub fn resource_loaded(resource: &Rc<dyn PersistResourceInterface>, iid: u32) {
    if !enabled() || iid != IID_IGZ_PERSIST_RESOURCE {
        return;
    }
    if let Some(exemplar) = resource.role::<dyn ResExemplarInterface>() {
        exemplar_loaded(&*exemplar);
    }
}

/// An exemplar was just read: applies the installed patches for its key, when exemplar patching is on.
pub fn exemplar_loaded(exemplar: &dyn ResExemplarInterface) {
    if !enabled() {
        return;
    }
    let installed = INSTALLED.with(|i| i.borrow().clone());
    if let Some(patches) = installed {
        patches.apply(exemplar);
    }
}

#[cfg(test)]
mod tests_mod_opt_in {
    use super::*;

    #[test]
    fn a_mod_opt_in_enables_patching_except_in_a_deterministic_run() {
        let _rules = rules_lock::hold();
        let live = framework::clock::deterministic_on_this_thread(false);
        let without = enabled();
        set_mod_opt_in(true);
        assert!(enabled());
        let deterministic = framework::clock::deterministic_on_this_thread(true);
        assert!(!enabled());
        drop(deterministic);
        set_mod_opt_in(false);
        assert_eq!(enabled(), without);
        drop(live);
    }

    /// Behaviour: the published `exemplar_patching` rule turns patching on with no opt-in;
    /// the original rules leave it off.
    /// Why: port-only; the rule is how any mod asks for the content format, and its default is the original game.
    #[test]
    fn the_exemplar_patching_rule_enables_patching_on_its_own() {
        use framework::extension::rules::RuleSet;
        let live = framework::clock::deterministic_on_this_thread(false);
        set_mod_opt_in(false);
        {
            let _rules = rules_lock::hold();
            assert!(!enabled(), "original rules: off");
        }
        {
            let _rules = rules_lock::publish(RuleSet { exemplar_patching: true, ..RuleSet::default() });
            assert!(enabled(), "the rule alone turns patching on");
        }
        {
            let _rules = rules_lock::publish(RuleSet { exemplar_patching: false, ..RuleSet::default() });
            assert!(!enabled());
        }
        drop(live);
    }
}
