//! The picture around the HUD: the city's stand-in backdrop (day or night), flat stand-ins in the holes the game
//! draws into, premultiplied compositing and PNG encoding.

use avenue_ui::{Rect, Region, UiLayer};

/// The colour of the minimap's stand-in, by day and by night.
const MINIMAP: [[u8; 3]; 2] = [[44, 74, 48], [22, 36, 30]];
/// The colour of an advisor face's stand-in, by day and by night.
const FACE: [[u8; 3]; 2] = [[138, 135, 128], [86, 84, 92]];

/// A plain stand-in for the city: a soft green-to-brown ground with a faint 64 px grid, so see-through parts of the
/// HUD show; at night a dark blue ground with dim lights on the grid. RGBA, opaque, `width * height * 4` bytes.
#[must_use]
pub fn backdrop(width: u32, height: u32, night: bool) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        let t = y as f32 / height.max(1) as f32;
        let base = if night {
            [18.0 + 8.0 * t, 24.0 + 6.0 * t, 44.0 - 8.0 * t]
        } else {
            [72.0 + 40.0 * t, 104.0 - 10.0 * t, 70.0 - 6.0 * t]
        };
        for x in 0..width {
            let on_line = x % 64 == 0 || y % 64 == 0;
            let pixel = if night && on_line && (x / 64 + y / 64) % 3 == 0 {
                // Street lights along the grid.
                [96.0, 84.0, 52.0]
            } else {
                let line = if on_line { 14.0 } else { 0.0 };
                base.map(|c| c + line)
            };
            rgba.extend(pixel.map(|c| c.clamp(0.0, 255.0) as u8));
            rgba.push(255);
        }
    }
    rgba
}

/// Fills the places the game draws into (the minimap, the advisors' faces) with flat colours, so a shot shows where
/// they are. `regions` are in logical pixels; `scale` turns them into the frame's physical pixels.
pub fn stand_ins(rgba: &mut [u8], width: u32, regions: &[Region], scale: f32, night: bool) {
    let time = usize::from(night);
    for region in regions {
        let colour = if region.name == "minimap" {
            MINIMAP[time]
        } else if region.name.starts_with("advisor-face:") {
            FACE[time]
        } else {
            continue;
        };
        fill(rgba, width, scaled(region.rect, scale), colour);
    }
}

/// Paints a rectangle of the opaque picture `rgba` (`width` pixels a row) with one colour, cut at the picture's edges.
fn fill(rgba: &mut [u8], width: u32, [x0, y0, w, h]: [u32; 4], colour: [u8; 3]) {
    let height = u32::try_from(rgba.len() / 4).unwrap_or(u32::MAX) / width.max(1);
    for y in y0..y0.saturating_add(h).min(height) {
        for x in x0..x0.saturating_add(w).min(width) {
            let at = (y as usize * width as usize + x as usize) * 4;
            rgba[at..at + 3].copy_from_slice(&colour);
        }
    }
}

/// Lays the premultiplied HUD over the opaque picture of the same size.
pub fn over(under: &mut [u8], top: &UiLayer) {
    for (to, from) in under.chunks_exact_mut(4).zip(top.pixels.chunks_exact(4)) {
        let keep = 255 - u32::from(from[3]);
        for c in 0..3 {
            to[c] = (u32::from(from[c]) + u32::from(to[c]) * keep / 255).min(255) as u8;
        }
    }
}

/// The whole frame: the backdrop, the stand-ins, then the HUD. RGBA, opaque, the HUD layer's size.
#[must_use]
pub fn composite(hud: &UiLayer, regions: &[Region], scale: f32, night: bool) -> Vec<u8> {
    let mut rgba = backdrop(hud.width, hud.height, night);
    stand_ins(&mut rgba, hud.width, regions, scale, night);
    over(&mut rgba, hud);
    rgba
}

/// Encodes an opaque RGBA frame as PNG; `fast` trades size for speed (the live server), else the default
/// compression (batch files).
///
/// # Errors
/// When the buffer does not hold `width * height` pixels.
pub fn encode_png(width: u32, height: u32, rgba: &[u8], fast: bool) -> Result<Vec<u8>, String> {
    if rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 {
        return Err(format!("png: {} bytes do not make {width}x{height} RGBA pixels", rgba.len()));
    }
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(if fast { png::Compression::Fast } else { png::Compression::Default });
    encoder.write_header().and_then(|mut writer| writer.write_image_data(rgba)).map_err(|e| format!("png: {e}"))?;
    Ok(bytes)
}

/// A logical rectangle in physical pixels: `x, y, width, height`.
fn scaled(rect: Rect, scale: f32) -> [u32; 4] {
    let at = |v: f32| (v * scale).round().max(0.0) as u32;
    [at(rect.x), at(rect.y), at(rect.width), at(rect.height)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luma(rgba: &[u8]) -> f64 {
        let sum: f64 = rgba
            .chunks_exact(4)
            .map(|p| 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]))
            .sum();
        sum / (rgba.len() / 4) as f64
    }

    /// A HUD layer of `width` x `height` with one opaque white square at the top left and nothing elsewhere.
    fn hud(width: u32, height: u32) -> UiLayer {
        let mut pixels = vec![0; (width * height * 4) as usize];
        for y in 0..4 {
            for x in 0..4 {
                let at = ((y * width + x) * 4) as usize;
                pixels[at..at + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        UiLayer { width, height, pixels, damage: None }
    }

    /// The frame is the HUD's size, every pixel opaque, the HUD's opaque pixels on top and the backdrop where the
    /// HUD is see-through.
    #[test]
    fn composite_is_opaque_and_sized() {
        let frame = composite(&hud(40, 30), &[], 1.0, false);
        assert_eq!(frame.len(), 40 * 30 * 4);
        assert!(frame.chunks_exact(4).all(|p| p[3] == 255));
        assert_eq!(&frame[..4], &[255, 255, 255, 255], "the HUD's square");
        let ground = &backdrop(40, 30, false)[(10 * 40 + 10) * 4..(10 * 40 + 10) * 4 + 4];
        assert_eq!(&frame[(10 * 40 + 10) * 4..(10 * 40 + 10) * 4 + 4], ground, "the backdrop shows through");
    }

    /// The night backdrop is darker than the day one, so the HUD's legibility over a dark city can be checked.
    #[test]
    fn night_backdrop_is_darker() {
        let day = backdrop(64, 48, false);
        let night = backdrop(64, 48, true);
        assert_eq!((day.len(), night.len()), (64 * 48 * 4, 64 * 48 * 4));
        assert!(luma(&night) + 30.0 < luma(&day), "night {} day {}", luma(&night), luma(&day));
    }

    /// The PNG reads back at the same size with the same pixels, fast or not.
    #[test]
    fn png_round_trips() {
        let frame = composite(&hud(20, 10), &[], 1.0, true);
        for fast in [true, false] {
            let png = encode_png(20, 10, &frame, fast).expect("it encodes");
            let decoder = png::Decoder::new(std::io::Cursor::new(png));
            let mut reader = decoder.read_info().expect("it decodes");
            let mut back = vec![0; reader.output_buffer_size()];
            let info = reader.next_frame(&mut back).expect("one frame");
            assert_eq!((info.width, info.height), (20, 10));
            assert_eq!(&back[..info.buffer_size()], &frame[..]);
        }
        assert!(encode_png(20, 10, &frame[..8], false).is_err(), "a short buffer is refused");
    }

    /// The minimap's and the faces' places are filled at the frame's scale; other regions are left alone.
    #[test]
    fn stand_ins_fill_view_regions() {
        let regions = [
            Region { name: "minimap".into(), rect: Rect { x: 2.0, y: 2.0, width: 3.0, height: 3.0 } },
            Region { name: "advisor-face:finance".into(), rect: Rect { x: 10.0, y: 0.0, width: 2.0, height: 2.0 } },
            Region { name: "blur".into(), rect: Rect { x: 0.0, y: 8.0, width: 4.0, height: 2.0 } },
        ];
        let mut rgba = backdrop(32, 24, false);
        let ground = rgba.clone();
        stand_ins(&mut rgba, 32, &regions, 2.0, false);
        let px = |rgba: &[u8], x: usize, y: usize| rgba[(y * 32 + x) * 4..(y * 32 + x) * 4 + 3].to_vec();
        assert_eq!(px(&rgba, 5, 5), MINIMAP[0], "minimap at 2x: 4..10");
        assert_eq!(px(&rgba, 9, 9), MINIMAP[0]);
        assert_eq!(px(&rgba, 10, 10), px(&ground, 10, 10), "just outside");
        assert_eq!(px(&rgba, 21, 1), FACE[0], "face at 2x: 20..24");
        assert_eq!(px(&rgba, 1, 17), px(&ground, 1, 17), "an unknown region stays the backdrop");
        let mut night = backdrop(32, 24, true);
        stand_ins(&mut night, 32, &regions, 2.0, true);
        assert_eq!(px(&night, 5, 5), MINIMAP[1]);
        // A region that runs off the frame is cut at its edge.
        let edge = [Region { name: "minimap".into(), rect: Rect { x: 30.0, y: 20.0, width: 50.0, height: 50.0 } }];
        let mut small = backdrop(32, 24, false);
        stand_ins(&mut small, 32, &edge, 1.0, false);
        assert_eq!(px(&small, 31, 23), MINIMAP[0]);
    }
}
