//! Turns one `[Font Styles]` value from FontStyle.ini into a font.
//! The value is `<face list>, <size>, <style parameters separated by |>, <id>`: split on ',' into at most 4 fields, then the style parameters split on '|' into at most 12. Each parameter is `name` or `name=value`, both lowercased. The recognised names, in order, are: bold (style 1), italic (2), under / underline (4), strike / strikethrough (8), shadow (0x10), aa (none 1, color 2, bg / background 3), color and bgcolor (`r,g,b`, each parsed with atoi, missing ones 0, converted to native colour), gamma, sharpness, xscale, yscale, xadvancescale (parsed as a float, only for a non-empty value), and linespacing / charspacing (atoi). The font is then acquired from the font service with faces, size 0, the style and `true`, and when the WCM service exists its setters are applied as described in [`create_font_style_from_specification`].

use framework::cast::*;
use std::rc::Rc;

use av_win::controls::grid::script::{ato_uint32_hex_a, convert_to_uint_ptr_a, parse_delimited_text};
use graphic::font::{Font, FontInterface};

/// `SetFontColor`'s background when the style gives no colour (0x08000000).
pub const DEFAULT_BACKGROUND: u32 = graphic::font::DEFAULT_COLOR;

/// What the parameters of one specification ask for.
#[derive(Clone, Debug, PartialEq)]
pub struct FontStyleSpec {
    pub faces: String,
    pub size: u32,
    /// `FontAcquire` style bits (bold 1, italic 2, underline 4, strike 8, shadow 0x10).
    pub style: u32,
    /// `SetAntialiasing` mode, 0 when `aa` was not given.
    pub antialiasing: u32,
    /// (r, g, b) of `color` and `bgcolor`; `colored` when either was given.
    pub color: (i32, i32, i32),
    pub bg_color: (i32, i32, i32),
    pub has_color: bool,
    pub has_bg_color: bool,
    pub gamma: f32,
    pub sharpness: f32,
    pub x_scale: f32,
    pub y_scale: f32,
    pub line_spacing: i32,
    pub char_spacing: i32,
    pub x_advance_scale: f32,
    /// The fourth field, `AtoUint32HexA`.
    pub id: u32,
}

/// C `atoi` on the bytes: blanks, a sign, decimal digits; 0 without digits.
fn atoi(s: &[u8]) -> i32 {
    let mut i = 0;
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    let mut v: i64 = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        v = v.wrapping_mul(10).wrapping_add(i64::from(s[i] - b'0'));
        i += 1;
    }
    (if neg { -v } else { v }).trunc::<i32>()
}

fn atof(s: &[u8]) -> f32 {
    framework::xglobal::parse_float_english(s).to_f32_lossy()
}

/// The parsing half of `CreateFontStyleFromSpecification` (everything before
/// `FontAcquire`), as a value.
pub fn parse_font_style_spec(spec: &str) -> FontStyleSpec {
    let mut fields = parse_delimited_text(spec.as_bytes(), b',', 4);
    fields.resize(4, Vec::new());
    let mut out = FontStyleSpec {
        faces: String::from_utf8_lossy(&fields[0]).into_owned(),
        size: convert_to_uint_ptr_a(&fields[1]).trunc::<u32>(),
        style: 0,
        antialiasing: 0,
        color: (0, 0, 0),
        bg_color: (0, 0, 0),
        has_color: false,
        has_bg_color: false,
        gamma: 0.0,
        sharpness: 0.0,
        x_scale: 1.0,
        y_scale: 1.0,
        line_spacing: 0,
        char_spacing: 0,
        x_advance_scale: 1.0,
        id: 0,
    };
    for param in parse_delimited_text(&fields[2], b'|', 12) {
        // When the parameter contains `=` after its first character, the text before it is the name and the text after it is the value.
        let (mut name, mut value) = match param.iter().position(|&c| c == b'=') {
            Some(pos) if pos > 0 => (param[..pos].to_vec(), param[pos + 1..].to_vec()),
            _ => (param.clone(), Vec::new()),
        };
        name.make_ascii_lowercase();
        value.make_ascii_lowercase();
        match name.as_slice() {
            b"bold" => out.style |= 1,
            b"italic" => out.style |= 2,
            b"under" | b"underline" => out.style |= 4,
            b"strike" | b"strikethrough" => out.style |= 8,
            b"shadow" => out.style |= 0x10,
            b"aa" => match value.as_slice() {
                b"none" => out.antialiasing = 1,
                b"color" => out.antialiasing = 2,
                b"bg" | b"background" => out.antialiasing = 3,
                _ => {}
            },
            b"color" | b"bgcolor" => {
                let mut rgb = parse_delimited_text(&value, b',', 3);
                rgb.resize(3, Vec::new());
                let c = (atoi(&rgb[0]), atoi(&rgb[1]), atoi(&rgb[2]));
                if name == b"color" {
                    out.color = c;
                    out.has_color = true;
                } else {
                    out.bg_color = c;
                    out.has_bg_color = true;
                }
            }
            b"gamma" if !value.is_empty() => out.gamma = atof(&value),
            b"sharpness" if !value.is_empty() => out.sharpness = atof(&value),
            b"xscale" if !value.is_empty() => out.x_scale = atof(&value),
            b"yscale" if !value.is_empty() => out.y_scale = atof(&value),
            b"linespacing" if !value.is_empty() => out.line_spacing = atoi(&value),
            b"charspacing" if !value.is_empty() => out.char_spacing = atoi(&value),
            b"xadvancescale" if !value.is_empty() => out.x_advance_scale = atof(&value),
            _ => {}
        }
    }
    out.id = ato_uint32_hex_a(&fields[3]);
    out
}

/// Converts an RGB colour to the native value of the graphic system (`GraphicSystemImpl`).
/// Returns 0 without a graphic system. Unlike the original game, this does not dereference a
/// missing one.
pub fn native_rgb(r: i32, g: i32, b: i32) -> u32 {
    use graphic::simgl::graphic_system::GraphicSystemImpl;
    graphic::services::get::<Rc<GraphicSystemImpl>>(graphic::ids::SERVICE_GZGRAPHICSYSTEM)
        .map_or(0, |gs| gs.convert_rgb_value_to_native(r.trunc::<u8>(), g.trunc::<u8>(), b.trunc::<u8>()))
}

/// Returns the font (`None` when there is no font service or no face is found) and the id.
/// When the WCM service is available, the font is configured with: `SetAntialiasing` when `aa` was given; `SetFontColor` with (native black, 0x08000000) when no colours were given, otherwise (color, bgcolor), each 0 when not given; `SetAntialiasingGammaCorrection` and `SetAntialiasingSharpness` when not 0; `SetScaling` when either scale is not 1; `SetSpacingAdjustment(charspacing, linespacing)` when either is not 0; and `SetAdvanceScaling(xadvancescale, 1)` when it is not 1.
pub fn create_font_style_from_specification(spec: &str) -> (Option<Rc<Font>>, u32) {
    let Some(fo) = graphic::services::font_system() else { return (None, 0) };
    create_font_style_with(
        spec,
        |s| fo.font_acquire_by_name(&s.faces, 0, s.size, s.style, true),
        || av_win::services::wcm().is_some(),
        native_rgb,
    )
}

/// Split out from the lookup so tests can drive the setters on a fake font. `acquire` gets the font from the font service via `FontAcquire(faces, 0, size, style, true)`, `wcm` reports whether the WCM service exists, and `rgb` converts RGB values to native colour.
pub fn create_font_style_with<F: FontInterface + ?Sized>(
    spec: &str,
    acquire: impl FnOnce(&FontStyleSpec) -> Option<Rc<F>>,
    wcm: impl FnOnce() -> bool,
    rgb: impl Fn(i32, i32, i32) -> u32,
) -> (Option<Rc<F>>, u32) {
    let s = parse_font_style_spec(spec);
    let Some(font) = acquire(&s) else { return (None, s.id) };
    if wcm() {
        if s.antialiasing != 0 {
            font.set_antialiasing(s.antialiasing);
        }
        if s.has_color || s.has_bg_color {
            let fg = if s.has_color { rgb(s.color.0, s.color.1, s.color.2) } else { 0 };
            let bg = if s.has_bg_color { rgb(s.bg_color.0, s.bg_color.1, s.bg_color.2) } else { 0 };
            font.set_font_color(fg, bg);
        } else {
            font.set_font_color(rgb(0, 0, 0), DEFAULT_BACKGROUND);
        }
        if s.gamma != 0.0 {
            font.set_antialiasing_gamma_correction(s.gamma);
        }
        if s.sharpness != 0.0 {
            font.set_antialiasing_sharpness(s.sharpness);
        }
        if s.x_scale != 1.0 || s.y_scale != 1.0 {
            font.set_scaling(s.x_scale, s.y_scale);
        }
        if s.line_spacing != 0 || s.char_spacing != 0 {
            font.set_spacing_adjustment(s.char_spacing, s.line_spacing);
        }
        if s.x_advance_scale != 1.0 {
            font.set_advance_scaling(s.x_advance_scale, 1.0);
        }
    }
    (Some(font), s.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines of the game's FontStyle.ini ({0, 0x4a87bfe8, 0x2a87bffc} in
    /// `SimCity_1.dat`) and of its header's examples.
    #[test]
    fn parses_the_game_specifications() {
        let s =
            parse_font_style_spec(r#""StocletITC TT",    "16",  "bold|aa=bg|linespacing=2|xscale=1.25",  0xaa809919"#);
        assert_eq!(s.faces, "StocletITC TT");
        assert_eq!((s.size, s.style, s.antialiasing, s.line_spacing, s.id), (16, 1, 3, 2, 0xaa809919));
        assert_eq!((s.x_scale, s.y_scale, s.x_advance_scale), (1.25, 1.0, 1.0));
        let s = parse_font_style_spec(
            r#""Arta, Arial", "14", "Bold | Italic | LineSpacing=2 | aa=bg | underline", 0xeadd276d"#,
        );
        assert_eq!(s.faces, "Arta, Arial");
        assert_eq!((s.size, s.style, s.antialiasing, s.line_spacing, s.id), (14, 1 | 2 | 4, 3, 2, 0xeadd276d));
        let s = parse_font_style_spec(r#""Arial MT, Arial",  "13",   "",    0xe9c86b63"#);
        assert_eq!((s.faces.as_str(), s.size, s.style, s.id), ("Arial MT, Arial", 13, 0, 0xe9c86b63));
        let s = parse_font_style_spec(
            r#""Arta", "11", "aa=bg|xscale=0.95|xadvancescale=1|color=234,12|charspacing=-1", 0x4a809912"#,
        );
        assert_eq!((s.x_scale, s.x_advance_scale, s.char_spacing), (0.95, 1.0, -1));
        assert_eq!((s.has_color, s.color, s.has_bg_color), (true, (234, 12, 0), false));
    }
}
