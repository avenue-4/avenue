//! Opens a window and draws real `SimCity 4` data through the graphic pipeline, the way the game draws its UI:
//! * the services are obtained at startup (draw system, graphic system, font system); the canvas wraps the winit window and the wgpu driver handles rendering;
//! * `Init` picks the mode and creates the screen buffer;
//! * every frame `Draw` sets the UI rendering mode and asks the canvas to paint; the paint handler draws with a draw context on the screen buffer, which goes through the wgpu driver;
//! * the picture is the loading screen (PNG from `SimCity_1.dat`, decoded into an ARGB8888 buffer), a terrain texture from `SimCity_2.dat` (FSH) and a caption in the Arta font (`GameData/Fonts/Arta.mxf`). The font system is set up with antialiasing 3 and a default font renderer, so the text goes onto the screen's active draw buffer through the draw context: glyphs are cached in an ARGB4444 texture page and blitted by the driver's engine.
//! * the message server is ticked every frame, so device-lost and restore messages from the driver reach the graphic system.
//!   `cargo run -p graphic --example graphic_demo -- [--frames N] [--screenshot out.png] [--window-capture win.png]`
//!   With `--screenshot` the back buffer is read back after the last frame and written as PNG; `--window-capture` also takes a macOS screen capture of the window's frame.

use std::cell::RefCell;
use std::io::BufReader;
use std::rc::Rc;
use std::sync::Arc;

use framework::cast::*;
use framework::math::Rect;
use graphic::director;
use graphic::draw::DrawFontRenderer;
use graphic::draw::{DrawContext, DrawContextInterface, DrawSystemImpl};
use graphic::font::{DEFAULT_COLOR, Font, FontInterface, FontRenderer, FontSurface, FontSysImpl};
use graphic::simgl::canvas::{CanvasListener, WindowCanvas, canvas_msg};
use graphic::simgl::driver::GDriverInterface;
use graphic::simgl::graphic_system::{
    DisplayMetrics, GraphicSystemImpl, pre_init_set_desired_game_resolution, pre_init_set_windowed_mode,
};
use graphic::wgpu_driver::WgpuDriver;
use graphic::{BufferColorType, BufferInterface, PixelBuffer, ct, ids, services};
use persist::dbpf::{DBPF, TGI};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};

/// The game's `GameData` folder (`AVENUE_GAMEDATA`, else the default Steam install); empty when absent.
fn game_data() -> String {
    framework::install_dir::game_data_dir().map(|p| p.display().to_string()).unwrap_or_default()
}

/// The caption, one line per entry.
const CAPTION: [&str; 2] =
    ["SimCity 4 - graphic port", "cGZDrawContext > cGZDrawContextRenderToSimGL > SimGL driver > wgpu"];

/// Reads one DBPF entry.
fn dbpf_entry(file: &str, tgi: TGI) -> Option<Vec<u8>> {
    let f = std::fs::File::open(format!("{}/{file}", game_data())).ok()?;
    let mut r = BufReader::new(f);
    let dbpf = DBPF::read(&mut r).ok()?;
    let e = dbpf.get_entry(&tgi)?;
    dbpf.read_entry(&mut r, e).ok()
}

/// Decodes an image entry with the one GimexFactory of the game into a
/// `PixelBuffer` of `color_type`. The factory's pixel vector is only ever
/// resized, so what one load leaves behind shows through the next
/// (paletted FSHs show leftovers of the image before, as in the game).
fn load_image(
    gimex: &mut av_image::GimexFactory,
    file: &str,
    tgi: TGI,
    color_type: u32,
) -> Option<Rc<dyn BufferInterface>> {
    let data = dbpf_entry(file, tgi)?;
    let img = gimex.load(&data, 48, None, color_type)?;
    let b = PixelBuffer::new();
    if !b.init(img.width, img.height, BufferColorType::of(color_type)) {
        return None;
    }
    b.write_surface_bytes(&img.bits);
    Some(b)
}

/// The first FSH texture of `SimCity_2.dat` of at least 128×128, as an
/// ARGB8888 buffer through av_image's FSH reader (the image layer picks FSH by the file
/// extension, hence the ".fsh" name with hint 50).
fn load_fsh_texture(gimex: &mut av_image::GimexFactory) -> Option<Rc<dyn BufferInterface>> {
    let f = std::fs::File::open(format!("{}/SimCity_2.dat", game_data())).ok()?;
    let mut r = BufReader::new(f);
    let dbpf = DBPF::read(&mut r).ok()?;
    for e in dbpf.entries.iter().filter(|e| e.tgi.type_id == 0x7AB50E44).take(400) {
        let Ok(data) = dbpf.read_entry(&mut r, e) else { continue };
        if let Some(img) = gimex.load(&data, 50, Some("texture.fsh"), ct::ARGB8888)
            && img.width >= 128
            && img.height >= 128
        {
            let b = PixelBuffer::new();
            b.init(img.width, img.height, BufferColorType::of(ct::ARGB8888));
            b.write_surface_bytes(&img.bits);
            return Some(b);
        }
    }
    None
}

/// The caption's fonts: Arta at `size * 2` for the title, `size` for the
/// rest, each with the font system's default renderer.
struct Caption {
    title: Rc<Font>,
    body: Rc<Font>,
    pad: i32,
}

impl Caption {
    fn new(fonts: &FontSysImpl, size: u32) -> Option<Caption> {
        let title = fonts.font_acquire_by_name("Arta", 0, size * 2, 0, true)?;
        let body = fonts.font_acquire_by_name("Arta", 0, size, 0, true)?;
        println!("caption: {} at {} and {} px", title.get_file_path(), size * 2, size);
        Some(Caption { title, body, pad: size.cast_signed() })
    }

    fn font(&self, i: usize) -> &Rc<Font> {
        if i == 0 { &self.title } else { &self.body }
    }

    /// The box the lines take, padding included.
    fn size(&self, lines: &[&str]) -> (i32, i32) {
        let w = lines
            .iter()
            .enumerate()
            .map(|(i, l)| self.font(i).get_string_width(l.as_bytes(), l.len().trunc::<u32>()))
            .max()
            .unwrap_or(0);
        let h: i32 = (0..lines.len()).map(|i| self.font(i).get_line_height()).sum();
        (w.cast_signed() + 2 * self.pad, h + 2 * self.pad)
    }

    /// `DrawTextLine` onto `surface`, the screen's active draw buffer (a
    /// DrawContextAsBuffer): with DrawFontRenderer the glyphs go
    /// through its draw context.
    fn draw(&self, surface: &dyn BufferInterface, x: i32, y: i32, lines: &[&str]) {
        let mut y = y + self.pad;
        for (i, line) in lines.iter().enumerate() {
            let font = self.font(i);
            let color = if i == 0 { 0xFFFF_FFFF } else { 0xFFF0_D060 };
            font.draw_text_line(
                Some(FontSurface::Buffer(surface)),
                x + self.pad,
                y,
                line.as_bytes(),
                line.len().trunc::<u32>(),
                color,
                DEFAULT_COLOR,
                None,
                None,
            );
            y += font.get_line_height();
        }
    }
}

/// What the window manager does on the canvas paint message: draw the
/// frame with a draw context on the screen buffer.
struct Painter {
    gs: Rc<GraphicSystemImpl>,
    ctx: RefCell<Option<Rc<DrawContext>>>,
    splash: Rc<dyn BufferInterface>,
    texture: Option<Rc<dyn BufferInterface>>,
    caption: Option<Caption>,
}

impl CanvasListener for Painter {
    fn on_canvas_message(&self, msg_type: u32) {
        if msg_type != canvas_msg::PAINT {
            return;
        }
        let Some(sb) = self.gs.screen_buffer() else { return };
        let ctx = self
            .ctx
            .borrow_mut()
            .get_or_insert_with(|| {
                let c = DrawContext::new();
                let target: Rc<dyn BufferInterface> = sb.clone();
                c.set_target(Some(target));
                // Configured as the screen's active draw buffer: alpha blending and modulated blts.
                c.set_alpha_blend(1);
                c.set_blt_modulate(true);
                c
            })
            .clone();
        let area = sb.get_buffer_area();
        let (w, h) = (area.right, area.bottom);
        // Background.
        ctx.set_color(0xFF20_3040);
        ctx.fill(&area);
        // The loading screen, scaled to fit, keeping its 4:3 shape.
        let (sw, sh) = (self.splash.width().cast_signed(), self.splash.height().cast_signed());
        let scale = (w.to_f32_lossy() / sw.to_f32_lossy()).min(h.to_f32_lossy() / sh.to_f32_lossy());
        let (dw, dh) = ((sw.to_f32_lossy() * scale).trunc_sat::<i32>(), (sh.to_f32_lossy() * scale).trunc_sat::<i32>());
        let (dx, dy) = ((w - dw) / 2, (h - dh) / 2);
        ctx.set_color(0xFFFF_FFFF);
        ctx.blt(&self.splash, &Rect::new(0, 0, sw, sh), &Rect::new(dx, dy, dx + dw, dy + dh));
        // An FSH texture of the game, 1:1, on a dark frame in the corner.
        if let Some(t) = &self.texture {
            let (tw, th) = (t.width().cast_signed(), t.height().cast_signed());
            ctx.set_color(0xFF10_1010);
            ctx.fill(&Rect::new(24, 24, 40 + tw, 40 + th));
            ctx.set_color(0xFFFF_FFFF);
            ctx.blt(t, &Rect::new(0, 0, tw, th), &Rect::new(32, 32, 32 + tw, 32 + th));
        }
        // The caption at the bottom left: a translucent box, then the text
        // on the screen's active draw buffer.
        let caption_at = self.caption.as_ref().map(|c| {
            let (cw, ch) = c.size(&CAPTION);
            let (cx, cy) = (32, h - 32 - ch);
            ctx.set_color(0xC010_1820);
            ctx.fill(&Rect::new(cx, cy, cx + cw, cy + ch));
            (cx, cy)
        });
        ctx.flush();
        if let (Some(c), Some((cx, cy))) = (&self.caption, caption_at) {
            let active = sb.active_draw_buffer();
            c.draw(active.as_ref(), cx, cy, &CAPTION);
        }
    }
}

struct State {
    window: Arc<Window>,
    gs: Rc<GraphicSystemImpl>,
    canvas: Rc<WindowCanvas>,
    driver: Rc<WgpuDriver>,
    draw_system: Rc<DrawSystemImpl>,
    _fonts: Rc<FontSysImpl>,
    _painter: Rc<Painter>,
}

struct App {
    state: Option<State>,
    frames: u32,
    max_frames: u32,
    screenshot: Option<String>,
    /// macOS screen capture of the window's frame (`screencapture -R`).
    window_capture: Option<String>,
}

impl App {
    fn start(&mut self, el: &ActiveEventLoop) {
        let attrs = Window::default_attributes()
            .with_title("Avenue 4 graphic demo")
            .with_inner_size(winit::dpi::LogicalSize::new(1024.0, 768.0));
        let window = Arc::new(el.create_window(attrs).expect("window"));
        let size = window.inner_size();
        let (w, h) = (size.width, size.height);

        // The directors' OnStart add the system services; the framework
        // then inits them (the draw system first, the graphic system once
        // the driver and canvas are in place, the font system after).
        let server: services::MessageServer = framework::message2::MessageServer2::new();
        services::register(framework::accessor::SVC_MESSAGE_SERVER2.service_id, server);
        director::gzdraw_director_on_start(&director::gzdraw_director());
        director::gzgraphic_director_on_start(&director::gzgraphic_director());
        director::font_director_on_start(&director::font_director());
        let draw_system = services::get::<Rc<DrawSystemImpl>>(ids::SERVICE_GZDRAWSYSTEM).expect("draw system service");
        draw_system.init();
        let gs = services::get::<Rc<GraphicSystemImpl>>(ids::SERVICE_GZGRAPHICSYSTEM).expect("graphic system service");
        let fonts = services::font_system().expect("font system service");
        let canvas = WindowCanvas::new();

        let driver = WgpuDriver::new_for_window(window.clone(), w, h).expect("wgpu driver");
        gs.add_gdriver(driver.clone());

        // The app's PreInit calls: windowed, at the window's pixel size.
        pre_init_set_windowed_mode(true);
        pre_init_set_desired_game_resolution(DisplayMetrics::new(w, h, 32));

        canvas.attach_window(window.clone(), false);
        gs.set_platform(canvas.clone());
        gs.set_canvas(Some(canvas.clone()));
        canvas.add_listener(gs.clone());
        assert!(gs.init(), "cGZGraphicSystem::Init failed");

        // The video mode the canvas sets up on the Mac: the windowed mode
        // of the window's size.
        driver.init();
        let mode = (0..driver.count_video_modes())
            .filter_map(|i| driver.get_video_mode_info(i))
            .find(|m| !m.full_screen && m.width == w && m.height == h && m.depth == 32)
            .map_or(-1, |m| m.index);
        driver.set_video_mode(mode, std::ptr::null_mut(), true, false);
        canvas.post_init();

        // One GimexFactory for every load, as in the game.
        let mut gimex = av_image::GimexFactory::new();
        let splash = load_image(
            &mut gimex,
            "SimCity_1.dat",
            TGI { type_id: 0x856DDBAC, group_id: 0x46A006B0, instance_id: 0x362B8543 },
            ct::ARGB8888,
        )
        .expect("loading screen from SimCity_1.dat");
        // Font set-up: antialiasing 3 and, when a draw system exists, a font renderer installed as the default and then released; then the game's fonts. The caption is sized for the window's pixels (the UI's 12 px at a scale of 1).
        fonts.init();
        fonts.set_default_font_antialiasing(3);
        let draw_dir = director::gzdraw_director();
        let iid = graphic::font::ids::IID_IGZFONTRENDERER;
        if graphic::draw::draw_system().is_some()
            && let Some(obj) = draw_dir.get_class_object(ids::CLSID_GZDRAWFONTRENDERER, iid)
            && let Some(r) = director::com_object::<DrawFontRenderer>(&obj)
        {
            framework::refcount::release(&*r); // com_object's own interface lookup
            let renderer: Rc<dyn FontRenderer> = r.clone();
            fonts.set_default_font_renderer(Some(renderer));
            framework::refcount::release(&*r);
        }
        fonts.add_all_fonts_from_directory(&format!("{}/Fonts/", game_data()));
        let ui_size = (12.0 * window.scale_factor()).round().trunc_sat::<u32>();
        let caption = Caption::new(&fonts, ui_size);
        let painter = Rc::new(Painter {
            gs: gs.clone(),
            ctx: RefCell::new(None),
            splash,
            texture: load_fsh_texture(&mut gimex),
            caption,
        });
        canvas.add_listener(painter.clone());
        window.request_redraw();
        self.state = Some(State { window, gs, canvas, driver, draw_system, _fonts: fonts, _painter: painter });
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.state.is_none() {
            self.start(el);
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(st) = &self.state else { return };
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::CursorMoved { .. } => st.canvas.handle_window_event(&event),
            WindowEvent::RedrawRequested => {
                // The framework's tick: the message server, then the
                // services.
                if let Some(server) = services::message_server() {
                    server.on_tick(0);
                }
                st.draw_system.on_tick(16);
                st.gs.draw();
                st.driver.present();
                self.frames += 1;
                if self.frames >= self.max_frames {
                    if let Some(path) = &self.screenshot {
                        let (w, h) = st.driver.size();
                        let rgba = st.driver.read_pixels();
                        let file = std::fs::File::create(path).expect("screenshot file");
                        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
                        enc.set_color(png::ColorType::Rgba);
                        enc.set_depth(png::BitDepth::Eight);
                        enc.write_header().unwrap().write_image_data(&rgba).unwrap();
                        println!("screenshot {path} ({w}x{h})");
                    }
                    if let Some(path) = &self.window_capture {
                        let scale = st.window.scale_factor();
                        let pos = st.window.outer_position().map_or_default(|p| p.to_logical::<f64>(scale));
                        let size = st.window.outer_size().to_logical::<f64>(scale);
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
                } else {
                    st.window.request_redraw();
                }
            }
            _ => {}
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned());
    let max_frames = arg("--frames").and_then(|s| s.parse().ok()).unwrap_or(u32::MAX);
    let screenshot = arg("--screenshot");
    let window_capture = arg("--window-capture");
    let el = EventLoop::new().expect("event loop");
    let mut app = App { state: None, frames: 0, max_frames, screenshot, window_capture };
    el.run_app(&mut app).expect("run");
}
