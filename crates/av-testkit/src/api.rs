//! What a facade test may name besides the facade: the interfaces with their methods and the
//! value types (docs/ARCHITECTURE-TARGET.md section 9, rule 2). They come from `av_api` and
//! `framework` (the old `av_iface` is a re-export shim), behind the same `av_testkit::api::*`.
//!
//! The same globs `av_api`'s root re-exports, without its module names: a `pub use
//! av_api::*` would bring the modules `av_api::av_sim`, `av_api::av_disasters`... and
//! shadow the domain crates of the same name in a test (`av_disasters::CLASSES` would resolve to
//! the interface module), and `sl`/`inject`, which a facade test does not name.

pub use framework::Object;
pub use framework::class_registry::ClsId;
pub use framework::init_shutdown::InitShutdown;
pub use framework::object::InterfaceId;
pub use framework::object::RoleLookup;
// The sound services the audio classes take from the framework: SndSysInterface (av_api::sl) and
// SndMgrInterface (av_win; its home is av_api::gz, a board note).
pub use av_api::sl::{SndEventStd, SndSysInterface};
pub use av_win::ctrl_mgr::SndMgrInterface;
pub use framework::message2::{Message2, MessageServer2Interface, MessageTarget2Interface};
// The message catalog and the typed bus API (docs/ARCHITECTURE-TARGET.md section 3): the
// catalog's types by name as `msg::CityPostInit`, the typed send/post/subscribe, the
// subscription lists and the typed dispatch.
pub use av_api::UnknownList;
pub use av_api::advisors_api::*;
pub use av_api::app::*;
pub use av_api::audio::*;
pub use av_api::automata_api::*;
pub use av_api::disasters::*;
pub use av_api::effects::*;
pub use av_api::gz::*;
pub use av_api::lib_api::*;
pub use av_api::msg;
pub use av_api::msg::{MessageId, MessageRef, MessageServer2Ext, Subscriptions, TargetRef, match_msg, subscriptions};
pub use av_api::networks::*;
pub use av_api::res::*;
pub use av_api::s3dlib::*;
pub use av_api::sclua::*;
pub use av_api::sim::*;
pub use av_api::types::*;
pub use av_api::ui_api::*;

// The services table and a record of slot writes (`av_api::services`, over `av_core`), and the slot-update functions of the city and view scopes.
pub use av_api::services::{SERVICES, Scope, SlFn, SlotInfo, SlotSet, sl_accessor};

pub use crate::{
    Class, Dat, FakeAdvisorSystem, FakeAnimationTickManager, FakeCity, FakeCommandServer, FakeDisasterInstance,
    FakeEffectsManager, FakeGrid, FakeOccupant, FakeOccupantManager, FakePropertyHolder, FakeSimulator, FakeValue,
    FakeWinApp, Msg, Original, Probe, Sent, World,
};
