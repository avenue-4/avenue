//! Behaviour of the region-view thumbnail reader over real DBPF files: which instances are read and in what
//! order, how the pixels come out, which extension the decoder is told, and how every kind of damaged or missing
//! record is skipped instead of failing the region screen.

use super::*;
use persist::dbpf_writer::DBPFWriter;
use std::io::{Cursor, Write};
use std::path::PathBuf;

/// A save file in the temp directory, removed when dropped.
struct Save(PathBuf);

impl Save {
    fn new(tag: &str, bytes: &[u8]) -> Save {
        let p = std::env::temp_dir().join(format!("sc4region_thumbs_{tag}_{}.sc4", std::process::id()));
        File::create(&p).unwrap().write_all(bytes).unwrap();
        Save(p)
    }

    fn read(&self) -> Vec<Thumbnail> {
        read_region_view_thumbnails(self.0.to_str().unwrap())
    }
}

impl Drop for Save {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn thumb(instance: u32) -> TGI {
    TGI { type_id: THUMBNAIL_TYPE, group_id: THUMBNAIL_GROUP, instance_id: instance }
}

const NAME_RECORD: TGI = TGI { type_id: STRING_RECORD_TYPE, group_id: THUMBNAIL_GROUP, instance_id: 1 };

/// A DBPF holding `records`, written by the game's own DBPF writer (with every record compressed when asked).
fn dbpf(records: &[(TGI, Vec<u8>)], compress: bool) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    let mut w = DBPFWriter::new();
    w.enable_compression_all(compress);
    for (tgi, data) in records {
        w.write_record(&mut out, *tgi, data).unwrap();
    }
    w.flush(&mut out).unwrap();
    out.into_inner()
}

/// The B, G, R, A bytes of a `w` x `h` image whose pixel (x, y) is `(x * 40, y * 40, 7, 255 - x - y)` in R, G, B, A.
fn bgra(w: u32, h: u32) -> Vec<u8> {
    let mut v = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let (r, g, b, a) = ((x * 40) as u8, (y * 40) as u8, 7u8, (255 - x - y) as u8);
            v.extend_from_slice(&[b, g, r, a]);
        }
    }
    v
}

/// The R, G, B, A bytes the reader returns for [`bgra`].
fn rgba(w: u32, h: u32) -> Vec<u8> {
    bgra(w, h).chunks(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect()
}

/// An image file encoded by the game's image writer, with the format taken from `name`'s extension.
fn image(w: u32, h: u32, name: &str) -> Vec<u8> {
    let bits = bgra(w, h);
    let rect = [0, 0, w.cast_signed(), h.cast_signed()];
    let (ok, bytes) = av_image::save(&bits, (w * 4) as usize, 9, 32, rect, 49, Some(name), 100).unwrap();
    assert!(ok, "the writer encodes {name}");
    bytes
}

fn png(w: u32, h: u32) -> Vec<u8> {
    image(w, h, "t.png")
}

/// A string record holding `name`: a u32 length and its bytes.
fn name_record(name: &str) -> Vec<u8> {
    let mut v = u32::try_from(name.len()).unwrap().to_le_bytes().to_vec();
    v.extend_from_slice(name.as_bytes());
    v
}

fn summary(t: &[Thumbnail]) -> Vec<(u32, u32, u32)> {
    t.iter().map(|t| (t.instance, t.width, t.height)).collect()
}

/// Behaviour: a missing file, an empty file and a file that is not a DBPF give no thumbnail.
/// Why: the region screen asks for every city's thumbnails; a stray or half-written file must only lose its image.
#[test]
fn unreadable_files_give_no_thumbnail() {
    assert!(read_region_view_thumbnails("/nonexistent/av-region/none.sc4").is_empty());
    assert!(Save::new("empty", b"").read().is_empty());
    assert!(Save::new("not_dbpf", b"PNG? no, a text file that is long enough to be read").read().is_empty());
    assert!(Save::new("magic_only", b"DBPF").read().is_empty());
}

/// Behaviour: a valid save without a thumbnail record gives none.
/// Why: a city saved before it was ever viewed from the region has no region-view image.
#[test]
fn save_without_thumbnail_records_gives_none() {
    let s = Save::new("no_thumbs", &dbpf(&[(TGI { type_id: 1, group_id: 2, instance_id: 3 }, vec![1; 64])], false));
    assert!(s.read().is_empty());
}

/// Behaviour: the image is returned as R, G, B, A rows, with its width, height and instance.
/// Why: the decoder hands out 0xAARRGGBB pixels (B, G, R, A bytes); the renderer uploads RGBA, so the red and blue
/// channels must be swapped and alpha kept.
#[test]
fn single_thumbnail_decodes_to_rgba() {
    let s = Save::new("single", &dbpf(&[(thumb(0), png(5, 3))], false));
    let t = s.read();
    assert_eq!(summary(&t), [(0, 5, 3)]);
    assert_eq!(t[0].rgba.len(), 5 * 3 * 4);
    assert_eq!(t[0].rgba, rgba(5, 3));
}

/// Behaviour: all four instances come back in the order 0, 2, 4, 6, whatever the order of the records in the file.
/// Why: the region view draws them in that order (the base image, then the overlays).
#[test]
fn four_instances_come_back_in_instance_order() {
    let s = Save::new(
        "four",
        &dbpf(&[(thumb(6), png(1, 1)), (thumb(4), png(2, 2)), (thumb(2), png(3, 3)), (thumb(0), png(4, 4))], false),
    );
    assert_eq!(summary(&s.read()), [(0, 4, 4), (2, 3, 3), (4, 2, 2), (6, 1, 1)]);
}

/// Behaviour: odd instances (1, 3, 5) and instances past 6 are never read.
/// Why: the game writes the region view at instances 0, 2, 4 and 6 only; instance 1 of the group is the file name.
#[test]
fn only_even_instances_up_to_6_are_read() {
    let s = Save::new(
        "odd",
        &dbpf(&[(thumb(0), png(2, 2)), (thumb(2), png(2, 2)), (thumb(3), png(3, 3)), (thumb(8), png(4, 4))], false),
    );
    assert_eq!(summary(&s.read()), [(0, 2, 2), (2, 2, 2)]);
}

/// Behaviour: when instance 0 does not decode, nothing is returned, even if the other instances are fine.
/// Why: the original only goes on to instance 2 once instance 0 has been read.
#[test]
fn corrupt_instance_0_stops_the_read() {
    let mut broken = png(4, 4);
    broken.truncate(20);
    let s = Save::new("bad0", &dbpf(&[(thumb(0), broken), (thumb(2), png(2, 2)), (thumb(4), png(2, 2))], false));
    assert!(s.read().is_empty());
    let s = Save::new("garbage0", &dbpf(&[(thumb(0), vec![0x5a; 200]), (thumb(2), png(2, 2))], false));
    assert!(s.read().is_empty());
}

/// Behaviour: without instance 2, instances 4 and 6 are not read.
/// Why: the original tries 4 and 6 only when instance 2 exists.
#[test]
fn missing_instance_2_skips_4_and_6() {
    let s = Save::new("no2", &dbpf(&[(thumb(0), png(2, 2)), (thumb(4), png(3, 3)), (thumb(6), png(4, 4))], false));
    assert_eq!(summary(&s.read()), [(0, 2, 2)]);
}

/// Behaviour: an instance 2 that exists but does not decode is skipped, and 4 and 6 are still read; a bad 4 does
/// not stop 6.
/// Why: the existence of instance 2 is what gates 4 and 6, not its decoding; each overlay stands alone.
#[test]
fn corrupt_overlays_are_skipped_one_by_one() {
    let s = Save::new(
        "bad2",
        &dbpf(&[(thumb(0), png(2, 2)), (thumb(2), vec![1, 2, 3]), (thumb(4), png(3, 3)), (thumb(6), png(4, 4))], false),
    );
    assert_eq!(summary(&s.read()), [(0, 2, 2), (4, 3, 3), (6, 4, 4)]);
    let s = Save::new(
        "bad4",
        &dbpf(&[(thumb(0), png(2, 2)), (thumb(2), png(1, 1)), (thumb(4), vec![9; 70]), (thumb(6), png(4, 4))], false),
    );
    assert_eq!(summary(&s.read()), [(0, 2, 2), (2, 1, 1), (6, 4, 4)]);
}

/// Behaviour: an empty instance 0 record gives no thumbnail.
/// Why: an image with no frame is no thumbnail; it must not come back as a zero-sized image.
#[test]
fn empty_record_gives_no_thumbnail() {
    let s = Save::new("empty0", &dbpf(&[(thumb(0), Vec::new()), (thumb(2), png(2, 2))], false));
    assert!(s.read().is_empty());
}

/// Behaviour: a record of exactly the size limit is read; one byte more is refused before it is read.
/// Why: the original writes a record of up to 4999999 bytes to its temp file and skips anything larger.
#[test]
fn record_size_limit_is_inclusive() {
    let mut at_limit = png(3, 2);
    at_limit.resize(MAX_RECORD_SIZE as usize, 0);
    let s = Save::new("at_limit", &dbpf(&[(thumb(0), at_limit)], false));
    assert_eq!(summary(&s.read()), [(0, 3, 2)]);
    let mut over = png(3, 2);
    over.resize(MAX_RECORD_SIZE as usize + 1, 0);
    let s = Save::new("over_limit", &dbpf(&[(thumb(0), over)], false));
    assert!(s.read().is_empty());
}

/// Behaviour: an index entry pointing past the end of the file gives no thumbnail.
/// Why: a save truncated by a crash keeps its index; the reader must not read past the end of the file.
#[test]
fn record_past_the_end_of_the_file_is_skipped() {
    let mut b = b"DBPF".to_vec();
    for v in [1u32, 0, 0, 0, 0, 0, 0, 7, 1, 48, 20] {
        b.extend(v.to_le_bytes());
    }
    for v in [THUMBNAIL_TYPE, THUMBNAIL_GROUP, 0, 4096, 1000] {
        b.extend(v.to_le_bytes());
    }
    assert!(Save::new("past_end", &b).read().is_empty());
}

/// Behaviour: a compressed thumbnail record decodes like a plain one.
/// Why: the game compresses save records it finds worth compressing; an uncompressed image format such as BMP is.
#[test]
fn compressed_bmp_thumbnail_decodes() {
    // A solid sky-blue image: B, G, R, A = (235, 206, 135, 255).
    let bits: Vec<u8> = [235u8, 206, 135, 255].repeat(32 * 32);
    let (ok, bmp) = av_image::save(&bits, 32 * 4, 9, 32, [0, 0, 32, 32], 49, Some("t.bmp"), 100).unwrap();
    assert!(ok);
    let bytes = dbpf(&[(NAME_RECORD, name_record("Temp.bmp")), (thumb(0), bmp)], true);
    let d = DBPF::read(&mut BufReader::new(Cursor::new(bytes.clone()))).unwrap();
    assert!(d.compressed_entry_count() > 0, "the writer compressed the image record");
    let t = Save::new("compressed", &bytes).read();
    assert_eq!(summary(&t), [(0, 32, 32)]);
    assert!(t[0].rgba.chunks(4).all(|p| p[..3] == [135, 206, 235]), "R, G, B survive the compressed BMP");
}

/// Behaviour: the extension named by the file-name record is the one the decoder is told; without a name record
/// (or with a damaged one) the default `.png` is used.
/// Why: the original writes the bitmap to a temp file named after that record and lets the decoder pick by
/// extension; a damaged name must fall back to the format the game writes.
#[test]
fn file_name_record_names_the_extension() {
    let bmp = image(4, 4, "t.bmp");
    let named = Save::new("named_bmp", &dbpf(&[(NAME_RECORD, name_record("Temp.bmp")), (thumb(0), bmp)], false));
    assert_eq!(summary(&named.read()), [(0, 4, 4)]);
    let mut damaged = name_record("Temp.bmp");
    damaged[..4].copy_from_slice(&1000u32.to_le_bytes());
    let fallback = Save::new("damaged_name", &dbpf(&[(NAME_RECORD, damaged), (thumb(0), png(3, 3))], false));
    assert_eq!(summary(&fallback.read()), [(0, 3, 3)]);
    let short = Save::new("short_name", &dbpf(&[(NAME_RECORD, vec![1, 0]), (thumb(0), png(2, 3))], false));
    assert_eq!(summary(&short.read()), [(0, 2, 3)]);
}

/// Behaviour: a PNG thumbnail behind a name without an extension still decodes.
/// Why: the decoder is asked to try the extension and then probe the content, so a missing extension only
/// costs the shortcut.
#[test]
fn name_without_extension_falls_back_to_probing() {
    let s = Save::new("no_ext", &dbpf(&[(NAME_RECORD, name_record("Temp")), (thumb(0), png(3, 1))], false));
    assert_eq!(summary(&s.read()), [(0, 3, 1)]);
}
