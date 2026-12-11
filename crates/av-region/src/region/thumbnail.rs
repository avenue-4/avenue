//! Decodes the region-view thumbnails stored in a city's .sc4 file to RGBA.
//! Reads the records keyed by type `0x8a2482b9` and group `0x4a2482bb` (the 64-bit key `0x4a2482bb8a2482b9`) at instances 0, 2, 4 and 6.
//! The file extension comes from the string record at group `0x4a2482bb`, instance 1 (type `0x2026960b`).
//! A record over 4999999 bytes is skipped.
//! Each bitmap is decoded in memory with av_image rather than being written to a temp file.
//! Instance 2 is only tried when instance 0 decoded. Instances 4 and 6 are only tried when instance 2 exists.

use std::fs::File;
use std::io::BufReader;

use framework::cast::*;
use persist::DBPF;
use persist::dbpf::TGI;

pub const THUMBNAIL_TYPE: u32 = 0x8a2482b9;
pub const THUMBNAIL_GROUP: u32 = 0x4a2482bb;
/// `ReadStringRecord`'s fixed type (539399691).
pub const STRING_RECORD_TYPE: u32 = 0x2026960b;
/// Extension used for thumbnail bitmap files when the save does not name one.
pub const DEFAULT_BITMAP_FILE_EXTENSION: &str = ".png";
/// `if (size <= 4999999)` before writing the temp file.
pub const MAX_RECORD_SIZE: u32 = 4_999_999;

/// One thumbnail image (RGBA8, row-major).
pub struct Thumbnail {
    pub instance: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn read_record(dbpf: &DBPF, r: &mut BufReader<File>, tgi: TGI) -> Option<Vec<u8>> {
    let e = dbpf.get_entry(&tgi)?;
    // The stored size is checked before reading, so an oversized record is never allocated.
    if e.size > MAX_RECORD_SIZE {
        return None;
    }
    let data = dbpf.read_entry(r, e).ok()?;
    if data.len().trunc::<u32>() > MAX_RECORD_SIZE {
        return None;
    }
    Some(data)
}

/// `ReadCityRegionViewThumbnailBitmapFile` (:488): `GimexFactory::`
/// LoadFromFile(tempPath, &buffer, 9), which is `LoadWithReader` with hint 50
/// (the path's extension, then probing) into a buffer of color type 9
/// (32 bpp, 0xAARRGGBB per pixel); the pixels come out as RGBA bytes. An
/// empty image (a reader with no frame) is no thumbnail.
fn decode(file_bytes: &[u8], ext: &str, instance: u32) -> Option<Thumbnail> {
    let name = format!("Temp.{ext}");
    let img = av_image::load(file_bytes, 50, Some(&name), av_image::factory::COLOR_TYPE_ARGB8888_ALT)?;
    let (w, h) = (img.width, img.height);
    if w == 0 || h == 0 || img.bits.len() < img.stride * h as usize {
        return None;
    }
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h as usize {
        for p in img.bits[y * img.stride..].as_chunks::<4>().0.iter().take(w as usize) {
            rgba.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }
    Some(Thumbnail { instance, width: w, height: h, rgba })
}

/// Reads the region-view thumbnail(s) of a city save (the DBPF at `path`), in
/// instance order (0, 2, 4, 6), only the ones present and decoded.
pub fn read_region_view_thumbnails(path: &str) -> Vec<Thumbnail> {
    let mut out = Vec::new();
    let Ok(f) = File::open(path) else { return out };
    let mut r = BufReader::new(f);
    let Ok(dbpf) = DBPF::read(&mut r) else { return out };
    let key = |i| TGI { type_id: THUMBNAIL_TYPE, group_id: THUMBNAIL_GROUP, instance_id: i };
    // Falls back to `.png` unless the save's string record (group `0x4a2482bb`, instance 1) gives a name.
    // The record is read as a stream: a u32 length followed by that many bytes. The saves hold "Temp.png".
    // The extension is taken from the path of that name.
    let ext =
        read_record(&dbpf, &mut r, TGI { type_id: STRING_RECORD_TYPE, group_id: THUMBNAIL_GROUP, instance_id: 1 })
            .and_then(|b| {
                let n = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
                let name = String::from_utf8_lossy(b.get(4..4 + n)?).into_owned();
                Some(name.rfind('.').map_or(String::new(), |i| name[i..].to_string()))
            })
            .unwrap_or_else(|| DEFAULT_BITMAP_FILE_EXTENSION.to_string());
    let ext = ext.trim_start_matches('.').to_string();
    let Some(d0) = read_record(&dbpf, &mut r, key(0)) else { return out };
    let Some(t0) = decode(&d0, &ext, 0) else { return out };
    out.push(t0);
    let Some(d2) = read_record(&dbpf, &mut r, key(2)) else { return out };
    if let Some(t) = decode(&d2, &ext, 2) {
        out.push(t);
    }
    for i in [4, 6] {
        if let Some(t) = read_record(&dbpf, &mut r, key(i)).and_then(|d| decode(&d, &ext, i)) {
            out.push(t);
        }
    }
    out
}

#[cfg(test)]
mod tests_thumbnails;

#[cfg(test)]
mod tests_oversized_record {
    use super::*;
    use std::io::Write;

    /// A record whose stored size exceeds the limit is refused before it is read.
    #[test]
    fn oversized_record_is_refused_before_reading() {
        let p = std::env::temp_dir().join(format!("av-region-thumb-{}.dbpf", std::process::id()));
        let mut b = b"DBPF".to_vec();
        for v in [1u32, 0, 0, 0, 0, 0, 0, 7, 1, 52, 0] {
            b.extend(v.to_le_bytes());
        }
        b.extend([0u8; 4]); // payload at 48
        let tgi = TGI { type_id: THUMBNAIL_TYPE, group_id: THUMBNAIL_GROUP, instance_id: 0 };
        for v in [tgi.type_id, tgi.group_id, tgi.instance_id, 48, MAX_RECORD_SIZE + 1] {
            b.extend(v.to_le_bytes());
        }
        File::create(&p).unwrap().write_all(&b).unwrap();
        let mut r = BufReader::new(File::open(&p).unwrap());
        let dbpf = DBPF::read(&mut r).unwrap();
        assert!(read_record(&dbpf, &mut r, tgi).is_none());
        drop(r);
        let _ = std::fs::remove_file(p);
    }
}
