//! Helpers shared by the backend's tests.
#![allow(dead_code)]

use avenue_ui::state::{NewsItem, PollState};
use avenue_ui::{Size, ThemeSet, UiLayer, UiSession, UiStateSnapshot};
use avenue_ui_blitz::BlitzBackend;

/// A city in full swing: every part of the HUD has something to show.
pub fn sample_state() -> UiStateSnapshot {
    let mut state = UiStateSnapshot::default();
    state.city.name = "Porto Sereno".into();
    state.city.population = 184_302;
    state.city.mode = "mayor".into();
    state.city.established = true;
    state.city.rating = 68;
    state.funds.balance = 1_284_220;
    state.funds.monthly_income = 41_200;
    state.funds.monthly_expense = 38_950;
    state.funds.monthly_net = 2_250;
    state.date.year = 2004;
    state.date.month = 3;
    state.date.label = "Mar 2004".into();
    state.speed = 2;
    state.rci.residential = 0.62;
    state.rci.commercial = 0.28;
    state.rci.industrial = -0.35;
    state.camera.zoom = 4;
    state.minimap.available = true;
    state.polls.push(PollState { id: "traffic".into(), label: "Traffic".into(), value: 0.4, trend: 0 });
    state.news.push(NewsItem { title: "New stadium opens".into(), urgent: false, good: true });
    state
}

/// A session showing `state` with the given themes.
pub fn session(themes: ThemeSet, width: u32, height: u32, scale: f32) -> UiSession<BlitzBackend> {
    let size = Size { width, height };
    let mut session = UiSession::new(BlitzBackend::new(size, scale), themes, size, scale);
    session.set_state(&sample_state());
    session
}

pub fn paint(session: &mut UiSession<BlitzBackend>) -> UiLayer {
    let mut layer = UiLayer::default();
    session.paint(&mut layer);
    layer
}

/// The pixel at a physical position, as `[r, g, b, a]`.
pub fn pixel(layer: &UiLayer, x: u32, y: u32) -> [u8; 4] {
    let at = (y as usize * layer.width as usize + x as usize) * 4;
    [layer.pixels[at], layer.pixels[at + 1], layer.pixels[at + 2], layer.pixels[at + 3]]
}

/// Saves an RGBA picture named `name` in the system temporary folder, for a look.
pub fn save_png(name: &str, width: u32, height: u32, rgba: &[u8]) {
    let file = std::fs::File::create(std::env::temp_dir().join(name)).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().unwrap().write_image_data(rgba).unwrap();
}

/// Premultiplied RGBA over an opaque colour: what the picture looks like on top of something.
pub fn over(layer: &UiLayer, background: [u8; 3]) -> Vec<u8> {
    let mut out = Vec::with_capacity(layer.pixels.len());
    for px in layer.pixels.chunks_exact(4) {
        let keep = 255 - u32::from(px[3]);
        for c in 0..3 {
            out.push((u32::from(px[c]) + u32::from(background[c]) * keep / 255).min(255) as u8);
        }
        out.push(255);
    }
    out
}

/// A session showing one page: `html` as the whole HUD, styled by `css`, with the given fonts only.
pub fn page(css: &str, html: &str, fonts: &[(&str, &[u8])], width: u32, height: u32) -> UiSession<BlitzBackend> {
    use avenue_ui::template::Template;
    use avenue_ui::theme::{FontAsset, StyleSheet, ThemeLayer};
    let mut layer = ThemeLayer { id: "page".into(), ..ThemeLayer::default() };
    layer.templates.insert("hud".into(), Template::parse(html).unwrap());
    let reset = "html, body { margin: 0; background: transparent; } .av-root { position: absolute; left: 0; top: 0; \
                 right: 0; bottom: 0; font: 20px Figtree; }";
    layer.styles.push(StyleSheet { layer: "core".into(), name: "page".into(), css: format!("{reset}\n{css}") });
    for (name, bytes) in fonts {
        layer.fonts.push(FontAsset { name: (*name).into(), bytes: std::sync::Arc::new(bytes.to_vec()) });
    }
    let mut themes = ThemeSet::default();
    themes.layers.push(layer);
    let size = Size { width, height };
    UiSession::new(BlitzBackend::new(size, 1.0), themes, size, 1.0)
}

/// How many pixels have any ink.
pub fn ink(layer: &UiLayer) -> usize {
    layer.pixels.chunks_exact(4).filter(|px| px[3] > 0).count()
}

/// Saves a part of an RGBA picture enlarged `zoom` times, to look at details.
pub fn save_zoom(name: &str, width: u32, rgba: &[u8], [x0, y0, w, h]: [u32; 4], zoom: u32) {
    let mut out = Vec::with_capacity((w * h * zoom * zoom * 4) as usize);
    for y in 0..h * zoom {
        for x in 0..w * zoom {
            let at = (((y0 + y / zoom) * width + x0 + x / zoom) * 4) as usize;
            out.extend_from_slice(&rgba[at..at + 4]);
        }
    }
    save_png(name, w * zoom, h * zoom, &out);
}
