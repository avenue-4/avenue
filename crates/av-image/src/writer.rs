//! The image writer API (`GIMEX_wopen` / `GIMEX_write` / `GIMEX_wclose`) over the codec writers: FSH 1, JPEG 2, PNG 3, BMP 4, TGA 5, GIF 6.
//!
//! A writer collects the bytes sent to its GSTREAM. JPEG, PNG, BMP and TGA encode one complete file per `write` (PNG only accepts the first frame); GIF writes its signature at open, a screen descriptor with the first frame, one image per frame and the trailer at close; FSH collects its shapes and writes the file at close.
//!
//! Writers are opened for one frame: the factory always begins a write with a hint and a frame count of 1. The count only matters to FSH, which refuses frames past it.

use crate::fsh::FshWriter;
use crate::gif::GifWriter;
use crate::info::GimexInfo;
use crate::{bmp, jpeg, png, tga};

/// An open image output.
pub struct Writer {
    module: u32,
    out: Vec<u8>,
    frames: i32,
    gif: Option<GifWriter>,
    fsh: Option<FshWriter>,
}

impl Writer {
    /// `GIMEX_wopen` for `module`; None for the NULL entries, whose wopen
    /// returns 0.
    pub fn open(module: u32) -> Option<Writer> {
        Writer::open_frames(module, 1)
    }

    /// Opens a writer for `module` with the given frame count. Only FSH keeps the count. Returns None for the NULL entries, which the open call rejects with 0.
    pub fn open_frames(module: u32, frames: i32) -> Option<Writer> {
        let mut w = Writer { module, out: Vec::new(), frames: 0, gif: None, fsh: None };
        match module {
            1 => w.fsh = Some(FshWriter::open(frames)),
            2..=5 => {}
            6 => w.gif = Some(GifWriter::open(&mut w.out)),
            _ => return None,
        }
        Some(w)
    }

    pub fn module(&self) -> u32 {
        self.module
    }

    /// `GIMEX_write`: encodes one frame (`pixels` rows `stride` bytes apart,
    /// 8bpp indices or 32bpp B, G, R, A as described by `info`). Returns the
    /// original's success flag; bytes may have been written either way.
    pub fn write(&mut self, info: &GimexInfo, pixels: &[u8], stride: i32) -> bool {
        let ok = match self.module {
            1 => match self.fsh.as_mut() {
                Some(f) => f.write(info, pixels, stride),
                None => false,
            },
            2 => jpeg::write(&mut self.out, info, pixels, stride),
            3 => {
                if self.frames != 0 {
                    return false;
                }
                let (ok, counted) = png::write_frame(&mut self.out, info, pixels, stride);
                if !counted {
                    return ok;
                }
                ok
            }
            4 => bmp::write(&mut self.out, info, pixels, stride),
            5 => tga::write(&mut self.out, info, pixels, stride),
            6 => match self.gif.as_mut() {
                Some(g) => g.write(&mut self.out, info, pixels, stride),
                None => false,
            },
            _ => false,
        };
        self.frames += 1;
        ok
    }

    /// `GIMEX_wclose`: the bytes written.
    pub fn close(mut self) -> Vec<u8> {
        if let Some(g) = self.gif.take() {
            g.close(&mut self.out);
        }
        if let Some(f) = self.fsh.take() {
            f.close(&mut self.out);
        }
        self.out
    }
}

/// Encodes one frame with `module` (open, write, close).
pub fn encode(module: u32, info: &GimexInfo, pixels: &[u8], stride: i32) -> Option<(bool, Vec<u8>)> {
    let mut w = Writer::open(module)?;
    let ok = w.write(info, pixels, stride);
    Some((ok, w.close()))
}
