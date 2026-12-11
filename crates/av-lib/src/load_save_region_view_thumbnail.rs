//! fn:ReadCityRegionViewThumbnailBitmapFile, fn:ReadCityRegionViewThumbnails: port of the original game module (sheet R1-O0-07).
//! fn:ReadCityRegionViewThumbnails(StringInterface const&, ...): sheet R1-O2-02.

use std::ffi::c_void;
use std::rc::Rc;

use av_iface::{BufferInterface, EngineString, PersistDBSegment, PersistResourceKey};
use framework::file::{AccessMode, CreateDisposition, DiskFile};

use crate::load_save_help_extra::{close_save_game, load_string_record, open_save_game};
use crate::sl_cursor::{file_make_temp_path_name, file_remove};

/// Colour type requested from the file loader when reading the region-view thumbnail bitmap: 9.
pub const K_THUMBNAIL_COLOR_TYPE: i32 = 9;

/// Reads a region-view thumbnail bitmap from a file with colour type 9; `None` when the file cannot be loaded.
pub fn read_city_region_view_thumbnail_bitmap_file(path: &EngineString) -> Option<Rc<dyn BufferInterface>> {
    gimex_factory_load_from_file(path, K_THUMBNAIL_COLOR_TYPE)
}

/// Loads the file into a new buffer (`graphic::buffer::PixelBuffer::new()`); a failed load releases the buffer and gives `None`.
pub fn gimex_factory_load_from_file(path: &EngineString, color_type: i32) -> Option<Rc<dyn BufferInterface>> {
    let b: Rc<dyn BufferInterface> = graphic::buffer::PixelBuffer::new();
    gimex_factory_load_from_file_into(path, &*b, color_type).then_some(b)
}

/// Opens the file read-only, requiring it to exist; a failed open returns false. The reader then runs `av_image::load` over the file's bytes, trying the extension as a hint before probing. The buffer is initialised with the width, height and colour type, locked with `LOCK_GIMEX`, filled with the translated rows, and unlocked. A file that opens without frames succeeds with the buffer left untouched.
fn gimex_factory_load_from_file_into(path: &EngineString, buffer: &dyn BufferInterface, color_type: i32) -> bool {
    let mut file = DiskFile::with_path(path.as_str());
    if file.open(AccessMode::Read, CreateDisposition::OpenExisting, 1).is_err() {
        return false;
    }
    let mut data = Vec::new();
    let mut chunk = vec![0u8; 0x1_0000];
    loop {
        match file.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => data.extend_from_slice(&chunk[..n]),
        }
    }
    // The buffer is initialised with the requested colour type, and translation writes the buffer's own format, so a native type (1 or 3) becomes the screen format the buffer picks. Here translation runs before the buffer exists, so the resolved type is the one a buffer initialised with the requested type reports.
    let resolved = resolved_color_type(color_type);
    let img = av_image::load(&data, 50, Some(path.as_str()), resolved);
    if file.is_open() {
        file.close();
    }
    let Some(img) = img else { return false };
    if img.width == 0 || img.height == 0 {
        return true;
    }
    let ct = graphic::color_type::BufferColorType { color_type: img.color_type, bits_per_pixel: img.bpp };
    if !buffer.init(img.width, img.height, ct) {
        return false;
    }
    if !buffer.lock(LOCK_GIMEX) {
        return false;
    }
    let bits = buffer.get_color_surface_bits();
    let stride = buffer.get_color_surface_stride() as isize;
    let row = img.stride.min(stride.unsigned_abs());
    for y in 0..img.height as usize {
        // SAFETY: the buffer is locked, `height` rows of `stride` bytes from `bits`, so row `y` starts in bounds.
        let dst_row = unsafe { bits.offset(y.cast_signed() * stride) };
        // SAFETY: `row <= stride` bytes fit in that row and `img.bits` is a distinct Rust slice, so no overlap.
        unsafe { std::ptr::copy_nonoverlapping(img.bits[y * img.stride..].as_ptr(), dst_row, row) };
    }
    buffer.unlock(LOCK_GIMEX);
    true
}

/// The colour type a buffer initialised with `color_type` ends up with: the same type, or for the native 1 and 3 the screen pixel format. The table bpp is 0 outside 2..9.
fn resolved_color_type(color_type: i32) -> u32 {
    let t = color_type.cast_unsigned();
    if t | 2 != 3 {
        return t;
    }
    let probe: Rc<dyn BufferInterface> = graphic::buffer::PixelBuffer::new();
    let ct = graphic::color_type::BufferColorType { color_type: t, bits_per_pixel: 0 };
    if !probe.init(1, 1, ct) {
        return t;
    }
    probe.get_color_type().color_type
}

/// Lock/Unlock flags used when loading av_image data.
const LOCK_GIMEX: u32 = 0x8080;

/// Record type of region-view thumbnails: group 0x4a2482bb, type 0x8a2482b9.
pub const K_THUMBNAIL_TYPE: u32 = 0x8a24_82b9;
/// Group of the thumbnail records and of the extension string record (1243906747).
pub const K_THUMBNAIL_GROUP: u32 = 0x4a24_82bb;
/// Records larger than this size are not read.
const K_MAX_THUMBNAIL_SIZE: u32 = 4_999_999;
/// Default bitmap file extension, matching `avenue::region::thumbnail::DEFAULT_BITMAP_FILE_EXTENSION`.
pub const K_DEFAULT_BITMAP_FILE_EXTENSION: &str = ".png";

/// Extracts a path's extension using `framework::file`.
fn file_get_path_extension(path: &EngineString, ext: &mut EngineString) -> bool {
    framework::file::get_path_extension(path, ext)
}

/// One record of the thumbnail into the temp file: `GetRecordSize`, the reused byte vector
/// resized to it, `ReadRecord` (size in/out), `DiskFile(path).Open(2, 3, 1)`, `Write(data, size)`,
/// `Close`. `None` when the size or `ReadRecord`'s result is above 4999999 (unsigned) or the open
/// fails; `Some(write ok)` otherwise.
fn copy_record_to_file(
    seg: &dyn PersistDBSegment,
    key: &PersistResourceKey,
    buf: &mut Vec<u8>,
    path: &EngineString,
) -> Option<bool> {
    let mut size = seg.get_record_size(key);
    if size > K_MAX_THUMBNAIL_SIZE {
        return None;
    }
    buf.resize(size as usize, 0);
    if seg.read_record(key, buf.as_mut_ptr().cast::<c_void>(), &mut size) > K_MAX_THUMBNAIL_SIZE {
        return None;
    }
    let mut file = DiskFile::with_path(path.as_str());
    // Write-opens the temp file, creating it if missing without truncating it. `CreateAlways` would truncate, so `OpenAlways` is used. A longer file left at `path` keeps its tail past the bytes written (same choice as `sc4_read_binary_record`).
    if file.open(AccessMode::Write, CreateDisposition::OpenAlways, 1).is_err() {
        return None;
    }
    // Unlike the original game, the write stops at the end of the buffer even when the size read
    // from the record is larger than the buffer holds.
    // The write never goes past the buffer.
    let data = &buf[..(size as usize).min(buf.len())];
    let ok = matches!(file.write(data), Ok(n) if n == data.len());
    file.close();
    Some(ok)
}

/// Reads region-view thumbnails from a save segment into `out0` and `out1`; the optional `out2` and `out3` are left alone. Both `out0` and `out1` are cleared first. Without the record for instance 0 it returns false. The temp file takes the extension of the string record (group 0x4a2482bb, instance 1) when present, else ".png". If no temp path can be made, it returns false. Instance 0 must load; any failure returns false. Instances 2, then 4 (only with `out2`), then 6 (only with `out3`) are read only while the result is still true. Quirks kept on purpose: a missing record, a size above 4999999 or a failed open keep the result true with that buffer NULL; only a failed write or bitmap load turns it false. The temp file is removed. On true every output gets its buffer (`AddRef`, possibly NULL); on false the outputs keep NULL, and `out2`/`out3` are untouched.
pub fn read_city_region_view_thumbnails(
    seg: &dyn PersistDBSegment,
    out_thumb_small: &mut Option<Rc<dyn BufferInterface>>,
    out_thumb_large: &mut Option<Rc<dyn BufferInterface>>,
    out_thumb_extra: Option<&mut Option<Rc<dyn BufferInterface>>>,
    out_thumb_extra2: Option<&mut Option<Rc<dyn BufferInterface>>>,
) -> bool {
    let mut b0: Option<Rc<dyn BufferInterface>> = None;
    let mut b1: Option<Rc<dyn BufferInterface>> = None;
    let mut b2: Option<Rc<dyn BufferInterface>> = None;
    let mut b3: Option<Rc<dyn BufferInterface>> = None;
    *out_thumb_small = None;
    *out_thumb_large = None;
    let mut key = PersistResourceKey { type_id: K_THUMBNAIL_TYPE, group_id: K_THUMBNAIL_GROUP, instance_id: 0 };
    if seg.test_for_record(&key) == 0 {
        return false;
    }
    let mut temp = EngineString::new();
    let mut ext = EngineString::from_str(K_DEFAULT_BITMAP_FILE_EXTENSION);
    let mut ext_record = EngineString::new();
    if load_string_record(seg, K_THUMBNAIL_GROUP, 1, &mut ext_record) {
        file_get_path_extension(&ext_record, &mut ext);
    }
    if !file_make_temp_path_name(&mut temp, Some(&ext)) {
        return false;
    }
    let mut buf: Vec<u8> = Vec::new();
    // Instance 0: every failure is false.
    let mut ok = match copy_record_to_file(seg, &key, &mut buf, &temp) {
        Some(true) => {
            b0 = read_city_region_view_thumbnail_bitmap_file(&temp);
            b0.is_some()
        }
        _ => false,
    };
    if ok {
        // Instances 2, 4 and 6 share the same branching logic.
        let mut next = |instance: u32, out: &mut Option<Rc<dyn BufferInterface>>| -> bool {
            key.instance_id = instance;
            if seg.test_for_record(&key) == 0 {
                return true;
            }
            match copy_record_to_file(seg, &key, &mut buf, &temp) {
                None => true,
                Some(false) => false,
                Some(true) => {
                    *out = read_city_region_view_thumbnail_bitmap_file(&temp);
                    out.is_some()
                }
            }
        };
        ok = next(2, &mut b1);
        if out_thumb_extra.is_some() && ok {
            ok = next(4, &mut b2);
        }
        if out_thumb_extra2.is_some() && ok {
            ok = next(6, &mut b3);
        }
    }
    file_remove(&temp);
    if !ok {
        return false;
    }
    *out_thumb_small = b0;
    *out_thumb_large = b1;
    if let Some(o) = out_thumb_extra {
        *o = b2;
    }
    if let Some(o) = out_thumb_extra2 {
        *o = b3;
    }
    true
}

/// Path variant: opens the save game at `path` (not writable, existing). If it cannot be opened, returns false with the outputs untouched. Otherwise it calls the segment variant with the same outputs, closes the save game, and returns that result.
pub fn read_city_region_view_thumbnails_from_path(
    path: &EngineString,
    out_thumb_small: &mut Option<Rc<dyn BufferInterface>>,
    out_thumb_large: &mut Option<Rc<dyn BufferInterface>>,
    out_thumb_extra: Option<&mut Option<Rc<dyn BufferInterface>>>,
    out_thumb_extra2: Option<&mut Option<Rc<dyn BufferInterface>>>,
) -> bool {
    let Some(seg) = open_save_game(path, false, true) else {
        return false;
    };
    let ok =
        read_city_region_view_thumbnails(&*seg, out_thumb_small, out_thumb_large, out_thumb_extra, out_thumb_extra2);
    close_save_game(&*seg);
    ok
}

#[cfg(test)]
mod native_color_type_tests {
    use super::*;

    /// A 2x2 RGB PNG (what the `sc4://HTML/46a006b0/...` backgrounds of the advice lists are).
    const PNG_2X2: [u8; 76] = [
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00,
        0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x02, 0x00, 0x00, 0x00, 0xfd, 0xd4, 0x9a, 0x73, 0x00, 0x00, 0x00,
        0x13, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x38, 0x91, 0x62, 0x04, 0x44, 0x0c, 0x5c, 0x22, 0x72, 0x40,
        0x04, 0x00, 0x1f, 0x6c, 0x03, 0x35, 0xe8, 0x0f, 0xa7, 0x08, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44,
        0xae, 0x42, 0x60, 0x82,
    ];

    /// The HTML document's image loader asks for colour type 1, the screen format. The buffer is initialised with it, and translation writes the format the buffer resolved, so the image loads. Bug B0371: it failed, and the News window lost its background.
    #[test]
    fn a_native_color_type_load_succeeds() {
        let path = std::env::temp_dir().join(format!("av-lib-native-{}.png", std::process::id()));
        std::fs::write(&path, PNG_2X2).unwrap();
        let out = gimex_factory_load_from_file(&EngineString::from_str(&path.to_string_lossy()), 1);
        let _ = std::fs::remove_file(&path);
        let b = out.expect("LoadFromFile(path, 1) gives the buffer");
        assert_eq!((b.width(), b.height()), (2, 2));
        let resolved = b.get_color_type().color_type;
        assert!(resolved != 1 && resolved != 3, "the buffer took a concrete format, got {resolved}");
    }
}
