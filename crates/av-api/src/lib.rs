//! av_iface: the COM interfaces of the original game, the
//! class faces, static-class slots and the value types they pass, under every game crate.
//! Conventions (ownership, parameter mapping, names): docs/ARCHITECTURE.md.

#![deny(unsafe_op_in_unsafe_fn)]
// Nested types are named with the owning type's name first, joined by an underscore, so a nested `VacateReason` of the lot interface becomes `Lot_VacateReason`. These names trip the camel-case lint, which is why it is allowed for this file.
#![allow(non_camel_case_types)]

// Frozen fakes in another crate still import this crate as `use av_iface::*`, its previous name.
#[cfg(test)]
extern crate self as av_iface;

/// Typed slots live in the framework crate so the engine crates below this one can use them too.
pub use framework::concrete_slot;
pub mod advisors_api;
pub mod app;
pub mod audio;
pub mod automata_api;
pub mod disasters;
pub mod effects;
pub mod gz;
/// IDs shared by more than one module of App (moved from avenue, step 3a).
pub mod ids;
/// The Persist interfaces the app calls, slot by slot (moved from avenue, step 3a).
pub mod iface;
pub mod lib_api;
pub mod msg;
pub mod networks;
pub mod res;
pub mod s3dlib;
pub mod safe_list;
pub mod sclua;
pub mod services;
pub mod sim;
pub mod sl;
pub mod types;
pub mod ui_api;
pub mod unknown_list;
pub mod world_translate;

/// What a game module brings in with one `use av_api::prelude::*`: the context of the game thread
/// and its accessors (`ctx().lot_manager()`, `ctx().service::<dyn I>(sid)`, `ctx().create::<dyn
/// I>(clsid)`), the typed the interface lookup, and the typed message API (`ctx().ms2().send(&M {..})`,
/// `subscriptions!`, `match_msg!`). docs/ARCHITECTURE-TARGET.md sections 2 to 4.
pub mod prelude {
    pub use crate::msg::{
        MessageId, MessageRef, MessageServer2Ext, Subscriptions, TargetRef, match_msg, subscriptions,
    };
    pub use crate::services::{Ctx, SlFn, ctx, enter};
    pub use framework::Object;
    pub use framework::class_registry::ClsId;
    pub use framework::object::InterfaceId;
    pub use framework::object::RoleLookup;
}

pub use advisors_api::*;
pub use app::*;
pub use audio::*;
pub use automata_api::*;
pub use disasters::*;
pub use effects::*;
pub use gz::*;
pub use lib_api::*;
pub use networks::*;
pub use res::*;
pub use s3dlib::*;
pub use sclua::*;
pub use sim::*;
pub use types::*;
pub use ui_api::*;
pub use unknown_list::UnknownList;
