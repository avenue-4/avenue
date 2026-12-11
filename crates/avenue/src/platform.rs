//! The platform half the Mac build sets up before the framework starts
//! (MacMain): `MacDisplay` (the display mode, the largest window, the native
//! sizes) and the drivers `LoadAllDrivers` finds (GZGraphic2.ini's classes on
//! the Mac). The port's front end (the `avenue` binary, a headless test)
//! hands them in before `Framework::s_init`; `AddSystemServices` gives them
//! to the graphic system it makes, before the framework Inits it.

use std::cell::RefCell;
use std::rc::Rc;

use framework::cast::*;
use graphic::simgl::driver::GDriverInterface;
use graphic::simgl::graphic_system::PlatformDisplay;

pub mod app_icon;
pub mod fps_hud;
pub mod frame;
pub mod text_input;

/// The hook that copies the 3D back buffer under an area of the screen.
type Compose3dHook = Rc<dyn Fn(framework::math::Rect)>;

thread_local! {
    static DISPLAY: RefCell<Option<Rc<dyn PlatformDisplay>>> = const { RefCell::new(None) };
    static DRIVERS: RefCell<Vec<Rc<dyn GDriverInterface>>> = const { RefCell::new(Vec::new()) };
    static COMPOSE_3D: RefCell<Option<Compose3dHook>> = const { RefCell::new(None) };
}

/// The GUI draws on a software screen buffer, while the 3D view draws on the wgpu driver.
/// Right after the renderer's draw, the front end copies the driver's back buffer under the view's absolute area of the screen. Child windows then paint over it.
pub fn set_compose_3d(f: Option<Compose3dHook>) {
    COMPOSE_3D.with(|x| *x.borrow_mut() = f);
}

/// See [`set_compose_3d`]: called by the 3D view after its renderer drew (no-op without a hook).
pub fn compose_3d(area: framework::math::Rect) {
    // This exists only in Avenue: the advisor faces shown by the HTML HUD, which appear through holes in the
    // HUD over the 3D world, are drawn into the view's frame before the frame is handed on.
    #[cfg(feature = "blitz-ui")]
    crate::ui_bridge::faces::draw_into_frame();
    if let Some(f) = COMPOSE_3D.try_with(|x| x.borrow().clone()).ok().flatten() {
        f(area);
    }
}

/// The 3D view's frame under the GUI (see `avenue::platform::set_compose_3d`). With the front
/// end's GPU frame path ([`frame`]) the driver's target goes to the compositor on the GPU and
/// the view's area becomes a hole in the UI layer. Otherwise the old way: the driver's back
/// buffer, after what is queued is drawn, read at the game's (logical) resolution and written
/// into the software screen over the view's area; a driver pixel is a screen pixel.
pub fn compose_driver_frame<S: graphic::wgpu_driver::DriverSink>(
    gs: &av_win::graphic_bind::GGraphicSystem,
    driver: &graphic::wgpu_driver::WgpuDriver<S>,
    area: framework::math::Rect,
) {
    if frame::stage_3d(gs, driver, area) {
        return;
    }
    let (dw, dh) = driver.size();
    let px = driver.read_pixels();
    let scr = &gs.screen();
    let (sw, sh) = (scr.width().min(dw), scr.height().min(dh));
    let (x0, y0) = (area.left.max(0).cast_unsigned(), area.top.max(0).cast_unsigned());
    let (x1, y1) = ((area.right.max(0).cast_unsigned()).min(sw), (area.bottom.max(0).cast_unsigned()).min(sh));
    scr.lock(graphic::buffer::LOCK_WRITE);
    // Direct surface write below, outside the wrappers that report damage (W1.8).
    gs.mark_damage(&area);
    // Port (speed): an X8R8G8B8 screen takes the rows straight into the surface its Lock
    // describes (the same value SetPixel's point writes: ConvertRGBValueToNative, alpha FF);
    // pixel by pixel through the draw context this took ~70% of the frame in release.
    let bits = scr.get_color_surface_bits();
    let stride = scr.get_color_surface_stride() as isize;
    let ct = scr.get_color_type().color_type;
    if !bits.is_null() && scr.get_bytes_per_pixel() == 4 && matches!(ct, 8 | 9) && x0 < x1 {
        for y in y0..y1 {
            let src = &px[((y * dw + x0) * 4) as usize..((y * dw + x1) * 4) as usize];
            // SAFETY: row `y` is inside the locked screen (clamped to its size above), so the offset stays in the surface.
            // The surface is a 4-byte-per-pixel buffer whose rows start on 4-byte boundaries.
            #[allow(clippy::cast_ptr_alignment)]
            let row_start = unsafe { bits.offset(y.wrap::<isize>() * stride) }.cast::<u32>();
            // SAFETY: `x0 < x1` is clamped to the screen width, so the column offset stays inside the row.
            let first = unsafe { row_start.add(x0 as usize) };
            // SAFETY: `x1 - x0` u32 pixels at `first` are inside the locked surface (clamped above), and the surface is
            // locked for writing, so nothing else aliases the row.
            let row = unsafe { std::slice::from_raw_parts_mut(first, (x1 - x0) as usize) };
            for (d, c) in row.iter_mut().zip(src.as_chunks::<4>().0) {
                *d = 0xff00_0000 | u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]);
            }
        }
    } else {
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * dw + x) * 4) as usize;
                scr.set_pixel(x, y, scr.convert_rgb_value_to_native(px[i], px[i + 1], px[i + 2]));
            }
        }
    }
    scr.unlock(graphic::buffer::LOCK_WRITE);
}

/// The 3D a window drew in its paint, over the GUI (see `av_win::draw_support::set_compose_window_3d`):
/// the pixels of `area` whose depth the draw wrote (below the 1.0 the window cleared it to) go
/// from the driver's back buffer into the software screen; the rest keeps what the GUI drew.
pub fn compose_driver_window<S: graphic::wgpu_driver::DriverSink>(
    gs: &av_win::graphic_bind::GGraphicSystem,
    driver: &graphic::wgpu_driver::WgpuDriver<S>,
    area: framework::math::Rect,
) {
    let scr = &gs.screen();
    let (dw, dh) = driver.size();
    let (sw, sh) = (scr.width().min(dw).cast_signed(), scr.height().min(dh).cast_signed());
    let (x0, y0) = (area.left.max(0), area.top.max(0));
    let (x1, y1) = (area.right.min(sw), area.bottom.min(sh));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let (w, h) = (x1 - x0, y1 - y0);
    let (px, depth) = driver.read_rect(x0, y0, w, h);
    scr.lock(graphic::buffer::LOCK_WRITE);
    for r in 0..h {
        for k in 0..w {
            let i = (r * w + k).wrap::<usize>();
            if depth[i] < 1.0 {
                let c = &px[i * 4..i * 4 + 4];
                scr.set_pixel(
                    (x0 + k).cast_unsigned(),
                    (y0 + r).cast_unsigned(),
                    scr.convert_rgb_value_to_native(c[0], c[1], c[2]),
                );
            }
        }
    }
    scr.unlock(graphic::buffer::LOCK_WRITE);
}

/// `MacDisplay` for this thread's graphic system.
pub fn set_display(d: Option<Rc<dyn PlatformDisplay>>) {
    DISPLAY.with(|x| *x.borrow_mut() = d);
}

pub fn display() -> Option<Rc<dyn PlatformDisplay>> {
    DISPLAY.try_with(|x| x.borrow().clone()).ok().flatten()
}

/// A driver the graphic system can load (added under its class ID).
pub fn add_gdriver(d: Rc<dyn GDriverInterface>) {
    DRIVERS.with(|x| x.borrow_mut().push(d));
}

pub fn gdrivers() -> Vec<Rc<dyn GDriverInterface>> {
    DRIVERS.try_with(|x| x.borrow().clone()).unwrap_or_default()
}

/// Drops what was handed in (between boots on one thread).
pub fn clear() {
    set_display(None);
    set_compose_3d(None);
    let _ = DRIVERS.try_with(|x| x.borrow_mut().clear());
}

/// Makes the backing store's framebuffer calls ([`crate::render_3d::BackingStoreFramebuffer`]) on the wgpu driver's context.
pub struct WgpuBackingStore<S: graphic::wgpu_driver::DriverSink = graphic::wgpu_driver::render::Renderer> {
    pub driver: Rc<graphic::wgpu_driver::WgpuDriver<S>>,
}

/// Blit mask (`GL_COLOR_BUFFER_BIT` | `GL_DEPTH_BUFFER_BIT`, 16640) and filter (`GL_NEAREST`, 9728) used when saving and restoring the backing store.
const BACKING_STORE_BLIT: (u32, u32) = (0x4100, 0x2600);

impl<S: graphic::wgpu_driver::DriverSink> crate::render_3d::BackingStoreFramebuffer for WgpuBackingStore<S> {
    fn blit_to_backing_store(&self, fbo: u32, src: [i32; 4], dst: [i32; 4]) {
        self.driver.gl_blit_framebuffer(0, fbo, src, dst, BACKING_STORE_BLIT.0, BACKING_STORE_BLIT.1);
        ui_backing_store_blit(true, src, dst);
    }
    fn blit_from_backing_store(&self, fbo: u32, src: [i32; 4], dst: [i32; 4]) {
        self.driver.gl_blit_framebuffer(fbo, 0, src, dst, BACKING_STORE_BLIT.0, BACKING_STORE_BLIT.1);
        ui_backing_store_blit(false, src, dst);
    }
    /// A driver sink without framebuffer objects answers (0, false): no backing store.
    fn create_backing_store(&self, width: i32, height: i32) -> (u32, bool) {
        self.driver.gl_create_framebuffer(width, height).unwrap_or((0, false))
    }
    fn delete_framebuffer(&self, fbo: u32) {
        self.driver.gl_delete_framebuffer(fbo);
    }
}

/// The GUI screen's half of the backing store. The renderer's 2D view objects draw into the same back buffer as the 3D view. The region view's tiled canvas blits its tiles into the active draw buffer. The 3D draw saves the whole viewport once, and every later frame starts by restoring it, which puts the clean canvas back under the GUI before the windows plot.
/// The active draw buffer here is the screen's software buffer, outside the driver's framebuffer, so the framebuffer blits alone never restored it. The tutorial signpost's arrow (a private buffer presented with alpha blending) was blended every frame over earlier arrows, leaving a ghost trail.
/// This mirrors each backing-store blit on the screen: the same rectangles (GL framebuffer coordinates, rows from the bottom of the screen) between the screen and a copy of its size.
pub struct UiBackingStore {
    pub gs: Rc<av_win::graphic_bind::GGraphicSystem>,
    /// The saved screen (physical pixels, rows of `width * 4` bytes, top row first).
    pub bits: Vec<u8>,
    pub size: (u32, u32),
}

thread_local! {
    static UI_BACKING_STORE: RefCell<Option<UiBackingStore>> = const { RefCell::new(None) };
}

/// Installs (or removes) [`UiBackingStore`] over this graphic system's screen.
pub fn install_ui_backing_store(gs: Option<Rc<av_win::graphic_bind::GGraphicSystem>>) {
    let _ = UI_BACKING_STORE
        .try_with(|u| *u.borrow_mut() = gs.map(|gs| UiBackingStore { gs, bits: Vec::new(), size: (0, 0) }));
}

/// A GL framebuffer rectangle (`x0, y0, x1, y1`, rows counted from the bottom of a screen `height` rows high,
/// logical pixels) as a top-down rectangle of physical pixels (`left, top, right, bottom`).
pub fn gl_rect_to_screen(r: [i32; 4], height: i32, scale: i32) -> [i32; 4] {
    [r[0] * scale, (height - r[3]) * scale, r[2] * scale, (height - r[1]) * scale]
}

/// Copies the rectangle `src` of `from` to `dst` of `to` (both `w`x`h` physical pixels, rows of the given strides;
/// top-down rectangles of the same size as the GL blit's, clipped to both images). With `only_changed`, rows
/// already equal are left alone. The rows written, top-down, as (first, end); None when none were.
#[allow(clippy::too_many_arguments)]
pub fn copy_rect(
    from: &[u8],
    from_stride: usize,
    to: &mut [u8],
    to_stride: usize,
    (w, h): (u32, u32),
    src: [i32; 4],
    dst: [i32; 4],
    only_changed: bool,
) -> Option<(usize, usize)> {
    let (dx, dy) = (dst[0] - src[0], dst[1] - src[1]);
    let (w, h) = (w.cast_signed(), h.cast_signed());
    let l = src[0].max(0).max(-dx);
    let t = src[1].max(0).max(-dy);
    let r = src[2].min(src[0] + (dst[2] - dst[0])).min(w).min(w - dx);
    let b = src[3].min(src[1] + (dst[3] - dst[1])).min(h).min(h - dy);
    if l >= r || t >= b {
        return None;
    }
    let mut rows: Option<(usize, usize)> = None;
    for y in t..b {
        let s = y.wrap::<usize>() * from_stride + l.wrap::<usize>() * 4;
        let d = (y + dy).wrap::<usize>() * to_stride + (l + dx).wrap::<usize>() * 4;
        let n = (r - l).wrap::<usize>() * 4;
        let (a, z) = (&from[s..s + n], &mut to[d..d + n]);
        if only_changed && a == &*z {
            continue;
        }
        z.copy_from_slice(a);
        let yy = (y + dy).wrap::<usize>();
        rows = Some(rows.map_or((yy, yy + 1), |(a, _)| (a, yy + 1)));
    }
    rows
}

/// The parts of the top-down rectangle `r` outside `hole` (each `left, top, right, bottom`, non-empty): `r` itself
/// when there is no hole or they do not meet, else up to four bands (above, below, left, right of the hole).
pub fn rect_minus(r: [i32; 4], hole: Option<[i32; 4]>) -> Vec<[i32; 4]> {
    if r[0] >= r[2] || r[1] >= r[3] {
        return Vec::new();
    }
    let Some(h) = hole.filter(|h| h[0] < r[2] && h[2] > r[0] && h[1] < r[3] && h[3] > r[1]) else {
        return vec![r];
    };
    let (mt, mb) = (r[1].max(h[1]), r[3].min(h[3]));
    [
        [r[0], r[1], r[2], h[1].min(r[3])],
        [r[0], h[3].max(r[1]), r[2], r[3]],
        [r[0], mt, h[0].min(r[2]), mb],
        [h[2].max(r[0]), mt, r[2], mb],
    ]
    .into_iter()
    .filter(|p| p[0] < p[2] && p[1] < p[3])
    .collect()
}

/// See [`UiBackingStore`]: `save` mirrors a blit from the framebuffer to the backing store, else the other way.
/// Only the parts of the screen outside the compositor's hole over a 3D view (the city) are copied: under the hole
/// the GUI layer is cleared every frame (`frame::stage_3d`) and the 3D's backing store is all on the GPU.
///
/// Port plumbing fix (the city's ghost of a closed submenu): before, a blit was skipped only when it lay wholly
/// inside the hole. One that reached past it (a `DoTranslatedViewUpdate` shift, the first city frame, a view
/// smaller than the screen) saved the GUI over the 3D (an open submenu) into the store and later restored that
/// snapshot onto the UI layer, so a closed submenu came back as a straight-edged ghost. The hole's part of a blit is
/// now never copied either way.
fn ui_backing_store_blit(save: bool, src: [i32; 4], dst: [i32; 4]) {
    let _ = UI_BACKING_STORE.try_with(|u| {
        let mut u = u.borrow_mut();
        let Some(u) = u.as_mut() else { return };
        let gs = u.gs.clone();
        let scale = gs.scale.max(1).cast_signed();
        let height = gs.screen().height().cast_signed();
        let (src, dst) = (gl_rect_to_screen(src, height, scale), gl_rect_to_screen(dst, height, scale));
        let (dx, dy) = (dst[0] - src[0], dst[1] - src[1]);
        let pieces = rect_minus(if save { src } else { dst }, frame::hole_rect());
        if pieces.is_empty() {
            return;
        }
        let written = gs.with_screen_bits(|bits, stride, w, h| {
            if u.size != (w, h) {
                u.size = (w, h);
                u.bits = vec![0; w as usize * h as usize * 4];
            }
            let store_stride = w as usize * 4;
            let mut written = Vec::new();
            for p in &pieces {
                let shift = |r: [i32; 4], x: i32, y: i32| [r[0] + x, r[1] + y, r[2] + x, r[3] + y];
                if save {
                    copy_rect(bits, stride, &mut u.bits, store_stride, (w, h), *p, shift(*p, dx, dy), false);
                } else if let Some((a, b)) =
                    copy_rect(&u.bits, store_stride, bits, stride, (w, h), shift(*p, -dx, -dy), *p, true)
                {
                    let (a, b) = (a.trunc::<u32>().cast_signed(), b.trunc::<u32>().cast_signed());
                    written.push([p[0].max(0), a, p[2].min(w.cast_signed()), b]);
                }
            }
            written
        });
        for r in written.into_iter().flatten() {
            // Written through the surface bits, outside the wrappers that report damage and outside the window
            // plot that reports screen writes (logical pixels, rounded outwards). The redraw skip must hear of it:
            // a clean panel it would leave on the screen lies under the restored canvas now and plots again.
            let r = framework::math::Rect::new(
                r[0] / scale,
                r[1] / scale,
                (r[2] + scale - 1) / scale,
                (r[3] + scale - 1) / scale,
            );
            gs.mark_damage(&r);
            if av_win::win::redraw_skip::active() {
                av_win::win::redraw_skip::note_write(r);
            }
        }
    });
}

/// Hands the driver's framebuffer calls to the 3D renderer before framework initialisation, which creates the backing store. Same thread as the game.
pub fn install_backing_store<S: graphic::wgpu_driver::DriverSink>(driver: Rc<graphic::wgpu_driver::WgpuDriver<S>>) {
    crate::render_3d::with_driver_statics(|s| s.framebuffer_ops = Some(Rc::new(WgpuBackingStore { driver })));
}

/// A fixed `MacDisplay`: the mode, the largest window and the native sizes.
pub struct FixedDisplay {
    pub current: (u32, u32, u32),
    pub window_max: (i32, i32),
    pub natives: Vec<(u32, u32)>,
}

impl PlatformDisplay for FixedDisplay {
    fn current_mode(&self) -> (u32, u32, u32) {
        self.current
    }
    fn window_max_sizes(&self) -> (i32, i32) {
        self.window_max
    }
    fn nth_native_resolution(&self, n: usize) -> (u32, u32) {
        self.natives.get(n).or(self.natives.last()).copied().unwrap_or((self.current.0, self.current.1))
    }
    /// Reports the machine's video memory ([`crate::mac_display`]), whatever the fixed mode. Returning (0, 0) made the graphics rules pick the software driver and the Low cars and sims setting (no vehicles, no pedestrians) on a first run.
    fn video_memory_info(&self) -> (u32, u32) {
        crate::mac_display::video_memory_info()
    }
}

/// Set to "1" to use the owner's real `~/Documents` (the bin's `--real-user-dir`).
pub const REAL_USER_DIR_ENV: &str = "AVENUE_REAL_USER_DIR";
/// Overrides the sandbox Documents folder.
pub const DOCUMENTS_ENV: &str = "AVENUE_DOCUMENTS";

/// The user's Documents folder (the user-domain documents directory). The user data directory is this folder plus "`SimCity` 4/".
/// Unlike the original game, the port never writes to the owner's real saves. By default this is a sandbox Documents folder
/// (`AVENUE_DOCUMENTS`, else `~/Library/Application Support/sc4port/Documents`) whose `SimCity 4/Regions` is copied once from the
/// real `~/Documents/SimCity 4/Regions` the first time it is missing. The real folder is used only with `AVENUE_REAL_USER_DIR=1`
/// (the bin's `--real-user-dir`). A `-UserDir:<path>` command-line argument still overrides the whole user directory.
/// The folders are `framework::os`'s: on macOS `~/Documents` and `~/Library/Application Support`. On Windows, unlike macOS,
/// the real folder is the Windows game's "My Documents" (`FOLDERID_Documents`, its `CSIDL_PERSONAL`) and the sandbox
/// `%APPDATA%\sc4port\Documents`. On Linux the XDG Documents folder and `$XDG_DATA_HOME/sc4port/Documents`.
pub fn documents_folder() -> Option<String> {
    let real = framework::os::documents_dir()?.to_string_lossy().into_owned();
    if std::env::var(REAL_USER_DIR_ENV).is_ok_and(|v| v == "1") {
        return Some(real);
    }
    let sandbox = match sandbox_override(std::env::var_os(DOCUMENTS_ENV).as_deref()) {
        Some(d) => d,
        None => framework::os::port_data_dir()?.join("sc4port/Documents").to_string_lossy().into_owned(),
    };
    seed_sandbox(std::path::Path::new(&real), std::path::Path::new(&sandbox));
    Some(sandbox)
}

/// The sandbox Documents folder a value of [`DOCUMENTS_ENV`] names, without trailing slashes; `None` when it is
/// unset, or empty, blank or only slashes (that would make the sandbox the current directory).
fn sandbox_override(value: Option<&std::ffi::OsStr>) -> Option<String> {
    let d = value?.to_string_lossy().trim_end_matches('/').to_string();
    (!d.trim().is_empty()).then_some(d)
}

/// Copies `<real>/SimCity 4/Regions` to `<sandbox>/SimCity 4/Regions` when the
/// latter is missing: into a temporary sibling first, then renamed, so two
/// processes starting together never see half a copy. Only reads `real`.
fn seed_sandbox(real: &std::path::Path, sandbox: &std::path::Path) {
    let dst = sandbox.join("SimCity 4").join("Regions");
    if dst.exists() {
        return;
    }
    let src = real.join("SimCity 4").join("Regions");
    let parent = sandbox.join("SimCity 4");
    if std::fs::create_dir_all(&parent).is_err() || !src.is_dir() {
        return;
    }
    let tmp = parent.join(format!(".Regions-seed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    if copy_tree(&src, &tmp).is_ok() && std::fs::rename(&tmp, &dst).is_ok() {
        crate::log_line!("avenue: user dir sandbox seeded from {}", src.display());
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

fn copy_tree(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let to = dst.join(e.file_name());
        let ty = e.file_type()?;
        if ty.is_dir() {
            copy_tree(&e.path(), &to)?;
        } else if ty.is_file() {
            std::fs::copy(e.path(), to)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod sandbox_tests {
    use super::*;

    /// Behaviour: `AVENUE_DOCUMENTS` names the sandbox without its trailing slashes; a value that is empty, blank or
    /// only slashes is treated as unset (the default sandbox), like the port's other variables. Why: trimming `/` to
    /// an empty path made the sandbox the current directory, so the real Regions were copied into `./SimCity 4/`
    /// wherever the game was started and the user directory pointed at `/SimCity 4/`.
    #[test]
    fn an_empty_documents_override_is_unset() {
        let over = |v: &str| sandbox_override(Some(std::ffi::OsStr::new(v)));
        assert_eq!(over("/tmp/docs/"), Some("/tmp/docs".to_owned()));
        assert_eq!(over("/tmp/docs"), Some("/tmp/docs".to_owned()));
        assert_eq!(over("rel/docs//"), Some("rel/docs".to_owned()));
        for unset in ["", "/", "///", "  "] {
            assert_eq!(over(unset), None, "{unset:?}");
        }
        assert_eq!(sandbox_override(None), None);
    }

    /// The sandbox is seeded from the real folder once, and the real folder
    /// is only read.
    #[test]
    fn seed_copies_regions_once() {
        let base = std::env::temp_dir().join(format!("sc4-sandbox-{}", std::process::id()));
        let real = base.join("real");
        let sb = base.join("sb");
        std::fs::create_dir_all(real.join("SimCity 4/Regions/Timbuktu")).unwrap();
        std::fs::write(real.join("SimCity 4/Regions/Timbuktu/City - A.sc4"), b"x").unwrap();
        seed_sandbox(&real, &sb);
        assert_eq!(std::fs::read(sb.join("SimCity 4/Regions/Timbuktu/City - A.sc4")).unwrap(), b"x");
        std::fs::write(sb.join("SimCity 4/Regions/Timbuktu/City - A.sc4"), b"y").unwrap();
        seed_sandbox(&real, &sb);
        assert_eq!(std::fs::read(sb.join("SimCity 4/Regions/Timbuktu/City - A.sc4")).unwrap(), b"y");
        assert_eq!(std::fs::read(real.join("SimCity 4/Regions/Timbuktu/City - A.sc4")).unwrap(), b"x");
        let _ = std::fs::remove_dir_all(&base);
    }
}

/// The system queries the config rule manager makes, answered for this machine and the port's graphic system. Installed by app init when the front end gave none (`config_rule_manager::set_config_system_info`).
/// Platform-layer divergences:
/// - The user name is the passwd entry's full name and the host name comes from gethostname, not the Mac's localized host name.
/// - The module name and version are read from the installed bundle's `CFBundleName` and `CFBundleShortVersionString`. The port's binary is not in the game's bundle, so they are the installed bundle's values ("Sim City 4 Deluxe Edition", "1.2.1", its Info.plist).
/// - The driver record and description are the wgpu driver's: hardware, DXT, 8 texture stages; no antialiasing.
pub struct HostSystemInfo;

/// The value of `hw.cpufrequency_max` as the Apple-silicon translation layer reports it to an `x86_64` process (2.4 GHz). The config log written on that machine shows `cpuSpeed = 2400` and a recommended graphic detail of 3.
pub const ROSETTA_HW_CPUFREQUENCY_MAX: u64 = 2_400_000_000;

/// Divides a frequency in hertz by 1,000,000 using `(v * 0x431bde82d7b634db) >> 64 >> 18` (the compiler's unsigned division by 1000000), truncated to the 32-bit result.
pub fn cpu_speed_from_frequency(v: u64) -> u32 {
    (((u128::from(v) * 0x431b_de82_d7b6_34db_u128) >> 64) as u64 >> 18) as u32
}

/// `GS()` as the port's concrete graphic system.
fn gs() -> Option<Rc<graphic::simgl::graphic_system::GraphicSystemImpl>> {
    graphic::services::get::<Rc<graphic::simgl::graphic_system::GraphicSystemImpl>>(
        graphic::ids::SERVICE_GZGRAPHICSYSTEM,
    )
}

impl crate::config_rule_manager::ConfigSystemInfo for HostSystemInfo {
    /// `NSFullUserName` ([`crate::os::config_user_name`]: on the Mac the passwd gecos, else the
    /// login name).
    fn user_name(&self) -> String {
        crate::os::config_user_name()
    }
    fn module_name(&self) -> String {
        "Sim City 4 Deluxe Edition".into()
    }
    fn module_version(&self) -> String {
        "1.2.1".into()
    }
    /// The Mac build returns the literal "Windows NT 5.1".
    fn system_version(&self) -> String {
        "Windows NT 5.1".into()
    }
    /// Returns no name; the string is left empty.
    fn cpu_name(&self) -> String {
        String::new()
    }
    /// gethostname (`framework::os`).
    fn host_name(&self) -> String {
        framework::os::host_name()
    }
    /// Always 0 on this platform.
    fn cpu_flags(&self) -> u32 {
        0
    }
    /// Reads sysctl `hw.cpufrequency_max` (8 bytes, 0 when absent) and divides it by 1000000 with a multiply-shift.
    /// The key is read via [`crate::os::hw_cpu_frequency_max`], which on Apple silicon and outside macOS yields [`ROSETTA_HW_CPUFREQUENCY_MAX`] (see its divergences).
    fn cpu_speed(&self) -> u32 {
        cpu_speed_from_frequency(crate::os::hw_cpu_frequency_max())
    }
    /// The screen metrics, read from the graphics state.
    fn screen_mode(&self) -> [u32; 3] {
        gs().map_or([0, 0, 32], |gs| {
            let m = gs.get_screen_metrics();
            [m.width, m.height, m.depth]
        })
    }
    /// Reports the host's maximum memory and its free plus inactive memory, in MB, each rounded up to a multiple of 4. On failure it returns 134217728 / 16777216.
    /// (`framework::version::get_system_memory`, the query per OS in `framework::os`)
    fn system_memory(&self) -> (u32, u32) {
        let (_, total, free) = framework::version::get_system_memory();
        (total, free)
    }
    /// Reads the graphics state's memory figure (2: video memory, 0: texture memory).
    fn graphic_memory(&self, which: u32) -> u32 {
        gs().map_or(0, |gs| gs.video_memory(which))
    }
    fn driver_info(&self) -> crate::config_rule_manager::DriverInfo {
        let full = gs().is_some_and(|gs| gs.is_full_screen_mode());
        crate::config_rule_manager::DriverInfo {
            name: framework::string::EngineString::from_str("wgpu"),
            fullscreen: u8::from(full),
            // B0441: the original game's driver record says 2 (the D3D shim's two
            //             texture units); the config log printed 8.
            // Vendor/device ids stay the real hardware's (platform glue).
            texture_stages: 2,
            dxt: 1,
            hardware_driver: 1,
        }
    }
    fn antialiasing_enabled(&self) -> bool {
        false
    }
    /// Whether the renderer created its backing store framebuffer.
    fn backing_store(&self) -> bool {
        crate::render_3d::Render3D::has_backing_store()
    }
    /// The graphics driver's description. When it is empty, the fallback driver string "Mac OS" is used.
    fn driver_description(&self) -> String {
        let d = gs()
            .and_then(|gs| graphic::simgl::graphic_system::GraphicSystem2Interface::get_gdriver(&*gs))
            .map(|d| d.get_driver_info())
            .unwrap_or_default();
        if d.is_empty() { "Mac OS".to_string() } else { d }
    }
}

/// Builds a `CFString` from the text as UTF-8. If the bytes are not valid UTF-8 (as with the Latin-1 and DBCS texts from resource errors), nothing is shown.
/// Otherwise calls the `CFString` variant with flag 0 (the char* flag is dropped), then releases the string.
pub fn mac_tools_message_box_a(text: &[u8], _flag: u8) {
    let text = match text.iter().position(|&b| b == 0) {
        Some(n) => &text[..n],
        None => text,
    };
    if std::str::from_utf8(text).is_err() {
        return;
    }
    mac_tools_message_box_a_cf(text, 0);
}

/// Does nothing off the main thread ([`framework::os::is_main_thread`]). Otherwise copies the text into a 512-byte UTF-8 buffer and shows it as an error alert when `flag` is set, or as an information alert otherwise.
/// There is no SDL here, so the modal alert comes from [`crate::os::show_alert`] (`CFUserNotificationDisplayAlert` on macOS) and has no parent window. A text that does not fit the 512-byte buffer shows an empty message.
/// With `AVENUE_BACKGROUND` set (automated runs) the alert is not shown and the text goes to stderr, so nothing waits for a click.
pub fn mac_tools_message_box_a_cf(text: &[u8], is_error: u8) {
    if !framework::os::is_main_thread() {
        return;
    }
    let text: &[u8] = if text.len() >= 512 { b"" } else { text };
    if os_alerts_suppressed() {
        eprintln!("SimCity 4: {}", String::from_utf8_lossy(text));
        return;
    }
    crate::os::show_alert(text, is_error != 0);
}

// This exists only in Avenue: the automation switches (AVENUE_BACKGROUND / AVENUE_MUTE) as an
// API for the headless test kernel, which must not depend on the process environment.
static NO_OS_ALERTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static NO_AUDIO_OUTPUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// No OS alert (`MessageBoxA`'s CFUserNotification): the text goes to stderr.
pub fn set_os_alerts_suppressed(on: bool) {
    NO_OS_ALERTS.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// `set_os_alerts_suppressed(true)` or `AVENUE_BACKGROUND` in the environment.
pub fn os_alerts_suppressed() -> bool {
    NO_OS_ALERTS.load(std::sync::atomic::Ordering::Relaxed) || std::env::var_os("AVENUE_BACKGROUND").is_some()
}

/// The environment switch the tools set on every automated run of the game (tools/sc4kit's
/// runner): port-only tooling, never a player's setting.
pub const AUTOMATED_ENV: &str = "AVENUE_AUTOMATED";

/// This exists only in Avenue (tooling): this process is an automated run (`AVENUE_BACKGROUND` or
/// `AVENUE_AUTOMATED` in the environment). Such a run reads no mod of the owner's
/// (`crate::mod_boot::isolate`) and renders the 3D at scale 1 (`frame::render_scale`), so its
/// saves, shots and goldens depend neither on the user's folders nor on the display.
pub fn automated_run() -> bool {
    automated_run_in(|k| std::env::var_os(k))
}

/// [`automated_run`] with the environment given.
pub fn automated_run_in(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> bool {
    ["AVENUE_BACKGROUND", AUTOMATED_ENV].iter().any(|k| var(k).is_some())
}

/// No audio output device (the mixer still runs).
pub fn set_audio_output_muted(on: bool) {
    NO_AUDIO_OUTPUT.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// `set_audio_output_muted(true)` or `AVENUE_MUTE` in the environment.
pub fn audio_output_muted() -> bool {
    NO_AUDIO_OUTPUT.load(std::sync::atomic::Ordering::Relaxed) || std::env::var_os("AVENUE_MUTE").is_some()
}

#[cfg(test)]
mod headless_switch_tests {
    #[test]
    fn switches_turn_on_without_the_environment() {
        super::set_os_alerts_suppressed(true);
        super::set_audio_output_muted(true);
        assert!(super::os_alerts_suppressed() && super::audio_output_muted());
        // An alert headless: printed, no modal OS window to wait for.
        super::mac_tools_message_box_a_cf(b"headless", 0);
    }

    /// Behaviour: the kit's marker or a background run makes an automated run; nothing else does.
    /// Why: port-only tooling (mods isolated in automated runs, docs/ARCHITECTURE.md "Mods").
    #[test]
    fn automated_runs_are_the_kit_marker_or_a_background_run() {
        let env = |set: &'static [&'static str]| move |k: &str| set.contains(&k).then(|| std::ffi::OsString::from("1"));
        assert!(!super::automated_run_in(env(&[])));
        assert!(!super::automated_run_in(env(&["AVENUE_SECONDS", "AVENUE_MUTE"])));
        assert!(super::automated_run_in(env(&["AVENUE_BACKGROUND"])));
        assert!(super::automated_run_in(env(&[super::AUTOMATED_ENV])));
    }
}

#[cfg(test)]
mod backing_store_tests;

#[cfg(test)]
mod ui_backing_store_skip_tests;

#[cfg(test)]
mod b0441_tests {
    use super::*;
    use crate::config_rule_manager::ConfigSystemInfo;

    /// The driver record reports 2 texture units, so the config log shows `textureStages = 2`.
    #[test]
    fn driver_info_texture_stages_is_two() {
        assert_eq!(HostSystemInfo.driver_info().texture_stages, 2);
    }
}

#[cfg(test)]
mod ui_backing_store_tests {
    use super::*;

    /// GL rows count from the bottom: the bottom 10 rows of a 100-row screen are the top-down rows 90..100.
    #[test]
    fn gl_rects_flip_to_top_down_and_scale() {
        assert_eq!(gl_rect_to_screen([5, 0, 20, 10], 100, 1), [5, 90, 20, 100]);
        assert_eq!(gl_rect_to_screen([0, 0, 64, 48], 48, 2), [0, 0, 128, 96]);
    }

    /// Port plumbing (city ghost of a closed submenu): a backing-store blit reaching past the 3D view's hole is
    /// split into the bands outside it, so the hole's pixels (the GUI over the 3D) are never saved nor restored; no
    /// hole, or a rectangle beside it, is copied whole; one inside it gives nothing.
    #[test]
    fn rect_minus_keeps_only_the_parts_outside_the_hole() {
        let hole = Some([10, 10, 90, 50]);
        assert_eq!(rect_minus([0, 0, 100, 60], None), vec![[0, 0, 100, 60]]);
        assert_eq!(rect_minus([0, 0, 5, 5], hole), vec![[0, 0, 5, 5]]);
        assert!(rect_minus([20, 20, 30, 30], hole).is_empty());
        assert!(rect_minus([5, 5, 5, 9], hole).is_empty(), "an empty rectangle gives nothing");
        let p = rect_minus([0, 0, 100, 60], hole);
        assert_eq!(p, vec![[0, 0, 100, 10], [0, 50, 100, 60], [0, 10, 10, 50], [90, 10, 100, 50]]);
        let area: i32 = p.iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum();
        assert_eq!(area, 100 * 60 - 80 * 40, "the bands tile the rectangle minus the hole");
        // A translated blit shifted past the hole's right edge: only the strip beyond it.
        assert_eq!(rect_minus([40, 10, 110, 50], hole), vec![[90, 10, 110, 50]]);
    }

    /// A shifted blit (`DoTranslatedViewUpdate`'s) keeps the size, clips to both images and reports the rows it
    /// wrote; with `only_changed` equal rows are not counted.
    #[test]
    fn copy_rect_shifts_clips_and_reports_rows() {
        let (w, h) = (8u32, 6u32);
        let from: Vec<u8> = (0..w * h * 4).map(|i| (i % 251).trunc::<u8>()).collect();
        let mut to = vec![0u8; from.len()];
        let rows = copy_rect(&from, 32, &mut to, 32, (w, h), [0, 0, 8, 6], [2, 1, 10, 7], false);
        assert_eq!(rows, Some((1, 6)));
        assert_eq!(&to[32 + 8..32 + 32], &from[..24]);
        assert_eq!(&to[..32], &[0u8; 32]);
        let again = copy_rect(&from, 32, &mut to, 32, (w, h), [0, 0, 8, 6], [2, 1, 10, 7], true);
        assert_eq!(again, None, "nothing changed");
    }

    /// Region view, tutorial signpost: the canvas drawn by the renderer's static pass is saved with the backing store, and each frame's restore puts it back on the GUI screen while the store is valid. The signpost arrow, alpha blended over it, therefore sits on the clean canvas rather than over the previous frame's arrow.
    /// Why: the canvas and the GUI are drawn into the same back buffer, which the backing store copies.
    #[test]
    fn the_backing_store_restores_the_canvas_under_the_gui() {
        let (_wm, gs) = av_win::graphic_bind::setup(16, 12).expect("graphic setup");
        install_ui_backing_store(Some(gs.clone()));
        let canvas = |gs: &av_win::graphic_bind::GGraphicSystem| {
            gs.with_screen_bits(|b, stride, w, h| {
                (0..h as usize).flat_map(|y| b[y * stride..y * stride + w as usize * 4].to_vec()).collect::<Vec<u8>>()
            })
            .expect("screen bits")
        };
        gs.with_screen_bits(|b, _, _, _| b.iter_mut().enumerate().for_each(|(i, v)| *v = (i % 253).trunc::<u8>()));
        let clean = canvas(&gs);
        // SaveBackingStore of the whole viewport (GL coordinates), then the GUI paints an arrow over it.
        ui_backing_store_blit(true, [0, 0, 16, 12], [0, 0, 16, 12]);
        gs.with_screen_bits(|b, stride, _, _| b[5 * stride + 6 * 4..5 * stride + 9 * 4].fill(0xee));
        let _ = gs.take_damage();
        // The next frame's RestoreBackingStore.
        ui_backing_store_blit(false, [0, 0, 16, 12], [0, 0, 16, 12]);
        assert!(canvas(&gs) == clean, "the arrow's pixels are gone, the canvas is back");
        assert!(
            matches!(gs.take_damage(), av_win::graphic_bind::Damage::Rect(r) if r.top <= 5 && r.bottom > 5),
            "the restored rows are reported to the frame commit"
        );
        install_ui_backing_store(None);
    }
}
