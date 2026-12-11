//! Window state flag bits. Names follow the UI script flag vocabulary where one exists; the others are named after what the window does with them.
//! Window is shown: set by show, cleared by hide, and reported by the visibility check.

/// Shown (ShowWindow/HideWindow/IsVisible). `winflag_visible`
pub const VISIBLE: u32 = 0x1;
/// Accepts input (`IsEnabled`). `winflag_enabled`
pub const ENABLED: u32 = 0x2;
/// Composite with alpha blending. `winflag_alphablend`
pub const ALPHA_BLEND: u32 = 0x4;
/// Modulate with the shade colour (`SetShadeColor`).
pub const SHADE: u32 = 0x8;
/// Fade in/out on show/hide (needs a private buffer: `0x1_0020`).
pub const FADE: u32 = 0x20;
/// `winflag_moveable`
pub const MOVEABLE: u32 = 0x100;
/// `winflag_sizeable`
pub const SIZEABLE: u32 = 0x200;
/// Not a Window flag: WinGenDlg and WinMsgBox set it while the
/// dialog is being dragged.
pub const FLAG_0X400: u32 = 0x400;
/// Z-order can change (ChildToFront/ChildToBack only move children that
/// have it; `SortChildren` keeps them in place). `winflag_sortable`
pub const SORTABLE: u32 = 0x800;
/// Set by `DoModalWin` for the duration of the modal loop.
pub const MODAL: u32 = 0x1000;
/// Init/Shutdown guard.
pub const INITIALIZED: u32 = 0x4000;
/// Can take the keyboard focus (`SetFocus`). `winflag_acceptfocus`
pub const ACCEPT_FOCUS: u32 = 0x8000;
/// Draws into its own offscreen buffer. `winflag_pbuff`
pub const PRIVATE_BUFFER: u32 = 0x1_0000;
/// The private buffer has a transparent colour. `winflag_pbufftrans`
pub const PRIVATE_BUFFER_TRANSPARENT: u32 = 0x20000;
/// Erase the private buffer to the transparent colour before painting
/// (with 0x20000). `winflag_pbufferase`
pub const PRIVATE_BUFFER_ERASE: u32 = 0x40000;
/// Hit tests look at the private buffer's pixel transparency
/// (`IsPointInWindow`*Coordinates). `winflag_mousetrans`
pub const MOUSE_TRANSPARENT: u32 = 0x80000;
/// Private buffer in video memory. `winflag_pbuffvid`
pub const PRIVATE_BUFFER_VIDEO: u32 = 0x10_0000;
/// Skipped by the cursor hit test (`GetChildWindowFromCursorPoint`,
/// `ProcessCursorMessage`). `winflag_ignoremouse`
pub const IGNORE_MOUSE: u32 = 0x200000;
/// The private buffer holds a painted frame: set after painting, cleared on both show and hide. `PrivateBuffer(false)` spawns a fade window only when this flag is set.
pub const PRIVATE_BUFFER_DIRTY: u32 = 0x400000;
/// Queued in the window manager's plot strategy this frame.
pub const PLOT_QUEUED: u32 = 0x4000000;
/// Draws straight to the screen buffer, outside its parent's composite;
/// `SetBufferToDrawTo` stops walking up at it.
pub const DRAW_ROOT: u32 = 0x8000000;

/// Window ctor: 35075 = VISIBLE | ENABLED | MOVEABLE | SORTABLE | `ACCEPT_FOCUS`.
pub const DEFAULT_FLAGS: u32 = 35075;
