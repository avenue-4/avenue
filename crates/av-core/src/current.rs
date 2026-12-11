//! The context of the game thread.
//!
//! Unlike the original game, whose globals exist once per process, each thread here has one current
//! context. The game reads them only from the game thread; worker threads get data (ARCHITECTURE.md
//! "Multithreading"). The context is created empty on first use, and a test can enter its own.

use std::any::TypeId;
use std::cell::RefCell;
use std::rc::Rc;
use std::thread::LocalKey;

use crate::context::{Context, ServiceTable};
use crate::thread_state::THREAD_STATE;

/// The thread-local holder of the current context (`services!` declares one).
///
/// When the thread ends its destructor leaves the scopes in a stated order (view, city, app)
/// instead of letting 80 thread-locals go in an unspecified one, and the objects that die then
/// still find the context through [`current`] (docs/ARCHITECTURE-TARGET.md 2.4).
pub struct Current<S: ServiceTable> {
    cur: RefCell<Option<Rc<Context<S>>>>,
}

impl<S: ServiceTable> Current<S> {
    pub const fn new() -> Self {
        Current { cur: RefCell::new(None) }
    }

    fn get_or_init(&self) -> Rc<Context<S>> {
        if let Some(c) = self.cur.borrow().as_ref() {
            return c.clone();
        }
        let c: Rc<Context<S>> = Rc::new(Context::new());
        *self.cur.borrow_mut() = Some(c.clone());
        c
    }
}

impl<S: ServiceTable> Default for Current<S> {
    fn default() -> Self {
        Current::new()
    }
}

impl<S: ServiceTable> Drop for Current<S> {
    fn drop(&mut self) {
        let Some(c) = self.cur.get_mut().take() else { return };
        THREAD_STATE.with(|tls| tls.teardown.set(Some((TypeId::of::<S>(), Rc::as_ptr(&c).cast::<()>()))));
        c.leave_all();
        THREAD_STATE.with(|tls| tls.teardown.set(None));
        drop(c);
    }
}

/// The current context of this thread (made empty on first use).
///
/// While the thread ends, an object dropped by the teardown gets the context being torn down;
/// after it, an empty one (its writes are lost, as nothing can read them any more).
pub fn current<S: ServiceTable>(key: &'static LocalKey<Current<S>>) -> Rc<Context<S>> {
    if let Ok(c) = key.try_with(Current::get_or_init) {
        return c;
    }
    if let Some((ty, p)) = THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.teardown))
        && ty == TypeId::of::<S>()
    {
        let p = p.cast::<Context<S>>();
        // SAFETY: `p` comes from `Rc::as_ptr` of the context `Current::drop` holds alive until it
        // clears TEARDOWN; the count is raised before the second Rc is made.
        unsafe { Rc::increment_strong_count(p) };
        // SAFETY: the strong count was raised on the line above, so this Rc owns its own count.
        return unsafe { Rc::from_raw(p) };
    }
    Rc::new(Context::new())
}

/// Makes `ctx` the current context of this thread until the guard drops; the previous one comes
/// back then.
pub fn enter<S: ServiceTable>(key: &'static LocalKey<Current<S>>, ctx: Rc<Context<S>>) -> Entered<S> {
    let prev = key.with(|cur| cur.cur.replace(Some(ctx)));
    Entered { key, prev: Some(prev) }
}

/// See [`enter`].
pub struct Entered<S: ServiceTable> {
    key: &'static LocalKey<Current<S>>,
    // Outer `None`: already restored; inner `None`: no context was entered before.
    #[allow(clippy::option_option)]
    prev: Option<Option<Rc<Context<S>>>>,
}

impl<S: ServiceTable> Drop for Entered<S> {
    fn drop(&mut self) {
        let prev = self.prev.take().flatten();
        // The entered context is dropped after the holder is released (its objects may read it).
        let left = self.key.try_with(|cur| cur.cur.replace(prev)).ok().flatten();
        drop(left);
    }
}
