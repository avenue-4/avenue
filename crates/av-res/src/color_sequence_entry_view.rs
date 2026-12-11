//! `WinColorPicker2` is the ARGB colour picker of the exemplar editor: a hue ring (the radius gives the alpha) with a saturation/value triangle inside it.
//! `ColorSequenceEntryView` is the colour sequence's edit view. `pick_color` opens the picker in a modal dialog.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_win::controls::value_support as vs;
use av_win::draw::BufferInterface as WinBuffer;
use av_win::win::{WinInterface, WinRef, Window};
use framework::math::Rect;

/// The chequerboard behind the ring alternates two greys (192/255 and 224/255) by `(x ^ y) & 4`, blended under the ring's alpha as `(1 - alpha) * grey`.
const RING_GRAY: [f32; 2] = [0.752_941_2, 0.878_431_4];

use framework::x86::cvttss2si as cvtt;

/// WinColorPicker2.
pub struct WinColorPicker2 {
    win: Window,
    /// Whether a drag is running on the hue ring
    dragging_hue: Cell<bool>,
    /// Whether a drag is running in the triangle
    dragging_sv: Cell<bool>,
    /// Four floats: alpha, then the pure hue in R, G, B
    hue: Cell<[f32; 4]>,
    /// Saturation (max - min in `SetColor`)
    sat: Cell<f32>,
    /// Value (min / (max - min) in `SetColor`)
    val: Cell<f32>,
    /// The centre of the ring
    center: Cell<(f32, f32)>,
    /// The outer and inner radius of the ring
    radius: Cell<(f32, f32)>,
    /// The triangle's rectangle (left, top, right, bottom)
    tri: Cell<Rect>,
    /// The ARGB colour
    color: Cell<u32>,
}

impl WinColorPicker2 {
    /// The `new WinColorPicker2` of `PickColor`: `Window()`, vptr and `f150 = 0` (u16). The rest comes from the
    /// `operator new` without zeroing in the original, up to `SetColor`: here it starts at 0.
    pub fn new() -> Rc<Self> {
        let me = Rc::new(WinColorPicker2 {
            win: Window::new(),
            dragging_hue: Cell::new(false),
            dragging_sv: Cell::new(false),
            hue: Cell::new([0.0; 4]),
            sat: Cell::new(0.0),
            val: Cell::new(0.0),
            center: Cell::new((0.0, 0.0)),
            radius: Cell::new((0.0, 0.0)),
            tri: Cell::new(Rect { left: 0, top: 0, right: 0, bottom: 0 }),
            color: Cell::new(0),
        });
        let w: WinRef = me.clone();
        Window::attach(&w);
        me
    }

    /// The ARGB colour, what `PickColor` returns.
    pub fn color(&self) -> u32 {
        self.color.get()
    }

    /// Recalculates the layout over the window's area.
    pub fn recalculate(&self) {
        self.recalculate_area(self.win.area());
    }

    /// Lays out a rectangle `a` (left, top, right, bottom): the ring fits in the smaller side, and the triangle is inscribed in the inner circle.
    pub fn recalculate_area(&self, a: Rect) {
        let w = a.right.wrapping_sub(a.left);
        let h = a.bottom.wrapping_sub(a.top);
        let half = h.min(w) / 2;
        let cx = half.to_f32_lossy();
        let cy = h.to_f32_lossy() * 0.5;
        let outer = half.wrapping_sub(1).to_f32_lossy();
        let inner = outer * 0.75;
        self.center.set((cx, cy));
        self.radius.set((outer, inner));
        let dw = cvtt(1.5 * inner);
        let dh = cvtt(1.732_050_8 * inner);
        let l = cvtt((cx - 0.5 * inner).floor());
        let t = cvtt((inner * -0.866_025_4 + cy).floor());
        self.tri.set(Rect { left: l, top: t, right: dw.wrapping_add(l), bottom: dh.wrapping_add(t) });
    }

    /// `point_to_alpha_hue`: the radius gives the alpha between the inner circle (0) and the outer one (1). Outside that range the point is rejected unless `clamp` is set, in which case the alpha is clamped to 0 or 1. The angle (`atan2f`, in sixths of a turn) gives the pure hue in `out[1..4]`.
    pub fn point_to_alpha_hue(&self, x: i32, y: i32, out: &mut [f32; 4], clamp: bool) -> bool {
        let (cx, cy) = self.center.get();
        let (outer, inner) = self.radius.get();
        let dx = x.to_f32_lossy() - cx;
        let dy = cy - y.to_f32_lossy();
        let dist = (dy * dy + dx * dx).sqrt();
        let mut alpha = (dist - inner) / (outer - inner);
        // NaN counts as inside the range, since both comparisons are false for it.
        if alpha < 0.0 || alpha > 1.0 {
            if !clamp {
                return false;
            }
            alpha = if alpha < 0.0 { 0.0 } else { 1.0 };
        }
        // Uses the x86 libm `atan2f`.
        let a = framework::x86_libm::atan2f(dy, dx) * 0.954_930_4;
        let fl = a.floor();
        let sector = cvtt(fl).wrapping_add(6);
        let sector = sector.wrapping_sub(sector / 6 * 6).cast_unsigned();
        out[0] = alpha;
        out[3] = 0.0;
        out[1] = 0.0;
        out[2] = 0.0;
        if sector > 5 {
            return true;
        }
        let frac = a - fl;
        // Each sector decides which channel is fixed at 1 or 1 - frac, and which channel takes the remainder.
        let (fixed, rest, v_fixed, v_rest) = match sector {
            0 => (1, 2, 1.0, frac),
            1 => (1, 2, 1.0 - frac, 1.0),
            2 => (2, 3, 1.0, frac),
            3 => (2, 3, 1.0 - frac, 1.0),
            4 => (3, 1, 1.0, frac),
            _ => (3, 1, 1.0 - frac, 1.0),
        };
        out[fixed] = v_fixed;
        out[rest] = v_rest;
        true
    }

    /// `point_to_sv`: the position in the triangle becomes saturation (x) and value (y relative to the column), clamped to [0, 1].
    /// Returns `(saturation, value)`, or `None` when the point misses the triangle and `clamp` is off.
    pub fn point_to_sv(&self, x: i32, y: i32, clamp: bool) -> Option<(f32, f32)> {
        let t = self.tri.get();
        let inside = t.left <= x && t.top <= y && t.right > x && t.bottom > y;
        if !inside && !clamp {
            return None;
        }
        let fx = x.wrapping_sub(t.left).to_f32_lossy() / t.right.wrapping_sub(t.left).wrapping_sub(1).to_f32_lossy();
        let fy = y.wrapping_sub(t.top).to_f32_lossy() / t.bottom.wrapping_sub(t.top).wrapping_sub(1).to_f32_lossy();
        let half = 0.5 * fx;
        if !clamp && (half > fy || fy > 1.0 - half) {
            return None;
        }
        let mut s = fx;
        if fx < 0.0 {
            s = 0.0;
        } else if fx > 1.0 {
            s = 1.0;
        }
        if s < 1.0 {
            let q = (fy + fx * -0.5) / (1.0 - fx);
            let mut v = q;
            if q < 0.0 {
                v = 0.0;
            } else if q > 1.0 {
                v = 1.0;
            }
            return Some((s, v));
        }
        Some((s, 0.0))
    }

    /// `compute_color`: builds ARGB from `hue[0]` (alpha) and, per channel, `hue[1..4] * s + (1 - s) * v`. Each channel is scaled by 255, offset by 0.5 and truncated.
    pub fn compute_color(hue: &[f32; 4], s: f32, v: f32) -> u32 {
        let a = cvtt(hue[0] * 255.0 + 0.5);
        let gray = (1.0 - s) * v;
        let r = cvtt((hue[1] * s + gray) * 255.0 + 0.5);
        let g = cvtt((hue[2] * s + gray) * 255.0 + 0.5);
        let b = cvtt((s * hue[3] + gray) * 255.0 + 0.5);
        (r << 16).wrapping_add(a << 24).wrapping_add(g << 8).wrapping_add(b).cast_unsigned()
    }

    /// `set_color` keeps the colour and splits it into the pure hue, saturation (max - min) and value (min / (max - min)), then invalidates itself and its parents.
    pub fn set_color(&self, c: u32) {
        self.set_color_fields(c);
        self.invalidate_self_and_parents();
    }

    /// The field updates of `set_color`, without the final invalidation.
    fn set_color_fields(&self, c: u32) {
        self.color.set(c);
        let a = (c >> 24).cast_signed().to_f32_lossy() / 255.0;
        let r = ((c >> 16) & 0xff).to_f32_lossy() / 255.0;
        let g = ((c >> 8) & 0xff).to_f32_lossy() / 255.0;
        let b = (c & 0xff).to_f32_lossy() / 255.0;
        // minss/maxss: `x < y ? x : y`, o segundo operando no empate.
        let m = if g < r { g } else { r };
        let lo = if b < m { b } else { m };
        let m = if g > r { g } else { r };
        let hi = if b > m { b } else { m };
        let delta = hi - lo;
        self.sat.set(delta);
        let mut h = self.hue.get();
        h[0] = a;

        let val = if delta <= 0.0 {
            h[1] = 1.0;
            h[2] = 0.0;
            h[3] = 0.0;
            0.0
        } else {
            let (idx, v) = if hi == r {
                h[1] = 1.0;
                if lo == g {
                    h[2] = 0.0;
                    (3, (b - lo) / delta)
                } else {
                    h[2] = (g - lo) / delta;
                    (3, 0.0)
                }
            } else if hi == g {
                h[2] = 1.0;
                if lo == r {
                    h[1] = 0.0;
                    (3, (b - lo) / delta)
                } else {
                    h[1] = (r - lo) / delta;
                    (3, 0.0)
                }
            } else {
                h[3] = 1.0;
                if lo == r {
                    h[1] = 0.0;
                    (2, (g - lo) / delta)
                } else {
                    h[1] = (r - lo) / delta;
                    (2, 0.0)
                }
            };
            h[idx] = v;
            lo / self.sat.get()
        };
        self.hue.set(h);
        self.val.set(val);
    }

    /// Opens a modal colour picker over the main window and returns the chosen colour.
    /// The dialog is 400 by 280, centred on the main window's area (signed division). It is captioned "Pick color". The dialog is created without a null check. The main window adds it as a child, and the picker fills the dialog's user area and is added as its child. The dialog's flag `0x1_0000` is set and flag 0x20000 cleared, the picker is set to the colour, and the dialog runs modally. Afterwards the main window removes the dialog and the picker's colour is returned. The two references are released by `Rc`.
    pub fn pick_color(color: u32) -> u32 {
        let obj = av_win::com::get_class_object(av_win::ids::CLSID_GZWIN_GEN, av_win::ids::IID_IGZWINGEN)
            .expect("GZCOM CreateInstance(cGZWinGen) (the original dereferences it)");
        let dlg = obj.as_win().expect("AsIGZWin of cGZWinGen");
        let main = dlg.get_main_window().expect("GetMainWindow (the original dereferences it)");
        let a = main.get_area();
        let cx = a.right.wrapping_add(a.left) / 2;
        let cy = a.bottom.wrapping_add(a.top) / 2;
        dlg.set_caption("Pick color");
        dlg.set_area(cx.wrapping_sub(200), cy.wrapping_sub(140), cx.wrapping_add(199), cy.wrapping_add(139));
        let picker = WinColorPicker2::new();
        main.child_add(&dlg);
        let user = av_win::controls::r#gen::as_gen(&*dlg)
            .map(av_win::controls::r#gen::WinGenInterface::get_user_area)
            .expect("cIGZWinGen");
        picker.set_area_rect(&user);
        let pw: WinRef = picker.clone();
        dlg.child_add(&pw);
        dlg.set_flag(0x1_0000, true);
        dlg.set_flag(0x20000, false);
        picker.set_color(color);
        let wm = dlg.get_window_manager().expect("GetWindowManager (the original dereferences it)");
        wm.do_modal_win(&dlg);
        main.child_delete(&dlg);
        picker.color()
    }

    /// Paints the ring and the triangle pixel by pixel into `buf` within the drawing area `draw`, under a buffer lock. Then paints the chequerboard beside the ring, even without the lock.
    pub fn paint_into(&self, buf: &Rc<dyn WinBuffer>, draw: Rect) -> bool {
        self.recalculate();
        let (outer, inner) = self.radius.get();
        let (cx, cy) = self.center.get();
        if buf.lock(0x8040) {
            let row_end = cvtt((outer + cy).ceil());
            let mut row = cvtt((cy - outer).ceil());
            if row < row_end {
                let o2 = outer * outer;
                let i2 = inner * inner;
                let mut px = [0.0f32; 4];
                loop {
                    let dy = row.to_f32_lossy() - cy;
                    let dy2 = dy * dy;
                    let d = o2 - dy2;
                    let half = (if d > 0.0 { d } else { 0.0 }).sqrt();
                    let mut col = cvtt((cx - half).ceil());
                    let col_end = cvtt((half + cx).ceil()).wrapping_sub(1);
                    if col_end > col {
                        let d = i2 - dy2;
                        let ih = (if d > 0.0 { d } else { 0.0 }).sqrt();
                        let hole_l = cvtt((cx - ih).ceil());
                        let hole_r = cvtt((ih + cx).ceil());
                        loop {
                            if (col < hole_l || col >= hole_r) && self.point_to_alpha_hue(col, row, &mut px, false) {
                                let a = px[0];
                                let k = usize::from((col ^ row) & 4 == 0);
                                let g = (1.0 - a) * RING_GRAY[k];
                                let r = px[1] * a + g;
                                let gg = px[2] * a + g;
                                let b = a * px[3] + g;
                                let x = draw.left.wrapping_add(col);
                                let y = draw.top.wrapping_add(row);
                                let n = buf.convert_rgb_value_to_native(
                                    cvtt(r * 255.0 + 0.5).trunc::<u8>(),
                                    cvtt(gg * 255.0 + 0.5).trunc::<u8>(),
                                    cvtt(b * 255.0 + 0.5).trunc::<u8>(),
                                );
                                buf.set_pixel(x.cast_unsigned(), y.cast_unsigned(), n);
                            }
                            col = col.wrapping_add(1);
                            if col == col_end {
                                break;
                            }
                        }
                    }
                    row = row.wrapping_add(1);
                    if row == row_end {
                        break;
                    }
                }
            }
            let t = self.tri.get();
            let rows = t.bottom.wrapping_sub(t.top);
            if t.bottom > t.top {
                let cols = t.right.wrapping_sub(t.left);
                let y0 = t.top.wrapping_add(draw.top);
                let sx = 1.0 / cols.to_f32_lossy();
                let sy = 1.0 / rows.to_f32_lossy();
                let x0 = draw.left.wrapping_add(t.left);
                let h = self.hue.get();
                for row in 0..rows {
                    let fy = row.to_f32_lossy() * sy;
                    let fy_d = f64::from(fy);
                    for col in 0..cols {
                        let s = col.to_f32_lossy() * sx;
                        let half = s * 0.5;
                        // Compared in double precision: 1.0 - half > fy.
                        if fy > half && 1.0f64 - f64::from(half) > fy_d {
                            let q = (fy - half) / (1.001 - s);
                            let s255 = s * 255.0;
                            let base = (255.0 - s255) * q + 0.5;
                            let r = cvtt(h[1] * s255 + base);
                            let g = cvtt(h[2] * s255 + base);
                            let b = cvtt(s255 * h[3] + base);
                            let n = buf.convert_rgb_value_to_native(r.trunc::<u8>(), g.trunc::<u8>(), b.trunc::<u8>());
                            buf.set_pixel(
                                x0.wrapping_add(col).cast_unsigned(),
                                y0.wrapping_add(row).cast_unsigned(),
                                n,
                            );
                        }
                    }
                }
            }
            buf.unlock(0x8040);
        }
        let left = cvtt(draw.left.to_f32_lossy() + (outer + outer) + 4.0);
        let r = Rect { left, top: draw.top, right: draw.right, bottom: draw.bottom };
        crate::misc::fill_with_transparency_grid(&GraphicView(buf.clone()), &r, self.color.get());
        true
    }
}

impl WinInterface for WinColorPicker2 {
    av_win::impl_win_plumbing!(win);

    /// Paints with the window's buffer and drawing area. A missing buffer panics via `expect`.
    fn on_paint(&self) -> bool {
        let buf = self
            .win
            .buffer_to_draw_to_ref()
            .expect("cGZWinColorPicker2::GZPaint without buffer (null in the original)");
        self.paint_into(&buf, self.win.area_to_draw_to())
    }

    /// The ring has priority over the triangle. If neither is hit, nothing happens. Otherwise the new colour is set, the window repaints and captures the mouse.
    fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        let mut h = self.hue.get();
        let hit = self.point_to_alpha_hue(x, y, &mut h, false);
        self.hue.set(h);
        self.dragging_hue.set(hit);
        if !hit {
            let sv = self.point_to_sv(x, y, false);
            if let Some((s, v)) = sv {
                self.sat.set(s);
                self.val.set(v);
            }
            let hit = sv.is_some();
            self.dragging_sv.set(hit);
            if !hit {
                return true;
            }
        }
        self.color.set(Self::compute_color(&self.hue.get(), self.sat.get(), self.val.get()));
        self.invalidate_self_and_parents();
        vs::set_capture(self);
        true
    }

    /// Clears both drag flags and releases mouse capture if this window holds it.
    fn on_mouse_up_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        self.dragging_hue.set(false);
        self.dragging_sv.set(false);
        if vs::am_capturing(self) {
            vs::release_capture(self);
        }
        true
    }

    /// Known quirk kept: the colour is emitted before the point updates the hue and SV, so it lags the cursor by one step.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        if self.dragging_hue.get() {
            self.color.set(Self::compute_color(&self.hue.get(), self.sat.get(), self.val.get()));
            let mut h = self.hue.get();
            self.point_to_alpha_hue(x, y, &mut h, true);
            self.hue.set(h);
            self.invalidate_self_and_parents();
        }
        if !self.dragging_sv.get() {
            return true;
        }
        self.color.set(Self::compute_color(&self.hue.get(), self.sat.get(), self.val.get()));
        if let Some((s, v)) = self.point_to_sv(x, y, true) {
            self.sat.set(s);
            self.val.set(v);
        }
        self.invalidate_self_and_parents();
        true
    }
}

/// Adds no cleanup of its own; the base window's drop runs.
impl Drop for WinColorPicker2 {
    fn drop(&mut self) {}
}

/// The Window's buffer (the av_win trait) seen as the Graphic's `BufferInterface`, which `FillWithTransparencyGrid`
/// (misc.rs) asks for. The two traits are the original's same BufferInterface, and the bridge only forwards the
/// slots: a shape divergence (two crates), not a behavioural one.
struct GraphicView(Rc<dyn WinBuffer>);

/// No face and no count of its own (the `Object` defaults): the bridge is never queried.
impl framework::Object for GraphicView {}

impl graphic::BufferInterface for GraphicView {
    fn init(&self, _w: u32, _h: u32, _t: graphic::BufferColorType) -> bool {
        unreachable!("GraphicView: Init")
    }
    framework::delegate! { to self.0;
        fn shutdown(&self) -> bool;
        fn uninitialize(&self) -> bool;
        fn lock(&self, flags: u32) -> bool;
        fn unlock(&self, flags: u32) -> bool;
        fn is_locked(&self) -> bool;
        fn width(&self) -> u32;
        fn height(&self) -> u32;
        fn get_buffer_area(&self) -> Rect;
    }
    fn get_memory_usage(&self) -> u32 {
        unreachable!("GraphicView: GetMemoryUsage")
    }
    fn get_color_type(&self) -> graphic::BufferColorType {
        unreachable!("GraphicView: GetColorType")
    }
    framework::delegate! { to self.0;
        fn get_bits_per_pixel(&self) -> u32;
        fn get_bytes_per_pixel(&self) -> u32;
        fn fill(&self, color: u32, rect: &Rect, clip: Option<&Rect>) -> bool;
    }
    fn fill_ltrb(&self, color: u32, l: i32, t: i32, r: i32, b: i32, clip: Option<&Rect>) -> bool {
        self.0.fill(color, &Rect { left: l, top: t, right: r, bottom: b }, clip)
    }
    framework::delegate! { to self.0;
        fn fill_all(&self, color: u32, clip: Option<&Rect>) -> bool;
        fn get_pixel(&self, x: u32, y: u32) -> u32;
        fn set_pixel(&self, x: u32, y: u32, value: u32);
        fn set_transparency(&self, color: u32);
        fn get_transparency(&self) -> bool;
        fn is_pixel_transparent(&self, x: u32, y: u32) -> bool;
        fn get_transparent_color(&self) -> Option<u32>;
        fn remove_transparency(&self);
        fn draw_line(&self, x1: i32, y1: i32, x2: i32, y2: i32, color: u32, thickness: u32) -> bool;
    }
    fn blt(&self, _src: &dyn graphic::BufferInterface, _s: &Rect, _d: &Rect, _c: Option<&Rect>) -> bool {
        unreachable!("GraphicView: Blt")
    }
    fn convert_rgb_value_to_native(&self, r: u8, g: u8, b: u8) -> u32 {
        self.0.convert_rgb_value_to_native(r, g, b)
    }
    fn convert_native_value_to_rgb(&self, value: u32) -> Option<(u8, u8, u8)> {
        Some(self.0.convert_native_value_to_rgb(value))
    }
    fn convert_rgba_value_to_native(&self, r: u8, g: u8, b: u8, a: u8) -> u32 {
        self.0.convert_rgba_value_to_native(r, g, b, a)
    }
    fn convert_native_value_to_rgba(&self, value: u32) -> Option<(u8, u8, u8, u8)> {
        Some(self.0.convert_native_value_to_rgba(value))
    }
    fn get_color_surface_bits(&self) -> *mut u8 {
        unreachable!("GraphicView: GetColorSurfaceBits")
    }
    fn get_color_surface_stride(&self) -> i32 {
        unreachable!("GraphicView: GetColorSurfaceStride")
    }
    fn get_change_counter(&self) -> u32 {
        unreachable!("GraphicView: GetChangeCounter")
    }
    fn get_hardware_cache(&self) -> Option<Rc<dyn graphic::BufferHardwareCache>> {
        None
    }
    fn set_hardware_cache(&self, _c: Option<Rc<dyn graphic::BufferHardwareCache>>) -> bool {
        false
    }
    fn is_ready(&self) -> bool {
        self.0.is_ready()
    }
}

// The view is a window with a standard type entry view as its base. Its value is a variant holding the flat sequence data and its count. The view also keeps a vector of (position, ARGB colour) pairs.
// The grid (`ID_GRID`, created in `init`) has three columns: position and colour in hexadecimal as editable text cells, and column 2 drawn by the view itself as a transparency chequerboard in the row's colour. The Add, Delete and Refresh buttons arrive as command messages (msg 3) through `do_message`, which does not call the base window's handler: any message it does not handle returns false.

use av_iface::VariantInterface;
use av_win::controls::btn::{WinBtnInterface, as_btn};
use av_win::controls::grid::{CellData, CellValue, owner_draw, owner_draw_info_of, query_grid};
use av_win::message::Message;
use av_win::rz::MessageTarget;
use framework::cast::*;

/// O ID da grade (`SetID` no Init, `GetChildAs` em RefreshGridRow/DoMessage): -1442206989.
// const initialiser: `as` is the only conversion available in a const context.
#[allow(clippy::cast_sign_loss)]
pub const ID_GRID: u32 = -1442206989i32 as u32;
/// The Add button (`SetID(-368265587)` in Init; `cmp $0xea0cb68d` in `DoMessage`).
pub const ID_ADD_BUTTON: u32 = 0xea0c_b68d;
/// The Delete button (1242347153).
pub const ID_DELETE_BUTTON: u32 = 0x4a0c_b691;
/// The Refresh button (705543662).
pub const ID_REFRESH_BUTTON: u32 = 0x2a0d_bdee;
/// The button command code of `OnCommand` (`cmp $0x287259f6, 8(%rsi)`).
pub const WIN_CMD_BUTTON: u32 = 0x2872_59f6;
/// O clique na grade (WinGrid notify CLICK, `cmp $0x9a1552d3`).
const MSG_GRID_CLICK: u32 = av_win::controls::grid::notify::CLICK;
/// msg 3: `OnCommand`.
const MSG_COMMAND: u32 = 3;

/// The list of pairs (position, ARGB colour) of a colour sequence property
pub struct ColorSequenceEntryView {
    /// The base window
    pub win: Window,
    /// The fields of the standard type entry view
    pub base: crate::standard_type_entry_views::StandardTypeEntryView,
    /// The edited value
    pub value: Rc<dyn VariantInterface>,
    /// A vector of pairs of unsigned integers
    pub entries: RefCell<Vec<(u32, u32)>>,
}

/// The `this` that Init passes to `SetOwnerDrawNotification`: the view's own message target.
/// Unlike the original game, the grid keeps an Rc and is a child of the view; with the view's Rc that
/// would be a cycle, so the target is a Weak that forwards to the window's `DoMessage`.
struct OwnerDrawTarget(std::rc::Weak<dyn WinInterface>);

impl MessageTarget for OwnerDrawTarget {
    fn do_message(&self, msg: &mut Message) -> bool {
        match self.0.upgrade() {
            Some(w) => w.do_message(msg),
            None => false,
        }
    }
}

/// The libc's `atoi` over the bytes up to the first NUL.
fn c_atoi(s: &[u8]) -> i32 {
    av_core::cstr::atoi(s)
}

/// The libc's `strtoul(s, 0, 16)` over the bytes up to the first NUL.
fn c_strtoul16(s: &[u8]) -> u64 {
    av_core::cstr::strtoul(s, 16).0
}

/// Comparison for sorting the position column (used by Refresh): each cell's caption is parsed as an integer and the result is `a - b`, wrapping on overflow. The cell windows are not null-checked.
pub fn position_sorter_go(a: Option<&CellData>, b: Option<&CellData>) -> i32 {
    let text = |c: Option<&CellData>| -> i32 {
        match &c.expect("CellData (the original does not test)").data {
            CellValue::Window(w) => c_atoi(w.get_caption().as_bytes()),
            _ => panic!("cPositionSorter::go: cell without window (the original calls the vtable at +0x10)"),
        }
    };
    let x = text(a);
    let y = text(b);
    x.wrapping_sub(y)
}

impl ColorSequenceEntryView {
    /// Allocates the view with its base parts and an empty vector of pairs, and returns the value-edit interface as an `Rc`.
    pub fn create() -> Rc<Self> {
        let base = crate::standard_type_entry_views::StandardTypeEntryView::new();
        Self::with_base(Window::default(), base, crate::property_view::new_variant())
    }

    /// The constructor's own part over an already-built base.
    pub fn with_base(
        win: Window,
        base: crate::standard_type_entry_views::StandardTypeEntryView,
        value: Rc<dyn VariantInterface>,
    ) -> Rc<Self> {
        av_win::win::finish_new(ColorSequenceEntryView { win, base, value, entries: RefCell::new(Vec::new()) })
    }

    /// A text button of Init: COM()->GetClassObject(WinBtn, WinBtnInterface)
    /// (result not tested), `SetCaption` on the `AsWin`, `FitSizeToContent`,
    /// WinMoveTo(x, 5), `SetID` and `ChildAdd` on the view.
    fn add_text_button(&self, caption: &str, x_of: Option<&WinRef>, id: u32) -> WinRef {
        let obj = av_win::com::get_class_object(av_win::ids::CLSID_GZWIN_BTN, av_win::ids::IID_IGZWINBTN)
            .expect("GetClassObject(cGZWinBtn) (the original does not test)");
        let w = obj.as_win().expect("cGZWinBtn::AsIGZWin");
        w.set_caption(caption);
        as_btn(&*w).expect("cIGZWinBtn").fit_size_to_content();
        // The x of the second and third is `get_r` of the previous one, read after SetCaption.
        let x = match x_of {
            Some(prev) => prev.get_r(),
            None => 5,
        };
        w.win_move_to(x, 5);
        w.set_id(id);
        self.child_add(&w);
        w
    }

    /// Initialises the view once. If the init flag is already set, returns true.
    /// Otherwise clears flag 0x800, sets flag `0x1_0000`, adds the background fill control, and creates the buttons: "Add" at (5, 5), then "Delete" and "Refresh" to its right. The grid's top sits below Add's bottom edge. The grid (`ID_GRID`) spans from (5, top) to (width - 5, height - 23). The graphics system is used without a null check. Colours black, white and (224, 224, 224) are converted to native. The grid gets flag 8 set, flag 16 cleared and flag 1 set. Default font colour is black for state 0 and white for state 1. Grid lines are black, the background grey, selection rules (2, 1). Column headings are "Position", "Value" and "Color". Owner-draw notification goes to this view. Each pair is added as a child and refreshed with `refresh_grid_row`. Then the base `init` runs.
    pub fn init(&self) -> bool {
        if self.win().flags() & av_win::flags::INITIALIZED != 0 {
            return true;
        }
        self.set_flag(2048, false);
        self.set_flag(65536, true);
        self.base.add_background_fill_control(self);
        let add = self.add_text_button("Add", None, ID_ADD_BUTTON);
        let del = self.add_text_button("Delete", Some(&add), ID_DELETE_BUTTON);
        let _refresh = self.add_text_button("Refresh", Some(&del), ID_REFRESH_BUTTON);
        let top = add.get_b();
        if let Some(obj) = av_win::com::get_class_object(av_win::ids::CLSID_GZWIN_GRID, av_win::ids::IID_IGZWINGRID) {
            let gw = obj.as_win().expect("cIGZWinGrid::AsIGZWin");
            gw.set_id(ID_GRID);
            gw.set_area(5, top, self.get_w().wrapping_sub(5), self.get_h().wrapping_sub(23));
            let gs = av_win::services::gs().expect("cIGZGraphicSystem (GetSystemService 0x73283c)");
            let black = gs.convert_rgb_value_to_native(0, 0, 0);
            let white = gs.convert_rgb_value_to_native(255, 255, 255);
            let grey = gs.convert_rgb_value_to_native(224, 224, 224);
            let g = query_grid(&*gw).expect("cIGZWinGrid");
            g.set_grid_flag(8);
            g.clear_grid_flag(16);
            g.set_grid_flag(1);
            g.set_default_font_color(black, 0);
            g.set_default_font_color(white, 1);
            g.set_grid_colors(black, black);
            g.set_background_color(grey);
            g.set_selection_rules(2, 1);
            g.set_column_heading(0, "Position");
            g.set_column_heading(1, "Value");
            g.set_column_heading(2, "Color");
            let me = self.win().this().expect("the view is an Rc (finish_new)");
            g.set_owner_draw_notification(Some(Rc::new(OwnerDrawTarget(Rc::downgrade(&me)))));
            self.child_add(&gw);
            let mut i = 0usize;
            while i < self.entries.borrow().len() {
                self.refresh_grid_row(i.trunc::<i32>());
                i += 1;
            }
            drop(gs);
        }
        av_win::win::base::init(self)
    }

    /// The grid via `GetChildAs(ID_GRID, WinGridInterface)`; the original does not test the pointer.
    fn grid(&self) -> WinRef {
        self.get_child_as(ID_GRID, av_win::ids::IID_IGZWINGRID).expect("GetChildAs(ID_GRID, cIGZWinGrid)")
    }

    /// Writes row `row` of the grid. Column 0 gets the position in decimal, column 1 the colour as 8 hex digits (both editable text cells). Column 2 is an empty, non-editable cell whose background is the colour converted to native from its r, g and b bytes. The row index is not range-checked. Returns 0.
    pub fn refresh_grid_row(&self, row: i32) -> u32 {
        let gw = self.grid();
        let g = query_grid(&*gw).expect("cIGZWinGrid");
        let (pos, color) = self.entries.borrow()[(row as isize).cast_unsigned()];
        let s = format!("{}", pos.cast_signed());
        g.set_cell_text_value(0, row, Some(s.as_bytes()), 0, 1, true);
        let s = format!("{color:08x}");
        g.set_cell_text_value(1, row, Some(s.as_bytes()), 0, 1, true);
        g.set_cell_text_value(2, row, Some(b""), 0, 1, false);
        let gs = av_win::services::gs().expect("RZ::GS()");
        let native = gs.convert_rgb_value_to_native(
            (color >> 16).trunc::<u8>(),
            (color >> 8).trunc::<u8>(),
            color.trunc::<u8>(),
        );
        drop(gs);
        g.set_cell_colors(2, row, 1, native);
        0
    }

    /// Handles grid, button and owner-draw messages. Does not call the base window's handler.
    /// Click on the grid: if the selection is in column 2, on a valid row, and there are two or more pairs, opens the colour picker for that row's colour and refreshes the row. Returns true.
    /// Command 3 from a button. Add: duplicates the selected row (or the last row, if there is no selection or it is past the end) directly below, then redoes the rows after it. With no pairs it panics. Delete: with a valid selection and two or more pairs, removes that pair and deletes the grid row. Refresh: sorts the grid by position, then for each row reads the position (decimal) and colour (hex) from the cells and refreshes the row. A missing cell keeps the previous text. Other button IDs do nothing. Returns true.
    /// Owner draw of column 2 on a valid row: fills the cell's clip area, offset by (1, 1), with the transparency chequerboard in the row's colour, then returns false. Other columns or rows return true.
    /// Owner draw of grid rows returns true. Anything else returns false.
    pub fn do_message(&self, m: &mut Message) -> bool {
        match m.msg_type {
            MSG_GRID_CLICK => {
                let gw = self.grid();
                let g = query_grid(&*gw).expect("cIGZWinGrid");
                if let Some(sel) = g.get_selection() {
                    let n = self.entries.borrow().len() as u64;
                    if n > i64::from(sel.row).cast_unsigned() && n >= 2 && sel.col.cast_unsigned() == 2 {
                        let c = self.entries.borrow()[sel.row.wrap::<usize>()].1;
                        let c = WinColorPicker2::pick_color(c);
                        self.entries.borrow_mut()[sel.row.wrap::<usize>()].1 = c;
                        self.refresh_grid_row(sel.row);
                    }
                }
                true
            }
            MSG_COMMAND => {
                if m.p1 != u64::from(WIN_CMD_BUTTON) {
                    return false;
                }
                match m.p2 {
                    x if x == u64::from(ID_REFRESH_BUTTON) => self.refresh_from_grid(),
                    x if x == u64::from(ID_DELETE_BUTTON) => {
                        let gw = self.grid();
                        let g = query_grid(&*gw).expect("cIGZWinGrid");
                        if let Some(sel) = g.get_selection() {
                            let n = self.entries.borrow().len() as u64;
                            if n > i64::from(sel.row).cast_unsigned() && n >= 2 {
                                self.entries.borrow_mut().remove(sel.row.wrap::<usize>());
                                g.delete_rows(sel.row, 1, 3);
                            }
                        }
                    }
                    x if x == u64::from(ID_ADD_BUTTON) => {
                        let gw = self.grid();
                        let g = query_grid(&*gw).expect("cIGZWinGrid");
                        let sel = g.get_selection();
                        let mut i = (self.entries.borrow().len().trunc::<i32>()).wrapping_sub(1);
                        if let Some(s) = sel
                            && s.row <= i
                        {
                            i = s.row;
                        }
                        {
                            let mut v = self.entries.borrow_mut();
                            let e = v[(i as isize).cast_unsigned()];
                            v.insert((i as isize + 1).cast_unsigned(), e);
                        }
                        let mut r = i64::from(i).cast_unsigned();
                        loop {
                            r = r.wrapping_add(1);
                            if self.entries.borrow().len() as u64 <= r {
                                break;
                            }
                            self.refresh_grid_row(r.trunc::<i32>());
                        }
                    }
                    _ => {}
                }
                true
            }
            owner_draw::CELL => {
                let Some(info) = owner_draw_info_of(m) else { return false };
                let info = info.borrow().clone();
                if info.col != 2 {
                    return true;
                }
                let row = info.row.cast_unsigned();
                let n = self.entries.borrow().len() as u64;
                if n <= u64::from(row) {
                    return true;
                }
                let gw = av_win::win::from_handle(m.p1).expect("the grid of the owner draw (+0x8)");
                let g = query_grid(&*gw).expect("cIGZWinGrid");
                let (buf, _area) = g.get_grid_buffer_to_draw_to();
                let mut r = info.clip.expect("the info's clip (+0x18, the original does not test)");
                r.left = r.left.wrapping_add(1);
                r.top = r.top.wrapping_add(1);
                let color = self.entries.borrow()[row as usize].1;
                let buf = buf.expect("GetBufferToDrawTo");
                crate::misc::fill_with_transparency_grid(&GraphicView(buf), &r, color);
                false
            }
            owner_draw::VERTICAL_LINE | owner_draw::HORIZONTAL_LINE => true,
            _ => false,
        }
    }

    /// The Refresh branch of `do_message`: sorts the grid by position, then reads each row back into the pairs and refreshes it.
    fn refresh_from_grid(&self) {
        let gw = self.grid();
        let g = query_grid(&*gw).expect("cIGZWinGrid");
        g.sort_column(0, 0, true, Some(position_sorter_go));
        let n = self.entries.borrow().len().trunc::<i32>();
        for r in 0..n {
            // The EngineString l104 is zeroed each time round and reused in the two reads.
            let mut s: Vec<u8> = Vec::new();
            if let Some(t) = g.get_cell_text_value(0, r) {
                s = t.into_bytes();
            }
            let pos = c_atoi(&s);
            self.entries.borrow_mut()[r.wrap::<usize>()].0 = pos.cast_unsigned();
            if let Some(t) = g.get_cell_text_value(1, r) {
                s = t.into_bytes();
            }
            let c = c_strtoul16(&s).trunc::<u32>();
            self.entries.borrow_mut()[r.wrap::<usize>()].1 = c;
            self.refresh_grid_row(r);
        }
    }

    /// Sets the value: the base class stores the variant, then the pair list is emptied and refilled with `count >> 1` pairs read as u32 values from the variant's raw data.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        self.value.copy_from(v);
        let mut e = self.entries.borrow_mut();
        e.clear();
        let n = self.value.get_count() >> 1;
        if n == 0 {
            return;
        }
        let p = self.value.uint32_values();
        for i in 0..n as usize {
            e.push((p[2 * i], p[2 * i + 1]));
        }
    }

    /// Gets the value: the pairs are flattened into a `Vec<u32>`, copied into a variant via `RefUint32`, and assigned to `out`.
    pub fn get_value(&self, out: &dyn VariantInterface) {
        let v: Vec<u32> = self.entries.borrow().iter().flat_map(|&(a, b)| [a, b]).collect();
        self.value.set_uint32_values(&v);
        out.copy_from(&*self.value);
    }
}

impl WinInterface for ColorSequenceEntryView {
    av_win::impl_win_plumbing!(win);

    /// Message handler entry point; see `do_message`.
    fn do_message(&self, m: &mut Message) -> bool {
        ColorSequenceEntryView::do_message(self, m)
    }

    /// Init entry point; see `init`.
    fn init(&self) -> bool {
        ColorSequenceEntryView::init(self)
    }
}

/// Exercises `init`, `refresh_grid_row` and `do_message` on a real window. `av_win::testing::setup` registers the window classes.
#[cfg(test)]
mod tests_grid;
