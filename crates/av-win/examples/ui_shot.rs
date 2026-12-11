//! Renders a UI script of the game offscreen through `Window` and the Graphic
//! crate and writes the frame as a PNG (no window): for checking screens
//! without a display.
//!
//! `cargo run -p av-win --example ui_shot --features script,graphic -- out.png [group:instance]`

#[path = "support/font.rs"]
mod font;
#[path = "support/res.rs"]
mod res;
#[path = "support/ui_build.rs"]
mod ui_build;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // `--image group:instance out.png`: writes a UI image resource as is.
    if args.get(1).map(std::string::String::as_str) == Some("--image") {
        let (g, i) = args[2].split_once(':').expect("group:instance");
        let key = persist::ResourceKey {
            type_id: 0x856D_DBAC,
            group_id: u32::from_str_radix(g, 16).unwrap(),
            instance_id: u32::from_str_radix(i, 16).unwrap(),
        };
        let rm = res::open().expect("game data");
        let bytes = rm.get_resource(&key).expect("resource");
        std::fs::write(&args[3], &bytes).unwrap();
        return;
    }
    let out = args.get(1).cloned().unwrap_or_else(|| "ui_shot.png".into());
    if let Some(s) = args.get(2) {
        // SAFETY: single-threaded at this point.
        unsafe { std::env::set_var("GZWIN_DEMO_SCRIPT", s) };
    }
    let (w, h) = (800u32, 600u32);
    let (wm, gs) = av_win::graphic_bind::setup(w, h).expect("Graphic draw system");
    let _built = ui_build::build(&wm);
    for _ in 0..3 {
        wm.on_tick(16);
        if let Some(ms) = av_win::services::ms() {
            ms.on_tick();
        }
        wm.invalidate_all_windows();
        wm.plot();
    }
    let rgba = gs.screen_rgba();
    let f = std::fs::File::create(&out).expect("output file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&rgba).unwrap();
    eprintln!("wrote {out}");
}
