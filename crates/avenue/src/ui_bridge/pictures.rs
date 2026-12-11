//! The `game://` pictures the theme asks for (catalog thumbnails, ...), read from the player's install.
//!
//! The game's pictures are buffers that live on the game thread, while the painter wants a source it may call from
//! anywhere. So the menus encode each picture they name to PNG once, on the game thread, when they are read
//! ([`store`]), and the source only looks the bytes up by address.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use avenue_ui_blitz::PictureSource;
use graphic::BufferInterface;

/// The encoded pictures, by address.
static PICTURES: LazyLock<Mutex<HashMap<String, Arc<Vec<u8>>>>> = LazyLock::new(Mutex::default);

/// The address of an item's picture: `game://item/<kind>/<id>`.
#[must_use]
pub(super) fn item_url(kind: &str, id: &str) -> String {
    format!("game://item/{kind}/{id}")
}

/// The kind and id an item picture's address names; None for any other address.
#[must_use]
pub(super) fn parse_item_url(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("game://item/")?;
    let (kind, id) = rest.split_once('/')?;
    let id = id.trim_end_matches('/');
    (!kind.is_empty() && !id.is_empty() && !id.contains('/')).then_some((kind, id))
}

/// Whether a picture is already kept at the address.
#[must_use]
pub(super) fn has(url: &str) -> bool {
    PICTURES.lock().unwrap_or_else(PoisonError::into_inner).contains_key(url)
}

/// Keeps a picture's PNG bytes at the address.
pub(super) fn store(url: String, png: Vec<u8>) {
    PICTURES.lock().unwrap_or_else(PoisonError::into_inner).insert(url, Arc::new(png));
}

/// The bytes kept for an address, found by the kind and id it names so that any spelling of the same item works.
fn lookup(url: &str) -> Option<Vec<u8>> {
    let (kind, id) = parse_item_url(url)?;
    let key = item_url(&kind.to_ascii_lowercase(), &id.to_ascii_lowercase());
    PICTURES.lock().unwrap_or_else(PoisonError::into_inner).get(&key).map(|bytes| bytes.as_ref().clone())
}

/// The source the painter asks for `game://` pictures.
pub(super) fn source() -> Option<PictureSource> {
    Some(Arc::new(lookup))
}

/// One frame of a strip of `count` equal frames side by side, as RGBA rows: the game's transparent colour (and
/// any transparent pixel) becomes fully transparent. None for an empty buffer or a frame outside it.
#[must_use]
pub(super) fn buffer_rgba(buffer: &dyn BufferInterface, frame: u32, count: u32) -> Option<(u32, u32, Vec<u8>)> {
    let count = count.max(1);
    let (width, height) = (buffer.width() / count, buffer.height());
    if width == 0 || height == 0 || frame >= count {
        return None;
    }
    let left = frame * width;
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        for x in left..left + width {
            if buffer.is_pixel_transparent(x, y) {
                rgba.extend_from_slice(&[0; 4]);
            } else {
                let native = buffer.get_pixel(x, y);
                let pixel = buffer
                    .convert_native_value_to_rgba(native)
                    .map(|(r, g, b, a)| [r, g, b, a])
                    .or_else(|| buffer.convert_native_value_to_rgb(native).map(|(r, g, b)| [r, g, b, 255]))
                    .unwrap_or([0; 4]);
                rgba.extend_from_slice(&pixel);
            }
        }
    }
    Some((width, height, rgba))
}

/// RGBA rows as PNG bytes; None when the rows do not hold `width` x `height` pixels.
#[must_use]
pub(super) fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
        return None;
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_urls_round_trip_and_other_addresses_are_refused() {
        let url = item_url("lot", "0x6a2b245f");
        assert_eq!(url, "game://item/lot/0x6a2b245f");
        assert_eq!(parse_item_url(&url), Some(("lot", "0x6a2b245f")));
        assert_eq!(parse_item_url("game://item/lot/0x1/"), Some(("lot", "0x1")));
        assert_eq!(parse_item_url("game://item/lot"), None);
        assert_eq!(parse_item_url("game://item//0x1"), None);
        assert_eq!(parse_item_url("game://item/lot/a/b"), None);
        assert_eq!(parse_item_url("game://mysim/1"), None);
        assert_eq!(parse_item_url("avenue://theme/tex/a.png"), None);
    }

    #[test]
    fn the_source_serves_what_was_stored_whatever_the_case_of_the_address() {
        store(item_url("network", "0xab"), vec![1, 2, 3]);
        assert!(has("game://item/network/0xab"));
        let source = source().expect("a source");
        assert_eq!(source("game://item/network/0xab"), Some(vec![1, 2, 3]));
        assert_eq!(source("game://item/Network/0xAB"), Some(vec![1, 2, 3]));
        assert_eq!(source("game://item/network/0xac"), None);
    }

    #[test]
    fn rgba_rows_encode_to_a_png_that_decodes_to_the_same_pixels() {
        let rgba = [255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, 10, 20, 30, 255];
        let png = encode_png(2, 2, &rgba).expect("encoded");
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let mut reader = png::Decoder::new(png.as_slice()).read_info().expect("a png");
        let mut out = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut out).expect("a frame");
        assert_eq!((info.width, info.height), (2, 2));
        assert_eq!(&out[..info.buffer_size()], &rgba);
        assert_eq!(encode_png(2, 2, &rgba[..12]), None);
        assert_eq!(encode_png(0, 2, &[]), None);
    }

    #[test]
    fn a_frame_of_a_strip_is_cut_out_and_transparent_pixels_lose_their_colour() {
        // Four 1x1 frames: red, green, magenta (the transparent colour) and blue.
        let strip = graphic::PixelBuffer::new();
        assert!(strip.init(4, 1, graphic::BufferColorType::new(graphic::ct::ARGB8888, 32)));
        for (x, [r, g, b]) in [[255, 0, 0], [0, 255, 0], [255, 0, 255], [0, 0, 255]].into_iter().enumerate() {
            strip.set_pixel(u32::try_from(x).unwrap_or(0), 0, strip.convert_rgba_value_to_native(r, g, b, 255));
        }
        strip.set_transparency(strip.convert_rgb_value_to_native(255, 0, 255));
        assert_eq!(buffer_rgba(&*strip, 1, 4), Some((1, 1, vec![0, 255, 0, 255])));
        assert_eq!(buffer_rgba(&*strip, 2, 4), Some((1, 1, vec![0, 0, 0, 0])));
        assert_eq!(buffer_rgba(&*strip, 0, 1).map(|(w, h, _)| (w, h)), Some((4, 1)));
        assert_eq!(buffer_rgba(&*strip, 4, 4), None);
    }
}
