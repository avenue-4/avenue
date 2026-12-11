//! The demo's resources: `SimCity_1.dat` through the persist resource
//! manager; PNGs decoded into `MemBuffers`, `LText` strings decoded; UI scripts
//! as text.

use std::rc::Rc;

use av_win::draw::BufferInterface;
use av_win::testing::MemBuffer;
use persist::{PersistResourceManager, ResourceKey};

pub fn open() -> Option<Rc<PersistResourceManager>> {
    let mut rm = PersistResourceManager::new();
    rm.load_archive_from_path(&framework::install_dir::game_data_dir()?.join("SimCity_1.dat")).ok()?;
    Some(Rc::new(rm))
}

/// Decodes a PNG into RGBA bytes.
pub fn decode_png_rgba(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let dec = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width, info.height);
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf[..(w * h * 4) as usize].to_vec(),
        png::ColorType::Rgb => buf[..(w * h * 3) as usize].chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => {
            buf.chunks(2).take((w * h) as usize).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect()
        }
        png::ColorType::Grayscale => buf.iter().take((w * h) as usize).flat_map(|&c| [c, c, c, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    Some((w, h, rgba))
}

/// A PNG as a buffer of the active graphic system (`GS()->CreateBuffer`,
/// Init ARGB8888, pixels through SetPixel): a Graphic PixelBuffer on the
/// Graphic path, a `MemBuffer` on the test rasteriser.
pub fn decode_png(bytes: &[u8]) -> Option<Rc<dyn BufferInterface>> {
    let (w, h, rgba) = decode_png_rgba(bytes)?;
    let gs = av_win::services::gs()?;
    let b = gs.create_buffer()?;
    if !b.init(w, h, av_win::draw::color_type::ARGB8888) {
        return Some(MemBuffer::from_rgba(w, h, &rgba));
    }
    b.lock(av_win::draw::lock_flags::WRITE_DISCARD);
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let v = b.convert_rgba_value_to_native(rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]);
            b.set_pixel(x, y, v);
        }
    }
    b.unlock(av_win::draw::lock_flags::WRITE_DISCARD);
    // The game's UI images use magenta as their transparent colour.
    b.set_transparency(b.convert_rgb_value_to_native(255, 0, 255));
    Some(b)
}

/// Installs the `LoadBuffer` / `LoadStringA` hooks the UI-script property code uses.
pub fn install(rm: &Rc<PersistResourceManager>) {
    let r = rm.clone();
    av_win::script_props::set_buffer_loader(Some(Rc::new(move |t, g, i| {
        let bytes = r.get_resource(&ResourceKey { type_id: t, group_id: g, instance_id: i }).ok()?;
        decode_png(&bytes)
    })));
    let r = rm.clone();
    av_win::script_props::set_string_loader(Some(Rc::new(move |g, i| {
        let bytes = r
            .get_resource(&ResourceKey { type_id: av_win::script_props::TYPE_LTEXT, group_id: g, instance_id: i })
            .ok()?;
        av_win::script_props::ltext_from_bytes(&bytes)
    })));
}

/// A UI script's text.
pub fn ui_script(rm: &PersistResourceManager, group: u32, instance: u32) -> Option<String> {
    let b = rm.get_resource(&ResourceKey { type_id: 0, group_id: group, instance_id: instance }).ok()?;
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    Some(String::from_utf8_lossy(&b[..n]).into_owned())
}
