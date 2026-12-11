//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::site::Session;
use std::cell::RefCell;

pub(crate) struct ThreadState {
    // site
    /// Boxed, so the take and put back of every site call move a pointer, not the whole session.
    pub(crate) session: RefCell<Option<Box<Session>>>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            session: RefCell::new(None),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The size of what one slot holds.
    fn slot_size<T>(_: &RefCell<Option<T>>) -> usize {
        size_of::<Option<T>>()
    }

    /// Behaviour: the site's session slot holds a pointer. Why: every site call takes the session out and puts it
    /// back; a boxed session makes that a pointer move instead of a copy of the whole runtime.
    #[test]
    fn site_session_is_boxed() {
        THREAD_STATE.with(|tls| assert_eq!(slot_size(&tls.session), size_of::<usize>()));
    }
}
