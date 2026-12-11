//! The HUD's minimap picture: the city drawn on the CPU from its own data, in the look a theme's `minimap.toml`
//! gives it.
//!
//! The ground is coloured by its height above the sea and lit by a soft hillshade, water by its depth; zoned cells and
//! lots take their zone's or kind's colour, or a data view paints its values with the view's own colour ramp; then
//! contours, the shoreline and the network lines are stroked with anti-aliased lines snapped to the pixel grid, and
//! the camera's view on the ground is drawn last. Every pass keeps its result, so a change repaints only what it
//! touches:
//! - the ground's colour and light at every sample: once per city, rotation, map size and style;
//! - zones, lots and the data view, and the lines over them: where cells changed;
//! - the view frame: over a copy of the rest, when the camera moves.

use std::ops::Range;
use std::time::{Duration, Instant};

use av_ui::win_mini_map::view_corner;
use avenue_ui::theme::{DataTable, DataValue, parse_data};
use framework::cast::*;
use rayon::prelude::*;

use crate::map_data::{DataGrid, LotInfo, NetworkPiece};

// ---- Colour --------------------------------------------------------------------------------------------------------

/// A colour, 0..255 a channel.
pub(super) type Rgb = [f32; 3];
/// A colour and its opacity (0..1).
pub(super) type Rgba = [f32; 4];

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The straight blend from `a` (at 0) to `b` (at 1).
pub(super) fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)]
}

fn times(c: Rgb, f: f32) -> Rgb {
    [c[0] * f, c[1] * f, c[2] * f]
}

fn rgb(c: Rgba) -> Rgb {
    [c[0], c[1], c[2]]
}

/// The grey of the same brightness.
pub(super) fn grey(c: Rgb) -> Rgb {
    let y = c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11;
    [y, y, y]
}

/// A colour from its hue (degrees), saturation and lightness (percent), as CSS `hsl()` makes it.
pub(super) fn hsl(hue: f32, saturation: f32, lightness: f32) -> Rgb {
    let (s, l) = (saturation / 100.0, lightness / 100.0);
    let chroma = s * l.min(1.0 - l);
    let channel = |n: f32| {
        let k = (n + hue / 30.0) % 12.0;
        l - chroma * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    [channel(0.0) * 255.0, channel(8.0) * 255.0, channel(4.0) * 255.0]
}

/// The colour at `at` along `(position, colour)` stops: the first stop's colour before it, the last's after it and
/// a straight blend between two stops.
pub(super) fn band(stops: &[(f32, Rgb)], at: f32) -> Rgb {
    let Some(&(first, colour)) = stops.first() else { return [0.0; 3] };
    if at <= first {
        return colour;
    }
    for pair in stops.windows(2) {
        let ((lo, a), (hi, b)) = (pair[0], pair[1]);
        if at <= hi {
            return mix(a, b, (at - lo) / (hi - lo));
        }
    }
    stops[stops.len() - 1].1
}

/// A CSS colour: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb(r, g, b)`, `rgba(r, g, b, a)`, `hsl(h, s%, l%)` or
/// `hsla(h, s%, l%, a)`; none for anything else.
pub(super) fn parse_color(text: &str) -> Option<Rgba> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        let digits: Vec<u8> = hex.chars().map(|c| c.to_digit(16).map(IntCast::trunc::<u8>)).collect::<Option<_>>()?;
        let channels: Vec<f32> = match digits.len() {
            3 | 4 => digits.iter().map(|d| f32::from(d * 17)).collect(),
            6 | 8 => digits.chunks(2).map(|p| f32::from(p[0] * 16 + p[1])).collect(),
            _ => return None,
        };
        let alpha = channels.get(3).map_or(1.0, |a| a / 255.0);
        return Some([channels[0], channels[1], channels[2], alpha]);
    }
    let (name, args) = text.strip_suffix(')')?.split_once('(')?;
    let args: Vec<f32> =
        args.split(',').map(|a| a.trim().trim_end_matches('%').trim().parse().ok()).collect::<Option<_>>()?;
    let alpha = args.get(3).copied().unwrap_or(1.0);
    match (name.trim(), args.len()) {
        ("rgb", 3) | ("rgba", 4) => Some([args[0], args[1], args[2], alpha]),
        ("hsl", 3) | ("hsla", 4) => {
            let [r, g, b] = hsl(args[0], args[1], args[2]);
            Some([r, g, b, alpha])
        }
        _ => None,
    }
}

/// The colour of every index (0..255) of a data view's ramp: a straight blend between its `(index, 0xAARRGGBB)`
/// stops, the first stop's colour before it and the last's after it, as the game spreads a view's legend colours.
pub(super) fn ramp_palette(stops: &[(u8, u32)]) -> Vec<Rgba> {
    let colour = |argb: u32| {
        let channel = |shift: u32| f32::from(((argb >> shift) & 0xff).trunc::<u8>());
        [channel(16), channel(8), channel(0), channel(24) / 255.0]
    };
    (0..=255u8)
        .map(|i| {
            let Some(&(first, c)) = stops.first() else { return [0.0; 4] };
            if i <= first {
                return colour(c);
            }
            for pair in stops.windows(2) {
                let ((lo, a), (hi, b)) = (pair[0], pair[1]);
                if i <= hi {
                    let t = f32::from(i - lo) / f32::from(hi - lo);
                    let (a, b) = (colour(a), colour(b));
                    return [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t), lerp(a[3], b[3], t)];
                }
            }
            colour(stops[stops.len() - 1].1)
        })
        .collect()
}

/// A channel rounded to a byte the way a canvas stores it: to the nearest, halves to even, clamped.
fn byte(v: f32) -> u8 {
    v.clamp(0.0, 255.0).round_ties_even().trunc_sat::<u8>()
}

// ---- Style ---------------------------------------------------------------------------------------------------------

/// The network classes the map draws, in drawing order, with the network types each stands for (pipes, subways and
/// power lines are not on the surface map).
const CLASSES: [(&str, &[u32]); 5] =
    [("street", &[3]), ("rail", &[1, 8, 9]), ("road", &[0, 10, 11]), ("avenue", &[6]), ("highway", &[2, 12])];
/// The zones with a colour a density: residential, commercial and industrial (farms are industry's first).
const ZONES: [&str; 3] = ["residential", "commercial", "industrial"];
/// The kinds of lots that are not zoned buildings, and the two the zone grid alone names.
const KINDS: [&str; 6] = ["park", "civic", "utility", "landmark", "transport", "other"];
const KIND_TRANSPORT: usize = 4;
const KIND_OTHER: usize = 5;
/// The zone grid's number of a building placed without a zone.
const ZONE_PLOPPED: i32 = 15;
/// A sample is water where the water is deeper than this (metres).
const WATER_DEPTH: f32 = 0.35;
/// A cell's side in world units (metres).
const CELL: f32 = 16.0;

/// How the lines of one network class look.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LineLook {
    pub color: Rgba,
    /// Device pixels at 1x and at 2x.
    pub width: [f32; 2],
    /// A wider line under it (2 pixels wider), if any.
    pub casing: Option<Rgba>,
}

/// A plain stroke.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct StrokeLook {
    pub color: Rgba,
    pub width: [f32; 2],
}

/// Height contours: a line every `every` metres above the sea, a stronger one every `major`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ContourLook {
    pub every: f32,
    pub major: f32,
    pub color: Rgba,
    pub major_color: Rgba,
    pub width: [f32; 2],
}

/// The camera's view on the ground: a fill, a halo and the outline.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FrameLook {
    pub line: Rgba,
    pub halo: Rgba,
    pub fill: Rgba,
    pub width: [f32; 2],
    pub halo_width: [f32; 2],
}

/// The ground under a data view, and how strongly the view's colours show.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct DataLook {
    /// How far the ground turns grey (0..1), then towards `tint` by `amount`.
    pub grey: f32,
    pub tint: Rgb,
    pub amount: f32,
    /// The view colour's opacity: `alpha[0] + alpha[1] * t`, `t` being the value's place along the ramp (0..1).
    pub alpha: [f32; 2],
    /// The opacity the network lines keep.
    pub lines: f32,
}

/// How the minimap looks: a preset of the theme's `minimap.toml`. [`Style::default`] is its `calm` preset.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Style {
    /// How strongly slopes are lit and shaded (0 is flat).
    pub relief: f32,
    /// The light's elevation (degrees), how much slopes are steepened before shading and how softly steep slopes
    /// saturate.
    pub light: f32,
    pub slope: f32,
    pub soften: f32,
    /// The ground's colour by height above the sea and the water's by depth, `(metres, colour)`.
    pub land: Vec<(f32, Rgb)>,
    pub water: Vec<(f32, Rgb)>,
    /// How much of its colour a zoned cell with no building shows.
    pub empty: f32,
    /// How much darker a lot's edge is (0: no seams).
    pub seams: f32,
    pub data: DataLook,
    /// Residential, commercial and industrial colours by density; a colour with an alpha is a see-through fill.
    pub zone: [[Rgba; 3]; 3],
    /// The colours of [`KINDS`].
    pub kind: [Rgba; 6],
    /// The lines of [`CLASSES`].
    pub lines: [LineLook; 5],
    pub shore: Option<StrokeLook>,
    pub contours: Option<ContourLook>,
    pub frame: FrameLook,
}

/// A colour written in CSS; the built-in style's colours are all valid.
fn css(text: &str) -> Rgba {
    parse_color(text).unwrap_or([0.0, 0.0, 0.0, 1.0])
}

fn opaque(c: Rgb) -> Rgba {
    [c[0], c[1], c[2], 1.0]
}

impl Default for Style {
    fn default() -> Style {
        let stop = |at: f32, text: &str| (at, rgb(css(text)));
        let line = |text: &str, width: [f32; 2]| LineLook { color: css(text), width, casing: None };
        Style {
            relief: 0.9,
            light: 40.0,
            slope: 2.2,
            soften: 1.6,
            land: vec![stop(0.0, "#b3bb98"), stop(40.0, "#c4c4a3"), stop(120.0, "#d6cfb8"), stop(260.0, "#e4dfd2")],
            water: vec![stop(0.0, "#a3c8d2"), stop(6.0, "#80adc0"), stop(30.0, "#55869f")],
            empty: 0.42,
            seams: 0.0,
            data: DataLook { grey: 1.0, tint: [232.0, 230.0, 222.0], amount: 0.3, alpha: [0.18, 0.74], lines: 0.55 },
            zone: [
                [opaque(hsl(100.0, 33.0, 74.0)), opaque(hsl(102.0, 34.0, 64.0)), opaque(hsl(104.0, 36.0, 54.0))],
                [opaque(hsl(211.0, 34.0, 80.0)), opaque(hsl(211.0, 36.0, 70.0)), opaque(hsl(211.0, 38.0, 60.0))],
                [opaque(hsl(72.0, 30.0, 76.0)), opaque(hsl(42.0, 46.0, 68.0)), opaque(hsl(34.0, 44.0, 58.0))],
            ],
            kind: [
                opaque(hsl(138.0, 28.0, 63.0)),
                opaque(hsl(262.0, 20.0, 74.0)),
                opaque(hsl(28.0, 12.0, 64.0)),
                opaque(hsl(46.0, 42.0, 72.0)),
                opaque(hsl(218.0, 8.0, 68.0)),
                opaque(hsl(0.0, 0.0, 73.0)),
            ],
            lines: [
                line("rgba(255, 253, 246, 0.5)", [1.0, 1.0]),
                line("rgba(92, 86, 78, 0.8)", [1.0, 1.0]),
                line("rgba(255, 253, 246, 0.9)", [1.0, 2.0]),
                line("#ffffff", [1.0, 2.0]),
                LineLook { casing: Some(css("rgba(70, 60, 40, 0.32)")), ..line("#fff7e4", [2.0, 3.0]) },
            ],
            shore: Some(StrokeLook { color: css("rgba(70, 110, 130, 0.35)"), width: [1.0, 1.0] }),
            contours: None,
            frame: FrameLook {
                line: css("#fffaf0"),
                halo: css("rgba(20, 24, 30, 0.55)"),
                fill: css("rgba(255, 255, 255, 0.12)"),
                width: [1.0, 2.0],
                halo_width: [3.0, 6.0],
            },
        }
    }
}

fn number(v: &DataValue) -> Option<f32> {
    v.as_float().map(f64::to_f32_lossy).or_else(|| v.as_integer().map(i64::to_f32_lossy))
}

fn set_number(t: &DataTable, key: &str, out: &mut f32) -> Result<(), String> {
    if let Some(v) = t.get(key) {
        *out = number(v).ok_or_else(|| format!("{key} is not a number"))?;
    }
    Ok(())
}

fn colour_of(v: &DataValue, key: &str) -> Result<Rgba, String> {
    v.as_str().and_then(parse_color).ok_or_else(|| format!("{key} is not a CSS colour"))
}

fn set_colour(t: &DataTable, key: &str, out: &mut Rgba) -> Result<(), String> {
    if let Some(v) = t.get(key) {
        *out = colour_of(v, key)?;
    }
    Ok(())
}

fn set_pair(t: &DataTable, key: &str, out: &mut [f32; 2]) -> Result<(), String> {
    if let Some(v) = t.get(key) {
        let pair = v.as_array().and_then(|a| Some([number(a.first()?)?, number(a.get(1)?)?]));
        *out = pair.ok_or_else(|| format!("{key} is not [at 1x, at 2x]"))?;
    }
    Ok(())
}

fn set_stops(t: &DataTable, key: &str, out: &mut Vec<(f32, Rgb)>) -> Result<(), String> {
    let Some(v) = t.get(key) else { return Ok(()) };
    let stop = |s: &DataValue| {
        let s = s.as_array()?;
        Some((number(s.first()?)?, rgb(parse_color(s.get(1)?.as_str()?)?)))
    };
    let stops: Option<Vec<_>> = v.as_array().map(|a| a.iter().map(stop).collect()).unwrap_or_default();
    *out = stops.filter(|s| !s.is_empty()).ok_or_else(|| format!("{key} is not [[metres, colour], ...]"))?;
    Ok(())
}

fn table<'a>(t: &'a DataTable, key: &str) -> Result<Option<&'a DataTable>, String> {
    t.get(key).map(|v| v.as_table().ok_or_else(|| format!("{key} is not a table"))).transpose()
}

impl Style {
    /// The style a `minimap.toml` picks with its `style` key: that preset's keys over the `calm` preset's (a table
    /// such as `[ink.lines]` key by key), over the built-in look for whatever both leave out.
    pub(super) fn from_toml(text: &str) -> Result<Style, String> {
        let file = parse_data(text)?;
        let name = file.get("style").and_then(DataValue::as_str).unwrap_or("calm");
        let preset = |name: &str| file.get(name).and_then(DataValue::as_table);
        let chosen = preset(name).ok_or_else(|| format!("there is no [{name}] style"))?;
        let mut merged = preset("calm").cloned().unwrap_or_default();
        for (key, value) in chosen {
            match (merged.get_mut(key), value) {
                (Some(DataValue::Table(base)), DataValue::Table(over)) => {
                    for (k, v) in over {
                        base.insert(k.clone(), v.clone());
                    }
                }
                _ => {
                    merged.insert(key.clone(), value.clone());
                }
            }
        }
        let mut style = Style::default();
        style.read(&merged).map_err(|e| format!("[{name}] {e}"))?;
        Ok(style)
    }

    /// Takes every key `t` gives.
    fn read(&mut self, t: &DataTable) -> Result<(), String> {
        for (key, out) in [
            ("relief", &mut self.relief),
            ("light", &mut self.light),
            ("slope", &mut self.slope),
            ("soften", &mut self.soften),
            ("empty", &mut self.empty),
            ("seams", &mut self.seams),
        ] {
            set_number(t, key, out)?;
        }
        set_stops(t, "land", &mut self.land)?;
        set_stops(t, "water", &mut self.water)?;
        if let Some(d) = table(t, "data")? {
            set_number(d, "grey", &mut self.data.grey)?;
            let mut tint = opaque(self.data.tint);
            set_colour(d, "tint", &mut tint)?;
            self.data.tint = rgb(tint);
            set_number(d, "amount", &mut self.data.amount)?;
            set_pair(d, "alpha", &mut self.data.alpha)?;
            set_number(d, "lines", &mut self.data.lines)?;
        }
        if let Some(z) = table(t, "zone")? {
            for (name, colours) in ZONES.iter().zip(&mut self.zone) {
                let Some(v) = z.get(*name) else { continue };
                let list =
                    v.as_array().filter(|a| a.len() == 3).ok_or_else(|| format!("zone.{name} is not 3 colours"))?;
                for (out, v) in colours.iter_mut().zip(list) {
                    *out = colour_of(v, name)?;
                }
            }
        }
        if let Some(k) = table(t, "kind")? {
            for (name, out) in KINDS.iter().zip(&mut self.kind) {
                set_colour(k, name, out)?;
            }
        }
        if let Some(l) = table(t, "lines")? {
            for ((name, _), out) in CLASSES.iter().zip(&mut self.lines) {
                let Some(spec) = table(l, name)? else { continue };
                set_colour(spec, "color", &mut out.color)?;
                set_pair(spec, "width", &mut out.width)?;
                out.casing = match spec.get("casing") {
                    None | Some(DataValue::Boolean(false)) => None,
                    Some(v) => Some(colour_of(v, "casing")?),
                };
            }
        }
        self.read_strokes(t)
    }

    /// The shoreline, the contours and the view frame.
    fn read_strokes(&mut self, t: &DataTable) -> Result<(), String> {
        match t.get("shore") {
            Some(DataValue::Boolean(false)) => self.shore = None,
            Some(_) => {
                let s = table(t, "shore")?.unwrap_or(t);
                let mut shore = self.shore.clone().unwrap_or(StrokeLook { color: [0.0; 4], width: [1.0, 1.0] });
                set_colour(s, "color", &mut shore.color)?;
                set_pair(s, "width", &mut shore.width)?;
                self.shore = Some(shore);
            }
            None => {}
        }
        match t.get("contours") {
            Some(DataValue::Boolean(false)) => self.contours = None,
            Some(_) => {
                let c = table(t, "contours")?.unwrap_or(t);
                let mut look = self.contours.clone().unwrap_or(ContourLook {
                    every: 10.0,
                    major: 50.0,
                    color: [0.0; 4],
                    major_color: [0.0; 4],
                    width: [1.0, 1.0],
                });
                set_number(c, "every", &mut look.every)?;
                set_number(c, "major", &mut look.major)?;
                set_colour(c, "color", &mut look.color)?;
                look.major_color = look.color;
                set_colour(c, "major-color", &mut look.major_color)?;
                set_pair(c, "width", &mut look.width)?;
                if look.every <= 0.0 {
                    return Err("contours.every must be above 0".into());
                }
                self.contours = Some(look);
            }
            None => {}
        }
        if let Some(f) = table(t, "frame")? {
            set_colour(f, "line", &mut self.frame.line)?;
            set_colour(f, "halo", &mut self.frame.halo)?;
            set_colour(f, "fill", &mut self.frame.fill)?;
            set_pair(f, "width", &mut self.frame.width)?;
            set_pair(f, "halo-width", &mut self.frame.halo_width)?;
        }
        Ok(())
    }
}

// ---- The city as the map reads it ----------------------------------------------------------------------------------

/// The city's ground: the height and water depth of every vertex, and the slope there.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Ground {
    /// Cells along x and z.
    pub cells: (usize, usize),
    pub sea: f32,
    altitude: Vec<f32>,
    water: Vec<f32>,
    /// The slope along x and z at every vertex (metres a metre). The sea floor counts as the sea's surface, so a steep
    /// drop under the water does not darken the shore.
    gx: Vec<f32>,
    gz: Vec<f32>,
    /// The highest ground above the sea.
    top: f32,
}

impl Ground {
    /// The ground of a city `cells` wide from its vertex heights and water depths (rows of x for each z); none when
    /// the grids do not fit the cells.
    pub(super) fn new(cells: (usize, usize), sea: f32, altitude: Vec<f32>, water: Vec<f32>) -> Option<Ground> {
        let (cx, cz) = cells;
        let vw = cx + 1;
        if cx == 0 || cz == 0 || altitude.len() != vw * (cz + 1) || water.len() != altitude.len() {
            return None;
        }
        let at = |k: usize| altitude[k].max(sea);
        let (mut gx, mut gz) = (vec![0.0; altitude.len()], vec![0.0; altitude.len()]);
        for z in 0..=cz {
            for x in 0..=cx {
                let k = z * vw + x;
                let (west, east) = (if x > 0 { k - 1 } else { k }, if x < cx { k + 1 } else { k });
                let (north, south) = (if z > 0 { k - vw } else { k }, if z < cz { k + vw } else { k });
                gx[k] = (at(east) - at(west)) / ((east - west).to_f32_lossy() * CELL);
                gz[k] = (at(south) - at(north)) / (((south - north) / vw).to_f32_lossy() * CELL);
            }
        }
        let top = altitude.iter().fold(f32::NEG_INFINITY, |m, &v| if v > m { v } else { m }) - sea;
        Some(Ground { cells, sea, altitude, water, gx, gz, top })
    }

    /// The colour and light of the ground at cell position `(u, v)`: the land's colour by height times its light,
    /// and the light; or the water's colour by depth and NaN.
    fn sample(&self, u: f32, v: f32, style: &Style, light: Light) -> [f32; 4] {
        let vw = self.cells.0 + 1;
        let (ix, iz) = (u.floor(), v.floor());
        let (tu, tv) = (u - ix, v - iz);
        let k = iz.trunc_sat::<usize>() * vw + ix.trunc_sat::<usize>();
        let at = |a: &[f32]| lerp(lerp(a[k], a[k + 1], tu), lerp(a[k + vw], a[k + vw + 1], tu), tv);
        let depth = at(&self.water);
        if depth > WATER_DEPTH {
            let c = band(&style.water, depth);
            return [c[0], c[1], c[2], f32::NAN];
        }
        // How much more (or less) the slope faces the light than flat ground does; steep slopes stay soft.
        let (gx, gz) = (at(&self.gx) * style.slope, at(&self.gz) * style.slope);
        let raw = (-gx * light.x - gz * light.z) / (1.0 + gx * gx + gz * gz).sqrt() / light.flat;
        let shade = raw / (1.0 + style.soften * raw.abs());
        let lit = 1.0 + style.relief * shade;
        let colour = times(band(&style.land, at(&self.altitude) - self.sea), lit);
        [colour[0], colour[1], colour[2], lit]
    }
}

/// A lot as the map paints it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lot {
    rect: [i32; 4],
    /// Its index in [`KINDS`] when it is not a zoned building.
    kind: Option<usize>,
    built: bool,
    /// A fixed variation of each lot's shade (-0.5..0.5), for styles that draw lots as roofs.
    shade: f32,
}

/// What stands on the city's cells, as the map draws it: zones, lots and how the network lines connect.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Cover {
    cells: (usize, usize),
    zones: Vec<i32>,
    lot_of: Vec<Option<usize>>,
    lots: Vec<Lot>,
    /// For each class of [`CLASSES`], each cell's connected sides (bits 0..3: west, north, east, south) and whether
    /// the cell carries the class at all (bit 4).
    conn: [Vec<u8>; 5],
}

impl Cover {
    /// The cover of a city `cells` wide from its zone grid (a row of x for each z), network pieces and lots.
    pub(super) fn new(cells: (usize, usize), zones: Vec<i32>, networks: &[NetworkPiece], lots: &[LotInfo]) -> Cover {
        let (cx, cz) = cells;
        let count = cx * cz;
        let zones = if zones.len() == count { zones } else { vec![0; count] };
        let mut lot_of = vec![None; count];
        let lots: Vec<Lot> = lots
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let [x1, z1, x2, z2] = l.rect;
                for z in x_range(z1, z2, cz) {
                    for x in x_range(x1, x2, cx) {
                        lot_of[z * cx + x] = Some(i);
                    }
                }
                let hash = x1.wrapping_mul(73_856_093) ^ z1.wrapping_mul(19_349_663);
                Lot {
                    rect: l.rect,
                    kind: KINDS.iter().position(|k| !l.kind.is_empty() && *k == l.kind),
                    built: l.built,
                    shade: (hash.cast_unsigned() % 7).to_f32_lossy() / 6.0 - 0.5,
                }
            })
            .collect();
        let class_of = |kind: u32| CLASSES.iter().position(|(_, kinds)| kinds.contains(&kind));
        let mut conn: [Vec<u8>; 5] = std::array::from_fn(|_| vec![0; count]);
        let mut has: [Vec<bool>; 5] = std::array::from_fn(|_| vec![false; count]);
        let inside = |p: &NetworkPiece| p.x.wrap::<usize>() < cx && p.z.wrap::<usize>() < cz;
        for p in networks.iter().filter(|p| inside(p)) {
            if let Some(c) = class_of(p.kind) {
                has[c][p.z.wrap::<usize>() * cx + p.x.wrap::<usize>()] = true;
            }
        }
        for p in networks.iter().filter(|p| inside(p)) {
            let Some(c) = class_of(p.kind) else { continue };
            let (x, z) = (p.x.wrap::<usize>(), p.z.wrap::<usize>());
            let mut sides = 0u8;
            if p.edges == 0 {
                // No edge configuration: the neighbours of the same class connect.
                for (s, (dx, dz)) in [(-1, 0), (0, -1), (1, 0), (0, 1)].into_iter().enumerate() {
                    let (nx, nz) = (x.wrapping_add_signed(dx), z.wrapping_add_signed(dz));
                    if nx < cx && nz < cz && has[c][nz * cx + nx] {
                        sides |= 1 << s;
                    }
                }
            } else {
                // One byte of the edge configuration a side: west, north, east, south.
                for s in 0..4 {
                    if (p.edges >> (s * 8)) & 0xff != 0 {
                        sides |= 1 << s;
                    }
                }
            }
            conn[c][z * cx + x] |= sides | 16;
        }
        Cover { cells, zones, lot_of, lots, conn }
    }

    /// The lot on cell `k`.
    fn lot(&self, k: usize) -> Option<&Lot> {
        self.lot_of[k].map(|i| &self.lots[i])
    }

    /// The cells (`[x1, z1, x2, z2]`, inclusive) where this cover looks different from `other`; none when nothing
    /// does.
    pub(super) fn changed(&self, other: &Cover) -> Option<[usize; 4]> {
        let (cx, cz) = self.cells;
        if self.cells != other.cells {
            return (cx > 0 && cz > 0).then(|| [0, 0, cx - 1, cz - 1]);
        }
        let mut found: Option<[usize; 4]> = None;
        for z in 0..cz {
            for x in 0..cx {
                let k = z * cx + x;
                let same = self.zones[k] == other.zones[k]
                    && self.lot(k) == other.lot(k)
                    && self.conn.iter().zip(&other.conn).all(|(a, b)| a[k] == b[k]);
                if !same {
                    found = Some(
                        found.map_or([x, z, x, z], |[x1, z1, x2, z2]| [x1.min(x), z1.min(z), x2.max(x), z2.max(z)]),
                    );
                }
            }
        }
        found
    }
}

/// The cells from `a` to `b` (inclusive) that are inside `0..len`.
fn x_range(a: i32, b: i32, len: usize) -> Range<usize> {
    let start = usize::try_from(a.max(0)).unwrap_or(0);
    let end = usize::try_from(b.saturating_add(1).max(0)).unwrap_or(0).min(len);
    start..end.max(start)
}

/// A data view ready to paint: its values a tract, softened, and the colour of every value.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct DataLayer {
    tracts: (usize, usize),
    values: Vec<f32>,
    palette: Vec<Rgba>,
    /// The ramp's first and last stop: where along its legend a value is.
    span: (f32, f32),
}

impl DataLayer {
    /// The layer of a data view's grid; none when it has too few tracts to blend or no colours.
    pub(super) fn new(grid: &DataGrid) -> Option<DataLayer> {
        let (tx, tz) = (grid.tracts.0.wrap::<usize>(), grid.tracts.1.wrap::<usize>());
        if tx < 2 || tz < 2 || grid.values.len() != tx * tz || grid.ramp.is_empty() {
            return None;
        }
        // A small binomial blur: a tract is a few pixels, and hard tract squares read as noise at this size.
        let mut values = vec![0.0; tx * tz];
        for z in 0..tz {
            for x in 0..tx {
                let (mut sum, mut weights) = (0.0, 0.0);
                for (j, wj) in [(z.wrapping_sub(1), 1.0), (z, 2.0), (z + 1, 1.0)] {
                    for (i, wi) in [(x.wrapping_sub(1), 1.0), (x, 2.0), (x + 1, 1.0)] {
                        if i < tx && j < tz {
                            sum += f32::from(grid.values[j * tx + i]) * wi * wj;
                            weights += wi * wj;
                        }
                    }
                }
                values[z * tx + x] = sum / weights;
            }
        }
        let first = f32::from(grid.ramp[0].0);
        let last = f32::from(grid.ramp[grid.ramp.len() - 1].0);
        Some(DataLayer { tracts: (tx, tz), values, palette: ramp_palette(&grid.ramp), span: (first, last) })
    }

    /// The value at cell position `(u, v)` of a city `cells` wide: a straight blend of the four tract centres
    /// around it.
    fn sample(&self, u: f32, v: f32, cells: (usize, usize)) -> f32 {
        let (tx, tz) = self.tracts;
        let (ftx, ftz) = (tx.to_f32_lossy(), tz.to_f32_lossy());
        let tu = (u / (cells.0.to_f32_lossy() / ftx) - 0.5).clamp(0.0, ftx - 1.0);
        let tv = (v / (cells.1.to_f32_lossy() / ftz) - 0.5).clamp(0.0, ftz - 1.0);
        let (x, z) = (tu.trunc_sat::<usize>().min(tx - 2), tv.trunc_sat::<usize>().min(tz - 2));
        let (fx, fz) = (tu - x.to_f32_lossy(), tv - z.to_f32_lossy());
        let at = |i: usize, j: usize| self.values[(z + j) * tx + x + i];
        lerp(lerp(at(0, 0), at(1, 0), fx), lerp(at(0, 1), at(1, 1), fx), fz)
    }

    /// The cells (`[x1, z1, x2, z2]`, inclusive) of a city `cells` wide that look different with this layer than
    /// with `other`; none when nothing does.
    fn changed(&self, other: &DataLayer, cells: (usize, usize)) -> Option<[usize; 4]> {
        let (cx, cz) = cells;
        if cx == 0 || cz == 0 {
            return None;
        }
        if self.tracts != other.tracts || self.palette != other.palette || self.span != other.span {
            return Some([0, 0, cx - 1, cz - 1]);
        }
        let (tx, tz) = self.tracts;
        let mut found: Option<[usize; 4]> = None;
        for (k, (a, b)) in self.values.iter().zip(&other.values).enumerate() {
            if a.to_bits() != b.to_bits() {
                let (x, z) = (k % tx, k / tx);
                found =
                    Some(found.map_or([x, z, x, z], |[x1, z1, x2, z2]| [x1.min(x), z1.min(z), x2.max(x), z2.max(z)]));
            }
        }
        let [x1, z1, x2, z2] = found?;
        // A tract's value blends into the cells up to its neighbours' centres: one tract further each way.
        let first = |t: usize, tracts: usize, cells: usize| t.saturating_sub(1) * cells / tracts;
        let last =
            |t: usize, tracts: usize, cells: usize| ((t + 2).min(tracts) * cells).div_ceil(tracts).min(cells) - 1;
        Some([first(x1, tx, cx), first(z1, tz, cz), last(x2, tx, cx), last(z2, tz, cz)])
    }

    /// The colour of a value (0..255, between whole values too) and its place along the ramp's legend (0..1).
    fn colour(&self, value: f32) -> (Rgba, f32) {
        let value = value.clamp(0.0, 255.0);
        let i = value.trunc_sat::<usize>().min(254);
        let t = value - i.to_f32_lossy();
        let (a, b) = (self.palette[i], self.palette[i + 1]);
        let colour = [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t), lerp(a[3], b[3], t)];
        let (lo, hi) = self.span;
        let place = if hi > lo { ((value - lo) / (hi - lo)).clamp(0.0, 1.0) } else { 1.0 };
        (colour, place)
    }
}

// ---- Geometry ------------------------------------------------------------------------------------------------------

/// Where a world point, given as fractions of the city's size, is on the map (0..1, x right, y down): the map turns
/// with the camera's quarter turns the way the classic minimap does.
pub(super) fn world_to_map(fx: f32, fz: f32, rot: i32) -> (f32, f32) {
    let (u, v) = (fx - 0.5, fz - 0.5);
    let (mut a, mut b) = if rot & 1 == 0 { (u, v) } else { (v, -u) };
    if rot & 2 != 0 {
        (a, b) = (-a, -b);
    }
    (a + 0.5, b + 0.5)
}

/// The world point (fractions of the city's size) under a map point: the inverse of [`world_to_map`].
pub(super) fn map_to_world(mx: f32, my: f32, rot: i32) -> (f32, f32) {
    let (mut a, mut b) = (mx - 0.5, my - 0.5);
    if rot & 2 != 0 {
        (a, b) = (-a, -b);
    }
    if rot & 1 == 0 { (a + 0.5, b + 0.5) } else { (-b + 0.5, a + 0.5) }
}

/// The point the camera centres on for a click at `(x, y)` of a map `side` pixels wide, as fractions of the city's
/// size: the click turned by the camera's quarter turns and kept inside the city, as the classic minimap's click.
pub(super) fn click_target(x: f32, y: f32, side: f32, rot: i32) -> (f32, f32) {
    let (u, v) = (x / side - 0.5, y / side - 0.5);
    // The offsets from the city's centre along z and x.
    let (mut dz, mut dx) = if rot & 1 != 0 { (u, -v) } else { (v, u) };
    if rot & 2 != 0 {
        (dz, dx) = (-dz, -dx);
    }
    ((dx + 0.5).clamp(0.0, 1.0), (dz + 0.5).clamp(0.0, 1.0))
}

/// The view frame's corners on a map `n` pixels wide: the pixels where the classic minimap puts the ground under the
/// view's corners (world units, `[x, z]`), at their centres.
pub(super) fn frame_corners(ground: &[[f32; 2]; 4], size: (f32, f32), rot: i32, n: usize) -> [(f32, f32); 4] {
    let pixels = i32::try_from(n).unwrap_or(i32::MAX);
    ground.map(|[x, z]| {
        let (px, py) = view_corner(x, z, size.0, size.1, rot, pixels, 0, 0);
        (px + 0.5, py + 0.5)
    })
}

/// Moves a pixel coordinate so a line `w` pixels wide covers whole pixels: odd widths on pixel centres, even widths
/// on pixel edges.
fn snap(p: f32, w: f32) -> f32 {
    if w % 2.0 == 0.0 { (p + 0.5).floor() } else { p.floor() + 0.5 }
}

/// The light over the ground: its direction (world x and z) and how bright flat ground is lit.
#[derive(Clone, Copy, Debug)]
struct Light {
    x: f32,
    z: f32,
    /// `sqrt(1 + tan(elevation)^2)`.
    flat: f32,
}

impl Light {
    /// Light from the map's top left, `elevation` degrees up, for a view turned `rot` quarter turns.
    fn new(rot: i32, elevation: f32) -> Light {
        let (p, q) = (map_to_world(0.0, 0.0, rot), map_to_world(1.0, 1.0, rot));
        let (x, z) = (p.0 - q.0, p.1 - q.1);
        let length = x.hypot(z);
        let el = elevation.to_radians().tan();
        Light { x: x / length, z: z / length, flat: (1.0 + el * el).sqrt() }
    }
}

/// The map's pixel grid: its side, the view's quarter turn and whether lines take their 2x widths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Grid {
    pub n: usize,
    pub rot: i32,
    pub hi_dpi: bool,
}

impl Grid {
    /// Samples a pixel takes along each side: more on small maps.
    fn ss(self) -> usize {
        if self.n >= 300 { 3 } else { 4 }
    }

    fn width(self, w: [f32; 2]) -> f32 {
        w[usize::from(self.hi_dpi)]
    }

    /// The cell position `(u, v)` of sample `(sx, sy)` of pixel `(px, py)`, in a city `cells` wide.
    fn sample_at(self, px: usize, py: usize, sx: usize, sy: usize, cells: (usize, usize)) -> (f32, f32) {
        let (n, ss) = (self.n.to_f32_lossy(), self.ss().to_f32_lossy());
        let mx = (px.to_f32_lossy() + (sx.to_f32_lossy() + 0.5) / ss) / n;
        let my = (py.to_f32_lossy() + (sy.to_f32_lossy() + 0.5) / ss) / n;
        let (fx, fz) = map_to_world(mx, my, self.rot);
        let (cx, cz) = (cells.0.to_f32_lossy(), cells.1.to_f32_lossy());
        ((fx * cx).clamp(0.0, cx - 1e-4), (fz * cz).clamp(0.0, cz - 1e-4))
    }

    /// The map pixel of a world point given in cells.
    fn at(self, x: f32, z: f32, cells: (usize, usize)) -> (f32, f32) {
        let (mx, my) = world_to_map(x / cells.0.to_f32_lossy(), z / cells.1.to_f32_lossy(), self.rot);
        let n = self.n.to_f32_lossy();
        (mx * n, my * n)
    }

    /// The pixels (`[x0, y0, x1, y1]`, end exclusive) over cells `[x1, z1, x2, z2]` (inclusive), `margin` pixels
    /// wider on every side.
    fn pixels_over(self, cells_rect: [usize; 4], cells: (usize, usize), margin: f32) -> [usize; 4] {
        let [x1, z1, x2, z2] = cells_rect.map(usize::to_f32_lossy);
        let corners =
            [(x1, z1), (x2 + 1.0, z1), (x1, z2 + 1.0), (x2 + 1.0, z2 + 1.0)].map(|(x, z)| self.at(x, z, cells));
        let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for (x, y) in corners {
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
        let n = self.n.to_f32_lossy();
        let clamp = |v: f32| v.clamp(0.0, n).trunc_sat::<usize>();
        [
            clamp((lo.0 - margin).floor()),
            clamp((lo.1 - margin).floor()),
            clamp((hi.0 + margin).ceil()),
            clamp((hi.1 + margin).ceil()),
        ]
    }
}

/// Runs `paint` on rows `rows` of `buf` (`width` items a row): in parallel in the live game, one after the other in
/// the deterministic mode, where nothing live-only runs.
fn each_row<T: Send>(buf: &mut [T], width: usize, rows: Range<usize>, paint: impl Fn(usize, &mut [T]) + Sync + Send) {
    let start = rows.start;
    let part = &mut buf[rows.start * width..rows.end * width];
    if framework::clock::deterministic() {
        part.chunks_mut(width).enumerate().for_each(|(i, row)| paint(start + i, row));
    } else {
        part.par_chunks_mut(width).enumerate().for_each(|(i, row)| paint(start + i, row));
    }
}

// ---- Raster pass ---------------------------------------------------------------------------------------------------

/// The ground's colour and light at every sample of a `grid` map, a pixel's samples together, pixels in rows.
fn ground_samples(ground: &Ground, style: &Style, grid: Grid) -> Vec<[f32; 4]> {
    let (n, ss) = (grid.n, grid.ss());
    let light = Light::new(grid.rot, style.light);
    let mut samples = vec![[0.0; 4]; n * n * ss * ss];
    each_row(&mut samples, n * ss * ss, 0..n, |py, row| {
        for px in 0..n {
            for sy in 0..ss {
                for sx in 0..ss {
                    let (u, v) = grid.sample_at(px, py, sx, sy, ground.cells);
                    row[(px * ss + sy) * ss + sx] = ground.sample(u, v, style, light);
                }
            }
        }
    });
    samples
}

/// The colour of zoned ground: `c` (the ground's colour, `light` its light) under the zone of cell `k`, at cell
/// position `(u, v)`. A lot's kind wins over the zone; a lot with a building shows its whole colour, zoned land still
/// empty part of it, and a see-through colour only its alpha of that.
fn zone_colour(c: Rgb, light: f32, cover: &Cover, k: usize, (u, v): (f32, f32), style: &Style) -> Rgb {
    let zone = cover.zones[k];
    if zone <= 0 {
        return c;
    }
    let lot = cover.lot(k);
    let colour = if let Some(kind) = lot.and_then(|l| l.kind) {
        style.kind[kind]
    } else if zone <= 9 {
        let index = zone.cast_unsigned().wrap::<usize>() - 1;
        style.zone[index / 3][index % 3]
    } else {
        style.kind[if zone == ZONE_PLOPPED { KIND_OTHER } else { KIND_TRANSPORT }]
    };
    let built = lot.is_some_and(|l| l.built);
    let see_through = colour[3] < 1.0;
    let mut amount = if built { 1.0 } else { style.empty };
    if see_through {
        amount *= colour[3];
    }
    let out = mix(c, rgb(colour), amount);
    match lot {
        Some(lot) if built && !see_through => {
            // Roofs and parks take half the relief, and a style with seams varies each lot slightly.
            let seams = style.seams != 0.0;
            let roof = 1.0 + (light - 1.0) * 0.5 + if seams { lot.shade * 0.07 } else { 0.0 };
            let mut out = times(out, roof);
            if seams {
                let [x1, z1, x2, z2] = lot.rect.map(i32::to_f32_lossy);
                let edge = (u - x1).min(x2 + 1.0 - u).min(v - z1).min(z2 + 1.0 - v);
                if edge < 0.14 {
                    out = times(out, 1.0 - style.seams);
                }
            }
            out
        }
        _ => out,
    }
}

/// What the raster pass paints from: the ground's samples and what stands on the cells.
struct RasterSource<'a> {
    samples: &'a [[f32; 4]],
    cells: (usize, usize),
    cover: &'a Cover,
    data: Option<&'a DataLayer>,
    style: &'a Style,
    grid: Grid,
}

impl RasterSource<'_> {
    /// The colour of one sample at cell position `(u, v)`.
    fn colour(&self, sample: [f32; 4], (u, v): (f32, f32)) -> Rgb {
        let c = [sample[0], sample[1], sample[2]];
        if sample[3].is_nan() {
            return c;
        }
        let (cx, cz) = self.cells;
        let k = v.trunc_sat::<usize>().min(cz - 1) * cx + u.trunc_sat::<usize>().min(cx - 1);
        let Some(data) = self.data else { return zone_colour(c, sample[3], self.cover, k, (u, v), self.style) };
        let look = &self.style.data;
        let ground = mix(mix(c, grey(c), look.grey), look.tint, look.amount);
        let (colour, place) = data.colour(data.sample(u, v, self.cells));
        mix(ground, rgb(colour), (look.alpha[0] + look.alpha[1] * place) * colour[3])
    }

    /// Paints the pixels of `rect` (`[x0, y0, x1, y1]`, end exclusive): each the average of its samples.
    fn paint(&self, pixels: &mut [[u8; 4]], rect: [usize; 4]) {
        let (n, ss) = (self.grid.n, self.grid.ss());
        let inv = 1.0 / (ss * ss).to_f32_lossy();
        each_row(pixels, n, rect[1]..rect[3], |py, row| {
            for (px, out) in (rect[0]..rect[2]).zip(&mut row[rect[0]..rect[2]]) {
                let mut sum = [0.0f32; 3];
                for sy in 0..ss {
                    for sx in 0..ss {
                        let sample = self.samples[((py * n + px) * ss + sy) * ss + sx];
                        let c = self.colour(sample, self.grid.sample_at(px, py, sx, sy, self.cells));
                        sum = [sum[0] + c[0], sum[1] + c[1], sum[2] + c[2]];
                    }
                }
                *out = [byte(sum[0] * inv), byte(sum[1] * inv), byte(sum[2] * inv), 255];
            }
        });
    }
}

// ---- Vector pass ---------------------------------------------------------------------------------------------------

/// A straight piece of a line, in map pixels: `[x0, y0, x1, y1]`.
type Seg = [f32; 4];

/// The lines of one network class: from a cell's centre to each connected side, or straight across a corner when a
/// piece turns between two neighbouring sides (so diagonal roads come out straight); a short piece when nothing
/// connects. Snapped for lines `w` pixels wide.
fn network_segments(cover: &Cover, class: usize, grid: Grid, w: f32) -> Vec<Seg> {
    let (cx, cz) = cover.cells;
    let point = |(x, z): (f32, f32)| {
        let (px, py) = grid.at(x, z, cover.cells);
        (snap(px, w), snap(py, w))
    };
    let mut segs = Vec::new();
    let mut push = |a: (f32, f32), b: (f32, f32)| {
        let (p, q) = (point(a), point(b));
        segs.push([p.0, p.1, q.0, q.1]);
    };
    for z in 0..cz {
        for x in 0..cx {
            let m = cover.conn[class][z * cx + x];
            if m & 16 == 0 {
                continue;
            }
            let (fx, fz) = (x.to_f32_lossy(), z.to_f32_lossy());
            let mid = |s: usize| match s {
                0 => (fx, fz + 0.5),
                1 => (fx + 0.5, fz),
                2 => (fx + 1.0, fz + 0.5),
                _ => (fx + 0.5, fz + 1.0),
            };
            let sides: Vec<usize> = (0..4).filter(|s| m & (1 << s) != 0).collect();
            match sides[..] {
                [a, b] if b - a == 1 || b - a == 3 => push(mid(a), mid(b)),
                [] => push((fx + 0.3, fz + 0.5), (fx + 0.7, fz + 0.5)),
                _ => {
                    for s in sides {
                        push((fx + 0.5, fz + 0.5), mid(s));
                    }
                }
            }
        }
    }
    segs
}

/// Marching squares over the vertex grid: the pieces where `field` crosses `level`, in map pixels.
fn iso_segments(field: &[f32], level: f32, cells: (usize, usize), grid: Grid, out: &mut Vec<Seg>) {
    let (cx, cz) = cells;
    let vw = cx + 1;
    for z in 0..cz {
        for x in 0..cx {
            let k = z * vw + x;
            let v = [field[k], field[k + 1], field[k + vw + 1], field[k + vw]];
            let above = v.map(|h| h > level);
            if above.iter().all(|a| *a) || !above.iter().any(|a| *a) {
                continue;
            }
            let (fx, fz) = (x.to_f32_lossy(), z.to_f32_lossy());
            let corner = [(fx, fz), (fx + 1.0, fz), (fx + 1.0, fz + 1.0), (fx, fz + 1.0)];
            let cuts: Vec<(f32, f32)> = (0..4)
                .filter(|&i| above[i] != above[(i + 1) & 3])
                .map(|i| {
                    let j = (i + 1) & 3;
                    let t = (level - v[i]) / (v[j] - v[i]);
                    grid.at(lerp(corner[i].0, corner[j].0, t), lerp(corner[i].1, corner[j].1, t), cells)
                })
                .collect();
            for [a, b] in cuts.as_chunks::<2>().0 {
                out.push([a.0, a.1, b.0, b.1]);
            }
        }
    }
}

/// Lays `colour` over a pixel at `amount` (0..1).
fn blend(pixel: &mut [u8; 4], colour: Rgb, amount: f32) {
    for (p, c) in pixel.iter_mut().zip(colour) {
        *p = byte(lerp(f32::from(*p), c, amount));
    }
}

/// Strokes `segs` (round caps and joins, `w` pixels wide) in `colour` at `alpha` over the pixels of `clip`
/// (`[x0, y0, x1, y1]`, end exclusive). A pixel takes the coverage of the piece that covers it most, so the pieces
/// of one line do not darken where they meet.
fn stroke(pixels: &mut [[u8; 4]], n: usize, segs: &[Seg], w: f32, colour: Rgba, alpha: f32, clip: [usize; 4]) {
    let [cx0, cy0, cx1, cy1] = clip;
    if cx1 <= cx0 || cy1 <= cy0 || colour[3] * alpha <= 0.0 {
        return;
    }
    let cw = cx1 - cx0;
    let mut coverage = vec![0.0f32; cw * (cy1 - cy0)];
    let radius = w / 2.0;
    let reach = radius + 1.0;
    let to_pixel = |v: f32, lo: usize, hi: usize| v.max(lo.to_f32_lossy()).trunc_sat::<usize>().clamp(lo, hi);
    for &[x0, y0, x1, y1] in segs {
        let (bx0, bx1) = (x0.min(x1) - reach, x0.max(x1) + reach);
        let (by0, by1) = (y0.min(y1) - reach, y0.max(y1) + reach);
        if bx1 < cx0.to_f32_lossy()
            || by1 < cy0.to_f32_lossy()
            || bx0 >= cx1.to_f32_lossy()
            || by0 >= cy1.to_f32_lossy()
        {
            continue;
        }
        let (dx, dy) = (x1 - x0, y1 - y0);
        let length2 = dx * dx + dy * dy;
        for py in to_pixel(by0.floor(), cy0, cy1)..to_pixel(by1.ceil() + 1.0, cy0, cy1) {
            for px in to_pixel(bx0.floor(), cx0, cx1)..to_pixel(bx1.ceil() + 1.0, cx0, cx1) {
                let (qx, qy) = (px.to_f32_lossy() + 0.5 - x0, py.to_f32_lossy() + 0.5 - y0);
                let t = if length2 > 0.0 { ((qx * dx + qy * dy) / length2).clamp(0.0, 1.0) } else { 0.0 };
                let distance = (qx - t * dx).hypot(qy - t * dy);
                let cell = &mut coverage[(py - cy0) * cw + (px - cx0)];
                *cell = cell.max((radius + 0.5 - distance).clamp(0.0, 1.0));
            }
        }
    }
    let strength = colour[3] * alpha;
    for py in cy0..cy1 {
        for px in cx0..cx1 {
            let cover = coverage[(py - cy0) * cw + (px - cx0)];
            if cover > 0.0 {
                blend(&mut pixels[py * n + px], rgb(colour), cover * strength);
            }
        }
    }
}

/// Draws the camera's view frame: its fill, then a halo and the outline, with mitred corners. Returns the pixels
/// it may have touched (`[x0, y0, x1, y1]`, end exclusive).
fn draw_frame(pixels: &mut [[u8; 4]], n: usize, corners: [(f32, f32); 4], look: &FrameLook, grid: Grid) -> [usize; 4] {
    let width = grid.width(look.width);
    let halo = grid.width(look.halo_width);
    let points = corners.map(|(x, y)| (snap(x, width), snap(y, width)));
    // How far past the outline the widest stroke reaches, with a pixel of anti-aliasing.
    let reach = width.max(halo) / 2.0 + 1.0;
    let nf = n.to_f32_lossy();
    let bounds = |quad: &[(f32, f32); 4], margin: f32| {
        let lo = |v: f32| (v - margin).floor().clamp(0.0, nf).trunc_sat::<usize>();
        let hi = |v: f32| (v + margin).ceil().clamp(0.0, nf).trunc_sat::<usize>();
        [
            lo(quad.iter().map(|q| q.0).fold(f32::MAX, f32::min)),
            lo(quad.iter().map(|q| q.1).fold(f32::MAX, f32::min)),
            hi(quad.iter().map(|q| q.0).fold(f32::MIN, f32::max)),
            hi(quad.iter().map(|q| q.1).fold(f32::MIN, f32::max)),
        ]
    };
    let Some(edges) = convex_edges(&points) else {
        // Not a convex outline (the view looks past the city's edge): the outline alone, with round corners.
        let area = bounds(&points, reach + 1.0);
        let segs: Vec<Seg> =
            (0..4).map(|i| [points[i].0, points[i].1, points[(i + 1) & 3].0, points[(i + 1) & 3].1]).collect();
        stroke(pixels, n, &segs, halo, look.halo, 1.0, area);
        stroke(pixels, n, &segs, width, look.line, 1.0, area);
        return area;
    };
    // The mitred corners' tips: where each two neighbouring edges, moved out by `reach`, meet.
    let tips: [(f32, f32); 4] = std::array::from_fn(|i| {
        let (a, b) = (edges[(i + 3) & 3], edges[i]);
        let (da, db) = (a.2 + reach, b.2 + reach);
        let det = a.0 * b.1 - a.1 * b.0;
        if det.abs() < 1e-6 {
            (points[i].0 + a.0 * reach, points[i].1 + a.1 * reach)
        } else {
            ((da * b.1 - a.1 * db) / det, (a.0 * db - da * b.0) / det)
        }
    });
    let area = bounds(&tips, 1.0);
    let inside = |sd: f32| (0.5 - sd).clamp(0.0, 1.0);
    for py in area[1]..area[3] {
        for px in area[0]..area[2] {
            let (x, y) = (px.to_f32_lossy() + 0.5, py.to_f32_lossy() + 0.5);
            // How far outside the outline the pixel is (negative inside); the largest of the edges' distances
            // gives mitred corners.
            let sd = edges.iter().map(|e| e.0 * x + e.1 * y - e.2).fold(f32::MIN, f32::max);
            let pixel = &mut pixels[py * n + px];
            for (colour, amount) in [
                (look.fill, inside(sd)),
                (look.halo, inside(sd - halo / 2.0) - inside(sd + halo / 2.0)),
                (look.line, inside(sd - width / 2.0) - inside(sd + width / 2.0)),
            ] {
                if amount > 0.0 {
                    blend(pixel, rgb(colour), amount * colour[3]);
                }
            }
        }
    }
    area
}

/// The outward edges `(nx, ny, d)` (`nx * x + ny * y = d` on the edge) of a convex quadrilateral; none when it is not
/// convex or has no area.
fn convex_edges(p: &[(f32, f32); 4]) -> Option<[(f32, f32, f32); 4]> {
    let turn = |i: usize| {
        let (a, b, c) = (p[i], p[(i + 1) & 3], p[(i + 2) & 3]);
        (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0)
    };
    let turns = [turn(0), turn(1), turn(2), turn(3)];
    let area = (0..4).map(|i| p[i].0 * p[(i + 1) & 3].1 - p[(i + 1) & 3].0 * p[i].1).sum::<f32>() / 2.0;
    if area.abs() < 1.0 || !(turns.iter().all(|t| *t >= 0.0) || turns.iter().all(|t| *t <= 0.0)) {
        return None;
    }
    let centre = (p.iter().map(|q| q.0).sum::<f32>() / 4.0, p.iter().map(|q| q.1).sum::<f32>() / 4.0);
    Some(std::array::from_fn(|i| {
        let (a, b) = (p[i], p[(i + 1) & 3]);
        let length = (b.0 - a.0).hypot(b.1 - a.1).max(f32::EPSILON);
        let (mut nx, mut ny) = ((b.1 - a.1) / length, -(b.0 - a.0) / length);
        if nx * (centre.0 - a.0) + ny * (centre.1 - a.1) > 0.0 {
            (nx, ny) = (-nx, -ny);
        }
        (nx, ny, nx * a.0 + ny * a.1)
    }))
}

// ---- The picture ---------------------------------------------------------------------------------------------------

/// How long the last passes took, for the cost report.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct PassTimes {
    pub ground: Duration,
    pub raster: Duration,
    pub lines: Duration,
    pub frame: Duration,
}

/// The map's picture and what it was drawn from. Every pass keeps its result: the setters say what changed and
/// [`Picture::render`] repaints only that.
#[derive(Default)]
pub(super) struct Picture {
    grid: Grid,
    style: Style,
    ground: Option<Ground>,
    cover: Cover,
    data: Option<DataLayer>,
    view: Option<ViewOnGround>,
    /// The ground's colour and light at every sample (empty: to work out again).
    samples: Vec<[f32; 4]>,
    /// The shoreline and the contours (minor, major), worked out with the samples.
    shore: Vec<Seg>,
    contours: (Vec<Seg>, Vec<Seg>),
    /// The network lines of every class (none: to work out again).
    networks: Option<[Vec<Seg>; 5]>,
    /// The raster pass, the raster with the lines, and that with the view frame: a row of `n` pixels each.
    raster: Vec<[u8; 4]>,
    base: Vec<[u8; 4]>,
    out: Vec<[u8; 4]>,
    /// Pixels to paint again (`[x0, y0, x1, y1]`, end exclusive), whether the frame must be drawn again, and the
    /// pixels the drawn frame covers.
    dirty: Option<[usize; 4]>,
    frame_dirty: bool,
    frame_area: Option<[usize; 4]>,
    pub times: PassTimes,
}

/// The ground under the camera view's corners (world units, `[x, z]`) and the city's size.
pub(super) type ViewOnGround = ([[f32; 2]; 4], (f32, f32));

/// The smallest rectangle holding both.
fn join(a: Option<[usize; 4]>, b: [usize; 4]) -> [usize; 4] {
    a.map_or(b, |a| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

impl Picture {
    /// The map's pixels, a row of `n` each: empty until the first render.
    pub(super) fn pixels(&self) -> &[[u8; 4]] {
        &self.out
    }

    pub(super) fn grid(&self) -> Grid {
        self.grid
    }

    pub(super) fn ground(&self) -> Option<&Ground> {
        self.ground.as_ref()
    }

    fn full(&self) -> [usize; 4] {
        [0, 0, self.grid.n, self.grid.n]
    }

    /// Everything is painted again: the samples and lines too.
    fn restart(&mut self) {
        self.samples.clear();
        self.networks = None;
    }

    pub(super) fn set_grid(&mut self, grid: Grid) {
        if grid != self.grid {
            self.grid = grid;
            self.restart();
        }
    }

    pub(super) fn set_style(&mut self, style: Style) {
        if style != self.style {
            self.style = style;
            self.restart();
        }
    }

    pub(super) fn set_ground(&mut self, ground: Ground) {
        if self.ground.as_ref() != Some(&ground) {
            if self.ground.as_ref().is_none_or(|g| g.cells != ground.cells) {
                self.networks = None;
            }
            self.ground = Some(ground);
            self.samples.clear();
        }
    }

    pub(super) fn set_cover(&mut self, cover: Cover) {
        let Some(changed) = cover.changed(&self.cover) else { return };
        let cells = cover.cells;
        self.cover = cover;
        self.networks = None;
        // The widest line reaches this far past the cells it stands on.
        let margin = self.style.lines.iter().map(|l| self.grid.width(l.width) + 2.0).fold(2.0, f32::max);
        let rect = self.grid.pixels_over(changed, cells, margin);
        self.dirty = Some(join(self.dirty, rect));
    }

    /// A data view on, off or read again: new values repaint the tracts that changed, anything else the whole map.
    pub(super) fn set_data(&mut self, data: Option<DataLayer>) {
        if data == self.data {
            return;
        }
        let rect = match (&data, &self.data, &self.ground) {
            (Some(new), Some(old), Some(ground)) => {
                new.changed(old, ground.cells).map(|cells| self.grid.pixels_over(cells, ground.cells, 2.0))
            }
            _ => Some(self.full()),
        };
        self.data = data;
        if let Some(rect) = rect {
            self.dirty = Some(join(self.dirty, rect));
        }
    }

    pub(super) fn set_view(&mut self, view: Option<ViewOnGround>) {
        if view != self.view {
            self.view = view;
            self.frame_dirty = true;
        }
    }

    /// Repaints what changed since the last render; the map pixels it changed (`[x0, y0, x1, y1]`, end exclusive).
    #[cfg(test)]
    pub(super) fn render(&mut self) -> Option<[usize; 4]> {
        self.render_within(usize::MAX)
    }

    /// As [`Picture::render`], with at most about `budget` changed pixels painted again: a band of the rows to
    /// paint, the rest left for the next renders. Ground samples worked out again count as nothing.
    pub(super) fn render_within(&mut self, budget: usize) -> Option<[usize; 4]> {
        let n = self.grid.n;
        let ground = self.ground.as_ref()?;
        if n == 0 || self.cover.cells != ground.cells {
            return None;
        }
        if self.samples.is_empty() {
            let started = Instant::now();
            self.samples = ground_samples(ground, &self.style, self.grid);
            self.shore.clear();
            if self.style.shore.is_some() {
                iso_segments(&ground.water, WATER_DEPTH, ground.cells, self.grid, &mut self.shore);
            }
            self.contours = (Vec::new(), Vec::new());
            if let Some(c) = &self.style.contours {
                let mut h = c.every;
                while h < ground.top {
                    let target = if h % c.major == 0.0 { &mut self.contours.1 } else { &mut self.contours.0 };
                    iso_segments(&ground.altitude, ground.sea + h, ground.cells, self.grid, target);
                    h += c.every;
                }
            }
            self.times.ground = started.elapsed();
            for buf in [&mut self.raster, &mut self.base, &mut self.out] {
                *buf = vec![[0, 0, 0, 255]; n * n];
            }
            self.dirty = Some(self.full());
        }
        let mut changed = None;
        if let Some(rect) = self.dirty.take() {
            let rows = (budget / (rect[2] - rect[0]).max(1)).max(1);
            let end = rect[3].min(rect[1].saturating_add(rows));
            if end < rect[3] {
                self.dirty = Some([rect[0], end, rect[2], rect[3]]);
            }
            let band = [rect[0], rect[1], rect[2], end];
            self.repaint(band);
            changed = Some(band);
            self.frame_dirty = true;
        }
        if self.frame_dirty {
            self.frame_dirty = false;
            let started = Instant::now();
            if let Some(old) = self.frame_area.take() {
                self.copy_base(old);
                changed = Some(join(changed, old));
            }
            if let Some((corners, size)) = self.view {
                let points = frame_corners(&corners, size, self.grid.rot, n);
                let area = draw_frame(&mut self.out, n, points, &self.style.frame, self.grid);
                self.frame_area = Some(area);
                changed = Some(join(changed, area));
            }
            self.times.frame = started.elapsed();
        }
        changed
    }

    /// The raster and the lines over the pixels of `rect`.
    fn repaint(&mut self, rect: [usize; 4]) {
        let Some(ground) = self.ground.as_ref() else { return };
        let started = Instant::now();
        let source = RasterSource {
            samples: &self.samples,
            cells: ground.cells,
            cover: &self.cover,
            data: self.data.as_ref(),
            style: &self.style,
            grid: self.grid,
        };
        source.paint(&mut self.raster, rect);
        self.times.raster = started.elapsed();
        let started = Instant::now();
        let n = self.grid.n;
        for y in rect[1]..rect[3] {
            self.base[y * n + rect[0]..y * n + rect[2]].copy_from_slice(&self.raster[y * n + rect[0]..y * n + rect[2]]);
        }
        let (style, grid) = (&self.style, self.grid);
        if let Some(c) = style.contours.as_ref().filter(|_| self.data.is_none()) {
            stroke(&mut self.base, n, &self.contours.0, grid.width(c.width), c.color, 1.0, rect);
            stroke(&mut self.base, n, &self.contours.1, grid.width(c.width), c.major_color, 1.0, rect);
        }
        if let Some(s) = &style.shore {
            stroke(&mut self.base, n, &self.shore, grid.width(s.width), s.color, 1.0, rect);
        }
        let cover = &self.cover;
        let networks = self.networks.get_or_insert_with(|| {
            std::array::from_fn(|c| network_segments(cover, c, grid, grid.width(style.lines[c].width)))
        });
        let alpha = if self.data.is_some() { style.data.lines } else { 1.0 };
        for (segs, look) in networks.iter().zip(&style.lines) {
            let w = grid.width(look.width);
            if let Some(casing) = look.casing {
                stroke(&mut self.base, n, segs, w + 2.0, casing, alpha, rect);
            }
            stroke(&mut self.base, n, segs, w, look.color, alpha, rect);
        }
        self.copy_base(rect);
        self.times.lines = started.elapsed();
    }

    /// The raster with its lines, without the frame, over the pixels of `rect`.
    fn copy_base(&mut self, rect: [usize; 4]) {
        let n = self.grid.n;
        for y in rect[1]..rect[3] {
            self.out[y * n + rect[0]..y * n + rect[2]].copy_from_slice(&self.base[y * n + rect[0]..y * n + rect[2]]);
        }
    }
}

#[cfg(test)]
mod tests;
