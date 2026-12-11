//! Renders every Console layout at 1920x1080 over the design's backgrounds, to compare with the design's shots, and
//! the city at smaller screen sizes:
//! `cargo run --release -p avenue-ui-blitz --example console_shots -- <output folder>`.
//!
//! The backgrounds, the item art and the advisor portraits are read at run time from the design folder
//! (`crates/avenue-ui/poc`), whose `sc4/` pictures are extracted from the player's own install and never kept in the
//! repository; without them the tiles and faces stay plain. Blitz itself decodes and scales every picture, through
//! pages that show one picture each.
//!
//! The Console is read from its folder (`crates/avenue-ui/assets/themes/console`), the files the game builds in, so
//! the shots show the folder as it is on disk.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use avenue_ui::state::{ModalState, QueryRow, QueryTarget, ToolState};
use avenue_ui::template::Template;
use avenue_ui::theme::{StyleSheet, ThemeLayer};
use avenue_ui::{Rect, Size, ThemeSet, UiInput, UiLayer, UiSession, UiStateSnapshot};
use avenue_ui_blitz::{BlitzBackend, PictureSource};

const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;

/// The design folder.
fn design() -> PathBuf {
    Path::new("../avenue-ui/poc").to_path_buf()
}

/// The Console, loaded from its folder.
fn console_theme() -> ThemeSet {
    ThemeSet::load_dir(Path::new("../avenue-ui/assets/themes/console"))
}

/// The portrait file of an advisor role.
fn portrait(role: &str) -> &str {
    match role {
        "assistant" => "mayor",
        "utilities" => "util",
        "safety" => "fire",
        "environment" => "env",
        other => other,
    }
}

/// Serves the design's pictures the way the game serves its own: `game://bg/<name>`, `game://art/<image id>` and
/// `game://face/<role>`.
fn pictures() -> PictureSource {
    let root = design();
    Arc::new(move |url: &str| {
        let file = match url.strip_prefix("game://")?.split_once('/')? {
            ("bg", name) => format!("bg-{name}.jpg"),
            ("art", id) => format!("sc4/m-{id}.png"),
            ("face", role) => format!("sc4/adv-{}.png", portrait(role)),
            _ => return None,
        };
        std::fs::read(root.join(file)).ok()
    })
}

/// The image ids of the design's item art, by item id (the item's name, lower case, words joined by dashes).
fn art_ids() -> HashMap<String, String> {
    let text = std::fs::read_to_string(design().join("dir-c2/art.js")).unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let mut parts = line.trim().trim_end_matches(',').splitn(2, "\": \"");
            let name = parts.next()?.strip_prefix('"')?;
            let id = parts.next()?.strip_suffix('"')?;
            Some((name.to_lowercase().replace(' ', "-").replace(',', ""), id.to_owned()))
        })
        .collect()
}

/// The Console's sample state, with the item art the design folder has.
fn sample() -> UiStateSnapshot {
    let mut state: UiStateSnapshot =
        serde_json::from_str(include_str!("../tests/common/console.json")).expect("the sample state reads");
    let art = art_ids();
    for item in state.build_menu.iter_mut().flat_map(|c| c.groups.iter_mut()).flat_map(|g| g.items.iter_mut()) {
        if let Some(id) = art.get(&item.id)
            && design().join(format!("sc4/m-{id}.png")).exists()
        {
            item.art = format!("game://art/{id}");
        }
    }
    let row = |label: &str, value: &str| QueryRow { label: label.into(), value: value.into(), ..QueryRow::default() };
    let meter = |label: &str, level: f32, tone: &str| QueryRow {
        label: label.into(),
        level: Some(level),
        tone: tone.into(),
        ..QueryRow::default()
    };
    state.query_target = Some(QueryTarget {
        title: "Maple Heights Apartments".into(),
        kind: "res".into(),
        sub: "High-wealth residential, 4×4".into(),
        status: "Fully occupied".into(),
        rows: vec![
            row("Residents", "1,240 / 1,300"),
            row("Commute", "32 min"),
            row("Land value", "§§ Medium"),
            meter("Desirability", 0.8, "good"),
            meter("Pollution", 0.3, "bad"),
        ],
        x: 1181.0,
        y: 410.0,
    });
    state.active_tool =
        Some(ToolState { kind: "zone".into(), id: "low-density-residential".into(), name: "Low Density".into() });
    state
}

/// One picture drawn by Blitz: `css` styles a box that fills a `width` x `height` page.
fn picture(css: &str, width: u32, height: u32) -> UiLayer {
    let mut layer = ThemeLayer { id: "picture".into(), ..ThemeLayer::default() };
    layer.templates.insert("hud".into(), Template::parse("<div class=\"pic\"></div>").expect("the page parses"));
    let page = format!(
        "html, body {{ margin: 0; background: transparent; }} .av-root {{ position: absolute; left: 0; top: 0; right: 0; \
         bottom: 0; }} .pic {{ position: absolute; left: 0; top: 0; right: 0; bottom: 0; {css} }}"
    );
    layer.styles.push(StyleSheet { layer: "core".into(), name: "picture".into(), css: page });
    let mut themes = ThemeSet::default();
    themes.layers.push(layer);
    let size = Size { width, height };
    let mut backend = BlitzBackend::new(size, 1.0);
    backend.set_picture_source(Some(pictures()));
    let mut session = UiSession::new(backend, themes, size, 1.0);
    let mut out = UiLayer::default();
    session.paint(&mut out);
    out
}

/// Lays premultiplied `top` over the opaque `under` (`width` wide) with its corner at `x`, `y`.
fn over(under: &mut [u8], width: u32, top: &UiLayer, x: i32, y: i32) {
    for row in 0..top.height as i32 {
        for col in 0..top.width as i32 {
            let (ux, uy) = (x + col, y + row);
            if ux < 0 || uy < 0 || ux >= width as i32 || uy as usize * width as usize * 4 >= under.len() {
                continue;
            }
            let from = ((row as u32 * top.width + col as u32) * 4) as usize;
            let to = (uy as usize * width as usize + ux as usize) * 4;
            let keep = 255 - u32::from(top.pixels[from + 3]);
            for c in 0..3 {
                let value = u32::from(top.pixels[from + c]) + u32::from(under[to + c]) * keep / 255;
                under[to + c] = value.min(255) as u8;
            }
        }
    }
}

fn save_png(path: &Path, width: u32, height: u32, rgba: &[u8]) {
    let file = std::fs::File::create(path).expect("the picture file opens");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().and_then(|mut w| w.write_image_data(rgba)).expect("the picture is written");
}

/// Reads a PNG as RGBA.
fn load_png(path: &Path) -> Option<(u32, Vec<u8>)> {
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).ok()?));
    let mut reader = decoder.read_info().ok()?;
    let mut data = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut data).ok()?;
    let rgba = match info.color_type {
        png::ColorType::Rgba => data[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => {
            data[..info.buffer_size()].chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect()
        }
        _ => return None,
    };
    Some((info.width, rgba))
}

/// Saves a part of a picture enlarged `zoom` times.
fn save_zoom(path: &Path, width: u32, rgba: &[u8], [x0, y0, w, h]: [u32; 4], zoom: u32) {
    let mut out = Vec::with_capacity((w * h * zoom * zoom * 4) as usize);
    for y in 0..h * zoom {
        for x in 0..w * zoom {
            let at = (((y0 + y / zoom) * width + x0 + x / zoom) * 4) as usize;
            out.extend_from_slice(&rgba[at..at + 4]);
        }
    }
    save_png(path, w * zoom, h * zoom, &out);
}

/// What the game draws into a hole of the layout: the minimap, or an advisor's portrait (the game's 36x41 picture,
/// twice its size, behind a round bezel).
fn fill_hole(name: &str, rect: Rect) -> Option<UiLayer> {
    let (w, h) = (rect.width.round() as u32, rect.height.round() as u32);
    if w == 0 || h == 0 {
        return None;
    }
    if name == "minimap" {
        return Some(picture("background: #24402a url(game://bg/wide) 40% 45% / 260% no-repeat;", w, h));
    }
    let role = name.strip_prefix("advisor-face:")?;
    let scale = (w as f32 / 36.0).max(h as f32 / 41.0).clamp(1.0, 2.0);
    let css = format!(
        "border-radius: 50%; background: #cfcdc8 url(game://face/{role}) 50% 30% / {:.0}px {:.0}px no-repeat;",
        36.0 * scale * 1.06,
        41.0 * scale * 1.06
    );
    Some(picture(&css, w, h))
}

/// One shot: the scene, a change to the sample state, and the clicks that open what it shows. A click written
/// `hover:<selector>` rests the pointer on the element instead, until its tooltip shows.
struct Shot {
    name: &'static str,
    background: &'static str,
    state: fn(&mut UiStateSnapshot),
    clicks: &'static [&'static str],
}

fn same(_: &mut UiStateSnapshot) {}

fn region(state: &mut UiStateSnapshot) {
    state.scene = "region".into();
}

fn region_empty(state: &mut UiStateSnapshot) {
    region(state);
    state.region.cities.retain(|city| city.id != "big-city");
    if let Some(picked) = state.region.picked.as_mut() {
        picked.city.clear();
        picked.name = "Unclaimed land".into();
        picked.sub = "Medium tile, 2×2 km".into();
        picked.text =
            "Nobody has founded a city here yet. Flat land by the river, with a highway connection to Northgate."
                .into();
        picked.population = 0;
    }
}

fn region_unpicked(state: &mut UiStateSnapshot) {
    region(state);
    state.region.picked = None;
}

fn modal(state: &mut UiStateSnapshot) {
    state.modal = Some(ModalState {
        title: "Reconcile city edges?".into(),
        text:
            "The edges of your city are at different altitudes from the neighbouring cities. Reconciling smooths the \
               border terrain so roads and rails can connect."
                .into(),
        buttons: vec!["Cancel".into(), "Reconcile now".into()],
        advisor_role: "assistant".into(),
        ..ModalState::default()
    });
}

fn god(state: &mut UiStateSnapshot) {
    state.city.mode = "god".into();
}

fn mysim(state: &mut UiStateSnapshot) {
    state.city.mode = "mysim".into();
}

fn vertical(state: &mut UiStateSnapshot) {
    state.hud_layout = "vertical".into();
}

const ZONES: &str = ".key[data-key=zones]";

const SHOTS: &[Shot] = &[
    Shot { name: "01-default", background: "close", state: same, clicks: &[ZONES] },
    Shot { name: "60-vertical", background: "close", state: vertical, clicks: &[] },
    Shot {
        name: "61-vertical-sub",
        background: "close",
        state: vertical,
        clicks: &[".side-menu .key[data-key=zones]"],
    },
    Shot {
        name: "62-vertical-catalog",
        background: "close",
        state: vertical,
        clicks: &[".side-menu .key[data-key=transport]"],
    },
    Shot {
        name: "63-vertical-civic",
        background: "close",
        state: vertical,
        clicks: &[".side-menu .key[data-key=civic]", ".side-sub .key:nth-child(2)"],
    },
    Shot {
        name: "64-vertical-search",
        background: "close",
        state: vertical,
        clicks: &[".side-menu .key[data-key=transport]", ".side-menu .k[data-key=side-search]"],
    },
    Shot { name: "02-transport", background: "close", state: same, clicks: &[".key[data-key=transport]"] },
    Shot {
        name: "03-civic",
        background: "close",
        state: same,
        clicks: &[".key[data-key=civic]", ".groups button[data-group=parks]"],
    },
    Shot { name: "04-budget", background: "close", state: same, clicks: &[ZONES, ".key[data-key=budget]"] },
    Shot { name: "05-modal", background: "close", state: modal, clicks: &[ZONES] },
    Shot { name: "06-demand", background: "close", state: same, clicks: &[ZONES, ".rci"] },
    Shot { name: "07-graphs", background: "close", state: same, clicks: &[ZONES, ".key[data-key=graphs]"] },
    Shot { name: "08-wide", background: "wide", state: same, clicks: &[ZONES] },
    Shot {
        name: "09-zones-commercial",
        background: "close",
        state: same,
        clicks: &[ZONES, ".zg[data-group=commercial] .tile:nth-child(2)"],
    },
    Shot { name: "10-advisors", background: "close", state: same, clicks: &[ZONES, ".key[data-key=advisors]"] },
    Shot {
        name: "12-rail",
        background: "close",
        state: same,
        clicks: &[".key[data-key=transport]", ".groups button[data-group=rail]"],
    },
    Shot { name: "14-closed", background: "close", state: same, clicks: &[] },
    Shot { name: "15-tooltip", background: "close", state: same, clicks: &["hover:.key[data-key=transport]"] },
    Shot { name: "16-tooltip-mode", background: "close", state: same, clicks: &["hover:.modes button[data-mode=god]"] },
    Shot { name: "30-opinion", background: "close", state: same, clicks: &[".key[data-key=opinion]"] },
    Shot { name: "31-data", background: "close", state: same, clicks: &[".key[data-key=data]"] },
    Shot { name: "32-neighbors", background: "close", state: same, clicks: &[".key[data-key=neighbors]"] },
    Shot {
        name: "33-options",
        background: "close",
        state: same,
        clicks: &[".k[data-key=options]", ".options-pop button:nth-child(3)"],
    },
    Shot { name: "34-options-list", background: "close", state: same, clicks: &[".k[data-key=options]"] },
    Shot { name: "35-map-views", background: "close", state: same, clicks: &[".map-view"] },
    Shot {
        name: "36-quit",
        background: "close",
        state: same,
        clicks: &[".k[data-key=options]", ".options-pop button:nth-child(5)"],
    },
    Shot {
        name: "37-budget-loans",
        background: "close",
        state: same,
        clicks: &[".key[data-key=budget]", "[data-tab=loans]"],
    },
    Shot {
        name: "38-budget-taxes",
        background: "close",
        state: same,
        clicks: &[".key[data-key=budget]", "[data-tab=taxes]"],
    },
    Shot { name: "39-god", background: "wide", state: god, clicks: &[".key[data-key=terraform]"] },
    Shot { name: "40-mysim", background: "close", state: mysim, clicks: &[".key[data-key=mysim]"] },
    Shot { name: "41-hidden", background: "close", state: same, clicks: &[".k[data-key=hide]"] },
    Shot {
        name: "42-tooltip-mayor",
        background: "close",
        state: same,
        clicks: &["hover:.keys.mayor .key[data-key=budget]"],
    },
    Shot { name: "20-region", background: "region", state: region, clicks: &[] },
    Shot { name: "21-region-menu", background: "region", state: region, clicks: &[".mk[data-key=region]"] },
    Shot { name: "22-region-empty", background: "region", state: region_empty, clicks: &[] },
    Shot {
        name: "28-region-tooltip",
        background: "region",
        state: region,
        clicks: &["hover:.hanger [data-key=borders]"],
    },
    Shot { name: "23-region-options", background: "region", state: region, clicks: &[".mk[data-key=options]"] },
    Shot { name: "24-region-cities", background: "region", state: region_unpicked, clicks: &[] },
    Shot {
        name: "25-region-delete",
        background: "region",
        state: region,
        clicks: &[".mk[data-key=region]", "[data-key=delete-region]"],
    },
    Shot {
        name: "26-region-new",
        background: "region",
        state: region,
        clicks: &[".mk[data-key=region]", "[data-key=new-region]"],
    },
    Shot { name: "27-region-found", background: "region", state: region_empty, clicks: &[".rcard [data-key=found]"] },
];

/// The detail crops of the city HUD: the mode switch's fillets, the build keys, the left end of the strip and the
/// demand meters with the mayor keys.
const CROPS: &[(&str, [u32; 4])] = &[
    ("fillets", [250, 820, 160, 120]),
    ("keys", [680, 950, 360, 100]),
    ("strip", [0, 1040, 480, 40]),
    ("mayor", [1620, 945, 300, 95]),
];

/// The smaller screens the console must fit, each shown with the zones menu open.
const SMALL_SCREENS: &[(u32, u32)] = &[(1600, 1200), (1280, 1024), (1024, 768)];

/// Paints one shot at the given size: the background, the game's pictures in the holes, then the HUD.
fn render(shot: &Shot, background: &UiLayer, width: u32, height: u32) -> Vec<u8> {
    let mut state = sample();
    (shot.state)(&mut state);
    let size = Size { width, height };
    let mut backend = BlitzBackend::new(size, 1.0);
    backend.set_picture_source(Some(pictures()));
    let mut session = UiSession::new(backend, console_theme(), size, 1.0);
    session.set_state(&state);
    for click in shot.clicks {
        if let Some(selector) = click.strip_prefix("hover:") {
            let Some(node) = session.query(selector).into_iter().next() else {
                eprintln!("{}: nothing matches {selector}", shot.name);
                continue;
            };
            let (x, y) = node.rect.center();
            session.input(&UiInput::PointerMove { x, y });
            session.tick(1.0);
        } else if session.click(click).is_none() {
            eprintln!("{}: nothing matches {click}", shot.name);
        }
    }
    for error in session.errors() {
        eprintln!("{}: {error:?}", shot.name);
    }
    let mut hud = UiLayer::default();
    session.paint(&mut hud);
    let mut rgba = background.pixels.clone();
    for region in session.view_regions() {
        if let Some(fill) = fill_hole(&region.name, region.rect) {
            over(&mut rgba, width, &fill, region.rect.x.round() as i32, region.rect.y.round() as i32);
        }
    }
    over(&mut rgba, width, &hud, 0, 0);
    rgba
}

fn backdrop(name: &str, width: u32, height: u32) -> UiLayer {
    picture(&format!("background: #1b2333 url(game://bg/{name}) center / cover no-repeat;"), width, height)
}

fn main() {
    let out = PathBuf::from(std::env::args().nth(1).expect("usage: console_shots <output folder> [shot name prefix]"));
    let only = std::env::args().nth(2);
    std::fs::create_dir_all(&out).expect("the output folder exists");
    let mut backgrounds = HashMap::new();
    for shot in SHOTS.iter().filter(|shot| only.as_deref().is_none_or(|prefix| shot.name.starts_with(prefix))) {
        let background = backgrounds.entry(shot.background).or_insert_with(|| backdrop(shot.background, WIDTH, HEIGHT));
        let rgba = render(shot, background, WIDTH, HEIGHT);
        save_png(&out.join(format!("{}.png", shot.name)), WIDTH, HEIGHT, &rgba);
        if shot.name == "01-default" {
            let design_shot = load_png(&design().join("dir-c2/shots/01-default.png"));
            for (name, rect) in CROPS {
                save_zoom(&out.join(format!("01-zoom-{name}.png")), WIDTH, &rgba, *rect, 3);
                if let Some((width, design_rgba)) = &design_shot {
                    save_zoom(&out.join(format!("01-zoom-{name}-design.png")), *width, design_rgba, *rect, 3);
                }
            }
        }
        println!("{}", shot.name);
    }
    if only.is_some() {
        return;
    }
    let shot = &SHOTS[0];
    for &(width, height) in SMALL_SCREENS {
        let rgba = render(shot, &backdrop("close", width, height), width, height);
        let name = format!("50-{width}x{height}");
        save_png(&out.join(format!("{name}.png")), width, height, &rgba);
        println!("{name}");
    }
}
