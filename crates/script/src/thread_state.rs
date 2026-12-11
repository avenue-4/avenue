//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::lua::script_server::LuaThreadData;

pub(crate) struct ThreadState {
    // lua::script_server
    /// The script that `on_tick` is currently resuming: its id (what the running-script ID query reports meanwhile) and its `LuaThreadData`, boxed in `scripts` so its address stays stable while it runs.
    /// Unlike the original game, the server is kept in a `RefCell` borrowed for the whole tick, so a command a running script sends (such as setting auto-yield) cannot borrow it again. It reads the running script here instead ([`running_script_id`],
    /// [`set_running_script_auto_yield`]).
    pub(crate) running: std::cell::Cell<(i32, *const LuaThreadData)>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            running: std::cell::Cell::new((-1, std::ptr::null())),
        }
    };
}
