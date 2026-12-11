//! The slot that holds the game's hosts for the length of one call. This file holds the crate's only `unsafe`.

use avenue_mod_api::{DrawHost, SimHost, SimView};
use wasmtime::Store;

use super::imports::State;

/// What a guest's imports may reach during one call.
pub(crate) enum Lend<'a> {
    Sim(&'a mut dyn SimHost),
    View(&'a dyn SimView),
    Draw(&'a mut dyn DrawHost),
}

/// Holds a [`Lend`] with its lifetime erased. It is filled only while a [`Lent`] guard is alive.
pub(crate) struct Slot(Option<Lend<'static>>);

// SAFETY: the slot is empty whenever the store is at rest (the guard empties it before `call` returns), and the
// store is moved between threads only at rest. The hosts inside are never touched from another thread.
unsafe impl Send for Slot {}

impl Slot {
    pub(crate) fn empty() -> Slot {
        Slot(None)
    }

    /// The sim host, when the call lent one.
    pub(crate) fn sim(&mut self) -> Option<&mut dyn SimHost> {
        match &mut self.0 {
            Some(Lend::Sim(host)) => Some(&mut **host),
            _ => None,
        }
    }

    /// The read-only view, from a sim host or a view.
    pub(crate) fn view(&self) -> Option<&dyn SimView> {
        match &self.0 {
            Some(Lend::Sim(host)) => Some(&**host),
            Some(Lend::View(view)) => Some(*view),
            _ => None,
        }
    }

    /// The draw host, when the call lent one.
    pub(crate) fn draw(&mut self) -> Option<&mut dyn DrawHost> {
        match &mut self.0 {
            Some(Lend::Draw(host)) => Some(&mut **host),
            _ => None,
        }
    }
}

/// The store while a lend is in it. Dropping it empties the slot, on every path out of the call.
pub(crate) struct Lent<'s> {
    store: &'s mut Store<State>,
}

impl std::ops::Deref for Lent<'_> {
    type Target = Store<State>;
    fn deref(&self) -> &Store<State> {
        self.store
    }
}

impl std::ops::DerefMut for Lent<'_> {
    fn deref_mut(&mut self) -> &mut Store<State> {
        self.store
    }
}

impl Drop for Lent<'_> {
    fn drop(&mut self) {
        self.store.data_mut().lend.0 = None;
    }
}

/// Puts `lend` in the store's slot until the returned guard is dropped; `'b: 's` keeps the hosts alive at least
/// as long as the guard.
pub(crate) fn lend<'s, 'b: 's>(store: &'s mut Store<State>, lend: Lend<'b>) -> Lent<'s> {
    // No safe design exists here: the store's data must be `'static`, so it cannot name the lifetime of hosts
    // borrowed for one call, and the hosts are borrowed trait objects that cannot be moved or shared into it.
    // This is the single place where that lifetime is erased; the guard is what makes it sound.
    // SAFETY: only the lifetime changes. The guard returned below borrows the store for `'s <= 'b` and its `Drop`
    // empties the slot, so no erased reference is read after the hosts it points to are gone.
    let erased = unsafe { std::mem::transmute::<Lend<'b>, Lend<'static>>(lend) };
    store.data_mut().lend.0 = Some(erased);
    Lent { store }
}
