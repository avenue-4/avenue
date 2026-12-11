//! Avenue's moddable UI layer, independent of the engine that draws it.
//!
//! The game publishes a typed [`UiStateSnapshot`] each frame; themes are folders of CSS and HTML templates stacked
//! over the built-in Core ([`ThemeSet`]); the [`Renderer`] turns both into an abstract tree, whose changes
//! ([`TreePatch`]) go to a [`UiBackend`]; clicks come back as typed [`UiCall`]s. A [`UiSession`] ties it together.
//!
//! This crate has no rendering or windowing dependency: a backend lives in its own crate.

pub mod backend;
pub mod call;
pub mod expr;
pub mod render;
pub mod session;
pub mod state;
pub mod template;
pub mod theme;
pub mod tree;

pub use backend::{
    Disposition, HoverTip, InputResult, PointerButton, QueryNode, Rect, Region, Size, UiBackend, UiInput, UiKey,
    UiLayer,
};
pub use call::{
    AdvisorAction, BudgetKind, CityMode, CompatAction, DealAction, GameCommand, LoanAction, MySimAction, RegionAction,
    UiAction, UiCall,
};
pub use render::{MAX_RENDER_NODES, MAX_RENDER_VISITS, MAX_TREE_DEPTH, Renderer};
pub use session::UiSession;
pub use state::{UiPatch, UiStateSnapshot};
pub use theme::{
    CONSOLE_ALIAS, DEFAULT_THEME, FALLBACK_THEME, FontAsset, StyleSheet, ThemeAsset, ThemeManifest, ThemeSet, UiError,
    compile_scss, resolve_asset_path,
};
pub use tree::{Element, Node, PatchOp, TreePatch};
