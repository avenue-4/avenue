//! macOS: the intro movie player, the App Nap switch, the window's text input switch and the exclusive display
//! capture, through the objc2 crates (`AVFoundation`, Quartz Core, `AppKit`, Foundation, Core Graphics).

use std::cell::Cell;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Once, OnceLock, Weak};

use avenue::intro_movie::{MoviePlayer, ScaleMode};
use framework::cast::*;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, Sel};
use objc2::{msg_send, sel};
use objc2_app_kit::{NSColor, NSView};
use objc2_av_foundation::{
    AVLayerVideoGravityResize, AVLayerVideoGravityResizeAspect, AVLayerVideoGravityResizeAspectFill, AVPlayer,
    AVPlayerItemStatus, AVPlayerLayer,
};
use objc2_foundation::{NSRange, NSString, NSURL};
use objc2_quartz_core::CAAutoresizingMask;
use winit::window::Window;

/// Core Graphics is read directly on the Mac (`avenue::os::main_display_modes)`: nothing to seed.
pub fn seed_display_modes(_window: &Window) {}

// ---- Application icon ----------------------------------------------------------------------------------------------

/// This exists only in Avenue. The game runs as a bare executable, without an app bundle, so the Dock and the app
/// switcher show the generic executable icon until the application is given one: the AV4 icon
/// (`avenue::platform::app_icon::PNG`) is set as `NSApplication`'s icon image. Called on the main thread once winit
/// made the application; elsewhere (or if the image does not decode) the icon is left as it is.
pub fn set_app_icon() {
    use objc2::AnyThread;
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;
    let Some(mtm) = MainThreadMarker::new() else { return };
    let data = NSData::with_bytes(avenue::platform::app_icon::PNG);
    let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else { return };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: a decoded image on the main thread's shared application; AppKit copies what it needs.
    unsafe { app.setApplicationIconImage(Some(&image)) };
}

/// winit has no window icon on macOS: the Dock's is the application's ([`set_app_icon`]).
pub fn window_icon() -> Option<winit::window::Icon> {
    None
}

// ---- Text input ----------------------------------------------------------------------------------------------------

/// A text box has the keyboard: the window's view hands out its text input context (see [`set_text_input`]).
static TEXT_INPUT: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// How deep the main thread is inside winit's own handling of a key or of composed text, which reads the
    /// view's text input context and stops the process when there is none.
    static IN_WINIT: Cell<u32> = const { Cell::new(0) };
}

/// The class of winit's view, and the subclass of it the game window's view is turned into.
static VIEW_CLASSES: OnceLock<Option<(&'static AnyClass, &'static AnyClass)>> = OnceLock::new();

/// This exists only in Avenue. The window takes text input only while a text box has the keyboard.
///
/// winit's view (winit 0.30) is an `NSTextInputClient` whatever `set_ime_allowed` says: the switch only stops it
/// handing key events to the input method, while the view keeps the text input context every `NSView` makes for
/// such a client. AppKit makes that context the active one whenever the view has the keyboard, and the active
/// context is what shows the system's input-source and Caps Lock badge (macOS 14 on) next to the insertion point,
/// which for a game window is a corner of the city. So the game window's view is turned once into a subclass of
/// winit's view that has no text input context while no text box has the keyboard. winit itself reads the context
/// on every key press and on composed text, and must always find one: while it handles those, the context is there.
pub fn set_text_input(window: &Window, on: bool) {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    TEXT_INPUT.store(on, Ordering::Release);
    let Some((winit_view, gated)) = *VIEW_CLASSES.get_or_init(view_classes) else { return };
    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::AppKit(h) = handle.as_raw() else { return };
    // SAFETY: winit's AppKit handle is the window's live NSView, on the main thread.
    let view = unsafe { h.ns_view.cast::<AnyObject>().as_ref() };
    if std::ptr::eq(view.class(), winit_view) {
        // SAFETY: the subclass adds methods only, no instance variables, so the object's layout stays winit's.
        unsafe { AnyObject::set_class(view, gated) };
    }
}

/// winit's view class and the gated subclass of it; `None` (and the window as winit makes it) when winit's class is
/// not there under its name.
fn view_classes() -> Option<(&'static AnyClass, &'static AnyClass)> {
    let winit_view = AnyClass::get(c"WinitView")?;
    if let Some(gated) = AnyClass::get(c"AvenueGameView") {
        return Some((winit_view, gated));
    }
    let mut builder = ClassBuilder::new(c"AvenueGameView", winit_view)?;
    // SAFETY: each function matches the Objective-C signature of the method it overrides.
    unsafe {
        builder.add_method(sel!(inputContext), input_context as extern "C-unwind" fn(_, _) -> _);
        builder.add_method(sel!(keyDown:), key_down as extern "C-unwind" fn(_, _, _));
        builder.add_method(sel!(unmarkText), unmark_text as extern "C-unwind" fn(_, _));
        builder.add_method(
            sel!(setMarkedText:selectedRange:replacementRange:),
            set_marked_text as extern "C-unwind" fn(_, _, _, _, _),
        );
    }
    let gated = builder.register();
    framework::av_info!("engine", "text input: the game view takes it only while a text box has the keyboard");
    Some((winit_view, gated))
}

/// Runs winit's own handling with the text input context there for it.
fn in_winit(f: impl FnOnce(&'static AnyClass)) {
    let Some((winit_view, _)) = VIEW_CLASSES.get().copied().flatten() else { return };
    IN_WINIT.set(IN_WINIT.get() + 1);
    f(winit_view);
    IN_WINIT.set(IN_WINIT.get() - 1);
}

/// `-inputContext`: the view's own context while a text box has the keyboard or winit asks, none otherwise.
extern "C-unwind" fn input_context(this: &AnyObject, _: Sel) -> *mut AnyObject {
    if !TEXT_INPUT.load(Ordering::Acquire) && IN_WINIT.get() == 0 {
        return std::ptr::null_mut();
    }
    let Some((winit_view, _)) = VIEW_CLASSES.get().copied().flatten() else { return std::ptr::null_mut() };
    // SAFETY: `inputContext` takes no argument and returns an object (or nil), not retained.
    unsafe { msg_send![super(this, winit_view), inputContext] }
}

extern "C-unwind" fn key_down(this: &AnyObject, _: Sel, event: *mut AnyObject) {
    // SAFETY: `keyDown:` takes the event and returns nothing.
    in_winit(|winit_view| unsafe { msg_send![super(this, winit_view), keyDown: event] });
}

extern "C-unwind" fn unmark_text(this: &AnyObject, _: Sel) {
    // SAFETY: `unmarkText` takes no argument and returns nothing.
    in_winit(|winit_view| unsafe { msg_send![super(this, winit_view), unmarkText] });
}

extern "C-unwind" fn set_marked_text(
    this: &AnyObject,
    _: Sel,
    text: *mut AnyObject,
    selected: NSRange,
    replaced: NSRange,
) {
    // SAFETY: the method takes the text and two ranges and returns nothing.
    in_winit(|winit_view| unsafe {
        msg_send![super(this, winit_view), setMarkedText: text, selectedRange: selected, replacementRange: replaced]
    });
}

// ---- Exclusive display ---------------------------------------------------------------------------------------------

/// The captured display (`CGDirectDisplayID`), 0 while none is.
static CAPTURED_DISPLAY: AtomicU32 = AtomicU32::new(0);
/// The captured display's mode: its pixel size (`width << 32 | height`) and its refresh rate (`f64` bits).
static CAPTURED_PIXELS: AtomicU64 = AtomicU64::new(0);
static CAPTURED_HZ: AtomicU64 = AtomicU64::new(0);
/// The panic hook that gives the display back is installed once.
static PANIC_HOOK: Once = Once::new();

// Core Graphics calls the `objc2-core-graphics` features this crate builds with leave out (`CGError`,
// `CGWindowLevel`, `CGDisplayConfiguration`).
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayCapture(display: u32) -> i32;
    fn CGDisplayRelease(display: u32) -> i32;
    fn CGDisplaySetDisplayMode(
        display: u32,
        mode: *const objc2_core_graphics::CGDisplayMode,
        options: *const std::ffi::c_void,
    ) -> i32;
    fn CGRestorePermanentDisplayConfiguration();
    fn CGShieldingWindowLevel() -> i32;
}

/// Whether this platform captures the display itself for an exclusive full screen ([`ExclusiveDisplay::enter`]).
pub const EXCLUSIVE_DISPLAY_SUPPORTED: bool = true;

/// The mode to switch a captured display to, among `modes` (each a handle, its size in points, its size in pixels
/// and its refresh rate in hertz): the largest mode drawn one pixel per point (the panel's native pixels, no HiDPI
/// scaling) at its highest refresh rate; the largest pixel size when no mode is 1x. `None` without modes.
pub fn select_native_1x_mode<T>(
    modes: impl IntoIterator<Item = (T, (u32, u32), (u32, u32), f64)>,
) -> Option<(T, (u32, u32), f64)> {
    let modes: Vec<_> = modes.into_iter().collect();
    let one_x = |m: &(T, (u32, u32), (u32, u32), f64)| m.1 == m.2;
    let any_1x = modes.iter().any(one_x);
    let pixels = |(w, h): (u32, u32)| u64::from(w) * u64::from(h);
    modes
        .into_iter()
        .filter(|m| !any_1x || one_x(m))
        .max_by(|a, b| (pixels(a.2), a.2).cmp(&(pixels(b.2), b.2)).then(a.3.total_cmp(&b.3)))
        .map(|(t, _, px, hz)| (t, px, hz))
}

/// The captured display's mode (pixel size, refresh rate in hertz) while [`ExclusiveDisplay`] holds one.
pub fn exclusive_mode() -> Option<(u32, u32, f64)> {
    if CAPTURED_DISPLAY.load(Ordering::Acquire) == 0 {
        return None;
    }
    let px = CAPTURED_PIXELS.load(Ordering::Acquire);
    Some((
        (px >> 32).trunc::<u32>(),
        (px & u64::from(u32::MAX)).trunc::<u32>(),
        f64::from_bits(CAPTURED_HZ.load(Ordering::Acquire)),
    ))
}

/// Gives the captured display back (its permanent mode, then the capture); nothing when none is captured. Safe to
/// call twice and from the panic hook: the first caller takes the display.
fn release_capture() {
    let id = CAPTURED_DISPLAY.swap(0, Ordering::AcqRel);
    if id != 0 {
        // SAFETY: plain Core Graphics calls on a display this process captured.
        unsafe {
            CGRestorePermanentDisplayConfiguration();
            CGDisplayRelease(id);
        }
    }
}

/// The game window's `NSWindow` (through its content view), on the main thread.
fn ns_window(window: &Window) -> Option<Retained<objc2_app_kit::NSWindow>> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::AppKit(h) = window.window_handle().ok()?.as_raw() else { return None };
    // SAFETY: winit's AppKit handle is the window's live NSView.
    let view = unsafe { Retained::retain(h.ns_view.as_ptr().cast::<NSView>()) }?;
    view.window()
}

/// This exists only in Avenue. An exclusive full screen that covers the whole panel, notch band included, so the
/// presenter's opaque `CAMetalLayer` is the one layer on the display and macOS may scan it out directly
/// (Direct-to-Display) instead of compositing it.
///
/// winit's exclusive full screen switches the mode and then enters a Spaces full screen, which on a notched panel
/// stops below the camera housing (3456x2169 of a 3456x2234 panel) and is composited. Here the display is captured
/// and switched to its native 1x mode ([`select_native_1x_mode`]), the window raised above the capture's shield and
/// put in simple full screen, whose frame is the screen's whole frame. Dropping the guard, the panic hook, or
/// [`release_capture`] gives everything back.
pub struct ExclusiveDisplay {
    window: Weak<Window>,
    mode: (u32, u32, f64),
}

impl ExclusiveDisplay {
    /// Captures the window's display at its native mode and puts the window in simple full screen over it. `None`
    /// (nothing changed) in a deterministic run, without modes, or when the capture, the mode switch or the full
    /// screen is refused.
    #[allow(deprecated)]
    pub fn enter(window: &Arc<Window>) -> Option<Self> {
        use objc2_core_graphics::{CGDisplayCopyAllDisplayModes, CGDisplayMode, CGMainDisplayID};
        use winit::platform::macos::{MonitorHandleExtMacOS, WindowExtMacOS};
        if framework::clock::deterministic() || CAPTURED_DISPLAY.load(Ordering::Acquire) != 0 {
            return None;
        }
        let id = window.current_monitor().map_or_else(|| CGMainDisplayID(), |m| m.native_id());
        // SAFETY: a null options dictionary is allowed.
        let all = unsafe { CGDisplayCopyAllDisplayModes(id, None) }?;
        let modes = (0..all.count()).map(|i| {
            // SAFETY: i < count; the array holds CGDisplayModes, retained by `all`, which outlives the borrow.
            let m = unsafe { &*all.value_at_index(i).cast::<CGDisplayMode>() };
            let size =
                |w: usize, h: usize| (u32::try_from(w).unwrap_or(u32::MAX), u32::try_from(h).unwrap_or(u32::MAX));
            (
                m,
                size(CGDisplayMode::width(Some(m)), CGDisplayMode::height(Some(m))),
                size(CGDisplayMode::pixel_width(Some(m)), CGDisplayMode::pixel_height(Some(m))),
                CGDisplayMode::refresh_rate(Some(m)),
            )
        });
        let (mode, pixels, hz) = select_native_1x_mode(modes)?;
        PANIC_HOOK.call_once(|| {
            let previous = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                release_capture();
                previous(info);
            }));
        });
        // SAFETY: a display id from the window's monitor (or the main display).
        if unsafe { CGDisplayCapture(id) } != 0 {
            framework::av_error!("engine", "exclusive full screen: display {id} not captured");
            return None;
        }
        CAPTURED_PIXELS.store(u64::from(pixels.0) << 32 | u64::from(pixels.1), Ordering::Release);
        CAPTURED_HZ.store(hz.to_bits(), Ordering::Release);
        CAPTURED_DISPLAY.store(id, Ordering::Release);
        // SAFETY: a mode of this display's own list, still retained by `all`; no options.
        if unsafe { CGDisplaySetDisplayMode(id, std::ptr::from_ref(mode), std::ptr::null()) } != 0 {
            framework::av_error!("engine", "exclusive full screen: display {id} refused {}x{}", pixels.0, pixels.1);
            release_capture();
            return None;
        }
        // The capture's shield covers every window at a lower level. Also strip the window shadow, mark it opaque,
        // and attach a CAMetalLayer as the content view's root layer (before wgpu creates the surface) so
        // CoreAnimation has a single flat opaque layer tree with no offscreen pass blocking Direct-to-Display.
        if let Some(ns) = ns_window(window) {
            // SAFETY: a plain Core Graphics query and AppKit setters on the main thread.
            ns.setLevel((unsafe { CGShieldingWindowLevel() } + 1) as isize);
            ns.setHasShadow(false);
            ns.setOpaque(true);
            // The default dynamic `windowBackgroundColor` makes WindowServer composite the window
            // ("display rejected") even under a full-screen opaque CAMetalLayer; a plain colour
            // lets macOS scan out Direct-to-Display.
            ns.setBackgroundColor(Some(&NSColor::blackColor()));
            if let Some(view) = ns.contentView()
                && let Some(metal_cls) = AnyClass::get(c"CAMetalLayer")
            {
                // SAFETY: `+[CAMetalLayer layer]` returns a CALayer subclass on the main thread; setting it as the
                // view's layer before `setWantsLayer(true)` makes the view layer-hosting, so `raw-window-metal`
                // reuses this root layer directly without inserting a sublayer.
                let layer: Option<Retained<objc2_quartz_core::CALayer>> = unsafe { msg_send![metal_cls, layer] };
                if let Some(layer) = layer {
                    view.setLayer(Some(&layer));
                    view.setWantsLayer(true);
                }
            }
        }
        if !window.set_simple_fullscreen(true) {
            framework::av_error!("engine", "exclusive full screen: simple full screen refused");
            Self::lower(window);
            release_capture();
            return None;
        }
        framework::av_info!(
            "engine",
            "exclusive full screen: display {id} captured at {}x{} @ {hz} Hz, simple full screen",
            pixels.0,
            pixels.1
        );
        Some(ExclusiveDisplay { window: Arc::downgrade(window), mode: (pixels.0, pixels.1, hz) })
    }

    /// The captured mode: pixel size and refresh rate in hertz.
    pub fn mode(&self) -> (u32, u32, f64) {
        self.mode
    }

    /// The window back at the normal level.
    fn lower(window: &Window) {
        if let Some(ns) = ns_window(window) {
            ns.setLevel(0);
        }
    }
}

impl Drop for ExclusiveDisplay {
    /// The window out of simple full screen and back at the normal level (while it is alive), then the display's
    /// mode and capture given back.
    fn drop(&mut self) {
        use winit::platform::macos::WindowExtMacOS;
        if let Some(window) = self.window.upgrade() {
            window.set_simple_fullscreen(false);
            Self::lower(&window);
        }
        release_capture();
        framework::av_info!("engine", "exclusive full screen: display released");
    }
}

/// This exists only in Avenue, not in the original game. With `AVENUE_BACKGROUND=1` the window
/// is minimized and macOS App-Naps the process (the game thread drops to priority 4 and stalls
/// for seconds under load), which makes automated runs and their timings meaningless. The
/// background mode holds an `NSProcessInfo` activity for the life of the process:
/// `[[NSProcessInfo processInfo] beginActivityWithOptions:reason:]` with
/// `NSActivityUserInitiatedAllowingIdleSystemSleep` (0x00EFFFFF: no App Nap, but the Mac may
/// still sleep) | `NSActivityLatencyCritical` (0xFF00000000), the equivalent of the
/// `-NSAppSleepDisabled YES` argument without touching the user's defaults.
pub fn disable_app_nap() {
    use objc2_foundation::{NSActivityOptions, NSProcessInfo};
    const OPTIONS: u64 = 0x00EF_FFFF | 0xFF_0000_0000;
    let reason = NSString::from_str("AVENUE_BACKGROUND automated run");
    let token = NSProcessInfo::processInfo().beginActivityWithOptions_reason(NSActivityOptions(OPTIONS), &reason);
    // Kept on purpose so the assertion lasts until exit.
    std::mem::forget(token);
}

/// An `AVPlayer` whose `AVPlayerLayer` is a sublayer of the winit window's content view.
/// Platform plumbing.
///
/// `AVENUE_MUTE=1` mutes the player.
pub struct IntroPlayer {
    /// The window's content view, owned by winit's window (retained here).
    view: Retained<NSView>,
    /// `AVPlayer`.
    player: Option<Retained<AVPlayer>>,
    /// `AVPlayerLayer`.
    layer: Option<Retained<AVPlayerLayer>>,
    mode: ScaleMode,
    started: bool,
    mute: bool,
}

impl IntroPlayer {
    /// Sets up the player on the window's content view. The black window background is what shows around a movie letterboxed by its gravity.
    pub fn new(window: &Window) -> Option<Self> {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let RawWindowHandle::AppKit(h) = window.window_handle().ok()?.as_raw() else { return None };
        // SAFETY: winit's AppKit handle is the window's live NSView.
        let view = unsafe { Retained::retain(h.ns_view.as_ptr().cast::<NSView>()) }?;
        if let Some(win) = view.window() {
            win.setBackgroundColor(Some(&NSColor::blackColor()));
        }
        view.setWantsLayer(true);
        Some(IntroPlayer {
            view,
            player: None,
            layer: None,
            mode: ScaleMode::Aspect,
            started: false,
            mute: std::env::var_os("AVENUE_MUTE").is_some(),
        })
    }

    /// The movie layer on the view's current bounds. Its autoresizing mask (18) already follows
    /// the root layer; this is called on every `Resized` / `ScaleFactorChanged` too, so a full
    /// screen transition or the canvas's mode arriving mid-movie never leaves the movie at the old
    /// size or in a corner. Without implicit animation (`+[CATransaction setDisableActions:]`),
    /// so the layer snaps to the new frame instead of sliding there over 0.25 s.
    pub fn fit(&self) {
        let Some(layer) = self.layer.as_ref() else { return };
        let cls = objc2::class!(CATransaction);
        // SAFETY: +[CATransaction begin] on the main thread (the only caller is the winit event
        // loop); takes and returns nothing.
        let _: () = unsafe { objc2::msg_send![cls, begin] };
        // SAFETY: +[CATransaction setDisableActions:(BOOL)] inside the transaction just begun.
        let _: () = unsafe { objc2::msg_send![cls, setDisableActions: true] };
        layer.setFrame(self.view.bounds());
        // SAFETY: +[CATransaction commit] closes the transaction begun above.
        let _: () = unsafe { objc2::msg_send![cls, commit] };
    }
}

impl MoviePlayer for IntroPlayer {
    /// Creates an `AVPlayer` for the file URL. It does not block waiting for the asset's keys to load; readiness is checked later by `play` instead.
    fn open(&mut self, path: &Path, mode: ScaleMode) -> bool {
        self.close();
        self.mode = mode;
        if !path.is_file() {
            return false;
        }
        let Some(mtm) = MainThreadMarker::new() else { return false };
        let path = path.to_string_lossy();
        if path.contains('\0') {
            return false;
        }
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path));
        // SAFETY: a file URL; AVPlayer is made on the main thread (mtm).
        let player = unsafe { AVPlayer::playerWithURL(&url, mtm) };
        // SAFETY: -setMuted:(BOOL).
        unsafe { player.setMuted(self.mute) };
        self.player = Some(player);
        self.started = false;
        true
    }

    fn is_open(&self) -> bool {
        self.player.is_some()
    }

    /// Once the item has a presentation size, creates an `AVPlayerLayer` covering the content view's bounds (autoresizing 18: width | height sizable), applies the gravity of the scale mode, then starts playback.
    /// The view also holds the presenter's `CAMetalLayer`, since the game attaches before the intro so it boots meanwhile. The movie layer is raised above it (`zPosition` 1) so the movie is what shows, letterboxed on the window's black background.
    fn play(&mut self) {
        if self.started {
            return;
        }
        let Some(player) = self.player.clone() else { return };
        // SAFETY: AVPlayer -currentItem on a live AVPlayer this struct retains.
        let Some(item) = (unsafe { player.currentItem() }) else { return };
        // SAFETY: AVPlayerItem -status on the retained item just returned.
        if unsafe { item.status() } != AVPlayerItemStatus::ReadyToPlay {
            return;
        }
        // SAFETY: AVPlayerItem -presentationSize on the same retained item.
        let size = unsafe { item.presentationSize() };
        if size.width <= 0.0 || size.height <= 0.0 {
            return;
        }
        let Some(root) = self.view.layer() else { return };
        // SAFETY: the AVFoundation gravity constants are always set.
        let gravity = unsafe {
            match self.mode {
                ScaleMode::Aspect => AVLayerVideoGravityResizeAspect,
                ScaleMode::Stretch => AVLayerVideoGravityResize,
                ScaleMode::AspectFill => AVLayerVideoGravityResizeAspectFill,
            }
        };
        let Some(gravity) = gravity else { return };
        // SAFETY: +[AVPlayerLayer playerLayerWithPlayer:]; -setVideoGravity:.
        let layer = unsafe { AVPlayerLayer::playerLayerWithPlayer(Some(&player)) };
        layer.setFrame(self.view.bounds());
        layer.setAutoresizingMask(CAAutoresizingMask(18));
        layer.setZPosition(1.0);
        // SAFETY: -setVideoGravity: on the AVPlayerLayer created above, with one of the AVFoundation gravity constants.
        unsafe { layer.setVideoGravity(gravity) };
        root.addSublayer(&layer);
        self.layer = Some(layer);
        self.started = true;
        // SAFETY: AVPlayer -play.
        unsafe { player.play() };
    }

    fn started(&self) -> bool {
        self.started
    }

    /// Returns true when the rate is above zero, since `AVPlayer` pauses at the item's end.
    fn is_playing(&self) -> bool {
        // SAFETY: AVPlayer -rate.
        self.player.as_ref().is_some_and(|p| unsafe { p.rate() } > 0.0)
    }

    /// Pauses playback, removes the layer from the view, and releases both the player and the layer.
    fn close(&mut self) {
        let Some(player) = self.player.take() else { return };
        // SAFETY: AVPlayer -pause.
        unsafe { player.pause() };
        if let Some(layer) = self.layer.take() {
            layer.removeFromSuperlayer();
        }
        self.started = false;
    }
}

impl Drop for IntroPlayer {
    /// Closes the player on drop by calling `close`.
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::select_native_1x_mode;

    /// Behaviour: the largest mode drawn one pixel per point wins, at its highest refresh rate, over a HiDPI mode of
    /// the same backing size; without any 1x mode, the largest backing size wins.
    /// Why: only the panel's full native pixel size lets one opaque layer cover the display (Direct-to-Display).
    #[test]
    fn picks_largest_native_1x_mode_at_highest_refresh() {
        let modes = [
            ("hidpi120", (1728, 1117), (3456, 2234), 120.0),
            ("native120", (3456, 2234), (3456, 2234), 120.0),
            ("native60", (3456, 2234), (3456, 2234), 60.0),
            ("small120", (1920, 1080), (1920, 1080), 120.0),
        ];
        assert_eq!(select_native_1x_mode(modes), Some(("native120", (3456, 2234), 120.0)));
        let tie = [("native120", (3456, 2234), (3456, 2234), 120.0), ("hidpi120", (1728, 1117), (3456, 2234), 120.0)];
        assert_eq!(select_native_1x_mode(tie), Some(("native120", (3456, 2234), 120.0)));
        let hidpi = [("a", (1512, 982), (3024, 1964), 120.0), ("b", (1728, 1117), (3456, 2234), 60.0)];
        assert_eq!(select_native_1x_mode(hidpi), Some(("b", (3456, 2234), 60.0)));
        assert_eq!(select_native_1x_mode::<&str>([]), None);
    }
}
