//! The clouds of the regional view: a list of textured 128x128 squares that move along the drift vector and disappear when they pass the area's right edge.
//! The random generator is consumed in a fixed order (`init_cloud`, `set_cloud_area`, then painting), so the drawing sequence is deterministic.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;
use av_win::controls::grid::Timer;
use av_win::win::{WinInterface, Window};
use framework::cast::*;
use framework::random::Random;
use graphic::simgl::driver::GDriverInterface;

/// Window ID set during initialization (`SetID(1779102749)`).
pub const ID_REGION_CLOUDS: u32 = 0x6a0a_f41d;
/// Instance of the first of the 4 textures (Init: `GetBinding(i + 1247954518)`).
pub const CLOUD_TEXTURE_BASE: u32 = 0x4a62_4656;
/// Colour of the 4 vertices: white RGB with the high byte as alpha. The alpha byte is replaced by each cloud's opacity when painting.
pub const CLOUD_VERTEX_COLOR: u32 = 0x20ff_ffff;
/// Chance per frame of a cloud spawning (`RandomDoubleUniform() < 0.003000000026077032`, the
/// 0.003f promoted to double).
pub const CLOUD_SPAWN_CHANCE: f32 = 0.003;

/// A cloud: position `x` and `y`, velocity `dx` and `dy` per second, texture index, and opacity (only the low byte is used).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cloud {
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
    pub texture: i32,
    pub opacity: u8,
}

/// Vertex of format 10 of `Paint` (24 B): position, ARGB color and uv.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CloudVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub color: u32,
    pub u: f32,
    pub v: f32,
}

/// `WinRegionClouds`, a window built on `Window` as its base (the first field).
pub struct WinRegionClouds {
    pub base: Window,
    /// A timer measured in milliseconds.
    pub timer: RefCell<Timer>,
    /// A point holding the view offset.
    pub offset: Cell<(i32, i32)>,
    /// Four floats: left, top, right, bottom.
    pub area: Cell<[f32; 4]>,
    /// The normalized drift vector. Unlike the original game, it is not left uninitialized: here it starts at 0.
    pub drift: Cell<[f32; 2]>,
    /// The minimum opacity and the maximum (the constructor writes 16416: 32..64).
    pub opacity_range: Cell<(u8, u8)>,
    /// A list of `Cloud` values in list order (its size is stored alongside).
    pub clouds: RefCell<Vec<Cloud>>,
    /// Four optional texture bindings, `TextureBindingRef` each.
    pub textures: RefCell<[Option<Rc<TextureBindingRef>>; 4]>,
    /// A random number generator, seeded by the clock.
    pub rng: RefCell<Random>,
}

/// The frame time of `Paint`: `(float)min(elapsed, 200) / 1000.0f` (signed comparison).
pub fn frame_seconds(elapsed_ms: i32) -> f32 {
    (if elapsed_ms < 201 { elapsed_ms } else { 200 }).to_f32_lossy() / 1000.0f32
}

impl WinRegionClouds {
    /// Creates the window with a timer in milliseconds, offset 0, opacity 0x4020, an empty cloud list, null textures, and a random generator seeded with -1.
    /// Sets units to 4, clears flag `0x1_0000` and sets flag 0x200000.
    pub fn new() -> Rc<Self> {
        let w = av_win::win::finish_new(Self::new_unattached());
        w.set_flag(0x1_0000, false);
        w.set_flag(0x200000, true);
        w
    }

    /// Initial field values, without registering with the manager or setting the flags.
    pub fn new_unattached() -> Self {
        Self {
            base: Window::new(),
            timer: RefCell::new(Timer::new(4)),
            offset: Cell::new((0, 0)),
            area: Cell::new([0.0; 4]),
            drift: Cell::new([0.0; 2]),
            opacity_range: Cell::new((0x20, 0x40)),
            clouds: RefCell::new(Vec::new()),
            textures: RefCell::new([None, None, None, None]),
            rng: RefCell::new(Random::new(u32::MAX)),
        }
    }

    /// Does nothing if already started. Otherwise it initialises the base window, sets the window ID, loads the 4 cloud textures (binding IDs 0x4a624656 + i, releasing the previous one before each), sets the window area to the main window's size, and sets the cloud area to this window's size as floats.
    /// The texture binding factory is taken from `SL::spTextureBindingFactory`, which provides the same service as a system-service lookup.
    pub fn init_clouds(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        av_win::win::base::init(self.as_win());
        self.set_id(ID_REGION_CLOUDS);
        if let Some(f) = ctx().try_texture_binding_factory() {
            for i in 0..4usize {
                let old = self.textures.borrow_mut()[i].take();
                drop(old);
                let out = f.get_binding_by_id(CLOUD_TEXTURE_BASE + i.trunc::<u32>());
                self.textures.borrow_mut()[i] = out;
            }
        }
        let w = self.get_main_window().expect("GetMainWindow").get_w();
        let h = self.get_main_window().expect("GetMainWindow").get_h();
        self.set_area(0, 0, w, h);
        let mut a = self.area.get();
        a[0] = 0.0;
        a[2] = self.get_w().to_f32_lossy();
        a[1] = 0.0;
        a[3] = self.get_h().to_f32_lossy();
        self.area.set(a);
        true
    }

    /// If started, clears the started flag and shuts down the base window.
    pub fn shutdown_clouds(&self) -> bool {
        if !self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        self.set_flag(av_win::flags::INITIALIZED, false);
        av_win::win::base::shutdown(self.as_win());
        true
    }

    pub fn set_offset(&self, x: i32, y: i32) {
        self.offset.set((x, y));
    }

    /// Places a new cloud just left of the area: `x = left - 128`. `y` is random across the area height, starting 128 above the top (computed in double).
    /// Velocity is the drift vector scaled by the random factor `rand * 5 + 5`.
    /// Texture is a uniform random index from 0 to 4. Opacity is drawn from the configured opacity range.
    pub fn init_cloud(&self) -> Cloud {
        let a = self.area.get();
        let mut c = Cloud { x: a[0] + -128.0f32, ..Cloud::default() };
        let top = a[1];
        let bottom = a[3];
        let y_min = f64::from(-128.0f32 + top);
        let y_span = f64::from(bottom - top);
        let mut rng = self.rng.borrow_mut();
        let y_rand = rng.random_double_uniform();
        c.y = (y_rand * y_span + y_min).to_f32_lossy();
        let speed_rand = rng.random_double_uniform();
        let speed = (speed_rand * 5.0 + 5.0).to_f32_lossy();
        let d = self.drift.get();
        c.dx = d[0] * speed;
        c.dy = speed * d[1];
        c.texture = rng.random_sint32_range_uniform(0, 4);
        let (lo, hi) = self.opacity_range.get();
        c.opacity = rng.random_sint32_range_uniform(i32::from(lo), i32::from(hi)).trunc::<u8>();
        c
    }

    /// Stores the area, clears the list, and creates `(int)(((right - left) * (bottom - top)) as f64 * 2^-14)` clouds, one per 16384 square units of area.
    /// Each cloud is initialised with `init_cloud`, and its x is drawn from `rand * (right - left - 128) + (left - 128)`.
    /// The count counts down to 0, so a negative count would wrap around.
    pub fn set_cloud_area(&self, left: f32, top: f32, right: f32, bottom: f32) {
        self.area.set([left, top, right, bottom]);
        self.clouds.borrow_mut().clear();
        let a = self.area.get();
        // Converting an out-of-range or NaN float to an integer yields `i32::MIN` (0x80000000) rather than saturating as `as` does.
        let t = f64::from((a[2] - a[0]) * (a[3] - a[1])) * 6.103515625e-5;
        let mut n = if t > -2147483649.0 && t < 2147483648.0 { t.trunc_sat::<i32>() } else { i32::MIN };
        while n != 0 {
            let mut c = self.init_cloud();
            let a = self.area.get();
            let area_left = a[0];
            let area_width = a[2] - area_left;
            let x_min = f64::from(area_left + -128.0f32);
            let x_span = f64::from(area_width + -128.0f32);
            let x_rand = self.rng.borrow_mut().random_double_uniform();
            c.x = (x_rand * x_span + x_min).to_f32_lossy();
            self.clouds.borrow_mut().push(c);
            n = n.wrapping_sub(1);
        }
    }

    /// Scales the drift vector to unit length by multiplying by `1/sqrt(x*x + y*y)`.
    pub fn set_drift_vector(&self, x: f32, y: f32) {
        let inv_len = 1.0f32 / (x * x + y * y).sqrt();
        self.drift.set([x * inv_len, inv_len * y]);
    }

    pub fn set_opacity_range(&self, lo: u8, hi: u8) {
        self.opacity_range.set((lo, hi));
    }

    /// Does nothing unless the 4 textures are loaded. The first frame only starts the timer (dt 0). Later frames use [`frame_seconds`] of the elapsed time and restart the timer.
    /// Then it draws with the `SL::spGS2` driver ([`Self::paint_with_driver`]).
    /// The timer is restarted rather than started; its accumulated value stays 0 in this class.
    pub fn paint_clouds(&self) -> bool {
        if self.textures.borrow().iter().any(std::option::Option::is_none) {
            return true;
        }
        let dt = {
            let mut t = self.timer.borrow_mut();
            if t.is_timer_running() {
                let e = t.get_elapsed_time().cast_signed();
                let dt = frame_seconds(e);
                t.restart();
                dt
            } else {
                t.restart();
                0.0f32
            }
        };
        let gs2 = ctx().gs2();
        let drv = gs2.get_gdriver().expect("GetGDriver");
        self.paint_with_driver(&*drv, dt)
    }

    /// Sets the driver state: disable 3 and 0, enable 4, disable 1, enable 5, blend function (4, 5), texture stage 0 with coordinates and matrix. Then draws the quad from the interleaved arrays (10, 0).
    /// Adds a new cloud to the list. For each cloud: a cloud past the right edge is removed. Otherwise it sets alpha, draws at its position minus the offset using the first texture id with texture parameters and environment set, draws the 4-vertex quad, and moves by velocity times dt.
    pub fn paint_with_driver(&self, drv: &dyn GDriverInterface, dt: f32) -> bool {
        drv.disable(3);
        drv.disable(0);
        drv.enable(4);
        drv.disable(1);
        drv.enable(5);
        drv.blend_func(4, 5);
        drv.tex_stage(0);
        drv.tex_stage_coord(0);
        drv.tex_stage_matrix(None, 3, 2, 1);
        let mut verts = [
            CloudVertex { color: CLOUD_VERTEX_COLOR, ..Default::default() },
            CloudVertex { color: CLOUD_VERTEX_COLOR, u: 1.0, ..Default::default() },
            CloudVertex { color: CLOUD_VERTEX_COLOR, v: 1.0, ..Default::default() },
            CloudVertex { color: CLOUD_VERTEX_COLOR, u: 1.0, v: 1.0, ..Default::default() },
        ];
        let p = verts.as_mut_ptr();
        // SAFETY: `verts` lives until the end of the function and is only written by `p`; the driver reads the
        // vertices in the DrawArrays below, as in the original (the pointer stays in the driver).
        unsafe { drv.interleaved_arrays(10, 0, p as *const u8) };
        let r = self.rng.borrow_mut().random_double_uniform();
        if r < f64::from(CLOUD_SPAWN_CHANCE) {
            let c = self.init_cloud();
            self.clouds.borrow_mut().push(c);
        }
        let mut i = 0usize;
        loop {
            let c = {
                let cl = self.clouds.borrow();
                if i >= cl.len() {
                    break;
                }
                cl[i]
            };
            if c.x >= self.area.get()[2] {
                self.clouds.borrow_mut().remove(i);
                continue;
            }
            let (ox, oy) = self.offset.get();
            let screen_x = c.x - ox.to_f32_lossy();
            let screen_y = c.y - oy.to_f32_lossy();
            let right_x = screen_x + 128.0f32;
            let bottom_y = screen_y + 128.0f32;
            #[allow(clippy::multiple_unsafe_ops_per_block)]
            // sixteen field writes through one raw pointer to the 4 vertices of `verts`; a split would only repeat the same comment
            // SAFETY: see above; `p` points to the 4 vertices of `verts`.
            unsafe {
                for k in 0..4 {
                    let v = &mut *p.add(k);
                    v.color = (v.color & 0x00ff_ffff) | u32::from(c.opacity) << 24;
                }
                (*p).x = screen_x;
                (*p).y = screen_y;
                (*p.add(3)).x = right_x;
                (*p.add(3)).y = bottom_y;
                (*p.add(1)).x = right_x;
                (*p.add(1)).y = screen_y;
                (*p.add(2)).x = screen_x;
                (*p.add(2)).y = bottom_y;
            }
            drv.set_texture(self.texture_id(c.texture), 0);
            drv.tex_parameter(0, 0, 1);
            drv.tex_parameter(0, 1, 1);
            drv.tex_env_mode(0, 0, 1);
            drv.draw_arrays(1, 0, 4);
            {
                let mut cl = self.clouds.borrow_mut();
                let m = &mut cl[i];
                m.x += m.dx * dt;
                m.y += m.dy * dt;
            }
            i += 1;
        }
        true
    }

    /// `**(this + 0x1a8 + 8 * i)`: the first texture id of the TextureBindingRef (its ids).
    fn texture_id(&self, i: i32) -> u32 {
        let t = self.textures.borrow();
        let b = t[i.wrap::<usize>()].as_ref().expect("cS3DTextureBinding");
        b.texture(0)
    }
}

impl Drop for WinRegionClouds {
    /// Shuts down, releases the texture bindings, and clears the list. The base window's teardown is handled by its own base.
    fn drop(&mut self) {
        self.shutdown_clouds();
        let mut t = self.textures.borrow_mut();
        for i in (0..4).rev() {
            t[i] = None;
        }
        drop(t);
        self.clouds.borrow_mut().clear();
    }
}

impl WinInterface for WinRegionClouds {
    av_win::impl_win_plumbing!(base);
    fn init(&self) -> bool {
        self.init_clouds()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_clouds()
    }
    fn on_paint(&self) -> bool {
        self.paint_clouds()
    }
}
