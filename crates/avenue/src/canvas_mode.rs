//! The screen size from graphic system init to the window, in boot order:
//! 1. After the intro movie, the largest window is the main display's usable bounds minus the intro window's borders and 32 extra pixels of height ([`window_max_sizes`]).
//! 2. Startup preferences are applied: the resolution and full screen flag (with the `-r`, `-f` and `-w` switches already applied) become the graphic system's desired metrics.
//! 3. Graphic system init clamps the size to the largest window, applies the Mac build's 640x480 / 1024x768 swap, and sets the canvas rect.
//! 4. Canvas init sets the area and picks the driver's first video mode of that canvas size whose full screen flag matches the graphic system's and whose depth matches the screen pixel format's ([`canvas_init`]). It then sets that mode. Windowed: an SDL window of that size with only `SDL_WINDOW_OPENGL`, so it is not high-DPI and a Retina display shows it at its logical size. Full screen: an `SDL_WINDOW_FULLSCREEN_DESKTOP` window, with the mode scaled to the display by its scale factors.
//!    Port plumbing: the GL back buffer of that window is three pieces here (the `Window` software screen, the wgpu driver's back buffer, and the winit window), created before the framework starts. [`canvas_init`] gives the driver its mode, and the front end's hook ([`set_screen_hook`]) resizes the other two.

use std::cell::RefCell;
use std::rc::Rc;

use graphic::simgl::driver::{GDMode, GDriverInterface};
use graphic::simgl::graphic_system::{GraphicSystem2Interface, GraphicSystemImpl};

/// What the front end does with the mode the canvas set: (width, height, full screen).
pub type ScreenHook = Rc<dyn Fn(u32, u32, bool)>;

thread_local! {
    static SCREEN_HOOK: RefCell<Option<ScreenHook>> = const { RefCell::new(None) };
}

/// The front end's part of `MacDisplay::SetupDisplay`: called by [`canvas_init`] once the driver
/// took the mode.
pub fn set_screen_hook(f: Option<ScreenHook>) {
    SCREEN_HOOK.with(|h| *h.borrow_mut() = f);
}

/// The first screen's usable rectangle (without the menu bar and the Dock) as
/// `(x, y, width, height)` in points, with the origin at the top left of the main display like
/// the window positions. `None` where the OS has no such notion (everything but macOS) or when the
/// screen cannot be read; callers then fall back to the monitor's bounds.
#[cfg(target_os = "macos")]
pub fn usable_rect() -> Option<(i32, i32, i32, i32)> {
    use framework::cast::*;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::NSRect;
    let class = AnyClass::get(c"NSScreen")?;
    // SAFETY: +[NSScreen screens] returns an NSArray (or nil).
    let screens: Option<Retained<AnyObject>> = unsafe { msg_send![class, screens] };
    let screens = screens?;
    // SAFETY: -[NSArray firstObject] returns an object or nil.
    let main: Option<Retained<AnyObject>> = unsafe { msg_send![&*screens, firstObject] };
    let main = main?;
    // SAFETY: -[NSScreen frame] and -[NSScreen visibleFrame] return an NSRect.
    let full: NSRect = unsafe { msg_send![&*main, frame] };
    // SAFETY: as above.
    let vis: NSRect = unsafe { msg_send![&*main, visibleFrame] };
    if vis.size.width <= 0.0 || vis.size.height <= 0.0 {
        return None;
    }
    // Cocoa's origin is the bottom left; the window positions count from the top left.
    let top = full.origin.y + full.size.height - (vis.origin.y + vis.size.height);
    Some((
        (vis.origin.x - full.origin.x).trunc_sat::<i32>(),
        top.trunc_sat::<i32>(),
        vis.size.width.trunc_sat::<i32>(),
        vis.size.height.trunc_sat::<i32>(),
    ))
}

/// See the macOS version: other systems report no usable rectangle.
#[cfg(not(target_os = "macos"))]
pub fn usable_rect() -> Option<(i32, i32, i32, i32)> {
    None
}

/// The window borders `SDL_GetWindowBordersSize` reports: top, left, bottom, right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Borders {
    pub top: i32,
    pub left: i32,
    pub bottom: i32,
    pub right: i32,
}

/// The largest window, as set after the intro movie. The main display's usable bounds (without the menu bar and Dock, in points) are read from SDL. The border sizes are then set so that horizontal borders are left + right and vertical borders are top + 32 + bottom, keeping the usable width minus the horizontal borders by the usable height minus the vertical borders ([`window_max_sizes`]).
/// A full screen intro window has no borders. When the usable bounds cannot be read, the call is skipped and the statics keep their zero value; the port's caller then passes the display's size instead.
pub fn window_max_sizes(usable: (i32, i32), b: Borders) -> (i32, i32) {
    let (l, t) = (b.right + b.left, b.top + 0x20 + b.bottom);
    (usable.0 - l, usable.1 - t)
}

/// The search for the canvas video mode: the first driver video mode whose width and height match the canvas's, whose full screen flag equals the graphic system's `IsFullScreenMode`, and whose depth equals the screen pixel format's flags masked with `0x3f`.
pub fn pick_canvas_video_mode(
    modes: impl IntoIterator<Item = GDMode>,
    w: u32,
    h: u32,
    full_screen: bool,
    bits: u32,
) -> Option<u32> {
    modes
        .into_iter()
        .position(|m| m.width == w && m.height == h && m.full_screen == full_screen && m.depth == bits)
        .map(framework::cast::IntCast::trunc::<u32>)
}

/// This exists only in Avenue, for live play at the owner's request (2026-12-02): it sets the
/// smallest and largest desktop sizes (in points) the front end takes as the startup resolution
/// ([`native_startup_resolution`]).
/// Below the floor the game's panels do not fit; above the ceiling the UI is too small to use.
pub const NATIVE_RES_MIN: (u32, u32) = (1024, 768);
pub const NATIVE_RES_MAX: (u32, u32) = (4096, 2160);

/// This exists only in Avenue and applies to live play only: automated and deterministic runs never call this.
/// It uses the display's own logical size as the startup resolution, so the game's screen matches the display 1:1.
/// Full screen avoids stretching a 4:3 mode over a wide display.
/// Windowed, the graphic system's init still clamps it to the largest window.
/// Returns `None` outside [`NATIVE_RES_MIN`]..=[`NATIVE_RES_MAX`], in which case the preferences and the Mac 640x480 / 1024x768 swap decide as usual.
pub fn native_startup_resolution(desktop: (u32, u32)) -> Option<(u32, u32)> {
    let (w, h) = desktop;
    if let Some(fitted) = letterbox_resolution(desktop) {
        return Some(fitted);
    }
    let inside =
        (NATIVE_RES_MIN.0..=NATIVE_RES_MAX.0).contains(&w) && (NATIVE_RES_MIN.1..=NATIVE_RES_MAX.1).contains(&h);
    inside.then_some(desktop)
}

/// The shortest logical desktop height the letterbox path ([`letterbox_resolution`]) accepts.
pub const LETTERBOX_MIN_HEIGHT: u32 = 540;

/// This exists only in Avenue. A wide desktop that is only too short for the panels (1080p at 150%
/// is 1280x720 logical, below [`NATIVE_RES_MIN`]'s 768) gets the smallest game screen of its own
/// aspect ratio that is [`NATIVE_RES_MIN`]'s height tall (1365x768 for 16:9). Full screen scales
/// that screen down to the display with its aspect ratio kept, instead of stretching a 4:3 size.
/// `None` when the desktop is not short but wide enough (width at least [`NATIVE_RES_MIN`]'s,
/// height from [`LETTERBOX_MIN_HEIGHT`] up to below its height), or the fitted width would pass [`NATIVE_RES_MAX`].
pub fn letterbox_resolution(desktop: (u32, u32)) -> Option<(u32, u32)> {
    let (w, h) = desktop;
    if w < NATIVE_RES_MIN.0 || !(LETTERBOX_MIN_HEIGHT..NATIVE_RES_MIN.1).contains(&h) {
        return None;
    }
    let fitted = (u64::from(w) * u64::from(NATIVE_RES_MIN.1)).div_ceil(u64::from(h));
    let fitted = u32::try_from(fitted).ok().filter(|&fw| fw <= NATIVE_RES_MAX.0)?;
    Some((fitted, NATIVE_RES_MIN.1))
}

/// This exists only in Avenue. The monitor's video modes are physical pixels while the desktop size the game works
/// with is logical (physical divided by the monitor's scale factor). At 125% or 150% the Options dialog would list
/// sizes bigger than the screen. Each mode `(width, height, bits)` is divided by `scale` (rounded), the modes
/// larger than the logical `size` are dropped, and equal sizes of the same depth are listed once, in order.
pub fn logical_display_modes(
    modes: impl IntoIterator<Item = (u32, u32, u16)>,
    size: (u32, u32),
    scale: f64,
) -> Vec<(u32, u32, u16)> {
    use framework::cast::*;
    let scale = if scale.is_finite() && scale >= 1.0 { scale } else { 1.0 };
    let mut out: Vec<(u32, u32, u16)> = Vec::new();
    for (w, h, bits) in modes {
        let lw = (f64::from(w) / scale).round().trunc_sat::<u32>();
        let lh = (f64::from(h) / scale).round().trunc_sat::<u32>();
        if lw == 0 || lh == 0 || lw > size.0 || lh > size.1 || out.contains(&(lw, lh, bits)) {
            continue;
        }
        out.push((lw, lh, bits));
    }
    out
}

/// This exists only in Avenue: `(w, h, 32)` is added to the display modes the driver lists when no
/// mode has that size, so the canvas's search ([`pick_canvas_video_mode`]) finds a full screen mode
/// at the native resolution even when the display's mode list lacks its logical size.
pub fn ensure_display_mode(modes: &mut Vec<(u32, u32, u32)>, w: u32, h: u32) {
    if !modes.iter().any(|&(mw, mh, d)| mw == w && mh == h && d == 32) {
        modes.push((w, h, 32));
    }
}

fn driver_modes(d: &dyn GDriverInterface) -> Vec<GDMode> {
    (0..d.count_video_modes()).filter_map(|i| d.get_video_mode_info(i)).collect()
}

/// Canvas service Init. It runs after the graphic system's Init (priority 1500000, before the canvas's 1249999). It calls Init with the graphic system's canvas rect, then sets the matching mode ([`pick_canvas_video_mode`]) with SetVideoMode(index, window proc, false, page flipping enabled) and gives the window that size ([`set_screen_hook`]).
/// If no mode matches, it returns false: the canvas init shuts down and fails.
/// Once the mode is set, the canvas announces itself to its subscribers (the graphic system and the window manager): the window-created message, then the init message.
/// Port: without a graphic system or a driver (as in headless unit boots that provide neither) there is no window to make, so Init succeeds and announces nothing.
pub fn canvas_init(canvas: &graphic::simgl::canvas::WindowCanvas) -> bool {
    let Some(gs) = graphic::services::get::<Rc<GraphicSystemImpl>>(graphic::ids::SERVICE_GZGRAPHICSYSTEM) else {
        return true;
    };
    let Some(d) = gs.gdriver() else { return true };
    let r = gs.canvas_rect();
    let (w, h) = ((r.right - r.left).max(0).cast_unsigned(), (r.bottom - r.top).max(0).cast_unsigned());
    let full = gs.is_full_screen_mode();
    let bits = gs.screen_pixel_format().flags & 0x3f;
    let Some(i) = pick_canvas_video_mode(driver_modes(&*d), w, h, full, bits) else {
        crate::log_line!("avenue: cGZCanvasW32::Init: the driver has no {w}x{h}x{bits} mode (full screen {full})");
        return false;
    };
    let flip = GraphicSystem2Interface::is_page_flipping_enabled(&*gs);
    if !d.set_video_mode(i.cast_signed(), std::ptr::null_mut(), false, flip) {
        crate::log_line!("avenue: cGZCanvasW32::Init: SetVideoMode({i}) failed for {w}x{h}");
        return false;
    }
    if let Some(f) = SCREEN_HOOK.try_with(|x| x.borrow().clone()).ok().flatten() {
        f(w, h, full);
    }
    canvas.post_init();
    true
}

/// The front end's screen at the canvas size: the `Window` screen buffer, the main window's area, and the event queue's canvas rect, all taken from the canvas area. Used by [`set_screen_hook`].
pub fn resize_gzwin_screen(
    gs: &av_win::graphic_bind::GGraphicSystem,
    queue: &av_win::platform::WinEventQueue,
    w: u32,
    h: u32,
) {
    if !gs.resize_screen(w, h) {
        crate::log_line!("avenue: no {w}x{h} screen buffer");
        return;
    }
    if let Some(main) = av_win::services::wm().and_then(|wm| wm.get_main_window()) {
        main.set_area(0, 0, w.cast_signed(), h.cast_signed());
    }
    queue.set_canvas_rect(framework::math::Rect::new(0, 0, w.cast_signed(), h.cast_signed()));
}

#[cfg(test)]
mod tests;
