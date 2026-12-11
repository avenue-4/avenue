// Exercises the image writers through the save path, where the writer is chosen by the file path's extension,
// and reads the saved output back through the load path, where the reader is likewise chosen by extension.

use av_image::factory::{load, save, select_write_module};
use framework::cast::*;

/// What a `.fsh` snapshot is: `SaveToFile` picks the FSH writer by extension and
/// the one frame comes out as raw 32-bit pixels in a "`ShpF`" file.
#[test]
fn save_to_file_writes_fsh_for_the_fsh_extension() {
    let bits: Vec<u8> = (0..2 * 3 * 4).map(IntCast::trunc::<u8>).collect();
    let (ok, file) = save(&bits, 8, 8, 32, [0, 0, 2, 3], 49, Some("/tmp/shot.FSH"), 100).unwrap();
    assert!(ok);
    assert_eq!(&file[..4], b"ShpF");
    assert_eq!(file.len(), 64 + 32);
    assert_eq!(&file[0x20..0x24], &[0x7D, 1, 0, 0]);
    assert_eq!(&file[0x38..0x40], &[2, 0, 0, 0, 3, 0, 0, 0]);
    assert_eq!(&file[0x40..0x58], &bits[..]);
}

/// `BeginWrite(formatHint)`: 48 never writes, 49 and 50 take the module from the path's extension
/// (case-insensitive, nothing without a known extension), any other hint is the module index.
#[test]
fn save_to_file_picks_writer_by_extension() {
    assert_eq!(select_write_module(48, Some("a.png")), None);
    assert_eq!(select_write_module(49, None), None);
    assert_eq!(select_write_module(49, Some("shots/City.PNG")), Some(3));
    assert_eq!(select_write_module(50, Some("a.jpeg")), Some(2));
    assert_eq!(select_write_module(49, Some("a.bmp")), Some(4));
    assert_eq!(select_write_module(49, Some("a.tga")), Some(5));
    assert_eq!(select_write_module(49, Some("a.gif")), Some(6));
    assert_eq!(select_write_module(49, Some("a.txt")), None);
    assert_eq!(select_write_module(3, None), Some(3));
}

/// A 5x3 opaque 32-bit buffer (stride padded past the row) with a distinct color per pixel.
fn opaque_image() -> (Vec<u8>, usize, u32, u32) {
    let (w, h) = (5u32, 3u32);
    let stride = 4 * w.wrap::<usize>() + 4;
    let mut bits = vec![0u8; stride * h.wrap::<usize>()];
    for y in 0..h.wrap::<usize>() {
        for x in 0..w.wrap::<usize>() {
            let p = &mut bits[y * stride + x * 4..y * stride + x * 4 + 4];
            p.copy_from_slice(&[(x * 40).trunc::<u8>(), (y * 90).trunc::<u8>(), (x * 7 + y * 31).trunc::<u8>(), 255]);
        }
    }
    (bits, stride, w, h)
}

/// The lossless writers (PNG, BMP, TGA) give back, through the reader the same extension picks,
/// the pixels they were handed. (The FSH writer's "`ShpF`" snapshot is checked byte by byte above.)
#[test]
fn lossless_writers_round_trip_through_their_readers() {
    let (bits, stride, w, h) = opaque_image();
    for path in ["shot.png", "shot.bmp", "shot.tga"] {
        let (ok, file) = save(&bits, stride, 8, 32, [0, 0, w.wrap(), h.wrap()], 49, Some(path), 100).unwrap();
        assert!(ok, "{path}: write");
        let img = load(&file, 50, Some(path), 8).unwrap_or_else(|| panic!("{path}: read"));
        assert_eq!((img.width, img.height, img.bpp), (w, h, 32), "{path}");
        for y in 0..h.wrap::<usize>() {
            let row = 4 * w.wrap::<usize>();
            assert_eq!(
                &img.bits[y * img.stride..y * img.stride + row],
                &bits[y * stride..y * stride + row],
                "{path} row {y}"
            );
        }
    }
}

/// The JPEG writer is lossy: the size survives and the colors stay close at quality 100.
#[test]
fn jpeg_writer_round_trips_size_and_approximate_colors() {
    let (bits, stride, w, h) = opaque_image();
    let (ok, file) = save(&bits, stride, 8, 32, [0, 0, w.wrap(), h.wrap()], 49, Some("shot.jpg"), 100).unwrap();
    assert!(ok);
    assert_eq!(&file[..2], &[0xFF, 0xD8], "SOI marker");
    let img = load(&file, 50, Some("shot.jpg"), 8).unwrap();
    assert_eq!((img.width, img.height), (w, h));
    for y in 0..h.wrap::<usize>() {
        for x in 0..w.wrap::<usize>() {
            let a = &img.bits[y * img.stride + x * 4..][..3];
            let b = &bits[y * stride + x * 4..][..3];
            for c in 0..3 {
                assert!(a[c].abs_diff(b[c]) <= 48, "pixel {x},{y} channel {c}: {} vs {}", a[c], b[c]);
            }
        }
    }
}
