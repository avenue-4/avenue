//! Typed lookups of the system services the audio classes use.
//!
//! Each helper names one service and asks the game context for it as the view the caller works
//! with, so the numeric service IDs live here and nowhere else in the audio classes' logic.

use std::rc::Rc;

use av_api::prelude::ctx;
use av_iface::AudioScapeManagerInterface;
use framework::object::InterfaceId;

/// Service ID of the sound system.
const SID_SND_SYS: u32 = 600_755_104;
/// Service ID of the sound manager.
const SID_SND_MGR: u32 = 452_484_091;

/// The sound system, as the view `I` of it; `None` when it is not registered.
pub(crate) fn snd_sys<I: InterfaceId + framework::concrete_slot::Role + ?Sized>() -> Option<Rc<I>> {
    ctx().service::<I>(SID_SND_SYS)
}

/// The sound manager, as the view `I` of it; `None` when it is not registered.
pub(crate) fn snd_mgr<I: InterfaceId + framework::concrete_slot::Role + ?Sized>() -> Option<Rc<I>> {
    ctx().service::<I>(SID_SND_MGR)
}

/// The audio scape manager; `None` when it is not registered.
pub(crate) fn scape_manager() -> Option<Rc<dyn AudioScapeManagerInterface>> {
    ctx().try_audio_scape_manager()
}
