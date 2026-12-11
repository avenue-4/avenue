//! The two-slot init/shutdown interface that a COM object answers when its owner starts and stops it.
//! The audio director and the audio semaphore manager query their objects for this interface, then call its Init slot (slot 3) on startup and its Shutdown slot (slot 4) on shutdown.
//! This is a interface whose eventual home is `av_api::gz`. It lives here until that crate opens, so that av_audio and the test facade name the same trait.

use crate::Object;

/// Interface ID that the semaphore manager, event handler and listener match against when answering an interface lookup request for the init/shutdown interface.
pub const IID_IGZ_INIT_SHUTDOWN: u32 = 0x89e5_1472;

/// Start-up and shut-down calls, both returning `bool`.
pub trait InitShutdown: Object {
    fn init(&self) -> bool;
    fn shutdown(&self) -> bool;
}
crate::interface_id!(dyn InitShutdown = IID_IGZ_INIT_SHUTDOWN);
