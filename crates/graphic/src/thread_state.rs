//! This crate's thread-confined globals, gathered in one struct. Each thread that touches one of
//! them gets its own `ThreadState`, the same scope the separate `thread_local!` statics had; every
//! field keeps the `Cell`/`RefCell` and the initial value its static had.

use crate::simgl::graphic_system::DisplayMetrics;
use std::cell::Cell;
use std::cell::OnceCell;

pub(crate) struct ThreadState {
    // simgl::graphic_system
    /// Desired startup display metrics: 640×480 at 16 bits per pixel.
    pub(crate) desired_metrics: Cell<DisplayMetrics>,
    /// mbDesiredWindowedMode (data: 0).
    pub(crate) desired_windowed: Cell<bool>,
    /// mbDesiredPreferFlipping (data: 1).
    pub(crate) desired_prefer_flipping: Cell<bool>,
    /// mbDesiredUse3DAccelleration (data: 1).
    pub(crate) desired_use_3d: Cell<bool>,
    /// mDesiredExtraVRAMForTextures.
    pub(crate) desired_extra_vram: Cell<u32>,
    /// The UI orthographic matrix the UI rendering mode switch uses: built once, from the viewport
    /// of the first call, and reused afterwards.
    pub(crate) ui_ortho: OnceCell<[f32; 16]>,
    // simgl::screen_buffer
    /// See [`set_presented_by_compositor`].
    pub(crate) presented_by_compositor: Cell<bool>,
    // wgpu_driver::render
    /// Set once this thread's thread-local destructors have begun.
    pub(crate) tearing_down: std::cell::Cell<bool>,
}

thread_local! {
    pub(crate) static THREAD_STATE: ThreadState = const {
        ThreadState {
            desired_metrics: Cell::new(DisplayMetrics::new(640, 480, 16)),
            desired_windowed: Cell::new(false),
            desired_prefer_flipping: Cell::new(true),
            desired_use_3d: Cell::new(true),
            desired_extra_vram: Cell::new(0),
            ui_ortho: OnceCell::new(),
            presented_by_compositor: Cell::new(false),
            tearing_down: std::cell::Cell::new(false),
        }
    };
}
