//! Platform cursor operations for the cursor code: show/hide, named cursors and system cursors, plus the hardware-cursor flag read by the run loop and event handling.
//! Lives next to the cursor code because that is its only caller.
//! Uses winit rather than Cocoa/SDL. The `AppKit` cursor calls become a [`PlatformCursorState`] that the game thread publishes and the window thread applies to the winit window ([`take_platform_cursor`], polled by the app's event loop). The window thread only ever `try_lock`s it, so it never waits on the game thread.
//! The named cursor map keeps each cursor's image bytes and hot spot instead of an `AppKit` cursor object.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// The system cursor shapes that [`asl_cocoa_set_system_cursor`] selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemCursor {
    /// `arrowCursor` (ids 0 and 7).
    Arrow,
    /// `operationNotAllowedCursor` (id 18).
    OperationNotAllowed,
    /// `IBeamCursor` (id 4).
    IBeam,
    /// `crosshairCursor` (id 5).
    Crosshair,
    /// `pointingHandCursor` (id 10).
    PointingHand,
}

/// Image of a named cursor: 8 bits per component, 32 bits per pixel, 32-bit little-endian ARGB with alpha not premultiplied, so the bytes are B, G, R, A. Stored with its hot spot.
#[derive(Clone, Debug, PartialEq)]
pub struct CursorImage {
    pub width: u32,
    pub height: u32,
    pub bytes_per_row: u32,
    /// `height` rows of `bytes_per_row` bytes.
    pub bgra: Vec<u8>,
    /// `initWithImage:hotSpot:`'s `CGPoint`.
    pub hot_spot: (f64, f64),
}

impl CursorImage {
    /// CGImageCreate(width, height, 8, 32, bytesPerRow, ..., provider of `data`): NULL when the
    /// row is shorter than `width` pixels or the provider holds less than the image (Quartz
    /// rejects both).
    pub fn create(width: u32, height: u32, bytes_per_row: u32, pixel_bytes: &[u8]) -> Option<CursorImage> {
        if width == 0 || height == 0 || u64::from(bytes_per_row) < u64::from(width) * 4 {
            return None;
        }
        let need = bytes_per_row as usize * (height as usize - 1) + width as usize * 4;
        if pixel_bytes.len() < need {
            return None;
        }
        Some(CursorImage { width, height, bytes_per_row, bgra: pixel_bytes.to_vec(), hot_spot: (0.0, 0.0) })
    }

    /// The pixels as tightly packed R, G, B, A rows (what a winit custom cursor takes).
    pub fn to_rgba(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.width as usize * self.height as usize * 4);
        for y in 0..self.height as usize {
            let row = &self.bgra[y * self.bytes_per_row as usize..];
            for x in 0..self.width as usize {
                let p = &row[x * 4..x * 4 + 4];
                out.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
            }
        }
        out
    }
}

/// The cursor `NSCursor` `set` last made current.
#[derive(Clone, Debug, PartialEq)]
pub enum CursorShape {
    System(SystemCursor),
    Named(Arc<CursorImage>),
}

/// What `AppKit` holds of the cursor: the current one and the `hide`/`unhide` level (the cursor is
/// visible at 0). `generation` grows at every change.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlatformCursorState {
    pub generation: u64,
    pub shape: Option<CursorShape>,
    pub hide_level: u32,
}

static PLATFORM: Mutex<PlatformCursorState> =
    Mutex::new(PlatformCursorState { generation: 0, shape: None, hide_level: 0 });

thread_local! {
    /// Count of hide requests made through [`hide_cursor`] and [`show_cursor`], never below 0.
    static HIDE_COUNT: Cell<i64> = const { Cell::new(0) };
    /// gMacHardwardCursorSet.
    static MAC_HARDWARE_CURSOR_SET: Cell<bool> = const { Cell::new(false) };
    /// GetNamedCursorMap()'s sNamedCursorMap (built once, `dispatch_once`).
    static NAMED_CURSORS: RefCell<BTreeMap<Vec<u8>, Arc<CursorImage>>> = const { RefCell::new(BTreeMap::new()) };
}

/// A change of the `AppKit` state, published for the window thread.
fn update(f: impl FnOnce(&mut PlatformCursorState)) {
    let mut s = PLATFORM.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&mut s);
    s.generation = s.generation.wrapping_add(1);
}

/// The `AppKit` state when it changed since `seen` (the generation the caller applied last).
/// `try_lock`: a busy lock answers None and the caller asks again on its next pass.
pub fn take_platform_cursor(seen: u64) -> Option<PlatformCursorState> {
    let s = PLATFORM.try_lock().ok()?;
    (s.generation != seen).then(|| s.clone())
}

/// The `AppKit` state now (tests).
pub fn platform_cursor() -> PlatformCursorState {
    PLATFORM.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

/// sHideCount.
pub fn hide_count() -> i64 {
    HIDE_COUNT.with(std::cell::Cell::get)
}

/// gMacHardwardCursorSet.
pub fn mac_hardware_cursor_set() -> bool {
    MAC_HARDWARE_CURSOR_SET.with(std::cell::Cell::get)
}

/// Writes gMacHardwardCursorSet.
pub fn set_mac_hardware_cursor_set(v: bool) {
    MAC_HARDWARE_CURSOR_SET.with(|c| c.set(v));
}

/// Decrements the hide count, floored at 0, then unhides the cursor. The platform hide level never goes below zero.
pub fn show_cursor() {
    HIDE_COUNT.with(|c| c.set((c.get() - 1).max(0)));
    update(|s| s.hide_level = s.hide_level.saturating_sub(1));
}

/// Increments the hide count and hides the cursor.
pub fn hide_cursor() {
    HIDE_COUNT.with(|c| c.set(c.get() + 1));
    update(|s| s.hide_level = s.hide_level.saturating_add(1));
}

/// Whether the display is in windowed mode. Taken from the graphic system's fullscreen flag, inverted. Without a graphic system no display is set up, so this is false.
pub fn is_window_mode() -> bool {
    ctx().try_gs().is_some_and(|gs| !gs.is_full_screen_mode())
}

/// Run-loop prologue: when windowed and the hardware cursor is enabled, shows the cursor. Installed with [`Framework::set_run_show_cursor`].
pub fn run_show_cursor() {
    if is_window_mode() && mac_hardware_cursor_set() {
        show_cursor();
    }
}

/// Stores a named cursor: builds an image from the given pixels with the given hot spot, and inserts it into the named cursor map under `name` (UTF-8), replacing any existing entry.
pub fn mac_add_named_cursor(name: &[u8], image: &CursorImage, hot_spot: (f64, f64)) {
    let mut cursor = image.clone();
    cursor.hot_spot = hot_spot;
    NAMED_CURSORS.with(|m| m.borrow_mut().insert(c_name(name), Arc::new(cursor)));
}

/// Makes the named cursor current. Returns false and does nothing if no cursor with that name is in the map.
pub fn mac_set_named_cursor(name: &[u8]) -> bool {
    let Some(c) = NAMED_CURSORS.with(|m| m.borrow().get(&c_name(name)).cloned()) else {
        return false;
    };
    update(|s| s.shape = Some(CursorShape::Named(c)));
    true
}

/// Selects a system cursor: 0 and 7 are the arrow, 18 operation-not-allowed, 4 the I-beam, 5 the crosshair, 10 the pointing hand. Any other id writes "Unexpected cursor" (no newline) to stderr.
pub fn asl_cocoa_set_system_cursor(id: u32) {
    let c = match id {
        0 | 7 => SystemCursor::Arrow,
        18 => SystemCursor::OperationNotAllowed,
        4 => SystemCursor::IBeam,
        5 => SystemCursor::Crosshair,
        10 => SystemCursor::PointingHand,
        _ => {
            use std::io::Write;
            let _ = std::io::stderr().write_all(b"Unexpected cursor");
            return;
        }
    };
    update(|s| s.shape = Some(CursorShape::System(c)));
}

/// The bytes of a C string (up to its first NUL).
fn c_name(name: &[u8]) -> Vec<u8> {
    name.iter().take_while(|&&c| c != 0).copied().collect()
}

#[cfg(test)]
pub(crate) fn reset_for_test() {
    HIDE_COUNT.with(|c| c.set(0));
    MAC_HARDWARE_CURSOR_SET.with(|c| c.set(false));
    NAMED_CURSORS.with(|m| m.borrow_mut().clear());
    let mut s = PLATFORM.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    s.shape = None;
    s.hide_level = 0;
}

/// The tests that touch the process-wide `AppKit` state run one at a time.
#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests;
