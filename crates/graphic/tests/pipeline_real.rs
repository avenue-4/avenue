//! The whole UI pipeline on real game data, headless: the `SimCity` 4 loading
//! screen (PNG in `SimCity_1.dat`, decoded by av_image into an ARGB8888
//! PixelBuffer) is drawn with a DrawContext on the screen buffer of a
//! GraphicSystemImpl whose `SimGL` driver is the wgpu backend, and the read
//! back frame must hold the image's pixels exactly where it was blitted.

use std::cell::RefCell;
use std::io::BufReader;
use std::rc::Rc;

use framework::cast::*;
use framework::math::Rect;
use graphic::draw::{DrawContext, DrawContextInterface, DrawSystemImpl};
use graphic::simgl::graphic_system::*;
use graphic::wgpu_driver::WgpuDriver;
use graphic::{BufferColorType, BufferInterface, PixelBuffer, ct, services};
use persist::dbpf::{DBPF, TGI};

/// The game's `GameData` folder (`AVENUE_GAMEDATA`, else the default Steam install); empty when absent.
fn game_data() -> String {
    framework::install_dir::game_data_dir().map(|p| p.display().to_string()).unwrap_or_default()
}

struct Display;
impl PlatformDisplay for Display {
    fn current_mode(&self) -> (u32, u32, u32) {
        (1024, 768, 32)
    }
    fn window_max_sizes(&self) -> (i32, i32) {
        (1024, 768)
    }
    fn nth_native_resolution(&self, _n: usize) -> (u32, u32) {
        (1024, 768)
    }
}

struct Canvas(RefCell<Option<Box<dyn Fn()>>>);
impl CanvasInterface for Canvas {
    fn uninitialize(&self) -> bool {
        true
    }
    fn restore(&self) -> bool {
        true
    }
    fn force_full_system_redraw(&self) {
        if let Some(f) = self.0.borrow().as_ref() {
            f();
        }
    }
    fn last_cursor_position_x(&self) -> i32 {
        0
    }
    fn last_cursor_position_y(&self) -> i32 {
        0
    }
    fn add_listener(&self, _listener: std::rc::Rc<dyn graphic::simgl::canvas::CanvasListener>) {}
    fn remove_listener(&self, _listener: &std::rc::Rc<dyn graphic::simgl::canvas::CanvasListener>) {}
}

#[test]
fn loading_screen_through_the_wgpu_pipeline() {
    let Ok(f) = std::fs::File::open(format!("{}/SimCity_1.dat", game_data())) else {
        eprintln!("SimCity 4 install not found, skipping");
        return;
    };
    let mut r = BufReader::new(f);
    let dbpf = DBPF::read(&mut r).unwrap();
    let tgi = TGI { type_id: 0x856DDBAC, group_id: 0x46A006B0, instance_id: 0x362B8543 };
    let data = dbpf.read_entry(&mut r, dbpf.get_entry(&tgi).unwrap()).unwrap();
    let img = av_image::load(&data, 48, None, ct::ARGB8888).unwrap();
    let src = PixelBuffer::new();
    src.init(img.width, img.height, BufferColorType::of(ct::ARGB8888));
    src.write_surface_bytes(&img.bits);
    let src_bytes = src.surface_bytes();
    let splash: Rc<dyn BufferInterface> = src;

    let (w, h) = (1024u32, 768u32);
    let ds = DrawSystemImpl::new();
    ds.init();
    graphic::draw::system::register_draw_system(&ds);
    let gs = GraphicSystemImpl::new();
    services::register_graphic_system(&gs);
    let Some(driver) = WgpuDriver::new_headless_ready(w, h) else {
        eprintln!("no wgpu adapter, skipping");
        return;
    };
    gs.add_gdriver(driver.clone());
    pre_init_set_windowed_mode(true);
    pre_init_set_desired_game_resolution(DisplayMetrics::new(w, h, 32));
    let canvas = Rc::new(Canvas(RefCell::new(None)));
    gs.set_platform(Rc::new(Display));
    gs.set_canvas(Some(canvas.clone()));
    assert!(gs.init());
    gs.on_canvas_init();

    let sb = gs.screen_buffer().unwrap();
    let ctx = DrawContext::new();
    let target: Rc<dyn BufferInterface> = sb.clone();
    ctx.set_target(Some(target));
    let (dx, dy) = (112, 84);
    {
        let ctx = ctx.clone();
        let splash = splash.clone();
        *canvas.0.borrow_mut() = Some(Box::new(move || {
            ctx.set_color(0xFF20_3040);
            ctx.fill(&Rect::new(0, 0, 1024, 768));
            ctx.set_color(0xFFFF_FFFF);
            ctx.blt(&splash, &Rect::new(0, 0, 800, 600), &Rect::new(dx, dy, dx + 800, dy + 600));
            ctx.flush();
        }));
    }
    // One frame the way the game draws one.
    gs.draw();
    let px = driver.read_pixels();
    let at = |x: usize, y: usize| {
        let i = (y * w as usize + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert_eq!(at(5, 5), [0x20, 0x30, 0x40, 0xFF], "background fill");
    let stride = 800 * 4;
    let mut wrong = 0;
    for y in 0..600usize {
        for x in 0..800usize {
            let s = &src_bytes[y * stride + x * 4..y * stride + x * 4 + 4]; // B, G, R, A
            if at(dx.wrap::<usize>() + x, dy.wrap::<usize>() + y) != [s[2], s[1], s[0], 0xFF] {
                wrong += 1;
            }
        }
    }
    assert_eq!(wrong, 0, "{wrong} of 480000 loading-screen pixels differ from the source image");
}
