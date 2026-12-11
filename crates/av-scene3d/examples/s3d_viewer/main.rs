//! Draws a textured 3D model of the game through this crate's pipeline:
//! * the model is read by `ResModel::read` from `SimCity_1.dat`;
//! * `GetModelFrame` binds its material textures through the texture binding factory, which loads the FSH resources from the .dat files (`FSHTexture`, decoded by av_image) and creates/uploads the driver textures on the `SimGL` driver of the `graphic` crate (wgpu);
//! * a camera (ortho volume, `LookAt`) gives the projection and the view transform; the meshes go to the driver with `InterleavedArrays` and `DrawElements`, the way model instances are rendered for `SimGL`. That renderer is not this module's: `draw_context.rs` holds the parts used here (the camera matrices and the material render state; its header lists what is left out). The GL clip depth goes to wgpu's range in the driver's shader, as for every `SimGL` client.
//!
//! cargo run -p av-scene3d --example `s3d_viewer` -- [--model GROUP:INSTANCE] [--frames N]
//!     [--screenshot out.png] [--window-capture out.png] [--scan]
//!
//! `--scan` lists the models with the most vertices whose textures all resolve.

use std::collections::HashSet;
use std::io::BufReader;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

mod draw_context;

use av_scene3d::camera::Camera;
use av_scene3d::fsh_texture::FSHTexture;
use av_scene3d::res_model::{ModelData, ResModel, TYPE_S3D};
use av_scene3d::texture_binding::{
    DEFAULT_RES_GROUP, GDriverTextures, TYPE_FSH, TextureBindingFactory, TextureBufferInfo, TextureSource,
};
use draw_context::{DrawAttributes, DrawContext};
use framework::cast::*;
use graphic::simgl::driver::{GDIndices, GDriverInterface};
use graphic::wgpu_driver::WgpuDriver;
use graphic::wgpu_driver::gdriver::clear_mask;
use persist::dbpf::{DBPF, TGI};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};

const GAME_DATA: &str = "Library/Application Support/Steam/steamapps/common/SimCity 4 Deluxe/Sim City 4 Deluxe Edition.app/Contents/GameData";

/// Default model (found with --scan): the robot of the disasters, `SimCity_1.dat`.
const DEFAULT_MODEL: (u32, u32) = (0xBADB_57F1, 0xEC04_0652);

/// The .dat files as a resource source (later files override earlier ones, as
/// the resource manager registers them).
struct Dats {
    files: Vec<(PathBuf, DBPF)>,
}

impl Dats {
    fn open() -> Dats {
        let dir = PathBuf::from(std::env::var("HOME").unwrap()).join(GAME_DATA);
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
            .expect("GameData")
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "dat"))
            .collect();
        paths.sort();
        let files = paths
            .into_iter()
            .filter_map(|p| {
                let mut r = BufReader::new(std::fs::File::open(&p).ok()?);
                let d = DBPF::read(&mut r).ok()?;
                Some((p, d))
            })
            .collect();
        Dats { files }
    }

    fn get(&self, key: &TGI) -> Option<Vec<u8>> {
        for (p, d) in self.files.iter().rev() {
            if let Some(e) = d.get_entry(key) {
                let mut r = BufReader::new(std::fs::File::open(p).ok()?);
                return d.read_entry(&mut r, e).ok();
            }
        }
        None
    }

    fn keys(&self, type_id: u32) -> impl Iterator<Item = TGI> + '_ {
        self.files
            .iter()
            .flat_map(move |(_, d)| d.entries.iter().filter(move |e| e.tgi.type_id == type_id).map(|e| e.tgi))
    }
}

impl TextureSource for Dats {
    fn with_texture(&self, key: &TGI, f: &mut dyn FnMut(&TextureBufferInfo<'_>)) {
        if let Some(t) = self.get(key).and_then(|data| FSHTexture::read(*key, &data, false)) {
            f(&t.buf_info());
        }
    }
}

fn scan(dats: &Dats) {
    let fsh: HashSet<(u32, u32)> = dats.keys(TYPE_FSH).map(|k| (k.group_id, k.instance_id)).collect();
    let mut best: Vec<(usize, TGI, usize, [f32; 3])> = Vec::new();
    for key in dats.keys(TYPE_S3D).collect::<Vec<_>>() {
        let Some(m) = dats.get(&key).and_then(|d| ResModel::read(key, &d)) else { continue };
        let mats = m.materials.borrow();
        let ids: Vec<u32> = mats
            .iter()
            .flat_map(|mt| mt.layers.iter().take(mt.layer_count as usize).map(|l| l.texture_id))
            .filter(|&i| i != 0)
            .collect();
        let found =
            ids.iter().filter(|&&i| fsh.contains(&(DEFAULT_RES_GROUP, i)) || fsh.contains(&(key.group_id, i))).count();
        if ids.is_empty() || found * 10 < ids.len() * 9 {
            continue;
        }
        if m.anim.num_frames != 1 {
            continue;
        }
        let verts: usize =
            m.meshes.iter().map(|s| m.vertex_arrays[s.frames[0].vertex.wrap::<usize>()].count as usize).sum();
        let b = m.model_bounds();
        let size = [b.max[0] - b.min[0], b.max[1] - b.min[1], b.max[2] - b.min[2]];
        best.push((verts, key, ids.len(), size));
    }
    best.sort_by_key(|b| std::cmp::Reverse(b.0));
    // Building-like: a lot or two wide, taller than wide.
    best.retain(|b| b.3[0] <= 48.0 && b.3[2] <= 48.0 && b.3[1] >= b.3[0].max(b.3[2]) * 0.8);
    for (v, k, t, s) in best.iter().take(40) {
        println!(
            "{:08x}:{:08x} vertices {v} textures {t} size {:.0}x{:.0}x{:.0}",
            k.group_id, k.instance_id, s[0], s[1], s[2]
        );
    }
}

struct Scene {
    model: ResModel,
    data: ModelData,
    camera: Camera,
    ctx: DrawContext,
    _factory: TextureBindingFactory,
}

impl draw_context::StateDriver for WgpuDriver {
    fn color_mask(&self, enable: bool) {
        GDriverInterface::color_mask(self, enable);
    }
    fn depth_func(&self, func: u32) {
        GDriverInterface::depth_func(self, func);
    }
    fn depth_mask(&self, enable: bool) {
        GDriverInterface::depth_mask(self, enable);
    }
    fn blend_func(&self, src: u32, dst: u32) {
        GDriverInterface::blend_func(self, src, dst);
    }
    fn alpha_func(&self, func: u32, reference: f32) {
        GDriverInterface::alpha_func(self, func, reference);
    }
    fn tex_env_mode(&self, target: u32, pname: u32, mode: u32) {
        GDriverInterface::tex_env_mode(self, target, pname, mode);
    }
    fn color_multiplier(&self, r: f32, g: f32, b: f32) {
        GDriverInterface::color_multiplier(self, r, g, b);
    }
    fn alpha_multiplier(&self, a: f32) {
        GDriverInterface::alpha_multiplier(self, a);
    }
    fn matrix_mode(&self, target: u32) {
        GDriverInterface::matrix_mode(self, target);
    }
    fn load_matrix(&self, m: &[f32; 16]) {
        GDriverInterface::load_matrix(self, m);
    }
    fn enable(&self, state: u32) {
        GDriverInterface::enable(self, state);
    }
    fn disable(&self, state: u32) {
        GDriverInterface::disable(self, state);
    }
    fn tex_stage(&self, stage: u32) {
        GDriverInterface::tex_stage(self, stage);
    }
    fn set_texture(&self, texture: u32, stage: u32) {
        GDriverInterface::set_texture(self, texture, stage);
    }
}

impl Scene {
    fn new(driver: &Rc<WgpuDriver>, key: TGI, w: u32, h: u32) -> Scene {
        let dats = Rc::new(Dats::open());
        let data = dats.get(&key).expect("model in the .dat files");
        let model = ResModel::read(key, &data).expect("S3D model");
        let factory = TextureBindingFactory::new();
        let gd: Rc<dyn GDriverInterface> = driver.clone();
        factory.init(Rc::new(GDriverTextures(gd)), dats.clone());
        let mut frame = ModelData::default();
        assert!(model.get_model_frame(0, &mut frame, &factory), "frame 0");
        let b = model.model_bounds();
        let c =
            [f32::midpoint(b.min[0], b.max[0]), f32::midpoint(b.min[1], b.max[1]), f32::midpoint(b.min[2], b.max[2])];
        let r = (0..3).map(|k| b.max[k] - b.min[k]).fold(0.0f32, f32::max).max(1.0);
        let mut camera = Camera::new();
        camera.set_viewport(w.to_f32_lossy(), h.to_f32_lossy());
        let aspect = w.to_f32_lossy() / h.to_f32_lossy();
        let half = r * 0.75;
        // Third and fourth arguments; this order keeps y up.
        camera.set_ortho(-half * aspect, half * aspect, -half, half, 1.0, 8.0 * r);
        // The game-like view: from the south-east, 45 degrees up.
        camera.set_position([c[0] + 2.0 * r, c[1] + 2.4 * r, c[2] + 2.0 * r]);
        camera.look_at(c, [0.0, 1.0, 0.0]);
        let (nv, nt) = (
            frame.meshes.iter().filter_map(|m| m.vertices.as_ref()).map(|v| v.count as usize).sum::<usize>(),
            factory.counters().0,
        );
        println!(
            "model {:08x}:{:08x}: {} meshes, {nv} vertices, {nt} textures bound; {}",
            key.group_id,
            key.instance_id,
            frame.meshes.len(),
            factory.stats_string().trim()
        );
        Scene { model, data: frame, camera, ctx: DrawContext::new(), _factory: factory }
    }

    fn draw(&mut self, d: &WgpuDriver) {
        // Frame setup for the advisor's model window: depth writes on, clear, the default render state sent unconditionally, then the camera. The colour clear is the viewer's (that window draws over its own background).
        d.depth_mask(true);
        d.clear_color(0.32, 0.45, 0.30, 1.0);
        d.clear_depth(1.0);
        d.clear(clear_mask::COLOR | clear_mask::DEPTH);
        self.ctx.set_default_render_state_unilaterally(d);
        self.ctx.set_camera(d, &mut self.camera);
        // A new model instance's draw attributes: flags 0, alpha 1.0.
        let attrs = DrawAttributes::default();
        for (mesh, mat) in self.data.meshes.iter().zip(&self.data.materials) {
            let (Some(va), Some(prims)) = (&mesh.vertices, &mesh.prims) else { continue };
            self.ctx.set_render_state_material(d, mat, attrs);
            // SAFETY: the vertex bytes live in the model, untouched until the draws end.
            unsafe { d.interleaved_arrays(va.format, i32::from(va.stride), va.data.as_ptr()) };
            for p in &prims.prims {
                match &mesh.indices {
                    Some(ix) => {
                        let (a, n) = (p.first as usize, p.count as usize);
                        if a + n <= ix.indices.len() {
                            d.draw_elements(p.prim_type, n.trunc::<i32>(), GDIndices::U16(&ix.indices[a..a + n]));
                        }
                    }
                    None => d.draw_arrays(p.prim_type, p.first.cast_signed(), p.count.cast_signed()),
                }
            }
        }
        let _ = &self.model;
    }
}

struct App {
    window: Option<Arc<Window>>,
    driver: Option<Rc<WgpuDriver>>,
    scene: Option<Scene>,
    key: TGI,
    frames: u32,
    max_frames: u32,
    screenshot: Option<String>,
    window_capture: Option<String>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Avenue 4 S3D model viewer")
            .with_inner_size(winit::dpi::LogicalSize::new(1024.0, 768.0));
        let window = Arc::new(el.create_window(attrs).expect("window"));
        let size = window.inner_size();
        let driver = WgpuDriver::new_for_window(window.clone(), size.width, size.height).expect("wgpu driver");
        driver.init();
        let mode = (0..driver.count_video_modes())
            .filter_map(|i| driver.get_video_mode_info(i))
            .find(|m| !m.full_screen && m.width == size.width && m.height == size.height)
            .map_or(-1, |m| m.index);
        driver.set_video_mode(mode, std::ptr::null_mut(), true, false);
        driver.flush();
        self.scene = Some(Scene::new(&driver, self.key, size.width, size.height));
        self.driver = Some(driver);
        window.request_redraw();
        self.window = Some(window);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let (Some(window), Some(driver), Some(scene)) = (&self.window, &self.driver, &mut self.scene) else { return };
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::RedrawRequested => {
                scene.draw(driver);
                driver.present();
                self.frames += 1;
                if self.frames < self.max_frames {
                    window.request_redraw();
                    return;
                }
                if let Some(path) = &self.screenshot {
                    scene.draw(driver);
                    let (w, h) = driver.size();
                    let rgba = driver.read_pixels();
                    let file = std::fs::File::create(path).expect("screenshot file");
                    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
                    enc.set_color(png::ColorType::Rgba);
                    enc.set_depth(png::BitDepth::Eight);
                    enc.write_header().unwrap().write_image_data(&rgba).unwrap();
                    println!("screenshot {path} ({w}x{h})");
                }
                if let Some(path) = &self.window_capture {
                    let scale = window.scale_factor();
                    let pos = window.outer_position().map_or_default(|p| p.to_logical::<f64>(scale));
                    let size = window.outer_size().to_logical::<f64>(scale);
                    let rect = format!(
                        "{},{},{},{}",
                        pos.x.trunc_sat::<i32>(),
                        pos.y.trunc_sat::<i32>(),
                        size.width.trunc_sat::<i32>(),
                        size.height.trunc_sat::<i32>()
                    );
                    let ok = std::process::Command::new("screencapture")
                        .args(["-x", "-R", &rect, path])
                        .status()
                        .is_ok_and(|s| s.success());
                    println!("window capture {path} ({rect}) {}", if ok { "ok" } else { "failed" });
                }
                el.exit();
            }
            _ => {}
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned());
    if args.iter().any(|a| a == "--scan") {
        scan(&Dats::open());
        return;
    }
    let (g, i) = arg("--model")
        .and_then(|s| {
            let (g, i) = s.split_once(':')?;
            Some((u32::from_str_radix(g, 16).ok()?, u32::from_str_radix(i, 16).ok()?))
        })
        .unwrap_or(DEFAULT_MODEL);
    let el = EventLoop::new().expect("event loop");
    let mut app = App {
        window: None,
        driver: None,
        scene: None,
        key: TGI { type_id: TYPE_S3D, group_id: g, instance_id: i },
        frames: 0,
        max_frames: arg("--frames").and_then(|s| s.parse().ok()).unwrap_or(u32::MAX),
        screenshot: arg("--screenshot"),
        window_capture: arg("--window-capture"),
    };
    el.run_app(&mut app).expect("run");
}
