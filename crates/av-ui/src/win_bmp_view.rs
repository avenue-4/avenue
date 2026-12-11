//! A view derived from [`WinBMP`] that shows its image zoomed and scrolled, used for the snapshot album and region thumbnails.
//! The struct embeds the base, forwards the inherited slots to `bmp::base::*` and overrides the ones this view changes.
//! Fields added by the view: zooming and scrolling flags (u8, both enabled), fit-image flag (u8, off), zoom min 0.125 and max 16.0 (f32), alignment (i32, 0 = top left, otherwise centred), zoom (f32, starts at 1.0), destination rect of the image in window pixels (four i32), scroll origin (two i32), right-drag anchor (two i32), time of last auto scroll (u64), minimum ms per scroll (u32, 20).
//! The av_iface interface carries Graphic buffers while `WinBMP` keeps `Window` buffers; the bridge is av_win's `GBuf` wrapper. `free_memory` is a no-op because Rust owns the memory.

use av_iface::msg::{self, MessageId};
use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

use av_iface::ui_api::{IID_I_WIN_BMP_VIEW, WinBMPViewInterface};
use av_win::controls::bmp::{self, WinBMP, WinBMPInterface, bmp_flag};
use av_win::controls::value_support;
use av_win::draw::BufferInterface;
use av_win::graphic_bind::GBuf;
use av_win::message::Message;
use av_win::win::{self, WinInterface, WinRef, Window};
use framework::Object;
use framework::math::Rect;
use framework::string::EngineString;

/// Writes one buffer to the named file with the given quality; answers the save status.
type SaveFn<'a> = dyn Fn(&EngineString, &Rc<dyn BufferInterface>, u32) -> u32 + 'a;

/// `cWinBMPView::DoMessage` / `OnMouseDownR`: the auto-scroll message the view
/// posts to itself while the right button holds the capture (0xFE342D2A).
pub const MSG_AUTO_SCROLL: u32 = <msg::AutoScroll as MessageId>::ID;
/// `cWinBMPView::Init`: COM()->GetClassObject(0xA2FFB5D3, 0x02FFBB60, &mpImageFactory).
pub const CLSID_GZ_GIMEX_FACTORY: u32 = 0xa2ff_b5d3;
/// `cWinBMPView::Init`: the IID asked of the av_image factory class.
pub const IID_IGZ_GIMEX_FACTORY: u32 = 0x02ff_bb60;

pub mod alignment {
    /// The image's top left corner at the origin.
    pub const TOP_LEFT: i32 = 0;
    /// Any other value: the image centred in the window.
    pub const CENTER: i32 = 1;
}

/// PixelBuffer lock flags `Paint` uses (0x8001 around the fill, 0x8010 around the blt).
const LOCK_FILL: u32 = 0x8001;
const LOCK_BLT: u32 = 0x8010;

thread_local! {
    /// cWinBMPView::mpImageFactory (static, shared by every view).
    static GIMEX_FACTORY: RefCell<Option<Rc<RefCell<av_image::factory::GimexFactory>>>> = const { RefCell::new(None) };
}

/// Loads the image file at `path` into a new buffer of `color_type` through the av_image image
/// loader, wrapped for av_win as a `graphic_bind::GBuf`. `None` when the file cannot be loaded.
pub fn gimex_factory_load_from_file(path: &EngineString, color_type: u32) -> Option<Rc<dyn BufferInterface>> {
    let b = ::av_lib::load_save_region_view_thumbnail::gimex_factory_load_from_file(path, color_type.cast_signed());
    b.map(|b| Rc::new(av_win::graphic_bind::GBuf(b)) as Rc<dyn BufferInterface>)
}

/// Saves the whole buffer by querying its area and passing that rectangle to [`gimex_factory_save_to_file_rect`].
pub fn gimex_factory_save_to_file(path: &EngineString, buffer: &Rc<dyn BufferInterface>, quality: u32) -> u32 {
    let area = buffer.get_buffer_area();
    gimex_factory_save_to_file_rect(path, &**buffer, &area, quality)
}

/// The graphic buffer behind a av_win buffer (the [`GBuf`] that load and GS give): the
/// surface bits and row stride are read from the `BufferInterface`.
fn graphic_buffer(b: &dyn BufferInterface) -> Rc<dyn graphic::BufferInterface> {
    b.graphic_buffer().expect("a cIGZBuffer without a surface (not a Graphic cGZBuffer)")
}

/// Opens the file for writing, creating or truncating it (the `CreateAlways` disposition). If that fails, returns 0.
/// Otherwise saves the rectangle of the buffer through a writer chosen by the path's extension, closes the file and returns the save's result.
pub fn gimex_factory_save_to_file_rect(
    path: &EngineString,
    buffer: &dyn BufferInterface,
    rect: &Rect,
    quality: u32,
) -> u32 {
    use framework::file::{AccessMode, CreateDisposition, DiskFile};
    let mut file = DiskFile::with_path(path.as_str());
    if file.open(AccessMode::Write, CreateDisposition::CreateAlways, 1).is_err() {
        return 0;
    }
    let ok = gimex_factory_save_to_file_writer(&mut file, path.as_str(), buffer, rect, quality);
    file.close();
    u32::from(ok)
}

/// Locks the buffer and converts the rectangle's pixels into a 32-bit frame via a new factory's `save`, as `write_bmp_to_file` does, then writes the encoded bytes to the file.
/// Returns false when no writer exists for the extension (`BeginWrite` fails).
fn gimex_factory_save_to_file_writer(
    file: &mut framework::file::DiskFile,
    path: &str,
    buffer: &dyn BufferInterface,
    rect: &Rect,
    quality: u32,
) -> bool {
    let g = graphic_buffer(buffer);
    let ct = g.get_color_type();
    let stride = g.get_color_surface_stride().max(0).wrap::<usize>();
    if !g.lock(0x8040) {
        return false;
    }
    let p = g.get_color_surface_bits();
    let bits = if p.is_null() {
        Vec::new()
    } else {
        // SAFETY: the locked surface has `height` rows of `stride` bytes.
        unsafe { std::slice::from_raw_parts(p, stride * g.height() as usize) }.to_vec()
    };
    g.unlock(0x8040);
    let r = [rect.left, rect.top, rect.right, rect.bottom];
    let Some((ok, bytes)) = av_image::factory::GimexFactory::new().save(
        &bits,
        stride,
        ct.color_type,
        ct.bits_per_pixel,
        r,
        49,
        Some(path),
        quality.cast_signed(),
    ) else {
        return false;
    };
    let _ = file.write(&bytes);
    ok
}
pub use framework::x86::cvttss2si as cvtt;

/// cWinBMPView.
pub struct WinBMPView {
    pub bmp: WinBMP,
    #[allow(
        dead_code,
        reason = "the self handle the original's InterfaceLookup hands out; nothing in the port reads it yet"
    )]
    me: Weak<WinBMPView>,
    st: RefCell<WinBmpViewState>,
}

/// Plain-data members of `WinBMPView`, kept in one `Send + Sync` struct behind `st`.
#[derive(Clone)]
struct WinBmpViewState {
    zooming: bool,
    scrolling: bool,
    fit_image_in_view: bool,
    zoom_min: f32,
    zoom_max: f32,
    alignment: i32,
    zoom: f32,
    dest: [i32; 4],
    origin: (i32, i32),
    drag: (i32, i32),
    last_scroll_ms: u64,
    min_ms_per_scroll: u32,
}

const _: () = {
    const fn plain<T: Send + Sync>() {}
    plain::<WinBmpViewState>();
};

crate::plain_state::plain_state_accessors!(WinBMPView, st, {
    zooming / put_zooming: bool,
    scrolling / put_scrolling: bool,
    fit_image_in_view / put_fit_image_in_view: bool,
    zoom_min / put_zoom_min: f32,
    zoom_max / put_zoom_max: f32,
    alignment / put_alignment: i32,
    zoom / put_zoom: f32,
    dest / put_dest: [i32; 4],
    origin / put_origin: (i32, i32),
    drag / put_drag: (i32, i32),
    last_scroll_ms / put_last_scroll_ms: u64,
    min_ms_per_scroll / put_min_ms_per_scroll: u32,
});

impl WinBMPView {
    /// Constructs the view with its defaults, then registers it as a `Window`.
    pub fn new() -> Rc<WinBMPView> {
        let rc = Rc::new_cyclic(|me| WinBMPView {
            bmp: WinBMP::new_data(),
            me: me.clone(),
            st: RefCell::new(WinBmpViewState {
                zooming: true,
                scrolling: true,
                fit_image_in_view: false,
                zoom_min: f32::from_bits(0x3e00_0000),
                zoom_max: f32::from_bits(0x4180_0000),
                alignment: 0,
                zoom: 1.0,
                dest: [0, 0, 0, 0],
                origin: (0, 0),
                drag: (0, 0),
                last_scroll_ms: 0,
                min_ms_per_scroll: 20,
            }),
        });
        let dynrc: WinRef = rc.clone();
        Window::attach(&dynrc);
        rc
    }

    // ---- state readers (tests, callers) ----

    pub fn zoom_range(&self) -> (f32, f32) {
        (self.zoom_min(), self.zoom_max())
    }
    pub fn dest_rect(&self) -> [i32; 4] {
        self.dest()
    }
    pub fn view_flags(&self) -> (bool, bool, bool) {
        (self.zooming(), self.scrolling(), self.fit_image_in_view())
    }
    pub fn drag_anchor(&self) -> (i32, i32) {
        self.drag()
    }

    // ---- trivials ----

    pub fn set_min_ms_per_scroll(&self, ms: u32) {
        self.put_min_ms_per_scroll(ms);
    }
    pub fn set_should_fit_image_in_view(&self, on: bool) {
        self.put_fit_image_in_view(on);
    }
    pub fn enable_zooming(&self, on: bool) {
        self.put_zooming(on);
    }
    pub fn enable_scrolling(&self, on: bool) {
        self.put_scrolling(on);
    }

    /// Returns the stored image buffer without adding a reference.
    pub fn get_bmp_ptr(&self) -> Option<Rc<dyn BufferInterface>> {
        self.bmp.image_ref()
    }

    /// Returns the image width, or 0 when there is no image.
    pub fn get_image_width(&self) -> u32 {
        self.bmp.image_ref().map_or(0, |b| b.width())
    }

    /// Returns the image height, or 0 when there is no image.
    pub fn get_image_height(&self) -> u32 {
        self.bmp.image_ref().map_or(0, |b| b.height())
    }

    /// Clamps the zoom to its range, clamps the scroll origin and computes the image's destination rectangle. Returns nothing.
    pub fn calculate_all_metrics(&self) {
        let w = self.get_image_width();
        let h = self.get_image_height();
        let ww = self.get_w().cast_unsigned();
        let wh = self.get_h().cast_unsigned();
        if w == 0 || h == 0 {
            return;
        }
        // Clamps the zoom to its range; a NaN zoom is left unchanged.
        let mut z = self.zoom();
        let lo = self.zoom_min();
        if lo > z {
            self.put_zoom(lo);
            z = lo;
        } else {
            let hi = self.zoom_max();
            if z > hi {
                self.put_zoom(hi);
                z = hi;
            }
        }
        let align = self.alignment();
        let (mut ox, mut oy) = self.origin();
        let sw = w.to_f32_lossy() * z;
        let swi = cvtt(sw);
        if ww < swi.cast_unsigned() {
            let oxf = ox.to_f32_lossy();
            if align != 0 {
                let half = ww >> 1;
                let lim = sw - half.cast_signed().to_f32_lossy();
                if oxf > lim {
                    ox = cvtt(lim);
                }
                if (ox.cast_unsigned()) < half {
                    ox = half.cast_signed();
                }
            } else {
                let lim = sw - ww.to_f32_lossy();
                if oxf > lim {
                    ox = cvtt(lim);
                }
                if ox < 0 {
                    ox = 0;
                }
            }
        } else {
            // The horizontal offset is zero when aligned top left, otherwise half the width.
            ox = if align == 0 { 0 } else { (w >> 1).cast_signed() };
        }
        self.put_origin((ox, oy));
        let sh = h.to_f32_lossy() * z;
        let shi = cvtt(sh);
        let centered;
        let mut half_wh = 0u32;
        if wh < shi.cast_unsigned() {
            let oyf = oy.to_f32_lossy();
            if align != 0 {
                half_wh = wh >> 1;
                let lim = sh - half_wh.cast_signed().to_f32_lossy();
                if oyf > lim {
                    oy = cvtt(lim);
                }
                if (oy.cast_unsigned()) < half_wh {
                    oy = half_wh.cast_signed();
                }
                centered = true;
            } else {
                let lim = sh - wh.to_f32_lossy();
                if oyf > lim {
                    oy = cvtt(lim);
                }
                if oy < 0 {
                    oy = 0;
                }
                centered = false;
            }
        } else if align != 0 {
            // The vertical offset is half the height in both alignments; it is kept as the origin only when centred.
            oy = (h >> 1).cast_signed();
            half_wh = wh >> 1;
            centered = true;
        } else {
            oy = 0;
            centered = false;
        }
        self.put_origin((ox, oy));
        if centered {
            let cx = ((ww >> 1).cast_signed()).wrapping_sub(swi / 2);
            let cy = (half_wh.cast_signed()).wrapping_sub(shi / 2);
            let r = cvtt(sw + cx.to_f32_lossy());
            let b = cvtt(sh + cy.to_f32_lossy());
            let dx = ((w >> 1).cast_signed()).wrapping_sub(ox);
            let dy = ((h >> 1).cast_signed()).wrapping_sub(oy);
            self.put_dest([cx.wrapping_add(dx), cy.wrapping_add(dy), r.wrapping_add(dx), b.wrapping_add(dy)]);
        } else {
            self.put_dest([ox.wrapping_neg(), oy.wrapping_neg(), swi.wrapping_sub(ox), shi.wrapping_sub(oy)]);
        }
    }

    pub fn set_alignment(&self, a: i32) {
        if self.alignment() == a {
            return;
        }
        self.put_alignment(a);
        self.calculate_all_metrics();
        self.invalidate_self_and_parents();
    }

    /// Zoom limits are clamped: the minimum to at least 0.25, the maximum to at most 256.
    pub fn set_zoom_range_min_max(&self, lo: f32, hi: f32) -> bool {
        self.put_zoom_min(if 0.25 > lo { 0.25 } else { lo });
        self.put_zoom_max(if 256.0 < hi { 256.0 } else { hi });
        true
    }

    /// Sets the zoom and keeps the image pixel at the window centre unchanged.
    pub fn set_zoom(&self, x: f32) -> bool {
        let old_origin = self.origin();
        let lo = self.zoom_min();
        let old = self.zoom();
        let mut nz = lo;
        if !(lo > x) {
            let hi = self.zoom_max();
            nz = x;
            if x > hi {
                nz = hi;
            }
        }
        if old == nz {
            return true;
        }
        let cx = self.get_w() / 2;
        let cy = self.get_h() / 2;
        let (mut ix, mut iy) = (0, 0);
        self.window_pixel_to_image_pixel(cx, cy, &mut ix, &mut iy);
        self.put_zoom(nz);
        self.calculate_all_metrics();
        self.center_on_image_pixel(ix, iy);
        self.calculate_all_metrics();
        if self.origin() == old_origin && self.zoom() == old {
            return true;
        }
        self.invalidate_self_and_parents();
        true
    }

    /// Multiplies the zoom by the factor and sets it.
    pub fn zoom_in(&self, f: f32) -> bool {
        self.set_zoom(f * self.zoom())
    }

    /// Returns false when the factor itself is below the zoom minimum (the factor is compared, not the resulting zoom).
    /// Otherwise divides the zoom by the factor and sets it.
    pub fn zoom_out(&self, f: f32) -> bool {
        if self.zoom_min() > f {
            return false;
        }
        self.set_zoom(self.zoom() / f)
    }

    pub fn set_origin(&self, x: i32, y: i32) -> bool {
        self.put_origin((x, y));
        self.calculate_all_metrics();
        self.invalidate_self_and_parents();
        true
    }

    pub fn center_on_image_pixel(&self, x: i32, y: i32) -> bool {
        let iw = self.get_image_width();
        let ih = self.get_image_height();
        let ww = self.get_w().cast_unsigned();
        if iw < ww {
            let wh = self.get_h().cast_unsigned();
            if x < 0 || ih < wh {
                return false;
            }
        } else if x < 0 {
            return false;
        }
        let iw2 = self.get_image_width();
        if y < 0 || iw2 <= x.cast_unsigned() {
            return false;
        }
        if self.get_image_height() <= y.cast_unsigned() {
            return false;
        }
        let ww = self.get_w().cast_unsigned();
        let wh = self.get_h().cast_unsigned();
        let z = self.zoom();
        let mut xs = x.to_f32_lossy() * z;

        let ys = if self.alignment() != 0 {
            z * y.to_f32_lossy()
        } else {
            xs -= (ww >> 1).cast_signed().to_f32_lossy();
            z * y.to_f32_lossy() - (wh >> 1).cast_signed().to_f32_lossy()
        };
        self.put_origin((cvtt(xs), cvtt(ys)));
        self.calculate_all_metrics();
        self.invalidate_self_and_parents();
        true
    }

    /// The result of converting the window pixel to an image pixel is ignored.
    pub fn center_on_window_pixel(&self, x: i32, y: i32) -> bool {
        let (mut ix, mut iy) = (0, 0);
        self.window_pixel_to_image_pixel(x, y, &mut ix, &mut iy);
        self.center_on_image_pixel(ix, iy)
    }

    pub fn window_pixel_to_image_pixel(&self, x: i32, y: i32, ix: &mut i32, iy: &mut i32) -> bool {
        *ix = x;
        *iy = y;
        if self.bmp.image_ref().is_none() {
            return false;
        }
        let d = self.dest();
        *ix = ix.wrapping_sub(d[0]);
        *iy = iy.wrapping_sub(d[1]);
        let z = self.zoom();
        *ix = cvtt((*ix).to_f32_lossy() / z);
        *iy = cvtt((*iy).to_f32_lossy() / z);
        let vx = *ix;
        if vx < 0 || vx.cast_unsigned() >= self.get_image_width() {
            return false;
        }
        let vy = *iy;
        if vy < 0 {
            return false;
        }
        (vy.cast_unsigned()) < self.get_image_height()
    }

    /// Scroll's step for ±1: a 32th of the image side, at least 1.
    fn scroll_step(d: i32, side: impl Fn() -> u32) -> i32 {
        match d {
            1 => {
                let s = side() >> 5;
                if s != 0 { s.cast_signed() } else { 1 }
            }
            -1 => {
                let s = side() >> 5;
                if s < 1 { -1 } else { (s.cast_signed()).wrapping_neg() }
            }
            _ => d,
        }
    }

    /// A step of ±1 moves by one 32nd of the image.
    pub fn scroll(&self, dx: i32, dy: i32) -> bool {
        if dx | dy == 0 {
            return true;
        }
        let old = self.origin();
        let dx = Self::scroll_step(dx, || self.get_image_width());
        let dy = Self::scroll_step(dy, || self.get_image_height());
        self.put_origin((old.0.wrapping_add(dx), old.1.wrapping_add(dy)));
        self.calculate_all_metrics();
        if self.origin() == old {
            return true;
        }
        self.invalidate_self_and_parents();
        true
    }

    pub fn clear_bmp(&self) {
        self.set_bmp(None);
    }

    /// Stores the image, resets the origin to 0, recalculates metrics and invalidates this view and its parents.
    pub fn set_bmp(&self, image: Option<Rc<dyn BufferInterface>>) {
        bmp::base::set_bmp(self, image);
        self.put_origin((0, 0));
        self.calculate_all_metrics();
        self.invalidate_self_and_parents();
    }

    /// Nothing to free: Rust owns the memory this would release.
    pub fn free_memory(&self, _p: *mut c_void) {}

    /// Writes the image to a file. The type (0 means 2) picks the extension: 1 `.png`, 2 `.jpg`, 3 `.gif`, 4 `.bmp`.
    /// The extension is appended when the name does not already end with it (byte comparison, case-sensitive).
    /// If the name changed, any existing file under the old name is deleted and `name` is updated to the new one.
    /// Then saves the buffer at quality 100 (the quality and extension arguments are not used) and returns the save's result.
    pub fn write_bmp_to_file(
        buffer: &Rc<dyn BufferInterface>,
        kind: u32,
        name: &mut EngineString,
        quality: u32,
        ext: &EngineString,
    ) -> i32 {
        Self::write_bmp_to_file_with(buffer, kind, name, quality, ext, &gimex_factory_save_to_file)
    }

    /// [`WinBMPView::write_bmp_to_file`] with the final save step supplied as `save` (tests record the call there).
    pub fn write_bmp_to_file_with(
        buffer: &Rc<dyn BufferInterface>,
        kind: u32,
        name: &mut EngineString,
        _quality: u32,
        _ext: &EngineString,
        save: &SaveFn<'_>,
    ) -> i32 {
        let mut path: Vec<u8> = name.as_str().as_bytes().to_vec();
        let orig: Vec<u8> = name.as_str().as_bytes().to_vec();
        let ext: Option<&[u8]> = match if kind != 0 { kind } else { 2 } {
            1 => Some(b".png"),
            3 => Some(b".gif"),
            4 => Some(b".bmp"),
            2 => Some(b".jpg"),
            _ => None,
        };
        if let Some(e) = ext
            && !path.ends_with(e)
        {
            path.extend_from_slice(e);
        }
        let path = EngineString::from_str(&String::from_utf8_lossy(&path));
        if path.as_str().as_bytes() != orig.as_slice() {
            // A file counts as existing when a stat of it succeeds. Removal deletes the file.
            let old = String::from_utf8_lossy(&orig).into_owned();
            if std::fs::metadata(&old).is_ok() {
                let _ = framework::file::DiskFile::delete(&old);
            }
            *name = EngineString::from_str(path.as_str());
        }
        save(&path, buffer, 100).cast_signed()
    }

    /// Loads the image file at `path` as a 32-bit buffer, creating the shared av_image factory on
    /// first use. `None` when the file cannot be loaded.
    pub fn load_bmp_from_file(path: &EngineString) -> Option<Rc<dyn BufferInterface>> {
        GIMEX_FACTORY.with(|f| {
            let mut f = f.borrow_mut();
            if f.is_none() {
                *f = Some(Rc::new(RefCell::new(av_image::factory::GimexFactory::new())));
            }
        });
        gimex_factory_load_from_file(path, 9)
    }

    /// Loads the image at `path`. If loading fails, clears the image and returns false.
    /// If fit-to-window is enabled and the image is larger than the window on one axis (window size divided by image size below 1.0 on width or height), the image is resampled into a new buffer the size of the window.
    /// That buffer replaces the image when its initialisation succeeded, even if one of the locks fails.
    /// Then sets the image and returns true.
    pub fn set_bmp_from_file(&self, path: &EngineString) -> bool {
        let Some(src) = Self::load_bmp_from_file(path) else {
            self.set_bmp(None);
            return false;
        };
        let mut img = Some(src.clone());
        if self.fit_image_in_view() {
            let iw = src.width();
            let ww = self.get_w();
            let ih = src.height();
            let wh = self.get_h();
            let wwf = ww.to_f32_lossy();
            let whf = wh.to_f32_lossy();
            if wwf / (iw.to_f32_lossy()) < 1.0 || whf / (ih.to_f32_lossy()) < 1.0 {
                let gs = av_win::services::gs().expect("RZ::GS() (the original does not test)");
                let nb = gs.create_buffer();
                let ok = match &nb {
                    // 64-bit cvttss2si on both, truncated to u32 by Init.
                    Some(b) => {
                        b.init((wwf.trunc_sat::<i64>()).trunc::<u32>(), (whf.trunc_sat::<i64>()).trunc::<u32>(), 9)
                    }
                    None => false,
                };
                if ok {
                    let nb = nb.expect("CreateBuffer");
                    if src.lock(0x8040) {
                        if nb.lock(0x8040) {
                            Self::resample_into(&*src, &*nb);
                            nb.unlock(0x8040);
                        }
                        src.unlock(0x8040);
                    }
                    img = Some(nb);
                }
            }
        }
        self.set_bmp(img);
        true
    }

    /// Works on both locked buffers: reads their colour surfaces, strides, colour types and sizes, then resamples the source into the destination.
    /// Buffer-area queries are omitted because their results are never read.
    fn resample_into(src: &dyn BufferInterface, dst: &dyn BufferInterface) {
        let (s, d) = (graphic_buffer(src), graphic_buffer(dst));
        let (dst_ct, src_ct) = (d.get_color_type().color_type, s.get_color_type().color_type);
        let (dp, ds) = (d.get_color_surface_bits(), d.get_color_surface_stride().cast_unsigned());
        let (sp, ss) = (s.get_color_surface_bits(), s.get_color_surface_stride().cast_unsigned());
        let (dw, dh) = (d.width().cast_signed(), d.height().cast_signed());
        let (sw, sh) = (s.width().cast_signed(), s.height().cast_signed());
        if dp.is_null() || sp.is_null() {
            return;
        }
        // SAFETY: both surfaces are locked (Lock 0x8040) and have `altura` rows of
        // `stride` bytes; they are different buffers (the new one is from the GS).
        // SAFETY: `sp` is the locked source surface, `ss` bytes per row for `sh` rows, valid until it is unlocked.
        let src_bits = unsafe { std::slice::from_raw_parts(sp, ss as usize * sh.max(0).wrap::<usize>()) };
        // SAFETY: `dp` is the locked destination surface (`ds` bytes per row, `dh` rows), a different buffer from the source, so the slices do not alias.
        let dst_bits = unsafe { std::slice::from_raw_parts_mut(dp, ds as usize * dh.max(0).wrap::<usize>()) };
        resample_surface(src_bits, ss, src_ct, sw, sh, dst_bits, ds, dst_ct, dw, dh);
    }

    fn gimex_factory_release() {
        let _ = GIMEX_FACTORY.try_with(|f| f.borrow_mut().take());
    }
}

impl WinInterface for WinBMPView {
    av_win::impl_win_plumbing!(bmp.win);
    /// The class's interface lookup (its `com_class!` faces), typed.
    fn as_bmp_win(self: std::rc::Rc<Self>) -> Option<std::rc::Rc<dyn WinBMPInterface>> {
        Some(self)
    }

    /// Answers the view's own interface ID with the embedded subobject; all other IDs are delegated to the base.
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_I_WIN_BMP_VIEW || bmp::base::query_interface(iid)
    }

    fn do_message(&self, m: &mut Message) -> bool {
        if m.msg_type != MSG_AUTO_SCROLL {
            if m.msg_type.wrapping_sub(7) <= 7 {
                return win::base::do_message(self, m);
            }
            return bmp::base::do_message(self, m);
        }
        // Reads the current time in milliseconds from the clock.
        let now = u64::from(av_win::rz::clock_ms());
        if u64::from(self.min_ms_per_scroll()).wrapping_add(self.last_scroll_ms()) < now {
            let (cx, cy) = match (self.win().wm(), self.win().this()) {
                (Some(m), Some(me)) => m.get_cursor_relative_position(&me),
                _ => (0, 0),
            };
            let (ax, ay) = self.drag();
            let dx = if cx > ax.wrapping_add(8) {
                1
            } else if cx < ax.wrapping_sub(8) {
                -1
            } else {
                0
            };
            let dy = if cy > ay.wrapping_add(8) {
                1
            } else if cy < ay.wrapping_sub(8) {
                -1
            } else {
                0
            };
            self.scroll(dx, dy);
            self.put_last_scroll_ms(now);
        }
        if value_support::am_capturing(self)
            && let (Some(m), Some(me)) = (self.win().wm(), self.win().this())
        {
            m.post_message_to_target5(Some(&me), MSG_AUTO_SCROLL, 0, 0, 0);
        }
        true
    }

    fn init(&self) -> bool {
        if !bmp::base::init(self) {
            return false;
        }
        self.calculate_all_metrics();
        // COM()->GetClassObject(0xA2FFB5D3, 0x02FFBB60, &mpImageFactory):
        // the COM class is GimexFactory, built directly here.
        GIMEX_FACTORY.with(|f| {
            let mut f = f.borrow_mut();
            if f.is_none() {
                *f = Some(Rc::new(RefCell::new(av_image::factory::GimexFactory::new())));
            }
        });
        true
    }

    fn shutdown(&self) -> bool {
        Self::gimex_factory_release();
        bmp::base::shutdown(self)
    }

    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        win::base::set_area(self, l, t, r, b);
        self.calculate_all_metrics();
    }

    /// Inherited from the base window type (hit test in screen coordinates).
    fn is_point_in_window_screen_coordinates(&self, x: i32, y: i32) -> bool {
        bmp::base::is_point_in_window_screen_coordinates(self, x, y)
    }

    fn on_paint(&self) -> bool {
        let w = self.win();
        let area = WinInterface::get_area_to_draw_to(self);
        let img = self.bmp.image_ref();
        let d = self.dest();
        if self.bmp.flags_raw() & bmp_flag::NO_FILL == 0 {
            let covers = img.is_some()
                && d[2].wrapping_sub(d[0]) >= area.right.wrapping_sub(area.left)
                && d[3].wrapping_sub(d[1]) >= area.bottom.wrapping_sub(area.top);
            if !covers {
                // The original dereferences the buffer without a check.
                if let Some(buf) = w.buffer_to_draw_to_ref()
                    && buf.lock(LOCK_FILL)
                {
                    buf.fill(self.get_fill_color_native(), &area, None);
                    buf.unlock(LOCK_FILL);
                }
            }
        }
        let Some(img) = img else { return true };
        let Some(buf) = w.buffer_to_draw_to_ref() else { return true };
        if !buf.lock(LOCK_BLT) {
            return true;
        }
        let src = Rect::new(0, 0, img.width().cast_signed(), img.height().cast_signed());
        let (l, t) = (area.left, area.top);
        let dst = Rect::new(d[0].wrapping_add(l), d[1].wrapping_add(t), d[2].wrapping_add(l), d[3].wrapping_add(t));
        if self.zoom() == 1.0 {
            buf.blt(&*img, &src, &dst, Some(&area));
        } else {
            // The stretched blit is implemented on graphic buffers. It is reachable when both sides are window wrappers of them.
            let gd = buf.graphic_buffer();
            let gs = img.graphic_buffer();
            if let (Some(gd), Some(gs)) = (gd, gs) {
                graphic::blt::draw_extra::draw_blt_stretch(&*gd, &*gs, &src, &dst, Some(&area));
            }
        }
        buf.unlock(LOCK_BLT);
        true
    }

    /// Arrow keys scroll the view. '+' and '-' zoom by a factor of 2.
    fn on_key_down(&self, key: u32, _flags: u32) -> bool {
        match key {
            37 if self.scrolling() => {
                self.scroll(-1, 0);
            }
            38 if self.scrolling() => {
                self.scroll(0, -1);
            }
            39 if self.scrolling() => {
                self.scroll(1, 0);
            }
            40 if self.scrolling() => {
                self.scroll(0, 1);
            }
            107 if self.zooming() => {
                self.zoom_in(2.0);
            }
            109 if self.zooming() => {
                self.zoom_out(2.0);
            }
            _ => {}
        }
        true
    }

    /// Always returns true.
    fn on_key_up(&self, _key: u32, _flags: u32) -> bool {
        true
    }

    fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        if self.scrolling() {
            self.center_on_window_pixel(x, y);
        }
        true
    }

    /// Inherited from the base window type.
    fn on_mouse_up_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        bmp::base::on_mouse_up_l(self, x, y)
    }

    /// Captures the mouse, records the anchor point, and sends the first auto-scroll message.
    fn on_mouse_down_r(&self, x: i32, y: i32, _flags: u32) -> bool {
        if !value_support::set_capture(self) {
            return true;
        }
        self.put_drag((x, y));
        if let (Some(m), Some(me)) = (self.win().wm(), self.win().this()) {
            m.post_message_to_target5(Some(&me), MSG_AUTO_SCROLL, 0, 0, 0);
        }
        true
    }

    fn on_mouse_up_r(&self, x: i32, y: i32, _flags: u32) -> bool {
        if !value_support::am_capturing(self) {
            return true;
        }
        self.put_drag((x, y));
        value_support::release_capture(self);
        true
    }

    /// Always returns true.
    fn on_mouse_move(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        true
    }

    /// Always returns true.
    fn on_mouse_wheel(&self, _x: i32, _y: i32, _flags: u32, _delta: i32) -> bool {
        true
    }
}

impl WinBMPInterface for WinBMPView {
    fn win_bmp(&self) -> &WinBMP {
        &self.bmp
    }
    fn as_bmp_dyn(&self) -> &dyn WinBMPInterface {
        self
    }
    /// Sets the bitmap shown by this view.
    fn set_bmp(&self, image: Option<Rc<dyn BufferInterface>>) {
        WinBMPView::set_bmp(self, image);
    }
}

impl Drop for WinBMPView {
    /// Releases the shared image factory, shuts down the base window, then drops the base window field.
    fn drop(&mut self) {
        Self::gimex_factory_release();
        bmp::base::shutdown(&*self);
    }
}

impl Object for WinBMPView {
    // The interfaces this view exposes are listed in the class declaration below. AddRef and Release come from the base window and have no side effect, so they use the defaults.
    // The message-target interface is not exposed as a face; the window base provides it.
    framework::interfaces! { WinBMPView {
        dyn WinBMPViewInterface,
        dyn WinBMPInterface,
        dyn Object,
        dyn WinInterface,
    } }
}

/// The BMP view trait (`IWinBMPView`). Buffers cross as av_win `GBuf` wrappers of the
/// graphic buffers the av_iface trait carries.
impl WinBMPViewInterface for WinBMPView {
    fn set_zoom(&self, zoom: f32) -> bool {
        WinBMPView::set_zoom(self, zoom)
    }
    fn zoom_in(&self, factor: f32) -> bool {
        WinBMPView::zoom_in(self, factor)
    }
    fn zoom_out(&self, factor: f32) -> bool {
        WinBMPView::zoom_out(self, factor)
    }
    fn set_zoom_range_min_max(&self, min_zoom: f32, max_zoom: f32) -> bool {
        WinBMPView::set_zoom_range_min_max(self, min_zoom, max_zoom)
    }
    fn set_origin(&self, x: i32, y: i32) -> bool {
        WinBMPView::set_origin(self, x, y)
    }
    fn center_on_image_pixel(&self, x: i32, y: i32) -> bool {
        WinBMPView::center_on_image_pixel(self, x, y)
    }
    fn center_on_window_pixel(&self, x: i32, y: i32) -> bool {
        WinBMPView::center_on_window_pixel(self, x, y)
    }
    fn window_pixel_to_image_pixel(&self, x: i32, y: i32, out_x: &mut i32, out_y: &mut i32) -> bool {
        WinBMPView::window_pixel_to_image_pixel(self, x, y, out_x, out_y)
    }
    fn scroll(&self, dx: i32, dy: i32) -> bool {
        WinBMPView::scroll(self, dx, dy)
    }
    fn set_min_ms_per_scroll(&self, min_ms: u32) {
        WinBMPView::set_min_ms_per_scroll(self, min_ms);
    }
    fn get_bmp(&self, out_buffer: &mut Option<Rc<dyn av_iface::BufferInterface>>) {
        *out_buffer = self.get_bmp_ptr().and_then(|b| b.graphic_buffer());
    }
    fn set_bmp(&self, buffer: Option<&Rc<dyn av_iface::BufferInterface>>) {
        WinBMPView::set_bmp(self, buffer.map(|b| Rc::new(GBuf(b.clone())) as Rc<dyn BufferInterface>));
    }
    fn set_bmp_from_file(&self, file_name: &EngineString) -> bool {
        WinBMPView::set_bmp_from_file(self, file_name)
    }
    fn free_memory(&self, ptr_to_free: *mut c_void) {
        WinBMPView::free_memory(self, ptr_to_free);
    }
    fn get_image_width(&self) -> u32 {
        WinBMPView::get_image_width(self)
    }
    fn get_image_height(&self) -> u32 {
        WinBMPView::get_image_height(self)
    }
}

/// The A8R8G8B8 pixel format shared by the two converters: 32 bits per pixel, with alpha mask 0xff000000, red 0xff0000, green 0xff00, and blue 0xff.
const ARGB_FORMAT: framework::rgb_color_converter::Format = framework::rgb_color_converter::Format {
    bits: 32,
    alpha: 0xff00_0000,
    red: 0x00ff_0000,
    green: 0xff00,
    blue: 0xff,
};

/// Converts a channel's 16384-scaled fixed-point sum to a byte by rounding with `(v + 0x2000) >> 14`.
/// Values outside 0..=255 are clamped: `~(v >> 31)` gives 0 for negatives and 255 above the range.
fn clamp_channel(v: i32) -> u32 {
    let t = v.wrapping_add(0x2000);
    let c = t >> 14;
    if c.cast_unsigned() > 0xff { u32::from((!(t >> 31)).trunc::<u8>()) } else { c.cast_unsigned() }
}

/// Multiplies the four channels of `px` by their weights `k` using 32-bit multiplication, and joins them into an A8R8G8B8 pixel.
fn weigh(px: impl Iterator<Item = (u32, i32)>) -> u32 {
    let (mut a, mut r, mut g, mut b) = (0i32, 0i32, 0i32, 0i32);
    for (p, k) in px {
        a = a.wrapping_add(((p >> 24).cast_signed()).wrapping_mul(k));
        r = r.wrapping_add((((p >> 16) & 0xff).cast_signed()).wrapping_mul(k));
        g = g.wrapping_add((((p >> 8) & 0xff).cast_signed()).wrapping_mul(k));
        b = b.wrapping_add(((p & 0xff).cast_signed()).wrapping_mul(k));
    }
    (clamp_channel(a) << 24)
        .wrapping_add(clamp_channel(r) << 16)
        .wrapping_add(clamp_channel(g) << 8)
        .wrapping_add(clamp_channel(b))
}

/// Separable cubic resampling, used when loading a bitmap from a file. It scales a surface of `sw`x`sh` pixels, of type `src_ct`, to `dw`x`dh` pixels, of type `dst_ct`.
/// Each source row is converted to A8R8G8B8 (a type with no conversion leaves the row unchanged) into a row of `max(sw, dw)` pixels. The output row is converted back to the destination type.
/// The scale is `dw/sw` and `dh/sh` (f32), capped at 1. Kernels have `(ceilf(4 / scale) + 1) & ~1` weights with 16 phases ([`generate_kernel_array`]).
/// Steps are `(int)(65536 / scale)` in 16.16 fixed point. The horizontal origin is `step/2 + 0x1_0000 - (half << 16) - 0x8000`. The vertical axis reuses the same `half` as the x axis.
/// For each output row, `max(ny, line - last loaded)` source rows (clamped to 0..sh-1) pass through the horizontal filter into the end of a window of `ny` rows, which rotates (`std::rotate`). Edge weights repeat the first or last pixel.
/// The vertical filter weighs the `ny` rows of the window using phase `(fy >> 12) & 15`.
#[allow(clippy::too_many_arguments)]
pub fn resample_surface(
    src: &[u8],
    src_stride: u32,
    src_ct: u32,
    sw: i32,
    sh: i32,
    dst: &mut [u8],
    dst_stride: u32,
    dst_ct: u32,
    dw: i32,
    dh: i32,
) {
    use framework::rgb_color_converter::{Format, RGBColorConverter};
    let to_dst = RGBColorConverter::new(&Format::from_color_type(dst_ct), &ARGB_FORMAT);
    let from_src = RGBColorConverter::new(&ARGB_FORMAT, &Format::from_color_type(src_ct));
    let mut row = vec![0u32; (if sw < dw { dw } else { sw }).max(0).wrap::<usize>()];
    let rx = dw.to_f32_lossy() / sw.to_f32_lossy();
    let sx = if 1.0f32 < rx { 1.0f32 } else { rx };
    let nx_raw = cvttss2si((4.0f32 / sx).ceil()).wrapping_add(1);
    let nx = nx_raw & !1;
    let mut tmp = vec![0u32; nx.max(0).wrap::<usize>()];
    let ry = dh.to_f32_lossy() / sh.to_f32_lossy();
    let sy = if 1.0f32 < ry { 1.0f32 } else { ry };
    let ny = cvttss2si((4.0f32 / sy).ceil()).wrapping_add(1) & !1;
    let mut rows: Vec<Vec<u32>> = vec![Vec::new(); ny.max(0).wrap::<usize>()];
    let mut kx = vec![0i32; nx.wrapping_shl(4).max(0).wrap::<usize>()];
    let mut ky = vec![0i32; ny.wrapping_shl(4).max(0).wrap::<usize>()];
    generate_kernel_array(nx, sx, &mut kx);
    generate_kernel_array(ny, sy, &mut ky);
    if dh <= 0 {
        return;
    }
    let step_x = cvttss2si(65536.0f32 / rx);
    let step_y = cvttss2si(65536.0f32 / ry);
    let half = ((nx_raw.cast_unsigned()) >> 1).cast_signed();
    let base = 0x10000i32.wrapping_sub(half.wrapping_shl(16));
    let x0 = (step_x >> 1).wrapping_add(base).wrapping_sub(0x8000);
    let mut fy = (step_y >> 1).wrapping_add(base).wrapping_sub(0x8000);
    let taps = half.wrapping_mul(2);
    let mut prev = ny.wrapping_neg();
    let mut dst_off = 0usize;
    // The row as bytes, for the Convert calls (the vector<unsigned> that the original passes as void*).
    fn bytes(v: &mut [u32]) -> &mut [u8] {
        // SAFETY: u32 -> u8 reinterprets the same memory, 4 bytes per element.
        unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr().cast::<u8>(), v.len() * 4) }
    }
    for _ in 0..dh {
        let mut line = fy >> 16;
        let mut count = ny.max(line.wrapping_sub(prev));
        while count > 0 {
            let clamped = line.min(sh.wrapping_sub(1)).max(0).cast_unsigned() as usize;
            let off = clamped * src_stride as usize;
            from_src.convert(bytes(&mut row), 0, &src[off..], 0, sw.cast_unsigned(), 1);
            if rows.len() > 1 {
                rows.rotate_left(1);
            }
            let last = rows.len().checked_sub(1).expect("ny > 0");
            rows[last].resize(dw.max(0).wrap::<usize>(), 0);
            if dw > 0 {
                let out = &mut rows[last];
                let mut fx = x0;
                for o in out.iter_mut().take(dw.wrap::<usize>()) {
                    let i = fx >> 16;
                    let phase = ((fx.cast_unsigned()) >> 12) & 0xf;
                    let copy = nx > 0 && (i < 0 || i > sw.wrapping_sub(nx));
                    *o = if nx <= 0 {
                        0
                    } else {
                        if copy {
                            for (d, t) in tmp.iter_mut().enumerate() {
                                let at = i64::from(i) + d.wrap::<i64>();
                                let idx = if at < 0 {
                                    0
                                } else if at < i64::from(sw) {
                                    at
                                } else {
                                    i64::from(sw) - 1
                                };
                                *t = row[idx.wrap::<usize>()];
                            }
                        }
                        let taps_px: &[u32] =
                            if copy { &tmp } else { &row[i.wrap::<usize>()..i.wrap::<usize>() + nx.wrap::<usize>()] };
                        let k = &kx[(phase.cast_signed()).wrapping_mul(taps).wrap::<usize>()..];
                        weigh(taps_px.iter().copied().zip(k.iter().copied()))
                    };
                    fx = fx.wrapping_add(step_x);
                }
            }
            line = line.wrapping_add(1);
            count -= 1;
        }
        prev = line;
        if dw > 0 {
            let phase = ((fy.cast_unsigned()) >> 12) & 0xf;
            let k = &ky[(phase.cast_signed()).wrapping_mul(ny).wrap::<usize>()..];
            for (x, o) in row.iter_mut().take(dw.wrap::<usize>()).enumerate() {
                *o = weigh(rows.iter().map(|r| r[x]).zip(k.iter().copied()));
            }
            to_dst.convert(&mut dst[dst_off..], 0, bytes(&mut row), 0, dw.cast_unsigned(), 1);
        }
        dst_off = dst_off.wrapping_add(dst_stride as usize);
        fy = fy.wrapping_add(step_y);
    }
}

use framework::cast::*;
use framework::x86::cvttss2si;

/// Builds the 16 phases of a cubic kernel (a = -0.5) of `n` weights in fixed point 16384, written to `out[phase * n + i]`.
/// The cubic is computed in f64 and the weights are stored as f32. The phase starts at `-((n >> 1) - 1) * step` and moves `-step / 16` per phase.
/// Weights are normalised by `16384 / sum` (f32). The integer remainder `sum(truncated) - 16384` is spread by adding (not subtracting) a fraction to each weight, using integer division and rounding toward the sign side.
pub fn generate_kernel_array(n: i32, step: f32, out: &mut [i32]) {
    let phase_step = 0.0625f32 * step;
    let mut phase = -(((n >> 1) - 1).to_f32_lossy() * step);
    let len = n.max(0).wrap::<usize>();
    let mut w = vec![0.0f32; len];
    for k in 0..16usize {
        if len != 0 {
            let mut x = phase;
            let mut sum = 0.0f32;
            for wi in &mut w {
                let a = x.abs();
                let d = f64::from(a);
                let v = if a < 1.0 {
                    (d * 1.5 + -2.5) * d * d + 1.0
                } else if a < 2.0 {
                    ((d * -0.5 + 2.5) * d + -4.0) * d + 2.0
                } else {
                    0.0
                };
                let v = v.to_f32_lossy();
                *wi = v;
                sum += v;
                x += step;
            }
            let norm = 16384.0f32 / sum;
            for wi in &mut w {
                *wi *= norm;
            }
            let mut rest = w.iter().fold(0i32, |acc, &v| acc.wrapping_add(cvttss2si(v)));
            rest = rest.wrapping_add(-16384);
            let last = (len - 1).trunc::<i32>();
            let mut div = last.wrapping_add(1);
            let mut neg = last.wrapping_neg();
            let row = &mut out[k * len..(k + 1) * len];
            for (i, wi) in w.iter().enumerate() {
                let next = div.wrapping_sub(1);
                let bias = if rest < 0 { neg } else { next };
                let q = bias.wrapping_add(rest).wrapping_div(div);
                row[i] = cvttss2si(*wi).wrapping_add(q);
                rest = rest.wrapping_sub(q);
                neg = neg.wrapping_add(1);
                div = next;
            }
        }
        phase -= phase_step;
    }
}

/// Covers the bitmap resampling and the save-to-file path, see [`gimex_factory_save_to_file`].
#[cfg(test)]
mod tests_resample_save;

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn state_is_send_and_sync() {
        fn assert_plain<T: Send + Sync>() {}
        assert_plain::<WinBmpViewState>();
    }

    #[test]
    fn defaults_match_constructor_and_accessors_round_trip() {
        let v = WinBMPView::new();
        assert_eq!(v.zoom(), 1.0);
        assert_eq!(v.zoom_range(), (0.125, 16.0));
        assert_eq!(v.view_flags(), (true, true, false));
        assert_eq!(v.min_ms_per_scroll(), 20);
        v.put_drag((3, 4));
        v.put_zoom(2.0);
        v.put_last_scroll_ms(99);
        assert_eq!(v.drag_anchor(), (3, 4));
        assert_eq!(v.zoom(), 2.0);
        assert_eq!(v.last_scroll_ms(), 99);
    }
}
