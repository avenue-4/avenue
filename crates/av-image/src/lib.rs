//! The image layer of the engine framework.
//!
//! What lives here, and what the engine uses it for:
//!
//! - [`fsh`]: the FSH container and the texture description the engine builds from it ([`fsh::TextureLayout`]: format code, size, mip levels, raw level offsets), plus the FSH reader.
//! - [`dxt`]: bit-exact DXT1/3/5 decompressor.
//! - [`png`], [`jpeg`], [`bmp`], [`tga`], [`gif`]: the image readers. PNG and JPEG use libpng 1.0.5 over zlib 1.1.3 and IJG libjpeg 6a, vendored in `vendor/` and built by `build.rs`. BMP, TGA and GIF are hand-written readers that match the codec's handling of truncated and malformed files (GIF uses a vendored copy of giflib's LZW decoder).
//! - [`gopenlib`]: the codec table, `GIMEX_find`, `*_is` probing and module selection when a read begins.
//! - [`factory`]: translates a decoded frame into buffer color types 4..9 and runs the load pipeline, and does the reverse for saving ([`factory::save`]).
//! - [`writer`]: the image writers, producing byte-identical output: JPEG and PNG through the same vendored libraries, BMP, TGA and GIF (giflib's LZW encoder) by hand, and FSH for the single frame kind that can be saved (see [`fsh::FshWriter`]).
//!
//! Pixel convention everywhere: 32bpp means bytes B, G, R, A per pixel (a little-endian u32 0xAARRGGBB); 8bpp means palette indices into [`GimexInfo::palette`].

pub mod bmp;
mod codecs;
pub mod dxt;
pub mod factory;
pub mod fsh;
pub mod gif;
pub mod gopenlib;
pub mod info;
pub mod jpeg;
pub mod png;
pub mod stream;
pub mod tga;
pub mod writer;

pub use factory::{BufferImage, GimexFactory, load, save, translate_from_buffer, translate_to_buffer};
pub use fsh::{ShapeFile, TextureLayout};
pub use gopenlib::{Module, Reader, select_module};
pub use info::{GimexImage, GimexInfo};
pub use stream::StreamKind;
pub use writer::Writer;

/// Decodes frame `frame` of `data` the way the factory would read it: module from
/// `hint`/`path` (see [`gopenlib::select_module`]), image output (8bpp indexed or
/// 32bpp B, G, R, A), stride `width * bpp / 8`.
/// With a `path` the data is a file on disk, without one a DBPF record (the two
/// seek differently, see [`stream`]).
pub fn decode(bytes: &[u8], hint: u32, path: Option<&str>, frame: i32) -> Option<GimexImage> {
    let module = select_module(hint, path, bytes)?;
    let kind = if path.is_some() { StreamKind::File } else { StreamKind::Record };
    let mut reader = Reader::open_stream(module, bytes, kind);
    if reader.frame_count() == 0 {
        return None;
    }
    reader.read_frame(frame)
}
