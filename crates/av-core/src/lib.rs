//! `av_core`: the game context.
//!
//! Service pointers are process-wide globals in one namespace (about 80 across three scopes), written from ten lifecycle functions, from app creation through view shutdown. This crate holds them as one value:
//!
//! - [`Slot`]: one service pointer;
//! - [`Scope`], [`SlFn`], [`SlotInfo`]: the table row of a slot (its SL name, its scope, and the lifecycle functions that write it);
//! - [`Context`]: the slots of a [`ServiceTable`] plus the record of who wrote what ([`Recorder`], [`SlotSet`]), the scope teardown in a stated order, and the framework (`GetFramework()`, its tick and idle lists);
//! - [`Current`], [`current`], [`enter`]: the context of the game thread;
//! - [`services!`]: the macro that declares the table (the slot types are the game's interfaces, so the table is instantiated above this crate, in `av_iface::services`).
//!
//! Process-wide globals become one context per thread, entered on the game thread. The slots are strong `Rc`s; they become `Weak` slots in a later step.
//!
//! Not here yet, with room left for them: the message catalog and subscriptions (they go in `av_api::msg` over `framework::message2`). The typed system-service lookup and COM creation are here (`ctx().service`, `ctx().create`): the context is the one lookup registry of the system services (`sl::get_system_service`, `sl::system_service`, and `rz::get_system_service` read it; `link_framework` ties it to the framework's `RemoveSystemService`).

mod context;
pub mod cstr;
mod current;
mod macros;
mod slot;
mod table;

pub use context::{Context, ServiceTable, SystemRegistry};
pub use current::{Current, Entered, current, enter};
pub use slot::{ErasedSlot, Slot};
pub use table::{Recorder, Scope, SlFn, SlotInfo, SlotSet};

/// The framework the game runs on (`av_base::Framework`), re-exported for the macro's users.
pub use av_base::Framework;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_com;
mod thread_state;
