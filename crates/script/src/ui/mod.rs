//! `UIScript`: LEGACY UI scripts -> windows.

pub mod legacy_control;
pub mod service;
pub mod vocabulary_table;
pub mod win;

pub use legacy_control::LegacyControl;
pub use service::{ScriptResources, ScriptableControlSet, UIScriptService};
pub use win::{WinDesc, WinHost, WinId, WinProp, WinTree};
