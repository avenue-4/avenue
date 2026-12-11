//! Module table: the linked table has 48 entries. Index 0 is unused, 1 is FSH, 2 is JPG, 3 is PNG, 4 is BMP, 5 is TGA, 6 is GIF, and 7..47 are unused.
//! Probing walks modules 1..47 and keeps the first module with the highest `*_is` score.

use crate::info::{GimexImage, GimexInfo};
use crate::stream::{GStream, StreamKind};
use crate::{bmp, fsh, gif, jpeg, png, tga};
use framework::cast::*;

/// Entries in `gfunctions` (the count `GIMEX_set/GIMEX_find` clamp against).
pub const MODULE_COUNT: u32 = 48;

/// Codec modules by their index in `gfunctions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Module {
    Null = 0,
    Fsh = 1,
    Jpg = 2,
    Png = 3,
    Bmp = 4,
    Tga = 5,
    Gif = 6,
}

impl Module {
    /// The module at `index` (7..47 are NULL entries; out of range is None).
    pub fn from_index(index: u32) -> Option<Module> {
        Some(match index {
            1 => Module::Fsh,
            2 => Module::Jpg,
            3 => Module::Png,
            4 => Module::Bmp,
            5 => Module::Tga,
            6 => Module::Gif,
            0 | 7..MODULE_COUNT => Module::Null,
            _ => return None,
        })
    }
}

/// The parts of `*_about` that the image layer reads back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct About {
    /// f0.
    pub id: u32,
    /// fc: capability flags; bit 1 makes an extension match score 4/3 instead of 2/1.
    pub flags: u32,
    /// f3c.. : extension slots in order.
    pub extensions: &'static [&'static str],
}

/// `XXX_about()` for the module at `index`.
pub fn about(index: u32) -> About {
    match Module::from_index(index).unwrap_or(Module::Null) {
        Module::Fsh => About { id: 1_399_353_414, flags: 67_155_967, extensions: &[".fsh", ".newfsh"] },
        Module::Jpg => About { id: 0x4A50_4547, flags: 46_039, extensions: &[".jpg", ".jpeg", ".jfif"] },
        Module::Png => About { id: 0x0050_4E47, flags: 0xA3D7, extensions: &[".png"] },
        Module::Bmp => About { id: 0x2E42_4D50, flags: 37_847, extensions: &[".bmp"] },
        Module::Tga => About { id: 0x2E54_4741, flags: 37_847, extensions: &[".tga", ".vda", ".icb", ".vst"] },
        Module::Gif => About { id: 0x2E47_4946, flags: 33_666_263, extensions: &[".gif"] },
        Module::Null => About { id: 1_314_212_940, flags: 4096, extensions: &[] },
    }
}

/// `GIMEX_find(extension, &slot)`: the module whose `about()` lists the extension,
/// 0 when none does. A leading '.', '+' or '-' is skipped, the comparison is
/// ASCII case-insensitive and stops at whitespace/control characters or '?'.
/// Slot 0 matches score 4 (2 without flag bit 1), later slots 3 (1); the search
/// ends once a score of 4 is found, and ties keep the earlier module.
pub fn find(extension: &str) -> (u32, Option<u32>) {
    let bytes = extension.as_bytes();
    let mut i = 0;
    if let Some(&c) = bytes.first()
        && c <= 46
        && (0x6800_0000_0000u64 >> c) & 1 != 0
    {
        i = 1;
    }
    if bytes.get(i).is_none_or(|&c| c < 33) {
        return (0, None);
    }
    let mut key = vec![b'.'];
    for &c in &bytes[i..] {
        if c < 33 || c == b'?' {
            break;
        }
        key.push(c);
        if key.len() >= 1024 {
            break;
        }
    }
    let lower = |c: u8| if c.wrapping_sub(b'A') < 26 { c + 32 } else { c };
    let (mut best_score, mut best, mut best_slot) = (0, 0u32, None);
    for slot in 0..8u32 {
        let (single, flagged) = if slot == 0 { (2, 4) } else { (1, 3) };
        for module in 1..MODULE_COUNT {
            if best_score > 3 {
                break;
            }
            let a = about(module);
            let Some(ext) = a.extensions.get(slot as usize) else { continue };
            let matches = ext.len() == key.len() && ext.bytes().zip(&key).all(|(e, &k)| lower(e) == lower(k));
            if matches {
                let score = if a.flags & 2 == 0 { single } else { flagged };
                if score > best_score {
                    best_score = score;
                    best = module;
                    best_slot = Some(slot);
                }
            }
        }
        if best_score >= 4 {
            break;
        }
    }
    (if best >= MODULE_COUNT { 0 } else { best }, best_slot)
}

/// `XXX_is(file)` for the module at `index`.
pub fn is(index: u32, file_data: &[u8]) -> i32 {
    match Module::from_index(index) {
        Some(Module::Fsh) => fsh::is(file_data),
        Some(Module::Jpg) => jpeg::is(file_data),
        Some(Module::Png) => png::is(file_data),
        Some(Module::Bmp) => bmp::is(file_data),
        Some(Module::Tga) => tga::is(file_data),
        Some(Module::Gif) => gif::is(file_data),
        _ => 0,
    }
}

/// The probe loop of `BeginRead` (hints 48 and 50): modules 1..47, first highest
/// score wins, 0 when every module scores 0.
pub fn probe(file_data: &[u8]) -> u32 {
    let (mut best, mut best_score) = (0, 0);
    for module in 1..MODULE_COUNT {
        let score = is(module, file_data);
        if score > best_score {
            best_score = score;
            best = module;
        }
    }
    best
}

/// Chooses the module for a read from the format hint: 48 probes the content, 49 uses the path's extension only, and 50 uses the extension, falling back to probing. Any other value is taken as the module index.
/// `path` is the file's path; inputs read from serial records have none.
pub fn select_module(hint: u32, path: Option<&str>, file_data: &[u8]) -> Option<u32> {
    if !(48..=50).contains(&hint) {
        return Some(hint);
    }
    let mut found = None;
    if hint >= 49
        && let Some(p) = path.filter(|p| !p.is_empty())
    {
        let path = framework::path::Path::from_path(p);
        let (m, _) = find(path.extension());
        if m != 0 {
            found = Some(m);
        }
    }
    if found.is_none() && hint != 49 {
        let m = probe(file_data);
        if m != 0 {
            found = Some(m);
        }
    }
    found
}

/// An opened image input (`GIMEX_open` handle).
pub struct Reader<'a> {
    module: u32,
    data: &'a [u8],
    stream: GStream<'a>,
    shape: Option<fsh::ShapeFile>,
    frames: i32,
}

impl<'a> Reader<'a> {
    /// `GIMEX_set(module)` + `GIMEX_open` on a DBPF record
    /// ([`StreamKind::Record`]). Unknown or NULL modules open with 0 frames.
    pub fn open(module: u32, file_data: &'a [u8]) -> Reader<'a> {
        Reader::open_stream(module, file_data, StreamKind::Record)
    }

    /// `GIMEX_set(module)` + `GIMEX_open` on a stream of the given kind.
    pub fn open_stream(module: u32, file_data: &'a [u8], kind: StreamKind) -> Reader<'a> {
        let stream = GStream::new(file_data, kind);
        let file_data = stream.data();
        let mut r = Reader { module, data: file_data, stream, shape: None, frames: 0 };
        r.frames = match Module::from_index(module) {
            Some(Module::Fsh) => {
                r.shape = fsh::open(file_data);
                r.shape.as_ref().map_or(0, |s| s.num_frames().cast_signed())
            }
            Some(Module::Png) => png::frame_count(file_data),
            Some(Module::Gif) => gif::frame_count(&mut r.stream),
            Some(Module::Jpg | Module::Bmp | Module::Tga) => 1,
            _ => 0,
        };
        r
    }

    pub fn module(&self) -> u32 {
        self.module
    }

    /// The count `GIMEX_open` returned.
    pub fn frame_count(&self) -> i32 {
        self.frames
    }

    /// `GIMEX_info(handle, frame)`. Readers other than FSH and GIF ignore `frame`.
    pub fn info(&mut self, frame: i32) -> Option<GimexInfo> {
        match Module::from_index(self.module)? {
            Module::Fsh => fsh::read_info(self.shape.as_mut()?, frame),
            Module::Png => png::read_info(self.data),
            Module::Jpg => jpeg::read_info(self.data),
            Module::Bmp => bmp::read_info(&mut self.stream),
            Module::Tga => tga::read_info(&mut self.stream),
            Module::Gif => gif::read_info(&mut self.stream, frame, self.frames),
            Module::Null => None,
        }
    }

    /// `GIMEX_read(handle, info, pixels, stride)`.
    pub fn read(&mut self, info: &GimexInfo, dst: &mut [u8], stride: i32) -> bool {
        match Module::from_index(self.module) {
            Some(Module::Fsh) => self.shape.as_mut().is_some_and(|s| fsh::read_pixels(s, info, dst, stride)),
            Some(Module::Png) => png::read_pixels(self.data, info, dst, stride),
            Some(Module::Jpg) => jpeg::read_pixels(self.data, info, dst, stride),
            Some(Module::Bmp) => bmp::read_pixels(&mut self.stream, info, dst, stride),
            Some(Module::Tga) => tga::read_pixels(&mut self.stream, info, dst, stride),
            Some(Module::Gif) => gif::read_pixels(&mut self.stream, info, dst, stride),
            _ => false,
        }
    }

    /// Reads frame `frame` into a fresh zeroed buffer of `width * height * bpp / 8` bytes, with stride `width * bpp / 8`.
    pub fn read_frame(&mut self, frame: i32) -> Option<GimexImage> {
        let info = self.info(frame)?;
        let mut pixels = vec![0u8; info.frame_bytes()?];
        let stride = info.row_bytes().trunc::<i32>();
        self.read(&info, &mut pixels, stride).then_some(GimexImage { info, pixels })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_matches_about_extensions_like_gimex_find() {
        assert_eq!(find(".png"), (3, Some(0)));
        assert_eq!(find("PNG"), (3, Some(0)));
        assert_eq!(find("-png"), (3, Some(0)), "a leading '+', '-' or '.' is skipped");
        assert_eq!(find("png?junk"), (3, Some(0)), "'?' ends the extension");
        assert_eq!(find("jpeg"), (2, Some(1)));
        assert_eq!(find(".JFIF"), (2, Some(2)));
        assert_eq!(find(".newfsh"), (1, Some(1)));
        assert_eq!(find("vst"), (5, Some(3)));
        assert_eq!(find(""), (0, None));
        assert_eq!(find("."), (0, None));
        assert_eq!(find(".xyz"), (0, None));
    }

    #[test]
    fn module_table_has_48_entries() {
        assert_eq!(Module::from_index(6), Some(Module::Gif));
        assert_eq!(Module::from_index(47), Some(Module::Null));
        assert_eq!(Module::from_index(48), None);
        assert_eq!(about(1).flags, 0x0400_B7FF);
    }

    #[test]
    fn begin_read_hints() {
        let mut shpi = b"SHPI".to_vec();
        shpi.resize(64, 0);
        // Probing never recognises real FSH files ("SHPI" scores 0 in FSH_is).
        assert_eq!(select_module(48, Some("/a/b.fsh"), &shpi), None);
        assert_eq!(select_module(50, Some("/a/b.fsh"), &shpi), Some(1));
        assert_eq!(select_module(49, Some("/a/b"), &shpi), None);
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        assert_eq!(select_module(50, None, &png), Some(3));
        assert_eq!(select_module(49, None, &png), None);
        assert_eq!(select_module(4, None, &png), Some(4));
        assert_eq!(png::is(&[0x89, b'P', b'N', b'G', 0, 0, 0, 0]), 50);
    }
}
