//! `Frame` `Window` — faithful port of `SimCity` 4's window system
//!: the window tree (Window), the window manager
//! (WinMgrBase / WinMgrW32: input routing capture > modal > main,
//! focus, deferred destroy, posted messages, key filters, modal loops), the
//! control manager (WinCtrlMgr), the controls and their notifications.
//!
//! The platform swap point is the canvas event queue (`platform`): on the
//! Mac, SDL events went through `SDLHandleEvent` and CanvasW32 into three
//! message targets of WinMgrW32; here winit events are translated into
//! the same messages (`winit_input`, feature `winit`). Drawing goes through
//! the DrawContextInterface / BufferInterface / FontInterface interfaces of `draw`, which
//! the Graphic crate implements.

pub mod com;
pub mod controls;
pub mod ctrl_mgr;
pub mod draw;
pub mod draw_support;
pub mod exposed;
pub mod fade;
pub mod flags;
#[cfg(feature = "graphic")]
pub mod graphic_bind;
pub mod headless;
pub mod html;
pub mod html_doc;
pub mod ids;
pub mod key_accelerator;
#[cfg(feature = "script")]
pub mod lua_script;
pub mod message;
pub mod mgr;
pub mod platform;
pub mod question;
pub mod rz;
#[cfg(feature = "script")]
pub mod script_host;
pub mod script_props;
pub mod services;
pub mod testing;
mod thread_state;
#[cfg(feature = "tools")]
pub mod tools_host;
pub mod types;
pub mod win;
#[cfg(feature = "winit")]
pub mod winit_input;
pub mod www;

pub use message::{Message, msg};
pub use mgr::WindowManager;
pub use win::{WinInterface, WinRef, Window};
