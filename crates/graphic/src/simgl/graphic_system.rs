//! Owns the `SimGL` drivers, keyed by class ID, and picks the default one.
//! Decides the startup resolution. On macOS, a request for 640×480 or 1024×768 becomes the display's native resolution (or the largest window). Fullscreen settings fall down the resolution ladder to the nearest available setting.
//! Determines the screen pixel format from the driver's video modes and creates the screen buffer.
//! Each tick, `Draw()` sets the UI rendering mode, asks the canvas to paint, draws the emulated cursor, swaps, and flushes.
//! The canvas (window and input) and the display queries are reached through [`CanvasInterface`] and [`PlatformDisplay`]; `crate::simgl::canvas` implements both with winit.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use framework::Object;
use framework::math::Rect;

use crate::buffer::{BufferInterface, PixelBuffer};
use crate::color_type::{BufferColorType, ct};
use crate::ids;
use crate::simgl::driver::{GDMode, GDriverInterface};
use crate::simgl::screen_buffer::ScreenBuffer;
use crate::thread_state::THREAD_STATE;
use framework::cast::*;

/// DisplayMetrics: 28 bytes; the first three fields are width, height
/// and bit depth (the rest is copied around untouched).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayMetrics {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub extra: [u32; 4],
}

impl DisplayMetrics {
    pub const fn new(width: u32, height: u32, depth: u32) -> Self {
        Self { width, height, depth, extra: [0; 4] }
    }
}

/// GPixelFormatDesc: `GetScreenPixelFormat` copies the 32 bytes that start
/// at the graphic system's pixel-format flags. `flags` bits 0..5 hold the
/// screen depth, bit 6 "not 8-bit", bit 7 "has masks", bit 8 "not 8-bit";
/// `masks` are the 16 bytes `DeterminePixelFormat` / `OnCanvasInit` copy from
/// the video mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GPixelFormatDesc {
    pub flags: u32,
    pub masks: [u32; 4],
    pub reserved: [u32; 3],
}

/// The default `SimGL` driver class: `nSGLDX7::cGDriver` (`LoadAllDrivers` falls
/// back to it when GZGraphic2.ini names none).
// const initialiser: `as` is the only conversion available in a const context.
#[allow(clippy::cast_sign_loss)]
pub const CLSID_DEFAULT_GDRIVER: u32 = -1160025850i32 as u32;
/// Second fallback of `LoadAllDrivers`.
pub const CLSID_FALLBACK_GDRIVER: u32 = 2060072390;
/// sscanf(s, "%X", &u) as `LoadAllDrivers` and `CallbackDriverLoad` use it
/// (libc's scanf: leading white space, an optional sign and "0x", then hex
/// digits; strtoumax saturates and the result is truncated to 32 bits).
/// None when no digit scans (the target is left untouched).
pub fn sscanf_hex(s: &str) -> Option<u32> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && (b[i] == b' ' || (b'\t'..=b'\r').contains(&b[i])) {
        i += 1;
    }
    let mut neg = false;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        neg = b[i] == b'-';
        i += 1;
    }
    if i + 1 < b.len() && b[i] == b'0' && (b[i + 1] | 0x20) == b'x' && b.get(i + 2).is_some_and(u8::is_ascii_hexdigit) {
        i += 2;
    }
    let start = i;
    let mut v: u64 = 0;
    while i < b.len() && b[i].is_ascii_hexdigit() {
        v = v.saturating_mul(16).saturating_add(u64::from((b[i] as char).to_digit(16).unwrap()));
        i += 1;
    }
    if i == start {
        return None;
    }
    let v = if neg { v.wrapping_neg() } else { v };
    Some(v.trunc::<u32>())
}

/// Message the graphic system subscribes to (`DoMessage` flushes the draw
/// system's buffer caches when it arrives).
// const initialiser: `as` is the only conversion available in a const context.
#[allow(clippy::cast_sign_loss)]
pub const MSG_FLUSH_BUFFER_CACHES: u32 = -1966429857i32 as u32;

/// `PreInitSetDesiredGameResolution`.
pub fn pre_init_set_desired_game_resolution(m: DisplayMetrics) {
    THREAD_STATE.with(|tls| tls.desired_metrics.set(m));
}
/// `GetGameMetrics`: the (possibly adjusted) desired startup metrics.
pub fn desired_game_resolution() -> DisplayMetrics {
    THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.desired_metrics))
}
/// `PreInitSetWindowedMode`.
pub fn pre_init_set_windowed_mode(windowed: bool) {
    THREAD_STATE.with(|tls| tls.desired_windowed.set(windowed));
}
/// `PreInitSetHardware3DAccellerationUse`.
pub fn pre_init_set_hardware_3d_acceleration_use(use_3d: bool) {
    THREAD_STATE.with(|tls| tls.desired_use_3d.set(use_3d));
}
/// `PreInitSetDesiredVRAMForTextures`.
pub fn pre_init_set_desired_vram_for_textures(bytes: u32) {
    THREAD_STATE.with(|tls| tls.desired_extra_vram.set(bytes));
}
pub fn desired_prefer_flipping() -> bool {
    THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.desired_prefer_flipping))
}

/// The display queries the graphic system makes on macOS, through the platform display and SDL.
pub trait PlatformDisplay {
    /// `MacDisplay::GetCurrentMode` → (width, height, depth).
    fn current_mode(&self) -> (u32, u32, u32);
    /// `NCT_GetWindowMaxSizes`: largest client area a window can have
    /// (9999 when unknown).
    fn window_max_sizes(&self) -> (i32, i32);
    /// `MacDisplay::GetNthNativeResolution`.
    fn nth_native_resolution(&self, n: usize) -> (u32, u32);
    /// `MacDisplay::GetVideoMemoryInfo` → (total, free).
    fn video_memory_info(&self) -> (u32, u32) {
        (0, 0)
    }
    /// `SDL_GetMouseState`.
    fn cursor_position(&self) -> (i32, i32) {
        (0, 0)
    }
}

/// CanvasInterface, as far as the graphic system uses it.
pub trait CanvasInterface {
    /// Uninitialises the canvas. Called before the previous driver is dropped when a new driver is set.
    fn uninitialize(&self) -> bool;
    /// Restores the canvas. Called after the new driver is set.
    fn restore(&self) -> bool;
    /// Slot 15 (`ForceFullSystemRedraw` / Paint): Draw calls it every frame;
    /// it sends the canvas paint message the window manager redraws on.
    fn force_full_system_redraw(&self);
    /// `LastCursorPositionX` / Y (slots 16, 17).
    fn last_cursor_position_x(&self) -> i32;
    fn last_cursor_position_y(&self) -> i32;
    /// Subscribes a target to the canvas messages (init, shutdown, restore, paint, activation).
    fn add_listener(&self, listener: Rc<dyn crate::simgl::canvas::CanvasListener>);
    /// Unsubscribes a target added with [`CanvasInterface::add_listener`].
    fn remove_listener(&self, listener: &Rc<dyn crate::simgl::canvas::CanvasListener>);
}
framework::interface_id!(dyn CanvasInterface = crate::simgl::canvas::IID_IGZCANVAS);

/// Converts the color type the Mac picks for the screen (`OnCanvasInit`:
/// depth > 16 → ARGB8888/32, otherwise ARGB4444/16).
pub fn screen_color_type_for_depth(depth: u32) -> BufferColorType {
    if depth > 16 { BufferColorType::new(ct::ARGB8888, 32) } else { BufferColorType::new(ct::ARGB4444, 16) }
}

/// Looks up a driver's class object by class ID.
type DriverClassLookup = Rc<dyn Fn(u32) -> Option<Rc<dyn GDriverInterface>>>;

/// GraphicSystemImpl (+ the Mac GraphicSystemW32 overrides).
pub struct GraphicSystemImpl {
    /// All plain-data fields; reached only through short `rd`/`upd` closures.
    st: RefCell<GraphicSystemState>,
    /// f70: the cursor image.
    cursor_buffer: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// fb8: drivers by class ID.
    drivers: RefCell<BTreeMap<u32, Rc<dyn GDriverInterface>>>,
    /// COM's driver class objects (see
    /// [`GraphicSystemImpl::set_driver_class_object`]).
    driver_class_object: RefCell<Option<DriverClassLookup>>,
    /// The current driver.
    gdriver: RefCell<Option<Rc<dyn GDriverInterface>>>,
    screen_buffer: RefCell<Option<Rc<ScreenBuffer>>>,
    canvas: RefCell<Option<Rc<dyn CanvasInterface>>>,
    platform: RefCell<Option<Rc<dyn PlatformDisplay>>>,
    self_weak: RefCell<Weak<GraphicSystemImpl>>,
    /// The message server and the target registered at init for the device-restore message (0x8acaa95f); shutdown removes them.
    notification: RefCell<Option<(crate::services::MessageServer, framework::message2::TargetRef)>>,
    /// The target init subscribed to the canvas messages; shutdown unsubscribes it.
    canvas_target: RefCell<Option<Rc<dyn crate::simgl::canvas::CanvasListener>>>,
    /// Speed optimisation: keeps a cache of the `RenderBufferToScreen` objects made for buffers
    /// that have none, stored per buffer (see [`FallbackCache`]).
    fallback_caches: RefCell<Vec<FallbackCache>>,
}

/// The plain-data (no handles) part of [`GraphicSystemImpl`].
#[derive(Clone, Debug)]
struct GraphicSystemState {
    service_running: bool,
    /// Init done.
    initialized: bool,
    /// 1 before the canvas exists, 0 after `OnCanvasInit`, 2 after `OnCanvasShutdown`.
    canvas_state: u32,
    /// `IsForceSystemRAMSurfaces`.
    force_system_ram: bool,
    /// Draw into the screen buffer (`DisableScreenBuffer` clears it).
    screen_buffer_enabled: bool,
    /// `LazyFlush` requested.
    lazy_flush: bool,
    /// `ShowCursor` counter (0 = visible).
    cursor_hide_count: i32,
    /// Cursor size and hot spot, stored as unsigned shorts.
    cursor_size: (u16, u16),
    cursor_hotspot: (u16, u16),
    /// `CanvasRect`.
    canvas_rect: Rect,
    /// `PauseDraw` counter.
    draw_paused: i32,
    default_driver_clsid: u32,
    settings_ini_path: String,
    /// `ADir()` (see [`GraphicSystemImpl::set_app_directory`]).
    app_directory: String,
    /// Init sets it from the desired windowed mode; `OnCanvasInit` consumes it.
    full_screen: bool,
    /// Bytes copied from the current video mode on canvas init.
    mode_flags: (u8, u8),
    /// The metrics the screen was set up with.
    current_metrics: DisplayMetrics,
    /// `GetScreenMetrics` result copied by Init.
    screen_metrics: DisplayMetrics,
    /// The screen pixel format.
    pixel_format: GPixelFormatDesc,
    /// !cursor emulation.
    no_cursor_emulation: bool,
    page_flipping: bool,
    /// `SetForceNoTranslucency`.
    force_no_translucency: bool,
    translucency_threshold: f32,
}

const _: () = {
    const fn ss<T: Send + Sync>() {}
    ss::<GraphicSystemState>()
};

impl GraphicSystemState {
    fn new(canvas_rect: Rect) -> Self {
        Self {
            service_running: false,
            initialized: false,
            canvas_state: 1,
            force_system_ram: false,
            screen_buffer_enabled: true,
            lazy_flush: false,
            cursor_hide_count: 0,
            cursor_size: (0, 0),
            cursor_hotspot: (0, 0),
            canvas_rect,
            draw_paused: 0,
            default_driver_clsid: 0,
            settings_ini_path: String::new(),
            app_directory: String::new(),
            full_screen: false,
            mode_flags: (0, 0),
            current_metrics: DisplayMetrics::default(),
            screen_metrics: DisplayMetrics::default(),
            pixel_format: GPixelFormatDesc { flags: 0x40, ..Default::default() },
            no_cursor_emulation: true,
            page_flipping: true,
            force_no_translucency: false,
            translucency_threshold: 0.0,
        }
    }
}

/// Speed only: the fallback cache that `RenderBufferToScreen` uses for a buffer without a hardware cache is kept per buffer, rather than made and freed on every call.
/// Previously each call allocated, filled and deleted a full-screen set of tile textures, which meant a full-screen allocation, conversion and GPU upload every frame.
/// The cache is now invalidated before each use, so each call still uploads the buffer's current pixels. The textures are reused; the pixels are the same.
struct FallbackCache {
    buffer: Weak<dyn BufferInterface>,
    /// The buffer's area and color type when the cache was made: its tiles follow them.
    area: Rect,
    color_type: u32,
    cache: Rc<dyn crate::buffer::BufferHardwareCache>,
}

/// At most this many buffers keep a fallback cache (the screen, the cursor, the progress
/// screen's buffers); the oldest goes first.
const MAX_FALLBACK_CACHES: usize = 8;

impl GraphicSystemImpl {
    /// Reads plain state; the borrow ends when `f` returns.
    fn rd<R>(&self, f: impl FnOnce(&GraphicSystemState) -> R) -> R {
        f(&self.st.borrow())
    }

    /// Updates plain state; `f` must not call back into `self`.
    fn upd<R>(&self, f: impl FnOnce(&mut GraphicSystemState) -> R) -> R {
        f(&mut self.st.borrow_mut())
    }

    pub fn new() -> Rc<GraphicSystemImpl> {
        let desired = desired_game_resolution();
        let gs = Rc::new(GraphicSystemImpl {
            st: RefCell::new(GraphicSystemState::new(Rect::new(
                0,
                0,
                desired.width.cast_signed(),
                desired.height.cast_signed(),
            ))),
            cursor_buffer: RefCell::new(None),
            drivers: RefCell::new(BTreeMap::new()),
            driver_class_object: RefCell::new(None),
            gdriver: RefCell::new(None),
            screen_buffer: RefCell::new(None),
            canvas: RefCell::new(None),
            platform: RefCell::new(None),
            self_weak: RefCell::new(Weak::new()),
            notification: RefCell::new(None),
            canvas_target: RefCell::new(None),
            fallback_caches: RefCell::new(Vec::new()),
        });
        *gs.self_weak.borrow_mut() = Rc::downgrade(&gs);
        gs
    }

    pub fn set_platform(&self, platform: Rc<dyn PlatformDisplay>) {
        *self.platform.borrow_mut() = Some(platform);
    }

    /// The platform display this graphic system was set up with ([`GraphicSystemImpl::set_platform`]), which the native resolution queries read.
    pub fn platform(&self) -> Option<Rc<dyn PlatformDisplay>> {
        self.platform.borrow().clone()
    }

    /// The canvas service the original looks up in Init (-1555690005).
    pub fn set_canvas(&self, canvas: Option<Rc<dyn CanvasInterface>>) {
        *self.canvas.borrow_mut() = canvas;
    }

    /// Adds a driver under its class ID (the map `LoadAllDrivers` fills from
    /// GZGraphic2.ini; here the wgpu driver registers itself under the
    /// class ID of the driver it replaces).
    pub fn add_gdriver(&self, driver: Rc<dyn GDriverInterface>) {
        let id = driver.get_gz_clsid();
        self.drivers.borrow_mut().entry(id).or_insert(driver);
    }

    /// `GetGDriverByID`.
    pub fn get_gdriver_by_id(&self, id: u32) -> Option<Rc<dyn GDriverInterface>> {
        self.drivers.borrow().get(&id).cloned()
    }

    /// `GetGDriverByIndex` (map order = ascending class ID).
    pub fn get_gdriver_by_index(&self, index: u32) -> Option<Rc<dyn GDriverInterface>> {
        self.drivers.borrow().values().nth(index as usize).cloned()
    }

    /// `SetDefaultDriverClassID`.
    pub fn set_default_driver_class_id(&self, id: u32) {
        self.upd(|s| s.default_driver_clsid = id);
    }

    /// `SetDriverSettingsIniFilePath`.
    pub fn set_driver_settings_ini_file_path(&self, path: &str) {
        let path = path.to_string();
        self.upd(|s| s.settings_ini_path = path);
    }

    /// `ADir()` for `LoadAllDrivers` (structural divergence: the graphic
    /// crate has no `FS()`; the boot hands in the file system's app
    /// directory, with its trailing separator). Empty without one.
    pub fn set_app_directory(&self, dir: &str) {
        let dir = dir.to_string();
        self.upd(|s| s.app_directory = dir);
    }

    /// Looks up a driver's class object by class ID; the driver loader uses it.
    /// The graphic crate has no COM registry, so the boot passes in a lookup over the drivers its front end created. Without a lookup, no class object is found.
    pub fn set_driver_class_object(&self, f: Option<DriverClassLookup>) {
        *self.driver_class_object.borrow_mut() = f;
    }

    /// Loads the drivers and chooses the default.
    /// The driver settings path is kept when it is set and the file exists; otherwise it becomes the application directory plus “GZGraphic2.ini”.
    /// That ini file is read. If it has a “Graphics Drivers” section, every entry is passed to the driver loader. Without one, three built-in entries are used, in this order: “SimGLRef.dll,  C4554841”, “SimGLSoft.dll, 7ACA35C6”, “SimGLDx7.dll,  BADB6906”.
    /// Then the default driver. A set class ID that is registered wins. Otherwise the ID becomes 0xBADB6906, overridden by the “Current Graphics Driver” or “Driver” entry (read as hex “%X”) when that section exists. The driver with that ID is looked up, then the one with 0x7ACA35C6, which is also stored as the ID.
    /// A driver found becomes the current driver, and the result is true.
    pub fn load_all_drivers(&self) -> bool {
        let path = self.rd(|s| s.settings_ini_path.clone());
        if path.is_empty() || !framework::file::file_exists(&framework::string::EngineString::from_str(&path)) {
            let mut p = self.rd(|s| s.app_directory.clone());
            p.push_str("GZGraphic2.ini");
            self.upd(|s| s.settings_ini_path = p);
        }
        let path = self.rd(|s| s.settings_ini_path.clone());
        let ini = framework::ini::IniFile::from_file(&path).unwrap_or_else(|_| {
            let mut i = framework::ini::IniFile::new();
            i.set_path(&path);
            i
        });
        if ini.section_exists_in_file("Graphics Drivers") {
            ini.enum_entries("Graphics Drivers", |key, value| self.callback_driver_load(key, value));
        } else {
            for entry in ["SimGLRef.dll,  C4554841", "SimGLSoft.dll, 7ACA35C6", "SimGLDx7.dll,  BADB6906"] {
                self.callback_driver_load("", entry);
            }
        }
        let mut driver = None;
        let preset = self.rd(|s| s.default_driver_clsid);
        if preset != 0 {
            driver = self.get_gdriver_by_id(preset);
        }
        if driver.is_none() {
            self.upd(|s| s.default_driver_clsid = CLSID_DEFAULT_GDRIVER);
            if ini.section_exists_in_file("Current Graphics Driver")
                && let Some(v) = ini.read_entry("Current Graphics Driver", "Driver")
                && let Some(id) = sscanf_hex(v)
            {
                self.upd(|s| s.default_driver_clsid = id);
            }
            let chosen = self.rd(|s| s.default_driver_clsid);
            driver = self.get_gdriver_by_id(chosen);
            if driver.is_none() {
                self.upd(|s| s.default_driver_clsid = CLSID_FALLBACK_GDRIVER);
                driver = self.get_gdriver_by_id(CLSID_FALLBACK_GDRIVER);
            }
        }
        match driver {
            Some(d) => {
                self.set_gdriver(Some(d));
                true
            }
            None => false,
        }
    }

    /// The value is split at its first comma. The part before it (the DLL name) is unused; the rest is read as a hex class ID, or 0 if it does not parse.
    /// The class object for that ID as a driver is initialised. If that reports a non-zero error, the driver is shut down and released.
    /// Otherwise the driver is stored under that ID, unless one is already there, in which case the new reference is dropped. The key is not read.
    pub fn callback_driver_load(&self, _key: &str, value: &str) {
        let rest = match value.find(',') {
            Some(i) => &value[i + 1..],
            None => "",
        };
        let clsid = sscanf_hex(rest).unwrap_or(0);
        let lookup = self.driver_class_object.borrow().clone();
        let Some(driver) = lookup.and_then(|f| f(clsid)) else { return };
        driver.init();
        if driver.get_error() != 0 {
            driver.shutdown();
            return;
        }
        self.drivers.borrow_mut().entry(clsid).or_insert(driver);
    }

    /// `SetGDriver`: tells the canvas before dropping the old driver and after
    /// installing the new one; a driver without video modes gets `Init()`.
    pub fn set_gdriver(&self, driver: Option<Rc<dyn GDriverInterface>>) {
        let same = match (&*self.gdriver.borrow(), &driver) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if self.gdriver.borrow().is_some() {
            if let Some(c) = self.canvas.borrow().clone() {
                c.uninitialize();
            }
            *self.gdriver.borrow_mut() = None;
            let new_val = (0, 0);
            self.upd(|s| s.mode_flags = new_val);
        }
        let Some(d) = driver else { return };
        *self.gdriver.borrow_mut() = Some(d.clone());
        if d.count_video_modes() == 0 {
            d.init();
        }
        if let Some(c) = self.canvas.borrow().clone() {
            c.restore();
        }
    }

    pub fn gdriver(&self) -> Option<Rc<dyn GDriverInterface>> {
        self.gdriver.borrow().clone()
    }

    /// The driver a "driver ID" argument selects: 0 = current, otherwise
    /// the one registered under that ID (then, like the original, the
    /// mode queries still run on the current driver).
    fn driver_for(&self, id: u32) -> Option<Rc<dyn GDriverInterface>> {
        let selected = if id == 0 { self.gdriver() } else { self.get_gdriver_by_id(id) };
        selected?;
        self.gdriver()
    }

    fn mode_matches(&self, mode: &GDMode, m: &DisplayMetrics, with_depth: bool) -> bool {
        mode_full_screen(mode) == self.rd(|s| s.full_screen)
            && mode.width == m.width
            && mode.height == m.height
            && (!with_depth || mode.depth == m.depth)
    }

    /// `IsScreenSettingAvailable`: a video mode with the same fullscreen flag,
    /// size and depth exists.
    pub fn is_screen_setting_available(&self, m: &DisplayMetrics, driver_id: u32) -> bool {
        let Some(d) = self.driver_for(driver_id) else { return false };
        let mut i = 0;
        while i < d.count_video_modes() {
            if let Some(mode) = d.get_video_mode_info(i)
                && self.mode_matches(&mode, m, true)
            {
                return true;
            }
            i += 1;
        }
        false
    }

    /// `DowngradeToAvailableScreenSetting`: first raises the depth to 32,
    /// then walks down 2048×1536 → 1600×1200 → 1280×1024 → 1024×768 →
    /// 800×600 → 640×480 → 320×240 (each step chosen by the pixel count of
    /// the current setting) until a matching mode exists; gives up below
    /// 76801 pixels.
    pub fn downgrade_to_available_screen_setting(&self, m: &mut DisplayMetrics, driver_id: u32) -> bool {
        let Some(d) = self.driver_for(driver_id) else { return false };
        loop {
            if m.depth <= 31 {
                m.depth = 32;
            } else {
                let pixels = (m.width.cast_signed()).wrapping_mul(m.height.cast_signed());
                let (w, h) = if pixels > 3145728 {
                    (2048, 1536)
                } else if pixels > 1920000 {
                    (1600, 1200)
                } else if pixels > 1310720 {
                    (1280, 1024)
                } else if pixels > 786432 {
                    (1024, 768)
                } else if pixels > 480000 {
                    (800, 600)
                } else if pixels > 307200 {
                    (640, 480)
                } else if pixels < 76801 {
                    return false;
                } else {
                    (320, 240)
                };
                m.width = w;
                m.height = h;
            }
            let mut i = 0;
            while i < d.count_video_modes() {
                if let Some(mode) = d.get_video_mode_info(i)
                    && self.mode_matches(&mode, m, true)
                {
                    return true;
                }
                i += 1;
            }
        }
    }

    /// Picks the video mode with the same fullscreen flag and size whose depth fits best, and records its depth and masks.
    /// Depth match scores: exact 5; 24 and 32 4; 16 and 32 2; 16 and 24 1.
    pub fn determine_pixel_format(&self, m: &DisplayMetrics, driver_id: u32) -> bool {
        let Some(d) = self.driver_for(driver_id) else { return false };
        if d.count_video_modes() == 0 {
            return false;
        }
        let mut best: i32 = -1;
        let mut best_score = 0;
        let mut i = 0;
        while i < d.count_video_modes() {
            if let Some(mode) = d.get_video_mode_info(i)
                && self.mode_matches(&mode, m, false)
            {
                let (a, b) = (mode.depth, m.depth);
                let score = if a == b {
                    5
                } else if (a == 32 && b == 24) || (a == 24 && b == 32) {
                    4
                } else if (a == 32 && b == 16) || (a == 16 && b == 32) {
                    2
                } else {
                    i32::from((a == 16 && b == 24) || (a == 24 && b == 16))
                };
                if score > best_score {
                    best_score = score;
                    best = i.cast_signed();
                }
            }
            i += 1;
        }
        if best < 0 {
            return false;
        }
        let Some(mode) = d.get_video_mode_info(best.cast_unsigned()) else { return false };
        let depth = mode.depth;
        let masks = mode_masks(&mode);
        let not8 = u32::from(depth != 8);
        let mut pf = self.rd(|s| s.pixel_format);
        pf.flags = not8 << 8 | (depth & 0x3f) | (pf.flags & 0xffff_fe00) | not8 << 6 | u32::from(masks[0] != 0) << 7;
        if depth != 8 {
            pf.masks = masks;
        }
        self.upd(|s| s.pixel_format = pf);
        true
    }

    /// `GetScreenMetrics` (W32: `MacDisplay::GetCurrentMode`).
    pub fn get_screen_metrics(&self) -> DisplayMetrics {
        let (w, h, d) = self.platform.borrow().as_ref().map_or((0, 0, 32), |p| p.current_mode());
        DisplayMetrics::new(w, h, d)
    }

    /// Chooses the startup resolution and pixel format, and creates the screen buffer.
    /// The canvas is handed in with [`GraphicSystemImpl::set_canvas`] rather than looked up. Framework registration is left to the COM director.
    pub fn init(&self) -> bool {
        if self.rd(|s| s.initialized) {
            return true;
        }
        let new_val = !THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.desired_windowed));
        self.upd(|s| s.full_screen = new_val);
        // The “flipping” command-line switch: a value starting with “off” (case-insensitive) clears the prefer-flipping setting.
        // The flag has no effect on the Mac screen buffer.
        if let Some(v) = framework::cmdline::CmdLine::from_env().get_switch_value("flipping")
            && v.to_lowercase().starts_with("off")
        {
            THREAD_STATE.with(|tls| tls.desired_prefer_flipping.set(false));
        }
        if self.gdriver().is_none() {
            if !self.load_all_drivers() {
                return false;
            }
        } else if let Some(d) = self.gdriver() {
            self.add_gdriver(d);
        }
        let screen = self.get_screen_metrics();
        self.upd(|s| s.screen_metrics = screen);
        let mut desired = desired_game_resolution();
        if !self.rd(|s| s.full_screen) {
            if screen.depth == desired.depth && screen.width >= desired.width {
                if screen.height < desired.height {
                    self.upd(|s| s.full_screen = true);
                } else {
                    let (max_w, max_h) = self.window_max_sizes();
                    if desired.width.cast_signed() > max_w || desired.height.cast_signed() > max_h {
                        desired.width = max_w.cast_unsigned();
                        desired.height = max_h.cast_unsigned();
                    }
                }
            } else {
                self.upd(|s| s.full_screen = true);
            }
        }
        let driver_id = self.gdriver().map_or(0, |d| d.get_gz_clsid());
        if self.rd(|s| s.full_screen)
            && !self.is_screen_setting_available(&desired, driver_id)
            && !self.downgrade_to_available_screen_setting(&mut desired, driver_id)
        {
            self.upd(|s| s.full_screen = false);
        }
        // The Mac build swaps the two classic sizes for the display's own.
        if (desired.width == 640 && desired.height == 480) || (desired.width == 1024 && desired.height == 768) {
            let (mut w, mut h) = self.nth_native_resolution(1);
            if !self.rd(|s| s.full_screen) {
                let (mw, mh) = self.window_max_sizes();
                if mw == 9999 {
                    (w, h) = self.nth_native_resolution(1);
                } else {
                    (w, h) = (mw.cast_unsigned(), mh.cast_unsigned());
                }
            }
            desired.width = w;
            desired.height = h;
        }
        THREAD_STATE.with(|tls| tls.desired_metrics.set(desired));
        let new_val = Rect::new(0, 0, desired.width.cast_signed(), desired.height.cast_signed());
        self.upd(|s| s.canvas_rect = new_val);
        self.upd(|s| s.current_metrics = desired);
        if !self.determine_pixel_format(&desired, driver_id) {
            return false;
        }
        // Buffers of the native color types take the screen format just determined; they ask the graphic system for it.
        let sb = ScreenBuffer::new();
        let gs: Rc<GraphicSystemImpl> = self.self_weak.borrow().upgrade().expect("GZGraphicSystem::new");
        sb.set_graphic_system(Rc::downgrade(&gs));
        // Init(w, h, preferFlipping, color type 1): type 1 resolves to the
        // screen format through DeterminePixelFormat.
        sb.init_screen(desired.width, desired.height, desired_prefer_flipping(), BufferColorType::new(ct::NATIVE_1, 0));
        *self.screen_buffer.borrow_mut() = Some(sb);
        // AddNotification(&target, 0x8acaa95f) on the message server: the
        // SimGL driver posts it after a device restore.
        if let Some(server) = crate::services::message_server() {
            let target: framework::message2::TargetRef = Rc::new(GSMessageTarget(self.self_weak.borrow().clone()));
            server.add_notification(&target, MSG_FLUSH_BUFFER_CACHES);
            *self.notification.borrow_mut() = Some((server, target));
        }
        let Some(canvas) = self.canvas.borrow().clone() else {
            return false;
        };
        // Subscribes to the canvas messages: from now on the canvas's init, shutdown and restore
        // reach `on_canvas_message`.
        let target: Rc<dyn crate::simgl::canvas::CanvasListener> =
            Rc::new(GSCanvasTarget(self.self_weak.borrow().clone()));
        canvas.add_listener(target.clone());
        *self.canvas_target.borrow_mut() = Some(target);
        self.upd(|s| s.initialized = true);
        true
    }

    fn window_max_sizes(&self) -> (i32, i32) {
        self.platform.borrow().as_ref().map_or((9999, 9999), |p| p.window_max_sizes())
    }

    fn nth_native_resolution(&self, n: usize) -> (u32, u32) {
        self.platform.borrow().as_ref().map_or((1024, 768), |p| p.nth_native_resolution(n))
    }

    /// In fullscreen, clears the fullscreen flag and sets it again through [`GraphicSystemImpl::set_full_screen_mode`] with true. Windowed, drops the prefer-flipping setting.
    /// Then reads the current video mode into the pixel format and re-initialises the screen buffer with the screen color type.
    /// There is no window-handle registry in this port, so no handle is passed on.
    pub fn on_canvas_init(&self) -> u32 {
        if self.rd(|s| s.full_screen) {
            self.upd(|s| s.full_screen = false);
            self.set_full_screen_mode(true);
        } else {
            THREAD_STATE.with(|tls| tls.desired_prefer_flipping.set(false));
        }
        let mut depth = 32;
        if let Some(d) = self.gdriver()
            && let Some(mode) = d.get_current_video_mode_info()
        {
            let new_val = mode_flag_bytes(&mode);
            self.upd(|s| s.mode_flags = new_val);
            let mut pf = self.rd(|s| s.pixel_format);
            pf.masks = mode_masks(&mode);
            self.upd(|s| s.pixel_format = pf);
            depth = mode.depth;
        }
        if self.rd(|s| s.screen_buffer_enabled)
            && let Some(sb) = self.screen_buffer.borrow().clone()
        {
            let m = desired_game_resolution();
            sb.init_screen(m.width, m.height, desired_prefer_flipping(), screen_color_type_for_depth(depth));
        }
        self.upd(|s| s.canvas_state = 0);
        depth
    }

    /// Marks the canvas as shut down, turns fullscreen off, then flushes the draw system's buffer caches.
    /// No window handle is kept in this port, so none is cleared.
    pub fn on_canvas_shutdown(&self) {
        self.upd(|s| s.canvas_state = 2);
        self.set_full_screen_mode(false);
        if let Some(ds) = crate::draw::draw_system() {
            ds.flush_buffer_caches();
        }
    }

    /// Does nothing when the mode is unchanged.
    /// Otherwise, unless the canvas was never set up, the screen buffer is uninitialised: its ready flag drops, and its init then returns early because it is still initialised, so it stays uninitialised.
    /// Going fullscreen queries the active draw buffer's width, height and color type, but the results are unused.
    /// The flag is then written. Unless the canvas is shut down, the screen buffer's VRAM preference refresh and restore run; both are empty here.
    pub fn set_full_screen_mode(&self, full: bool) {
        if full == self.rd(|s| s.full_screen) {
            return;
        }
        let sb = self.screen_buffer();
        if self.rd(|s| s.canvas_state) != 1
            && let Some(sb) = &sb
        {
            BufferInterface::uninitialize(sb.as_ref());
        }
        if full && let Some(sb) = &sb {
            let a = sb.active_draw_buffer();
            let _ = (a.width(), a.height(), a.get_color_type());
        }
        self.upd(|s| s.full_screen = full);
    }

    /// Message 0x8acaa95f, which the `SimGL` driver posts after a device restore, flushes the draw system's buffer caches. Every message is handled.
    pub fn do_message(&self, msg_type: u32) -> bool {
        if msg_type == MSG_FLUSH_BUFFER_CACHES
            && let Some(ds) = crate::draw::draw_system()
        {
            ds.flush_buffer_caches();
        }
        true
    }

    pub fn is_full_screen_mode(&self) -> bool {
        self.rd(|s| s.full_screen)
    }

    /// `ScreenBuffer()`.
    pub fn screen_buffer(&self) -> Option<Rc<ScreenBuffer>> {
        self.screen_buffer.borrow().clone()
    }

    /// `ActiveDrawBuffer()`: the screen buffer's active draw buffer.
    pub fn active_draw_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        self.screen_buffer().map(|sb| sb.active_draw_buffer())
    }

    /// `GetScreenColorType`: {1, 16} without a screen buffer.
    pub fn get_screen_color_type(&self) -> BufferColorType {
        match self.screen_buffer() {
            Some(sb) => sb.get_color_type(),
            None => BufferColorType::new(ct::NATIVE_1, 16),
        }
    }

    /// `ConvertRGBValueToNative` through the screen buffer.
    pub fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32 {
        self.screen_buffer().map_or(0, |sb| sb.convert_rgb_value_to_native(r, g, b))
    }

    /// Returns None when there is no screen buffer. Otherwise forwards the value to the buffer's conversion and returns Some, whatever that call reports.
    /// The results are returned as a tuple. When the buffer cannot convert, (0, 0, 0) is returned.
    pub fn convert_native_value_to_rgb(&self, value: u32) -> Option<(u8, u8, u8)> {
        let sb = self.screen_buffer()?;
        Some(sb.convert_native_value_to_rgb(value).unwrap_or((0, 0, 0)))
    }

    /// CreateBuffer(BufferInterface**): a new, uninitialised PixelBuffer.
    pub fn create_buffer(&self) -> Rc<PixelBuffer> {
        PixelBuffer::new()
    }

    /// `GetGameMetrics`.
    pub fn get_game_metrics(&self) -> DisplayMetrics {
        desired_game_resolution()
    }

    /// `CanvasRect`.
    pub fn canvas_rect(&self) -> Rect {
        self.rd(|s| s.canvas_rect)
    }

    /// `ShowCursor`: adds -1 when showing, +1 when hiding.
    pub fn show_cursor(&self, show: bool) {
        self.upd(|s| s.cursor_hide_count += if show { -1 } else { 1 });
    }

    /// `SetCursorBuffer` (size and hot spot are kept as unsigned shorts).
    pub fn set_cursor_buffer(&self, buffer: Option<Rc<dyn BufferInterface>>, hot_x: i32, hot_y: i32) {
        if let Some(b) = &buffer {
            let new_val = (b.width().trunc::<u16>(), b.height().trunc::<u16>());
            self.upd(|s| s.cursor_size = new_val);
            let new_val = (hot_x.trunc::<u16>(), hot_y.trunc::<u16>());
            self.upd(|s| s.cursor_hotspot = new_val);
        }
        *self.cursor_buffer.borrow_mut() = buffer;
    }

    /// `EnableCursorEmulation`.
    pub fn enable_cursor_emulation(&self, enable: bool) {
        self.upd(|s| s.no_cursor_emulation = !enable);
    }

    /// `PauseDraw` (W32) / `UnpauseDraw` / `IsDrawPaused`.
    pub fn pause_draw(&self) -> i32 {
        self.upd(|s| {
            s.draw_paused += 1;
            s.draw_paused
        })
    }
    pub fn unpause_draw(&self) -> i32 {
        self.upd(|s| {
            s.draw_paused -= 1;
            s.draw_paused
        })
    }
    pub fn is_draw_paused(&self) -> bool {
        self.rd(|s| s.draw_paused) != 0
    }

    /// `DisableScreenBuffer`: only before Init.
    pub fn disable_screen_buffer(&self) {
        if !self.rd(|s| s.initialized) {
            self.upd(|s| s.screen_buffer_enabled = false);
        }
    }

    /// `IsForceSystemRAMSurfaces` / `SetForceSystemRAMSurfaces`.
    pub fn is_force_system_ram_surfaces(&self) -> bool {
        self.rd(|s| s.force_system_ram)
    }
    pub fn set_force_system_ram_surfaces(&self, force: bool) {
        self.upd(|s| s.force_system_ram = force);
    }

    /// `VideoMemory` (W32): type 0 → free, type 2 → total.
    pub fn video_memory(&self, kind: u32) -> u32 {
        let (total, free) = self.platform.borrow().as_ref().map_or((0, 0), |p| p.video_memory_info());
        match kind {
            0 => free,
            2 => total,
            _ => 0,
        }
    }

    /// `GetCursorPosition` (W32: `SDL_GetMouseState`).
    pub fn get_cursor_position(&self) -> (i32, i32) {
        self.platform.borrow().as_ref().map_or((0, 0), |p| p.cursor_position())
    }

    /// The cursor rectangle Draw blits: the cursor buffer at the canvas'
    /// last cursor position minus the hot spot.
    fn cursor_rects(&self, canvas: &dyn CanvasInterface) -> (Rect, Rect) {
        let (w, h) = self.rd(|s| s.cursor_size);
        let (hx, hy) = self.rd(|s| s.cursor_hotspot);
        let src = Rect::new(0, 0, i32::from(w), i32::from(h));
        let x = canvas.last_cursor_position_x() - i32::from(hx);
        let y = canvas.last_cursor_position_y() - i32::from(hy);
        (src, Rect::new(x, y, i32::from(w) + x, i32::from(h) + y))
    }

    /// Draws one frame.
    pub fn draw(&self) -> bool {
        if self.rd(|s| s.draw_paused) != 0 {
            return true;
        }
        self.set_ui_rendering_mode();
        let canvas = self.canvas.borrow().clone();
        if let Some(c) = &canvas {
            c.force_full_system_redraw();
        }
        if self.rd(|s| s.screen_buffer_enabled)
            && let Some(sb) = self.screen_buffer()
        {
            let target = sb.active_draw_buffer();
            let cursor = self.cursor_buffer.borrow().clone();
            if target.is_ready()
                && self.rd(|s| s.cursor_hide_count) == 0
                && let (Some(cursor), Some(c)) = (cursor, &canvas)
            {
                let (src, dst) = self.cursor_rects(c.as_ref());
                if target.lock(0x8010) {
                    target.blt(cursor.as_ref(), &src, &dst, None);
                    target.unlock(0x8010);
                }
            }
            sb.swap();
        }
        if !self.rd(|s| s.lazy_flush) {
            return true;
        }
        let cursor = self.cursor_buffer.borrow().clone();
        if let (Some(cursor), Some(c)) = (cursor, &canvas) {
            let (src, dst) = self.cursor_rects(c.as_ref());
            self.render_buffer_to_screen(cursor.as_ref(), &src, &dst);
        }
        if let Some(d) = self.gdriver() {
            d.flush();
        }
        self.upd(|s| s.lazy_flush = false);
        true
    }

    /// Sets the fixed state the 2D layer draws with, and an orthographic projection of the viewport. The projection is built once and reused.
    pub fn set_ui_rendering_mode(&self) {
        let Some(d) = self.gdriver() else { return };
        if !d.is_device_ready() {
            return;
        }
        d.tex_stage(1);
        d.disable(5);
        d.tex_stage(0);
        d.enable(5);
        d.tex_stage_matrix(None, 3, 2, 1);
        d.tex_stage_coord(0);
        d.disable(2);
        d.enable(1);
        d.disable(1);
        d.disable(0);
        d.disable(4);
        d.disable(3);
        d.disable(6);
        d.alpha_multiplier(1.0);
        d.color_multiplier(1.0, 1.0, 1.0);
        d.depth_mask(false);
        d.color_mask(true);
        d.enable_vertex_colors(true, true);
        d.polygon_offset(0);
        d.set_viewport_full();
        let vp = d.get_viewport();
        let m = THREAD_STATE.with(|tls| {
            let o = &tls.ui_ortho;
            *o.get_or_init(|| ui_ortho_matrix(vp))
        });
        d.matrix_mode(1);
        d.load_matrix(&m);
        d.matrix_mode(0);
        d.load_identity();
    }

    /// Draws `src` of `buffer` to `dst` on the screen as textured quads, one draw per texture tile of the buffer's `SimGL` cache. A cache is created on the fly when the buffer has none, and is not attached to it.
    /// Stretching switches to linear filtering and half-texel insets. Buffers with an alpha channel are alpha-tested, and blended unless translucency is forced off. A shade color becomes the vertex color, with modulation. Color types 3 and 5 (RGB565) are refused.
    /// When the video mode's byte 0x2d says the driver blits itself, the source pixels go straight to the driver's `BitBlt`, or to `StretchBlt` when the sizes differ and the mode's byte 0x2e allows stretching. Color types with alpha use the `AlphaModulate` variants with white. The pixel row length is set first.
    /// The nSGLDX7 driver answers all of these with error 3, and the wgpu driver's modes never set the byte.
    fn render_buffer_bit_blt(
        &self,
        d: &dyn GDriverInterface,
        buffer: &dyn BufferInterface,
        src: &Rect,
        dst: &Rect,
        sel: usize,
        alpha: bool,
    ) {
        /// `d_100a27500`, `d_100a274e0` and `d_100a27520` for color types 2..=9:
        /// the eGDFormat, eGDType and bytes per pixel handed to the driver.
        const FORMAT: [u32; 8] = [5, 3, 3, 3, 3, 3, 2, 3];
        const TYPE: [u32; 8] = [1, 10, 10, 10, 10, 13, 1, 1];
        const BPP: [i32; 8] = [1, 2, 2, 2, 2, 2, 3, 4];
        let bpp = BPP[sel];
        let stride = buffer.get_color_surface_stride();
        let has_key = buffer.get_transparency();
        let bits = buffer.get_color_surface_bits();
        let key = if has_key { buffer.get_transparent_color().unwrap_or(0) } else { 0 };
        let offset = src.top.wrapping_mul(stride).wrapping_add(src.left.wrapping_mul(bpp));
        d.pixel_store(0, stride / bpp);
        // The pixels from the source rect's first one to the end of the
        // surface (the driver reads its rows from there).
        let len = (buffer.get_buffer_area().bottom.max(0).wrap::<usize>()) * (stride.max(0).wrap::<usize>());
        let data: &[u8] = if bits.is_null() || offset < 0 || offset.wrap::<usize>() >= len {
            &[]
        } else {
            let from = offset.wrap::<usize>();
            // SAFETY: `from < len`, and `len` bytes (the area's rows) follow `bits` inside the surface.
            unsafe { std::slice::from_raw_parts(bits.add(from), len - from) }
        };
        let (x, y) = (dst.left, dst.top);
        let (w, h) = (dst.right.wrapping_sub(dst.left), dst.bottom.wrapping_sub(dst.top));
        let (sw, sh) = (src.right.wrapping_sub(src.left), src.bottom.wrapping_sub(src.top));
        let same = sw == w && sh == h;
        let can_stretch = self.rd(|s| s.mode_flags).0 != 0;
        let (format, data_type) = (FORMAT[sel], TYPE[sel]);
        match (alpha, same) {
            (false, true) => d.bit_blt(x, y, w, h, format, data_type, data, has_key, key),
            (false, false) if can_stretch => d.stretch_blt(x, y, w, h, sw, sh, format, data_type, data, has_key, key),
            (true, true) => d.bit_blt_alpha_modulate(x, y, w, h, format, data_type, data, has_key, key, 0xFFFF_FFFF),
            (true, false) if can_stretch => {
                d.stretch_blt_alpha_modulate(x, y, w, h, sw, sh, format, data_type, data, has_key, key, 0xFFFF_FFFF);
            }
            _ => {}
        }
    }

    pub fn render_buffer_to_screen(&self, buffer: &dyn BufferInterface, src: &Rect, dst: &Rect) -> bool {
        self.render_buffer_impl(buffer, src, dst, true)
    }

    /// Speed optimisation: runs `RenderBufferToScreen` with only the driver state calls, for a
    /// frame the driver's target is not shown from (the screen buffer's `Swap` while the front
    /// end's compositor presents, [`crate::simgl::screen_buffer::set_presented_by_compositor`]).
    /// The same state reaches the driver, in the same order; the buffer's tiles are neither
    /// uploaded nor drawn. The bit-blt branch is not affected.
    pub fn render_buffer_state_only(&self, buffer: &dyn BufferInterface, src: &Rect, dst: &Rect) -> bool {
        self.render_buffer_impl(buffer, src, dst, false)
    }

    /// The cache used for `RenderBufferToScreen` is the buffer's own, or else the fallback kept for it ([`FallbackCache`]).
    /// A buffer that cannot be named (`as_rc` returns None) gets a new cache on each call.
    fn render_cache(&self, buffer: &dyn BufferInterface) -> Rc<dyn crate::buffer::BufferHardwareCache> {
        if let Some(c) = buffer.get_hardware_cache() {
            return c;
        }
        let Some(b) = buffer.as_rc() else {
            return crate::draw::BufferSimGLCache::new();
        };
        let (area, color_type) = (buffer.get_buffer_area(), buffer.get_color_type().color_type);
        let mut kept = self.fallback_caches.borrow_mut();
        // Dropped outside the borrow: a cache's Drop frees its textures through the driver.
        let mut gone: Vec<FallbackCache> = Vec::new();
        let mut i = 0;
        let mut found = None;
        while i < kept.len() {
            let e = &kept[i];
            match e.buffer.upgrade() {
                None => gone.push(kept.remove(i)),
                Some(eb) if Rc::ptr_eq(&eb, &b) => {
                    if e.area == area && e.color_type == color_type {
                        found = Some(e.cache.clone());
                        i += 1;
                    } else {
                        gone.push(kept.remove(i));
                    }
                }
                Some(_) => i += 1,
            }
        }
        let cache = if let Some(c) = found {
            // As a new cache: the buffer's pixels are uploaded again.
            c.invalidate();
            c
        } else {
            let c: Rc<dyn crate::buffer::BufferHardwareCache> = crate::draw::BufferSimGLCache::new();
            c.init(Rc::downgrade(&b));
            if kept.len() >= MAX_FALLBACK_CACHES {
                gone.push(kept.remove(0));
            }
            kept.push(FallbackCache { buffer: Rc::downgrade(&b), area, color_type, cache: c.clone() });
            c
        };
        drop(kept);
        drop(gone);
        cache
    }

    /// Reports how many buffers keep a fallback cache (used by tests).
    pub fn fallback_cache_count(&self) -> usize {
        self.fallback_caches.borrow().len()
    }

    fn render_buffer_impl(&self, buffer: &dyn BufferInterface, src: &Rect, dst: &Rect, draw: bool) -> bool {
        let Some(d) = self.gdriver() else { return false };
        if !d.is_device_ready() {
            return false;
        }
        let shade = buffer.query_shade_color();
        let has_shade = shade.is_some();
        let sel = buffer.get_color_type().color_type.wrapping_sub(2);
        if sel > 7 || (245u32 >> sel) & 1 == 0 {
            return false;
        }
        // 72058697844523009 = 0x0100010100000001: one byte per color type
        // 2..9, set for the types with alpha (2, 6, 7, 9).
        let alpha_test = (0x0100_0101_0000_0001u64 >> (sel * 8)) & 0xff != 0;
        if self.rd(|s| s.mode_flags).1 != 0 {
            self.render_buffer_bit_blt(d.as_ref(), buffer, src, dst, sel as usize, alpha_test);
            return true;
        }
        // Uses the buffer's own cache, whatever it is. A SimGL cache is only created when it has none ([`Self::render_cache`]).
        // A cache that is not a SimGL one fails the type check below, and nothing is drawn.
        // Without drawing, a buffer with no cache does not get a SimGL one, since none is needed for the state calls.
        let cache = if draw { Some(self.render_cache(buffer)) } else { buffer.get_hardware_cache() };
        let tiles = match &cache {
            Some(c) => match c.as_simgl_cache() {
                Some(t) => Some(t),
                None => return d.get_error() == 0,
            },
            None => None,
        };
        d.tex_stage(1);
        d.disable(5);
        d.tex_stage(0);
        d.enable(5);
        d.tex_stage_matrix(None, 3, 2, 1);
        let (sw, dw) = (src.right - src.left, dst.right - dst.left);
        let (sh, dh) = (src.bottom - src.top, dst.bottom - dst.top);
        let (stretch, sx, sy) = if sw == dw && sh == dh {
            (false, 1.0f32, 1.0f32)
        } else {
            (true, dw.to_f32_lossy() / sw.to_f32_lossy(), dh.to_f32_lossy() / sh.to_f32_lossy())
        };
        // The original calls these two and ignores the results.
        let _ = buffer.get_color_surface_bits();
        let _ = buffer.get_color_surface_stride();
        d.tex_env_mode(0, 0, u32::from(has_shade));
        d.depth_mask(false);
        d.depth_func(7);
        if alpha_test {
            d.enable(0);
            d.alpha_func(4, self.rd(|s| s.translucency_threshold));
            if self.rd(|s| s.force_no_translucency) {
                d.disable(4);
            } else {
                d.enable(4);
                d.blend_func(4, 5);
            }
        } else {
            d.disable(0);
            d.disable(4);
        }
        d.tex_parameter(0, 1, u32::from(stretch));
        d.tex_parameter(0, 0, u32::from(stretch));
        d.tex_parameter(0, 2, 2);
        d.tex_parameter(0, 3, 2);
        // State only: the end of the function without the tiles' upload and draws.
        let (true, Some(cache), Some(tiles)) = (draw, cache, tiles) else {
            d.disable(0);
            if has_shade {
                d.tex_env_mode(0, 0, 0);
            }
            return d.get_error() == 0;
        };
        let clock = crate::draw::draw_system().map_or(0, |ds| ds.get_buffer_cache_clock());
        // Refresh of the same cache, through its BufferHardwareCache part
        cache.refresh(clock);
        let tile_count = tiles.get_tile_count();
        let max_frags = tiles.get_max_fragments() as usize;
        let color = match shade {
            Some((c0, c1, c2, c3)) => u32::from_le_bytes([c0, c1, c2, c3]),
            None => 0xFFFF_FFFF,
        };
        let mut verts = vec![UiVertex { x: 0.0, y: 0.0, z: 0.0, color, u: 0.0, v: 0.0 }; max_frags * 4];
        let mut indices = vec![0u16; max_frags * 6];
        for q in 0..max_frags {
            let b = (q * 4).trunc::<u16>();
            indices[q * 6..q * 6 + 6].copy_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
        }
        // SAFETY: `verts` is neither moved nor reallocated until the last
        // DrawElements below.
        unsafe { d.interleaved_arrays(10, 0, verts.as_ptr().cast::<u8>()) };
        for t in 0..tile_count {
            let tile = tiles.get_tile(t);
            d.set_texture(tile.texture, 0);
            let (tw, th) = (tile.size.0.to_f32_lossy(), tile.size.1.to_f32_lossy());
            let mut quads = 0usize;
            for st in &tile.sub_tiles {
                let (rl, rt) = (st.src_x.cast_signed(), st.src_y.cast_signed());
                let (rr, rb) = (rl + st.width.cast_signed(), rt + st.height.cast_signed());
                if !(src.right > rl && src.left < rr && src.bottom > rt && src.top < rb) || quads >= max_frags {
                    continue;
                }
                let l = if src.left > rl { src.left } else { rl };
                let tp = if src.top > rt { src.top } else { rt };
                let r = if src.right < rr { src.right } else { rr };
                let b = if src.bottom < rb { src.bottom } else { rb };
                let tu0 = (l - rl) + st.tile_x.cast_signed();
                let tv0 = (tp - rt) + st.tile_y.cast_signed();
                let (mut u0, mut surface_bits) = (tu0.to_f32_lossy(), tv0.to_f32_lossy());
                let (mut u1, mut surface_stride) = ((tu0 + (r - l)).to_f32_lossy(), (tv0 + (b - tp)).to_f32_lossy());
                let (x0, y0, x1, y1);
                if stretch {
                    x0 = (l - src.left).to_f32_lossy() * sx + dst.left.to_f32_lossy();
                    y0 = (tp - src.top).to_f32_lossy() * sy + dst.top.to_f32_lossy();
                    x1 = dst.left.to_f32_lossy() + (r - src.left).to_f32_lossy() * sx;
                    y1 = dst.top.to_f32_lossy() + (b - src.top).to_f32_lossy() * sy;
                    u0 += 0.5;
                    surface_bits += 0.5;
                    u1 += -0.5;
                    surface_stride += -0.5;
                } else {
                    x0 = (dst.left + l - src.left).to_f32_lossy();
                    y0 = (tp + dst.top - src.top).to_f32_lossy();
                    x1 = (r + dst.left - src.left).to_f32_lossy();
                    y1 = (b + dst.top - src.top).to_f32_lossy();
                }
                let (nu0, nv0, nu1, nv1) = (u0 / tw, surface_bits / th, u1 / tw, surface_stride / th);
                let q = &mut verts[quads * 4..quads * 4 + 4];
                q[0].x = x0;
                q[0].y = y0;
                q[0].u = nu0;
                q[0].v = nv0;
                q[1].x = x0;
                q[1].y = y1;
                q[1].u = nu0;
                q[1].v = nv1;
                q[2].x = x1;
                q[2].y = y1;
                q[2].u = nu1;
                q[2].v = nv1;
                q[3].x = x1;
                q[3].y = y0;
                q[3].u = nu1;
                q[3].v = nv0;
                quads += 1;
            }
            d.draw_elements(0, (quads * 6).trunc::<i32>(), crate::simgl::driver::GDIndices::U16(&indices[..quads * 6]));
        }
        d.disable(0);
        if has_shade {
            d.tex_env_mode(0, 0, 0);
        }
        d.get_error() == 0
    }

    /// `LazyFlush`.
    pub fn lazy_flush_request(&self) {
        self.upd(|s| s.lazy_flush = true);
    }

    /// `GetScreenPixelFormat`.
    pub fn screen_pixel_format(&self) -> GPixelFormatDesc {
        self.rd(|s| s.pixel_format)
    }

    /// Shutdown.
    pub fn shutdown(&self) -> bool {
        if !self.rd(|s| s.initialized) {
            return true;
        }
        self.upd(|s| s.initialized = false);
        // Unsubscribes from the canvas messages.
        let canvas = self.canvas.borrow_mut().take();
        if let (Some(c), Some(t)) = (canvas, self.canvas_target.borrow_mut().take()) {
            c.remove_listener(&t);
        }
        // Removes the notification for message 0x8acaa95f from the message server.
        if let Some((server, target)) = self.notification.borrow_mut().take() {
            server.remove_notification(&target, MSG_FLUSH_BUFFER_CACHES);
        }
        if let Some(sb) = self.screen_buffer.borrow_mut().take() {
            sb.shutdown_screen();
        }
        // The kept fallback caches free their textures while the driver is still there.
        let kept = std::mem::take(&mut *self.fallback_caches.borrow_mut());
        drop(kept);
        self.free_all_drivers();
        true
    }

    /// Clears the current driver, then shuts down and releases every driver, and empties the map.
    fn free_all_drivers(&self) {
        self.set_gdriver(None);
        let drivers: Vec<Rc<dyn GDriverInterface>> = self.drivers.borrow().values().cloned().collect();
        for d in drivers {
            d.shutdown();
            framework::refcount::release(&*d); // Releases the driver's reference when all drivers are freed.
        }
        self.drivers.borrow_mut().clear();
    }

    pub fn is_initialized(&self) -> bool {
        self.rd(|s| s.initialized)
    }

    /// `OnTick`: Draw.
    pub fn on_tick(&self, _elapsed: u32) -> bool {
        self.draw()
    }
}

/// The graphic system's message target: hands the message to [`GraphicSystemImpl::do_message`]. The
/// target stops answering once the graphic system is gone.
struct GSMessageTarget(Weak<GraphicSystemImpl>);

impl framework::message2::MessageTarget2Interface for GSMessageTarget {
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        match self.0.upgrade() {
            Some(gs) if gs.is_initialized() => gs.do_message(msg.get_type()),
            _ => true,
        }
    }
}

/// The graphic system's canvas message target: hands the canvas message to
/// [`GraphicSystemImpl::on_canvas_message`]. The target stops answering once the graphic system is gone.
struct GSCanvasTarget(Weak<GraphicSystemImpl>);

impl crate::simgl::canvas::CanvasListener for GSCanvasTarget {
    fn on_canvas_message(&self, msg_type: u32) {
        if let Some(gs) = self.0.upgrade() {
            crate::simgl::canvas::CanvasListener::on_canvas_message(&*gs, msg_type);
        }
    }
}

/// `sVF_V3F_C4UB_T2F`, vertex format 10 (24 bytes): what `RenderBufferToScreen`
/// hands to `InterleavedArrays`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UiVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// ARGB, stored little-endian (B, G, R, A in memory).
    pub color: u32,
    pub u: f32,
    pub v: f32,
}

/// `SetUIRenderingMode`'s matrix for a viewport {l, t, r, b}:
/// m[0] = 2/(r-l), m[5] = -2/(b-t), m[12] = -1, m[13] = 1, m[14] = 0.5,
/// m[15] = 1, everything else 0 (row-major, translation in the last row).
pub fn ui_ortho_matrix(vp: Rect) -> [f32; 16] {
    let mut m = [0.0f32; 16];
    m[0] = 2.0 / (vp.right - vp.left).to_f32_lossy();
    m[5] = -2.0 / (vp.bottom - vp.top).to_f32_lossy();
    m[12] = -1.0;
    m[13] = 1.0;
    m[14] = 0.5;
    m[15] = 1.0;
    m
}

/// sGDMode accessors used here; see driver.rs for the layout.
fn mode_full_screen(mode: &GDMode) -> bool {
    mode.full_screen
}
fn mode_masks(mode: &GDMode) -> [u32; 4] {
    mode.masks
}
fn mode_flag_bytes(mode: &GDMode) -> (u8, u8) {
    (mode.flag_2e, mode.flag_2d)
}

/// GraphicSystemInterface (IID 0x0073283c), the class as its own face: the port has no
/// GraphicSystemInterface trait yet (66 slots, `tools/sc4skel.py --rust-iface
/// GraphicSystemInterface=GraphicSystemImpl`); its only implementation, this
/// struct, is the face (what `role::<GraphicSystemImpl>()` callers get).
impl framework::object::InterfaceId for GraphicSystemImpl {
    const IID: u32 = ids::IID_GZGRAPHICSYSTEM_B;
}

impl Object for GraphicSystemImpl {
    // Answers the interface IDs this graphic system supports: its platform base, then GraphicSystem2Interface, MessageTarget, FrameWorkHooks and GraphicSystemInterface, then the system-service and unknown interfaces.
    // The GraphicSystemInterface role is the struct itself.
    // The port has no trait for the platform base, MessageTarget or FrameWorkHooks. Those IIDs are not answered, since nothing in the port asks for them.
    framework::interfaces! { GraphicSystemImpl {
        dyn GraphicSystem2Interface,
        struct GraphicSystemImpl,
        dyn framework::system_service::SystemServiceInterface,
        dyn Object,
    } }
}

impl framework::system_service::SystemServiceInterface for GraphicSystemImpl {
    fn service_id(&self) -> u32 {
        ids::SERVICE_GZGRAPHICSYSTEM
    }
    fn set_service_id(&mut self, _id: u32) {}
    fn service_priority(&self) -> i32 {
        ids::PRIORITY_GZGRAPHICSYSTEM
    }
    fn service_tick_priority(&self) -> i32 {
        ids::PRIORITY_GZGRAPHICSYSTEM
    }
    fn is_service_running(&self) -> bool {
        self.rd(|s| s.service_running)
    }
    fn set_service_running(&mut self, running: bool) {
        self.upd(|s| s.service_running = running);
    }
    fn init(&mut self) -> bool {
        GraphicSystemImpl::init(self)
    }
    fn shutdown(&mut self) -> bool {
        GraphicSystemImpl::shutdown(self)
    }
    fn on_tick(&mut self, elapsed: u32) -> bool {
        GraphicSystemImpl::on_tick(self, elapsed)
    }
}

/// GraphicSystem2Interface (IID 3296425084): the base other modules reach the
/// graphic system through.
pub trait GraphicSystem2Interface: Object {
    fn get_gdriver(&self) -> Option<Rc<dyn GDriverInterface>>;
    fn get_gdriver_count(&self) -> u32;
    fn set_ui_rendering_mode(&self);
    fn render_buffer_to_screen(&self, buffer: &dyn BufferInterface, src: &Rect, dst: &Rect) -> bool;
    fn disable_screen_buffer(&self);
    fn get_screen_pixel_format(&self, desc: &mut GPixelFormatDesc) -> bool;
    fn lazy_flush(&self);
    fn set_enable_render_to_screen(&self, enable: bool);
    fn set_force_no_translucency(&self, force: bool, threshold: f32);
    fn is_translucency_enabled(&self) -> bool;
    fn get_translucency_threshold(&self) -> f32;
    fn enable_cursor_emulation(&self, enable: bool);
    fn enable_page_flipping(&self, enable: bool);
    fn is_page_flipping_enabled(&self) -> bool;
}
framework::interface_id!(dyn GraphicSystem2Interface = crate::ids::IID_IGZGRAPHICSYSTEM2);

impl GraphicSystem2Interface for GraphicSystemImpl {
    fn get_gdriver(&self) -> Option<Rc<dyn GDriverInterface>> {
        self.gdriver()
    }
    fn get_gdriver_count(&self) -> u32 {
        self.drivers.borrow().len().trunc::<u32>()
    }
    fn set_ui_rendering_mode(&self) {
        GraphicSystemImpl::set_ui_rendering_mode(self);
    }
    fn render_buffer_to_screen(&self, buffer: &dyn BufferInterface, src: &Rect, dst: &Rect) -> bool {
        GraphicSystemImpl::render_buffer_to_screen(self, buffer, src, dst)
    }
    fn disable_screen_buffer(&self) {
        GraphicSystemImpl::disable_screen_buffer(self);
    }
    fn get_screen_pixel_format(&self, desc: &mut GPixelFormatDesc) -> bool {
        *desc = self.rd(|s| s.pixel_format);
        true
    }
    fn lazy_flush(&self) {
        self.lazy_flush_request();
    }
    /// `SetEnableRenderToScreen`: empty in the original.
    fn set_enable_render_to_screen(&self, _enable: bool) {}
    fn set_force_no_translucency(&self, force: bool, threshold: f32) {
        self.upd(|s| s.force_no_translucency = force);
        self.upd(|s| s.translucency_threshold = threshold);
    }
    /// `IsTranslucencyEnabled`: !f180.
    fn is_translucency_enabled(&self) -> bool {
        !self.rd(|s| s.force_no_translucency)
    }
    fn get_translucency_threshold(&self) -> f32 {
        self.rd(|s| s.translucency_threshold)
    }
    fn enable_cursor_emulation(&self, enable: bool) {
        GraphicSystemImpl::enable_cursor_emulation(self, enable);
    }
    fn enable_page_flipping(&self, enable: bool) {
        self.upd(|s| s.page_flipping = enable);
    }
    fn is_page_flipping_enabled(&self) -> bool {
        self.rd(|s| s.page_flipping)
    }
}

/// Canvas messages: 0 runs canvas init, 1 runs canvas shutdown, and 7 re-initialises (shutdown, then init).
impl crate::simgl::canvas::CanvasListener for GraphicSystemImpl {
    /// Messages are ignored until init has succeeded.
    /// Message 0 runs canvas init, 1 canvas shutdown, and 7 re-init (shutdown, then init).
    fn on_canvas_message(&self, msg_type: u32) {
        use crate::simgl::canvas::canvas_msg;
        if !self.rd(|s| s.initialized) {
            return;
        }
        match msg_type {
            canvas_msg::INIT => {
                self.on_canvas_init();
            }
            canvas_msg::RESTORE => {
                self.on_canvas_shutdown();
                self.on_canvas_init();
            }
            canvas_msg::SHUTDOWN => self.on_canvas_shutdown(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod convert_native_tests {
    use super::*;

    /// Returns false without a screen buffer. With one, forwards the call to the buffer and returns true.
    /// Why: an earlier version of the trait implementation called itself forever.
    #[test]
    fn convert_native_value_to_rgb_follows_the_screen_buffer() {
        let gs = GraphicSystemImpl::new();
        assert_eq!(gs.convert_native_value_to_rgb(0x1234), None);
        *gs.screen_buffer.borrow_mut() = Some(ScreenBuffer::new());
        assert!(gs.convert_native_value_to_rgb(0x1234).is_some());
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_and_sync() {
        fn ss<T: Send + Sync>() {}
        ss::<GraphicSystemState>();
    }

    #[test]
    fn default_state_matches_the_constructor_defaults() {
        let s = GraphicSystemState::new(Rect::new(0, 0, 8, 6));
        assert_eq!(s.canvas_state, 1);
        assert!(s.screen_buffer_enabled && s.no_cursor_emulation && s.page_flipping);
        assert!(!s.initialized && !s.full_screen && !s.lazy_flush);
        assert_eq!((s.cursor_hide_count, s.draw_paused, s.default_driver_clsid), (0, 0, 0));
        assert_eq!(s.pixel_format.flags, 0x40);
    }

    #[test]
    fn accessors_round_trip_without_borrow_panics() {
        let gs = GraphicSystemImpl::new();
        gs.show_cursor(false);
        gs.show_cursor(false);
        gs.show_cursor(true);
        assert_eq!(gs.rd(|s| s.cursor_hide_count), 1);
        assert_eq!(gs.pause_draw(), 1);
        assert!(gs.is_draw_paused());
        assert_eq!(gs.unpause_draw(), 0);
        gs.set_driver_settings_ini_file_path("a.ini");
        gs.set_app_directory("dir/");
        assert_eq!(gs.rd(|s| (s.settings_ini_path.clone(), s.app_directory.clone())), ("a.ini".into(), "dir/".into()));
        gs.set_default_driver_class_id(7);
        assert_eq!(gs.rd(|s| s.default_driver_clsid), 7);
    }
}
