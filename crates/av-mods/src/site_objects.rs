//! The object sites of the game: what the engine's lot, building, network and vehicle choke points call when an
//! object is made, changed or removed, and what the city's open and save call for the objects' saved identities.
//! They reach the installed session like the sites of `crate::site`.
//!
//! With no mod loaded a site costs one relaxed load and the closure that would build the change never runs; with
//! mods loaded but none listening to the kind, [`wants_objects`] answers `false` and nothing is built, so a game
//! without object mods does nothing more, gives no identity, and its saves gain no record.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex, Weak};

use avenue_mod_api::{ObjRef, ObjectKind};

use crate::runtime::object_ids::ObjectIds;
pub use crate::runtime::objects::ObjectChange;
use crate::runtime::objects::ObjectState;
use crate::thread_state::THREAD_STATE;

thread_local! {
    /// Whether the open city is closing ([`while_city_closes`]).
    static CLOSING: Cell<bool> = const { Cell::new(false) };
}

/// Runs `close` (the city's shutdown) with the object sites quiet: the objects a closing city takes down stay in its
/// save and come back `Restored` when it opens again, so no mod hears them `Removed`.
pub fn while_city_closes<R>(close: impl FnOnce() -> R) -> R {
    let was = CLOSING.replace(true);
    let out = close();
    CLOSING.set(was);
    out
}

/// Whether a running mod listens to objects of `kind`. The engine asks this before it builds a change: `false` costs
/// one relaxed load when no mod is loaded, and nothing listens while the city closes ([`while_city_closes`]).
#[must_use]
pub fn wants_objects(kind: ObjectKind) -> bool {
    if !crate::site::active() || CLOSING.get() {
        return false;
    }
    // A call from inside a mod's hook finds the session taken: nothing listens from there.
    THREAD_STATE.with(|tls| {
        tls.session.try_borrow().is_ok_and(|session| session.as_ref().is_some_and(|s| s.mods.wants_objects(kind)))
    })
}

/// One committed change of an object; `change` builds it only when a mod listens to its kind (the engine asks
/// [`wants_objects`] first, which keeps the check out of its hot path).
pub fn object_changed(change: impl FnOnce() -> ObjectChange) {
    if !crate::site::active() || CLOSING.get() {
        return;
    }
    crate::site::with_session(|mods, world, out| {
        lend(mods.object_state());
        let change = change();
        mods.object_changed(world, &change, out);
    });
}

/// The restore pass after a city opened: every live object (lots before the buildings on them), each delivered as
/// `Restored`, and the saved objects no longer there as `Removed`.
pub fn objects_restored(live: &[ObjectChange]) {
    crate::site::with_session(|mods, world, out| {
        lend(mods.object_state());
        mods.objects_restored(world, live, None, out);
    });
}

/// The saved id of the live object `object` (a lot, or the building on it), for `WorldView::saved_id`; `None` when
/// the host gave the object no id. From inside a mod call (the session is taken for its length) the identities the
/// session lent answer, so a mod's `Holder::Lot`/`Holder::Occupant` attachment finds its key.
#[must_use]
pub fn saved_object_id(object: ObjRef) -> Option<u64> {
    let installed = THREAD_STATE.with(|tls| {
        let session = tls.session.try_borrow().ok()?;
        let mods = &session.as_ref()?.mods;
        lend(mods.object_state());
        Some(mods.saved_object_id(object))
    });
    installed.unwrap_or_else(|| lent_saved_id(object))
}

/// The open city's identities as the host record `avenue.object_ids` saves them; `None` when there is nothing to
/// save (no session, or no id was ever given), so a vanilla save stays as it was.
#[must_use]
pub fn object_ids_record() -> Option<Vec<u8>> {
    crate::site::with_mods(|mods| mods.object_ids_record()).flatten()
}

/// A city opened (or a new one was made, with `None`): the identities its save held. Bytes that do not decode leave
/// none, and the reason is given back for the game's log.
pub fn open_object_ids(record: Option<&[u8]>) -> Result<(), String> {
    crate::site::with_mods(|mods| {
        lend(mods.object_state());
        mods.open_object_ids(record)
    })
    .unwrap_or(Ok(()))
}

/// The engine's walk of the open city's live objects (lots, then the buildings on them, each as a `Restored`
/// change), for the restore pass of a mod enabled or reloaded live; `None` takes it away. Set by the game on the
/// thread that runs the simulator.
pub fn set_object_walk(walk: Option<fn() -> Vec<ObjectChange>>) {
    OBJECTS.with(|objects| objects.walk.set(walk));
}

/// The engine's walk of the live objects (empty while the game set none); the identities `objects` holds are lent from
/// then on, since a live enable runs inside the session's own call.
pub(crate) fn walk_objects(objects: &ObjectState) -> Vec<ObjectChange> {
    lend(objects);
    OBJECTS.with(|o| o.walk.get()).map(|walk| walk()).unwrap_or_default()
}

/// What the object sites keep on the thread beside the session: the engine's walk, and the identities of the
/// installed session's runtime, lent so that `WorldView::saved_id` still answers while a mod call has the session.
struct Objects {
    walk: Cell<Option<fn() -> Vec<ObjectChange>>>,
    /// Weak: a runtime dropped (uninstalled) lends nothing.
    lent: RefCell<Weak<Mutex<ObjectIds>>>,
}

thread_local! {
    static OBJECTS: Objects = const { Objects { walk: Cell::new(None), lent: RefCell::new(Weak::new()) } };
}

/// Lends the identities `objects` holds (a pointer compare when they already are).
fn lend(objects: &ObjectState) {
    let shared = objects.shared_ids();
    OBJECTS.with(|o| {
        if o.lent.borrow().as_ptr() != Arc::as_ptr(shared) {
            *o.lent.borrow_mut() = Arc::downgrade(shared);
        }
    });
}

/// The saved id of `object` from the lent identities: the answer while a mod call has the session. `None` when they
/// are in use on this very thread (an identity being given), or when no runtime lent any.
fn lent_saved_id(object: ObjRef) -> Option<u64> {
    let ids = OBJECTS.with(|o| o.lent.borrow().upgrade())?;
    let ids = ids.try_lock().ok()?;
    ids.get(object).map(|key| key.saved)
}

#[cfg(test)]
mod tests {
    use avenue_mod_api::{CellXZ, ChangeKind};

    use super::*;

    /// Behaviour: with no session on the thread every object site is inert: nothing listens, the change is never
    /// built, no id exists and there is no record to save.
    /// Why: the engine calls these from its choke points in every game, modded or not.
    #[test]
    fn without_a_session_the_object_sites_do_nothing() {
        for kind in ObjectKind::ALL {
            assert!(!wants_objects(kind));
        }
        object_changed(|| unreachable!("no change is built without a session"));
        assert_eq!(saved_object_id(ObjRef::from_raw(1)), None);
        assert_eq!(object_ids_record(), None);
        assert_eq!(open_object_ids(Some(&[1, 2, 3])), Ok(()));
        objects_restored(&[ObjectChange {
            kind: ObjectKind::Lot,
            change: ChangeKind::Restored,
            holder: ObjRef::from_raw(1),
            live: ObjRef::from_raw(1),
            type_id: 0,
            cell: CellXZ { x: 0, z: 0 },
        }]);
    }
}
