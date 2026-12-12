// Round trips, hand-built boundary files and adversarial inputs for every image codec: GIF, TGA,
// BMP, FSH (with the DXT decoder behind it), PNG and JPEG, plus the module table and the factory
// that dispatches to them. Damaged input must come back as None/false or as an image of the
// declared size, never as a panic or an out-of-bounds access.

use av_image::factory::{self, COLOR_TYPE_ARGB1555, COLOR_TYPE_ARGB4444, COLOR_TYPE_ARGB8888, COLOR_TYPE_RGB555};
use av_image::fsh::{self, ShapeFile, TextureLayout};
use av_image::gif::{self, GifWriter};
use av_image::gopenlib::{self, Module, Reader};
use av_image::info::{GINFO_SIZE, GimexImage, GimexInfo};
use av_image::stream::StreamKind;
use av_image::writer::Writer;
use av_image::{bmp, dxt, jpeg, png, tga};

/// Deterministic xorshift32, so every run sees the same bytes.
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() as usize) % n.max(1)
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next().to_le_bytes()[1]).collect()
    }
}

/// Decodes `frame` through `module` like `av_image::decode`, but refuses frames over 4 MiB so a damaged
/// header cannot make a test allocate and fill gigabytes.
fn capped(module: u32, bytes: &[u8], frame: i32) -> Option<GimexImage> {
    let mut r = Reader::open_stream(module, bytes, StreamKind::File);
    if r.frame_count() <= frame {
        return None;
    }
    let info = r.info(frame)?;
    if info.frame_bytes()? > 4 << 20 {
        return None;
    }
    let img = r.read_frame(frame)?;
    assert_eq!(img.pixels.len(), img.info.frame_bytes().unwrap(), "a decoded frame has its declared size");
    Some(img)
}

/// Oracle for hostile input: the decoder either refuses (`None`) or returns an image whose
/// dimensions are sane (non-negative, at most the 4 MiB cap), whose bit depth is whole bytes per
/// pixel and whose pixel buffer is exactly `width * height * bpp / 8` bytes. Returns whether an
/// image came back, so callers can pin which cases are refused.
fn assert_refused_or_sane(case: &str, img: &Option<GimexImage>) -> bool {
    let Some(img) = img else { return false };
    let i = &img.info;
    assert!(i.width >= 0 && i.height >= 0, "{case}: dimensions {}x{}", i.width, i.height);
    assert!(matches!(i.bpp, 8 | 16 | 24 | 32), "{case}: bpp {}", i.bpp);
    let want = i.width as usize * i.height as usize * (i.bpp as usize / 8);
    assert!(want <= 4 << 20, "{case}: {want} bytes is over the cap");
    assert_eq!(img.pixels.len(), want, "{case}: pixel buffer is width * height * bytes per pixel");
    true
}

/// Flips bytes (and sometimes truncates) `base` many times, decoding each variant through `module`.
fn mutate_and_decode(module: u32, base: &[u8], from: usize, rounds: usize, seed: u32) {
    let mut rng = Rng(seed);
    for _ in 0..rounds {
        let mut m = base.to_vec();
        for _ in 0..1 + rng.below(4) {
            let at = from + rng.below(m.len() - from);
            m[at] = rng.next() as u8;
        }
        if rng.below(4) == 0 {
            m.truncate(from + rng.below(m.len() - from + 1));
        }
        assert_refused_or_sane("mutated file", &capped(module, &m, 0));
    }
}

fn info32(width: i32, height: i32, alpha_bits: i32) -> GimexInfo {
    let mut i = GimexInfo::new(GINFO_SIZE);
    i.width = width;
    i.height = height;
    i.bpp = 32;
    i.source_bpp = 32;
    i.alpha_bits = alpha_bits;
    i.channel_bits = [8, 8, 8];
    i
}

fn info8(width: i32, height: i32, source_bpp: i32, palette: &[u32]) -> GimexInfo {
    let mut i = GimexInfo::new(GINFO_SIZE);
    i.width = width;
    i.height = height;
    i.bpp = 8;
    i.source_bpp = source_bpp;
    i.palette_count = palette.len() as i32;
    i.palette[..palette.len()].copy_from_slice(palette);
    i.channel_bits = [8, 8, 8];
    i
}

/// Opaque palette entries (0xAARRGGBB) with distinct colors.
fn opaque_palette(n: usize, seed: u32) -> Vec<u32> {
    let mut rng = Rng(seed);
    (0..n).map(|_| 0xFF00_0000 | (rng.next() & 0x00FF_FFFF)).collect()
}

/// BGRA pixels; alpha 255 unless `alpha`.
fn bgra(n: usize, alpha: bool, seed: u32) -> Vec<u8> {
    let mut rng = Rng(seed);
    let mut v = rng.bytes(n * 4);
    if !alpha {
        v.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
    }
    v
}

// ---------------------------------------------------------------------------------------------
// GIF
// ---------------------------------------------------------------------------------------------

/// A hand-built GIF: logical screen, optional global map, then blocks, then the trailer.
fn gif_file(width: u16, height: u16, global: Option<&[[u8; 3]]>, bg: u8, blocks: &[Vec<u8>]) -> Vec<u8> {
    let mut g = b"GIF89a".to_vec();
    g.extend_from_slice(&width.to_le_bytes());
    g.extend_from_slice(&height.to_le_bytes());
    match global {
        Some(map) => {
            let bits = (map.len().max(2) as u32).next_power_of_two().trailing_zeros() as u8;
            g.extend_from_slice(&[0x80 | ((bits - 1) << 4) | (bits - 1), bg, 0]);
            for i in 0..1usize << bits {
                g.extend_from_slice(map.get(i).unwrap_or(&[0, 0, 0]));
            }
        }
        None => g.extend_from_slice(&[0x70, bg, 0]),
    }
    for b in blocks {
        g.extend_from_slice(b);
    }
    g.push(0x3B);
    g
}

/// A graphic control extension.
fn gce(disposal: u8, transparent: Option<u8>, delay: u16) -> Vec<u8> {
    let d = delay.to_le_bytes();
    vec![0x21, 0xF9, 4, (disposal << 2) | u8::from(transparent.is_some()), d[0], d[1], transparent.unwrap_or(0), 0]
}

/// LZW codes of `width` bits, packed least significant bit first, as 255-byte sub-blocks.
fn lzw_blocks(min_code: u8, codes: &[u32], width: u32) -> Vec<u8> {
    let mut packed = Vec::new();
    let (mut acc, mut n) = (0u64, 0u32);
    for &c in codes {
        acc |= u64::from(c) << n;
        n += width;
        while n >= 8 {
            packed.push(acc as u8);
            acc >>= 8;
            n -= 8;
        }
    }
    if n > 0 {
        packed.push(acc as u8);
    }
    let mut out = vec![min_code];
    for chunk in packed.chunks(255) {
        out.push(chunk.len() as u8);
        out.extend_from_slice(chunk);
    }
    out.push(0);
    out
}

/// Image data with 9-bit codes that never grow: a clear code every 100 literals keeps the table
/// far below the width change, so every pixel is its own literal code.
fn lzw_literal(pixels: &[u8]) -> Vec<u8> {
    let mut codes = vec![256];
    for (i, &p) in pixels.iter().enumerate() {
        if i > 0 && i % 100 == 0 {
            codes.push(256);
        }
        codes.push(u32::from(p));
    }
    codes.push(257);
    lzw_blocks(8, &codes, 9)
}

/// An image descriptor (no local map) followed by `data`.
fn image_block(left: u16, top: u16, width: u16, height: u16, interlaced: bool, data: Vec<u8>) -> Vec<u8> {
    let mut b = vec![0x2C];
    for v in [left, top, width, height] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.push(if interlaced { 0x40 } else { 0 });
    b.extend(data);
    b
}

const FOUR: [[u8; 3]; 4] = [[0, 0, 0], [255, 0, 0], [0, 255, 0], [0, 0, 255]];

/// Only the two GIF signatures score.
#[test]
fn gif_probe() {
    assert_eq!(gif::is(b"GIF87a...."), 100);
    assert_eq!(gif::is(b"GIF89a"), 100);
    for no in [&b"GIF88a"[..], b"GIF8", b"", b"gif89a"] {
        assert_eq!(gif::is(no), 0);
    }
}

/// The writer and the reader agree at every color depth: pixels, palette, size and depth come
/// back; with neither frame rate nor transparency there is no control block and the rate reads 15.
#[test]
fn gif_round_trip_every_depth() {
    for bits in [1, 2, 4, 8] {
        let colors = 1usize << bits;
        let palette = opaque_palette(colors, bits as u32 + 1);
        let (w, h) = (13, 7);
        let mut rng = Rng(77 + bits as u32);
        let pixels: Vec<u8> = (0..w * h).map(|_| rng.below(colors) as u8).collect();
        let info = info8(w as i32, h as i32, bits, &palette);
        let mut out = Vec::new();
        let mut gw = GifWriter::open(&mut out);
        assert!(gw.write(&mut out, &info, &pixels, w as i32));
        gw.close(&mut out);
        let img = gif::decode(&out, 0).expect("decodes");
        assert_eq!((img.info.width, img.info.height, img.info.bpp, img.info.source_bpp), (13, 7, 8, bits));
        assert_eq!(img.info.palette_count, colors as i32);
        assert_eq!(&img.info.palette[..colors], &palette[..], "bits {bits}");
        assert_eq!(img.pixels, pixels, "bits {bits}");
        assert_eq!((img.info.alpha_bits, img.info.frame_rate), (0, 15.0));
    }
}

/// Transparency: the first palette entry with alpha <= 63 becomes the transparent index; every
/// pixel whose entry is that clear maps to it, and it reads back with alpha 0.
#[test]
fn gif_transparency_round_trip() {
    let mut palette = opaque_palette(16, 9);
    palette[3] &= 0x00FF_FFFF;
    palette[5] = (palette[5] & 0x00FF_FFFF) | 0x2000_0000;
    let mut info = info8(8, 4, 4, &palette);
    info.alpha_bits = 8;
    let pixels: Vec<u8> = (0..32).map(|i| [1, 3, 5, 9][i % 4]).collect();
    let mut out = Vec::new();
    let mut gw = GifWriter::open(&mut out);
    assert!(gw.write(&mut out, &info, &pixels, 8));
    gw.close(&mut out);
    let img = gif::decode(&out, 0).unwrap();
    let expect: Vec<u8> = pixels.iter().map(|&p| if p == 5 { 3 } else { p }).collect();
    assert_eq!(img.pixels, expect);
    assert_eq!(img.info.palette[3] >> 24, 0);
    assert_eq!(img.info.palette[1] >> 24, 0xFF);
    assert_eq!(img.info.alpha_bits, 1);
    assert_eq!(img.info.frame_rate, 10.0, "a transparent frame gets a 10/100 s delay");
}

/// The frame rate is stored as a delay of `100 / rate + 0.5` hundredths, truncated, and read back as
/// `100 / delay`.
#[test]
fn gif_frame_rate_round_trip() {
    for (rate, back) in [(25.0f32, 25.0f32), (10.0, 10.0), (3.0, 100.0 / 33.0)] {
        let mut info = info8(2, 2, 1, &opaque_palette(2, 1));
        info.frame_rate = rate;
        let mut out = Vec::new();
        let mut gw = GifWriter::open(&mut out);
        assert!(gw.write(&mut out, &info, &[0, 1, 1, 0], 2));
        gw.close(&mut out);
        assert_eq!(gif::decode(&out, 0).unwrap().info.frame_rate, back, "rate {rate}");
    }
}

/// Two frames with a rate: each control block disposes to the background, so frame 1 is the
/// background with only the second frame drawn at its origin. A frame past the last is None.
#[test]
fn gif_multi_frame_round_trip() {
    let palette = opaque_palette(4, 2);
    let mut first = info8(4, 4, 2, &palette);
    first.frame_rate = 10.0;
    let mut second = info8(2, 2, 2, &palette);
    second.frame_rate = 10.0;
    second.origin = [1, 2];
    let mut out = Vec::new();
    let mut gw = GifWriter::open(&mut out);
    assert!(gw.write(&mut out, &first, &[1; 16], 4));
    assert!(gw.write(&mut out, &second, &[2, 3, 3, 2], 2));
    gw.close(&mut out);
    let mut s = av_image::stream::GStream::new(&out, StreamKind::File);
    assert_eq!(gif::frame_count(&mut s), 2);
    assert_eq!(gif::decode(&out, 0).unwrap().pixels, [1; 16]);
    let f1 = gif::decode(&out, 1).unwrap();
    #[rustfmt::skip]
    let expect = [
        0, 0, 0, 0,
        0, 0, 0, 0,
        0, 2, 3, 0,
        0, 3, 2, 0,
    ];
    assert_eq!(f1.pixels, expect);
    assert_eq!(f1.info.frame, 1);
    assert!(gif::decode(&out, 2).is_none());
}

/// A later frame larger than the first grows the logical screen; deep frames are refused.
#[test]
fn gif_writer_screen_growth_and_refusals() {
    let palette = opaque_palette(2, 3);
    let mut out = Vec::new();
    let mut gw = GifWriter::open(&mut out);
    assert!(gw.write(&mut out, &info8(2, 2, 1, &palette), &[0, 1, 1, 0], 2));
    assert!(gw.write(&mut out, &info8(5, 3, 1, &palette), &[1; 15], 5));
    gw.close(&mut out);
    let img = gif::decode(&out, 1).unwrap();
    assert_eq!((img.info.width, img.info.height), (5, 3));

    let mut out = Vec::new();
    let mut gw = GifWriter::open(&mut out);
    assert!(!gw.write(&mut out, &info32(2, 2, 0), &[0; 16], 8));
    assert_eq!(out, b"GIF87a", "nothing is written for a refused frame");
}

/// Interlaced rows arrive in pass order 0, 4 | 2, 6 | 1, 3, 5, 7 and land on their logical rows.
#[test]
fn gif_interlaced_rows_are_reordered() {
    let (w, h) = (3usize, 8usize);
    let logical: Vec<u8> = (0..w * h).map(|i| (i / w) as u8).collect();
    let mut stream = Vec::new();
    for row in [0, 4, 2, 6, 1, 3, 5, 7] {
        stream.extend_from_slice(&logical[row * w..row * w + w]);
    }
    let pal: Vec<[u8; 3]> = (0..8).map(|i| [i * 30, 0, 0]).collect();
    let file = gif_file(3, 8, Some(&pal), 0, &[image_block(0, 0, 3, 8, true, lzw_literal(&stream))]);
    let img = gif::decode(&file, 0).unwrap();
    assert_eq!(img.info.variant, 1, "the interlace flag is reported");
    assert_eq!(img.pixels, logical);
}

/// Composition: frames before the one asked for are drawn when their disposal is "leave"
/// (1) and erased when it is "restore background" (2) or unspecified (0).
#[test]
fn gif_disposal_composition() {
    let base = image_block(0, 0, 4, 4, false, lzw_literal(&[1; 16]));
    let patch = image_block(1, 1, 2, 2, false, lzw_literal(&[2; 4]));
    #[rustfmt::skip]
    let kept = [
        1, 1, 1, 1,
        1, 2, 2, 1,
        1, 2, 2, 1,
        1, 1, 1, 1,
    ];
    #[rustfmt::skip]
    let erased = [
        0, 0, 0, 0,
        0, 2, 2, 0,
        0, 2, 2, 0,
        0, 0, 0, 0,
    ];
    for (first, expect) in [(Some(gce(1, None, 0)), kept), (Some(gce(2, None, 0)), erased), (None, erased)] {
        let mut blocks = Vec::new();
        blocks.extend(first.clone());
        blocks.push(base.clone());
        blocks.push(patch.clone());
        let file = gif_file(4, 4, Some(&FOUR), 0, &blocks);
        assert_eq!(gif::decode(&file, 0).unwrap().pixels, [1; 16]);
        assert_eq!(gif::decode(&file, 1).unwrap().pixels, expect, "{first:?}");
    }
}

/// A control block with a transparent index: those pixels are not stored (the screen is filled with
/// that index first), the entry reads with alpha 0, the delay gives the rate.
#[test]
fn gif_handmade_transparency_and_delay() {
    let px = [0, 3, 3, 1];
    let file = gif_file(2, 2, Some(&FOUR), 0, &[gce(0, Some(3), 50), image_block(0, 0, 2, 2, false, lzw_literal(&px))]);
    let img = gif::decode(&file, 0).unwrap();
    assert_eq!(img.pixels, px);
    assert_eq!(img.info.palette[3], 0x0000_00FF);
    assert_eq!(img.info.palette[1], 0xFFFF_0000);
    assert_eq!((img.info.alpha_bits, img.info.frame_rate), (1, 2.0));
}

/// Without a global map the palette is a gray ramp; comment extensions are skipped.
#[test]
fn gif_gray_ramp_and_comment_blocks() {
    let comment = vec![0x21, 0xFE, 5, b'h', b'e', b'l', b'l', b'o', 0];
    let file = gif_file(3, 1, None, 0, &[comment, image_block(0, 0, 3, 1, false, lzw_literal(&[7, 200, 0]))]);
    let img = gif::decode(&file, 0).expect("the comment is skipped");
    assert_eq!(img.pixels, [7, 200, 0]);
    for i in [0usize, 7, 128, 255] {
        let g = i as u32;
        assert_eq!(img.info.palette[i], 0xFF00_0000 | g << 16 | g << 8 | g);
    }
}

/// A file needs its trailer: no strict prefix of a valid file has any frame.
#[test]
fn gif_every_prefix_without_trailer_has_no_frames() {
    let palette = opaque_palette(16, 4);
    let mut info = info8(9, 9, 4, &palette);
    info.frame_rate = 5.0;
    let pixels: Vec<u8> = (0..81).map(|i| (i % 16) as u8).collect();
    let mut out = Vec::new();
    let mut gw = GifWriter::open(&mut out);
    assert!(gw.write(&mut out, &info, &pixels, 9));
    gw.close(&mut out);
    for cut in 0..out.len() {
        let mut s = av_image::stream::GStream::new(&out[..cut], StreamKind::File);
        assert_eq!(gif::frame_count(&mut s), 0, "cut {cut}");
        assert!(gif::decode(&out[..cut], 0).is_none());
    }
    assert_eq!(gif::decode(&out, 0).unwrap().pixels, pixels);
}

/// Damaged LZW data: codes past the table, a stream that ends without its end code, a code size
/// over 12 bits, and data blocks cut short. None of these panic; a frame that does decode has the
/// screen's size.
#[test]
fn gif_corrupt_code_streams() {
    let streams = [
        lzw_blocks(8, &[256, 1, 400, 401, 257], 9),
        lzw_blocks(8, &[256, 1, 2], 9),
        lzw_blocks(8, &[], 9),
        lzw_blocks(2, &[4, 1, 7, 7, 7, 7, 7, 5], 3),
        lzw_blocks(12, &[4096, 1, 257], 13),
        vec![8, 200, 1, 2, 3],
        vec![8],
        vec![0, 1, 0x55, 0],
    ];
    for (i, data) in streams.into_iter().enumerate() {
        let file = gif_file(4, 4, Some(&FOUR), 0, &[image_block(0, 0, 4, 4, false, data)]);
        if let Some(img) = capped(Module::Gif as u32, &file, 0) {
            assert_eq!(img.pixels.len(), 16, "stream {i}");
        }
    }
}

/// Degenerate geometry: an empty screen, a frame bigger than the screen, a frame placed far
/// outside it. Nothing writes outside the frame buffer.
#[test]
fn gif_degenerate_geometry() {
    let cases = [
        gif_file(0, 0, Some(&FOUR), 0, &[image_block(0, 0, 0, 0, false, lzw_literal(&[]))]),
        gif_file(0, 3, Some(&FOUR), 0, &[image_block(0, 0, 2, 2, false, lzw_literal(&[1; 4]))]),
        gif_file(2, 2, Some(&FOUR), 0, &[image_block(0, 0, 6, 6, false, lzw_literal(&[1; 36]))]),
        gif_file(2, 2, Some(&FOUR), 0, &[image_block(60000, 60000, 2, 2, false, lzw_literal(&[1; 4]))]),
        gif_file(2, 2, Some(&FOUR), 0, &[image_block(0, 0, 2, 8, true, lzw_literal(&[1; 16]))]),
    ];
    for (i, file) in cases.iter().enumerate() {
        if let Some(img) = gif::decode(file, 0) {
            assert_eq!(img.pixels.len(), (img.info.width * img.info.height) as usize, "case {i}");
        }
    }
}

/// An unknown block type, or a control block without its data, ends the walk with no frames.
#[test]
fn gif_unknown_blocks_have_no_frames() {
    let img = image_block(0, 0, 2, 2, false, lzw_literal(&[1; 4]));
    for bad in [vec![0x99], vec![0x21, 0xF9]] {
        let file = gif_file(2, 2, Some(&FOUR), 0, &[img.clone(), bad]);
        let mut s = av_image::stream::GStream::new(&file, StreamKind::File);
        assert_eq!(gif::frame_count(&mut s), 0);
        assert!(gif::decode(&file, 0).is_none());
    }
}

/// Random corruption of written and hand-built GIFs never panics.
#[test]
fn gif_mutation_fuzz() {
    let palette = opaque_palette(256, 5);
    let mut info = info8(16, 16, 8, &palette);
    info.alpha_bits = 0;
    info.frame_rate = 12.0;
    let mut out = Vec::new();
    let mut gw = GifWriter::open(&mut out);
    assert!(gw.write(&mut out, &info, &Rng(1).bytes(256), 16));
    assert!(gw.write(&mut out, &info, &Rng(2).bytes(256), 16));
    gw.close(&mut out);
    mutate_and_decode(Module::Gif as u32, &out, 6, 1500, 0x61F0_0001);
    let hand =
        gif_file(4, 8, Some(&FOUR), 0, &[gce(1, Some(2), 3), image_block(0, 0, 4, 8, true, lzw_literal(&[1; 32]))]);
    mutate_and_decode(Module::Gif as u32, &hand, 6, 1500, 0x61F0_0002);
}

// ---------------------------------------------------------------------------------------------
// TGA
// ---------------------------------------------------------------------------------------------

/// A hand-built TGA: 18-byte header, image id, colormap, pixel data.
#[allow(clippy::too_many_arguments)]
fn tga_file(
    image_type: u8,
    bpp: u8,
    desc: u8,
    w: u16,
    h: u16,
    cmap: Option<(u16, u16, u8, &[u8])>,
    data: &[u8],
) -> Vec<u8> {
    let id = b"corpus";
    let mut f = vec![id.len() as u8, u8::from(cmap.is_some()), image_type];
    let (first, len, bits, map) = cmap.unwrap_or((0, 0, 0, &[]));
    f.extend_from_slice(&first.to_le_bytes());
    f.extend_from_slice(&len.to_le_bytes());
    f.push(bits);
    f.extend_from_slice(&[0, 0, 0, 0]);
    f.extend_from_slice(&w.to_le_bytes());
    f.extend_from_slice(&h.to_le_bytes());
    f.extend_from_slice(&[bpp, desc]);
    f.extend_from_slice(id);
    f.extend_from_slice(map);
    f.extend_from_slice(data);
    f
}

/// Rows of `px`-byte pixels as TGA RLE packets that never cross a row: runs become run packets,
/// everything else raw packets, each at most 128 pixels.
fn tga_rle(data: &[u8], px: usize, width: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for row in data.chunks(px * width) {
        let pixels: Vec<&[u8]> = row.chunks(px).collect();
        let mut i = 0;
        while i < pixels.len() {
            let mut run = 1;
            while i + run < pixels.len() && run < 128 && pixels[i + run] == pixels[i] {
                run += 1;
            }
            if run > 1 {
                out.push(0x80 | (run - 1) as u8);
                out.extend_from_slice(pixels[i]);
                i += run;
            } else {
                let mut n = 1;
                while i + n < pixels.len() && n < 128 && pixels[i + n] != pixels[i + n - 1] {
                    n += 1;
                }
                out.push((n - 1) as u8);
                for p in &pixels[i..i + n] {
                    out.extend_from_slice(p);
                }
                i += n;
            }
        }
    }
    out
}

/// Reverses the row order of `data` (bottom-up file rows to top-down image rows).
fn flip_rows(data: &[u8], row: usize) -> Vec<u8> {
    data.chunks(row).rev().flatten().copied().collect()
}

/// Probing: impossible headers 0, implausible ones 60, else 100.
#[test]
fn tga_probe_scores() {
    let good = tga_file(2, 24, 0, 4, 4, None, &[0; 48]);
    assert_eq!(tga::is(&good), 100);
    let mut big = good.clone();
    big[12..14].copy_from_slice(&5000u16.to_le_bytes());
    assert_eq!(tga::is(&big), 60, "wider than 4096");
    for (at, v) in [(1, 2u8), (2, 4), (2, 12), (16, 12), (16, 33)] {
        let mut bad = good.clone();
        bad[at] = v;
        assert_eq!(tga::is(&bad), 0, "byte {at} = {v}");
    }
    assert_eq!(tga::is(&good[..17]), 100, "a short header reads as zeros past the end");
    assert_eq!(tga::is(&[]), 0);
}

/// 24-bit true color, bottom-up (the default) and top-down, comes out top-down B, G, R, 255.
#[test]
fn tga_24_bit_both_row_orders() {
    let (w, h) = (5usize, 3usize);
    let rows: Vec<u8> = Rng(24).bytes(w * h * 3);
    let expect: Vec<u8> = rows.chunks(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    let top_down = tga::decode(&tga_file(2, 24, 0x20, 5, 3, None, &rows)).unwrap();
    assert_eq!(top_down.pixels, expect);
    let bottom_up = tga::decode(&tga_file(2, 24, 0, 5, 3, None, &flip_rows(&rows, w * 3))).unwrap();
    assert_eq!(bottom_up.pixels, expect);
    assert_eq!((bottom_up.info.bpp, bottom_up.info.source_bpp, bottom_up.info.alpha_bits), (32, 24, 0));
}

/// 32-bit pixels keep their alpha and report 8 alpha bits.
#[test]
fn tga_32_bit_keeps_alpha() {
    let data = Rng(32).bytes(4 * 4 * 4);
    let img = tga::decode(&tga_file(2, 32, 0x28, 4, 4, None, &data)).unwrap();
    assert_eq!(img.pixels, data);
    assert_eq!(img.info.alpha_bits, 8);
}

/// 15/16-bit pixels expand each 5-bit channel with `v * 255 / 31` (floor); alpha reads 255.
#[test]
fn tga_16_bit_expansion() {
    let values: Vec<u16> = vec![0x0000, 0x7FFF, 0x8000, 0x001F, 0x03E0, 0x7C00, 0x1234, 0xFFFF];
    let data: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    for (bpp, desc) in [(16u8, 0x21u8), (15, 0x20)] {
        let img = tga::decode(&tga_file(2, bpp, desc, 8, 1, None, &data)).unwrap();
        assert_eq!((img.info.source_bpp, img.info.channel_bits, img.info.alpha_bits), (15, [5, 5, 5], 0));
        for (i, v) in values.iter().enumerate() {
            let c = |s: u16| ((u32::from(v >> s) & 31) * 255 / 31) as u8;
            assert_eq!(&img.pixels[i * 4..i * 4 + 4], &[c(0), c(5), c(10), 255], "{v:#06x}");
        }
    }
}

/// 8-bit images: gray (type 3) gets a gray ramp; colormapped (type 1) reads 16, 24 and 32-bit maps
/// at their first index; pixels stay indices.
#[test]
fn tga_8_bit_gray_and_colormapped() {
    let px: Vec<u8> = (0..12).collect();
    let gray = tga::decode(&tga_file(3, 8, 0x20, 4, 3, None, &px)).unwrap();
    assert_eq!(gray.pixels, px);
    assert_eq!((gray.info.bpp, gray.info.palette_count), (8, 256));
    assert_eq!(gray.info.palette[9], 0xFF09_0909);

    let map24: Vec<u8> = (0..12u8).flat_map(|i| [i, i * 2, i * 3]).collect();
    let img = tga::decode(&tga_file(1, 8, 0x20, 4, 3, Some((2, 12, 24, &map24)), &px)).unwrap();
    assert_eq!((img.info.palette_start, img.info.palette_count), (2, 12));
    assert_eq!(img.info.palette[2 + 5], 0xFF00_0000 | 15 << 16 | 10 << 8 | 5);
    assert_eq!(img.pixels, px);

    let map32: Vec<u8> = (0..4u8).flat_map(|i| [i, 1, 2, i * 60]).collect();
    let img = tga::decode(&tga_file(1, 8, 0x20, 4, 3, Some((0, 4, 32, &map32)), &px)).unwrap();
    assert_eq!(img.info.alpha_bits, 8);
    assert_eq!(img.info.palette[3], 180 << 24 | 2 << 16 | 1 << 8 | 3);

    let map16: Vec<u8> = [0x7FFFu16, 0x001F].iter().flat_map(|v| v.to_le_bytes()).collect();
    let img = tga::decode(&tga_file(1, 8, 0x20, 4, 3, Some((0, 2, 16, &map16)), &px)).unwrap();
    assert_eq!(&img.info.palette[..2], &[0xFFFF_FFFF, 0xFF00_00FF]);
}

/// RLE images (types 9, 10, 11) decode to exactly what the raw ones do, at every depth.
#[test]
fn tga_rle_matches_raw_at_every_depth() {
    let (w, h) = (37usize, 5usize);
    let map: Vec<u8> = (0..=255u8).flat_map(|i| [i, 255 - i, i / 2]).collect();
    for (raw_type, rle_type, bpp, cmap) in [
        (2u8, 10u8, 32u8, None),
        (2, 10, 24, None),
        (2, 10, 16, None),
        (3, 11, 8, None),
        (1, 9, 8, Some((0u16, 256u16, 24u8, &map[..]))),
    ] {
        let px = usize::from(bpp.div_ceil(8));
        let mut rng = Rng(u32::from(bpp) * 7 + u32::from(rle_type));
        // Runs of repeated pixels mixed with noise.
        let mut data = Vec::new();
        while data.len() < w * h * px {
            let p = rng.bytes(px);
            for _ in 0..1 + rng.below(6) {
                data.extend_from_slice(&p);
            }
        }
        data.truncate(w * h * px);
        let raw = tga::decode(&tga_file(raw_type, bpp, 0x20, w as u16, h as u16, cmap, &data)).unwrap();
        let packed = tga_rle(&data, px, w);
        let rle = tga::decode(&tga_file(rle_type, bpp, 0x20, w as u16, h as u16, cmap, &packed)).unwrap();
        assert_eq!(rle.info.compression, 1);
        assert_eq!(rle.pixels, raw.pixels, "bpp {bpp} type {rle_type}");
        assert_eq!(rle.info.palette, raw.info.palette);
    }
}

/// The writer's choices round trip through the reader: 32-bit with alpha, opaque 32-bit (stored as
/// 24), 5-5-5 channels (stored as 16), gray and colormapped 8-bit, raw and RLE.
#[test]
fn tga_writer_round_trips() {
    let (w, h) = (9i32, 6i32);
    let n = (w * h) as usize;
    let gray: Vec<u32> = (0..256u32).map(|i| 0xFF00_0000 | i << 16 | i << 8 | i).collect();
    let color = opaque_palette(16, 6);
    let mut rng = Rng(66);
    let idx16: Vec<u8> = (0..n).map(|_| rng.below(16) as u8).collect();
    let idx256 = rng.bytes(n);
    let c5 = |c: u32| (c * 255 / 31) as u8;
    let px555: Vec<u8> =
        (0..n).flat_map(|i| [c5(i as u32 % 32), c5((i as u32 * 3) % 32), c5((i as u32 * 7) % 32), 255]).collect();
    for rle in [0, 1] {
        let mut cases: Vec<(GimexInfo, Vec<u8>, i32)> = Vec::new();
        cases.push((info32(w, h, 8), bgra(n, true, 1), w * 4));
        cases.push((info32(w, h, 0), bgra(n, false, 2), w * 4));
        let mut i555 = info32(w, h, 0);
        i555.channel_bits = [5, 5, 5];
        cases.push((i555, px555.clone(), w * 4));
        cases.push((info8(w, h, 8, &gray), idx256.clone(), w));
        cases.push((info8(w, h, 4, &color), idx16.clone(), w));
        for (k, (mut info, pixels, stride)) in cases.into_iter().enumerate() {
            info.compression = rle;
            let mut out = Vec::new();
            assert!(tga::write(&mut out, &info, &pixels, stride), "case {k}");
            let back = tga::decode(&out).unwrap();
            assert_eq!(back.info.compression, rle, "case {k}");
            assert_eq!(back.pixels, pixels, "case {k} rle {rle}");
            if info.bpp == 8 {
                let count = info.palette_count as usize;
                assert_eq!(&back.info.palette[..count], &info.palette[..count], "case {k}");
            }
        }
    }
}

/// Every prefix of an RLE file decodes without panicking; the full file gives the image.
#[test]
fn tga_truncated_rle_every_prefix() {
    let data = bgra(64, true, 3);
    let file = tga_file(10, 32, 0x28, 8, 8, None, &tga_rle(&data, 4, 8));
    for cut in 0..file.len() {
        assert_refused_or_sane(&format!("tga prefix {cut}"), &capped(Module::Tga as u32, &file[..cut], 0));
    }
    assert_eq!(tga::decode(&file).unwrap().pixels, data);
}

/// Hostile headers: a colormap far past entry 255, a huge image id, packets that run past the
/// image, a negative-looking origin. None reads or writes outside its buffers.
#[test]
fn tga_hostile_headers() {
    let map = vec![0xAB; 3 * 400];
    let mut cases = vec![
        tga_file(1, 8, 0, 4, 4, Some((300, 400, 24, &map)), &[1; 16]),
        tga_file(1, 8, 0, 4, 4, Some((0xFFFF, 0xFFFF, 32, &map)), &[1; 16]),
        tga_file(10, 32, 0, 2, 2, None, &[0xFF, 1, 2, 3, 4, 0xFF, 5, 6, 7, 8]),
        tga_file(9, 8, 0, 3, 3, None, &[0x7F; 300]),
        tga_file(2, 24, 0x30, 3, 3, None, &[9; 27]),
    ];
    let mut id = tga_file(2, 24, 0, 1, 1, None, &[1, 2, 3]);
    id[0] = 255;
    cases.push(id);
    // Per case: `None` when the decoder refuses it, else the (width, height, bpp) of the image it
    // yields. Cases 0, 2, 3 and 4 (a colormap past entry 255, packets that run past the image, a
    // top-right origin) still give an image of the header's declared size; case 1 (a colormap of
    // 65535 entries) and case 5 (an id length larger than the file) are refused.
    let expect: [Option<(i32, i32, i32)>; 6] =
        [Some((4, 4, 8)), None, Some((2, 2, 32)), Some((3, 3, 8)), Some((3, 3, 32)), None];
    for (i, file) in cases.iter().enumerate() {
        let img = capped(Module::Tga as u32, file, 0);
        let got = img.as_ref().map(|m| (m.info.width, m.info.height, m.info.bpp));
        assert_eq!(got, expect[i], "tga case {i}");
        assert_refused_or_sane(&format!("tga case {i}"), &img);
    }
    // The 24-bit true-colour case is decoded to B, G, R, 255 per pixel, not left zero-filled.
    let img = capped(Module::Tga as u32, &cases[4], 0).unwrap();
    assert!(img.pixels.chunks(4).all(|p| p == [9, 9, 9, 255]));
}

/// Random corruption of TGA files never panics.
#[test]
fn tga_mutation_fuzz() {
    let data = bgra(100, true, 4);
    let mut info = info8(10, 10, 4, &opaque_palette(16, 8));
    info.compression = 1;
    let mut colormapped = Vec::new();
    assert!(tga::write(&mut colormapped, &info, &Rng(5).bytes(100).iter().map(|b| b & 15).collect::<Vec<_>>(), 10));
    for (k, base) in [tga_file(10, 32, 0x28, 10, 10, None, &tga_rle(&data, 4, 10)), colormapped].iter().enumerate() {
        mutate_and_decode(Module::Tga as u32, base, 0, 1500, 0x76A0_0000 + k as u32);
    }
}

// ---------------------------------------------------------------------------------------------
// BMP
// ---------------------------------------------------------------------------------------------

/// A BITMAPINFOHEADER (40 bytes) for the given fields.
fn dib40(w: i32, h: i32, bpp: u16, compression: u32, colors: u32) -> Vec<u8> {
    let mut d = Vec::new();
    for v in [40u32, w as u32, h as u32] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    d.extend_from_slice(&1u16.to_le_bytes());
    d.extend_from_slice(&bpp.to_le_bytes());
    for v in [compression, 0, 2835, 2835, colors, 0] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    d
}

/// A BMP file: file header, `dib` (header plus any masks), palette, pixel data.
fn bmp_file(dib: &[u8], palette: &[u8], data: &[u8]) -> Vec<u8> {
    let off = 14 + dib.len() + palette.len();
    let mut f = b"BM".to_vec();
    f.extend_from_slice(&((off + data.len()) as u32).to_le_bytes());
    f.extend_from_slice(&[0, 0, 0, 0]);
    f.extend_from_slice(&(off as u32).to_le_bytes());
    f.extend_from_slice(dib);
    f.extend_from_slice(palette);
    f.extend_from_slice(data);
    f
}

/// Rows packed at `bits` per pixel, padded to 4 bytes, bottom row first.
fn bmp_rows(pixels: &[u8], width: usize, bits: usize) -> Vec<u8> {
    let stride = (bits * width).div_ceil(32) * 4;
    let mut out = Vec::new();
    for row in pixels.chunks(width).rev() {
        let mut r = vec![0u8; stride];
        for (x, &p) in row.iter().enumerate() {
            match bits {
                1 => r[x / 8] |= (p & 1) << (7 - x % 8),
                4 => r[x / 2] |= (p & 15) << if x % 2 == 0 { 4 } else { 0 },
                _ => r[x] = p,
            }
        }
        out.extend(r);
    }
    out
}

#[test]
fn bmp_probe() {
    assert_eq!(bmp::is(b"BM"), 100);
    for no in [&b"BA"[..], b"B", b"", b"MB"] {
        assert_eq!(bmp::is(no), 0);
    }
}

/// 1, 4 and 8-bit palette images: indices come back, palettes with all-zero alpha read opaque.
#[test]
fn bmp_palette_depths() {
    for bits in [1u16, 4, 8] {
        let colors = 1usize << bits;
        let (w, h) = (11usize, 3usize);
        let mut rng = Rng(u32::from(bits));
        let pixels: Vec<u8> = (0..w * h).map(|_| rng.below(colors) as u8).collect();
        let pal: Vec<u8> = (0..colors).flat_map(|i| [i as u8, (i * 3) as u8, (i * 7) as u8, 0]).collect();
        let file = bmp_file(&dib40(w as i32, h as i32, bits, 0, 0), &pal, &bmp_rows(&pixels, w, bits.into()));
        let img = bmp::decode(&file).unwrap();
        assert_eq!((img.info.bpp, img.info.source_bpp, img.info.palette_count), (8, i32::from(bits), colors as i32));
        assert_eq!(img.pixels, pixels, "bits {bits}");
        let i = colors - 1;
        assert_eq!(
            img.info.palette[i],
            0xFF00_0000 | ((i * 7) as u32 & 0xFF) << 16 | ((i * 3) as u32 & 0xFF) << 8 | i as u32
        );
        assert_eq!(img.info.alpha_bits, 0);
    }
}

/// 16-bit BI_RGB is 5-5-5 scaled with `(v * 255 + 16) / 31`; 32-bit BI_RGB keeps the channels and
/// forces alpha to 255; 24-bit copies B, G, R.
#[test]
fn bmp_true_color_depths() {
    let values: Vec<u16> = vec![0, 0x7FFF, 0x001F, 0x03E0, 0x7C00, 0x2A55];
    let data: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    let img = bmp::decode(&bmp_file(&dib40(6, 1, 16, 0, 0), &[], &data)).unwrap();
    assert_eq!((img.info.source_bpp, img.info.channel_bits), (15, [5, 5, 5]));
    for (i, v) in values.iter().enumerate() {
        let c = |s: u16| ((u32::from(v >> s) & 31) * 255 + 16) / 31;
        let want = [c(0), c(5), c(10), 255].map(|x| x as u8);
        assert_eq!(&img.pixels[i * 4..i * 4 + 4], &want, "{v:#06x}");
    }

    let px32 = bgra(6, true, 9);
    let img = bmp::decode(&bmp_file(&dib40(3, 2, 32, 0, 0), &[], &flip_rows(&px32, 12))).unwrap();
    let opaque: Vec<u8> = px32.chunks(4).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    assert_eq!(img.pixels, opaque);

    let px24 = Rng(24).bytes(3 * 2 * 3);
    let rows: Vec<u8> = px24.chunks(9).rev().flat_map(|r| r.iter().copied().chain([0, 0, 0])).collect();
    let img = bmp::decode(&bmp_file(&dib40(3, 2, 24, 0, 0), &[], &rows)).unwrap();
    let want: Vec<u8> = px24.chunks(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    assert_eq!(img.pixels, want);
}

/// A negative height is a top-down file of the same image.
#[test]
fn bmp_negative_height_is_top_down() {
    let px: Vec<u8> = (0..20).collect();
    let pal: Vec<u8> = (0..=255u8).flat_map(|i| [i, i, i, 0]).collect();
    let up = bmp::decode(&bmp_file(&dib40(5, 4, 8, 0, 256), &pal, &bmp_rows(&px, 5, 8))).unwrap();
    let top_rows: Vec<u8> = px.chunks(5).flat_map(|r| r.iter().copied().chain([0, 0, 0])).collect();
    let down = bmp::decode(&bmp_file(&dib40(5, -4, 8, 0, 256), &pal, &top_rows)).unwrap();
    assert_eq!(down.info.height, 4);
    assert_eq!(up.pixels, px);
    assert_eq!(down.pixels, px);
}

/// BI_BITFIELDS 5-6-5 and a V4 header with an alpha mask: channels scale by their mask widths and
/// the V4 alpha is kept.
#[test]
fn bmp_bitfields_and_v4_alpha() {
    let mut dib = dib40(3, 1, 16, 3, 0);
    for m in [0xF800u32, 0x07E0, 0x001F] {
        dib.extend_from_slice(&m.to_le_bytes());
    }
    let values = [0xFFFFu16, 0x07E0, 0x8010];
    let data: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).chain([0, 0]).collect();
    let img = bmp::decode(&bmp_file(&dib, &[], &data)).unwrap();
    assert_eq!(img.info.channel_bits, [5, 6, 5]);
    for (i, v) in values.iter().enumerate() {
        let v = u32::from(*v);
        let s = |x: u32, n: u32| ((x * 255 + n / 2) / (n - 1)) as u8;
        let want = [s(v & 31, 32), s((v >> 5) & 63, 64), s(v >> 11, 32), 255];
        assert_eq!(&img.pixels[i * 4..i * 4 + 4], &want);
    }

    let mut v4 = dib40(2, 2, 32, 3, 0);
    v4[0] = 108;
    for m in [0x00FF_0000u32, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000] {
        v4.extend_from_slice(&m.to_le_bytes());
    }
    v4.resize(108, 0);
    let px = bgra(4, true, 12);
    let img = bmp::decode(&bmp_file(&v4, &[], &flip_rows(&px, 8))).unwrap();
    assert_eq!((img.info.variant, img.info.alpha_bits), (2, 8));
    assert_eq!(img.pixels, px);
}

/// A bitfield mask with no bits would divide by zero: the read fails instead.
#[test]
fn bmp_zero_mask_fails_the_read() {
    for masks in [[0u32, 0x7E0, 0x1F], [0xF800, 0, 0x1F], [0xF800, 0x7E0, 0]] {
        let mut dib = dib40(2, 1, 16, 3, 0);
        for m in masks {
            dib.extend_from_slice(&m.to_le_bytes());
        }
        assert!(bmp::decode(&bmp_file(&dib, &[], &[1, 2, 3, 4])).is_none(), "{masks:x?}");
    }
}

/// RLE8 and RLE4 rows (an encoded run, an absolute run, each row closed by 00 00) decode.
#[test]
fn bmp_rle8_and_rle4() {
    let pal: Vec<u8> = (0..=255u8).flat_map(|i| [i, i, i, 0]).collect();
    // Bottom row first: an encoded run of 4, then an absolute run of 4.
    let rle8 = [4, 9, 0, 0, 0, 4, 1, 2, 3, 4, 0, 0];
    let img = bmp::decode(&bmp_file(&dib40(4, 2, 8, 1, 256), &pal, &rle8)).unwrap();
    assert_eq!(img.info.compression, 1);
    assert_eq!(img.pixels, [1, 2, 3, 4, 9, 9, 9, 9]);

    let rle4 = [6, 0x12, 0, 0, 0, 6, 0xAB, 0xCD, 0xEF, 0, 0, 0];
    let img = bmp::decode(&bmp_file(&dib40(6, 2, 4, 2, 16), &pal[..64], &rle4)).unwrap();
    assert_eq!(img.pixels, [0xA, 0xB, 0xC, 0xD, 0xE, 0xF, 1, 2, 1, 2, 1, 2]);
}

/// The OS/2 header (12 bytes, 16-bit sizes, 3-byte palette entries).
#[test]
fn bmp_os2_header() {
    let mut dib = Vec::new();
    dib.extend_from_slice(&12u32.to_le_bytes());
    for v in [3u16, 2, 1, 8] {
        dib.extend_from_slice(&v.to_le_bytes());
    }
    let pal: Vec<u8> = (0..=255u8).flat_map(|i| [i, 0, 255 - i]).collect();
    let px = [0, 1, 2, 250, 251, 252];
    let img = bmp::decode(&bmp_file(&dib, &pal, &bmp_rows(&px, 3, 8))).unwrap();
    assert_eq!(img.info.variant, 1);
    assert_eq!(img.pixels, px);
    assert_eq!(img.info.palette[250], 0xFF05_00FA);
}

/// The writer's header variants round trip through the reader: plain 24 and 32-bit, V4 with
/// alpha, 5-6-5 bitfields, 1/4/8-bit palettes and RLE8.
#[test]
fn bmp_writer_round_trips() {
    let (w, h) = (7i32, 5i32);
    let n = (w * h) as usize;
    let ends: Vec<u8> = Rng(8).bytes(n * 4).iter().map(|b| if b & 1 == 0 { 0 } else { 255 }).collect();
    let mut cases: Vec<(GimexInfo, Vec<u8>, i32, bool)> = Vec::new();
    cases.push((info32(w, h, 0), bgra(n, false, 1), w * 4, false));
    let mut v4 = info32(w, h, 8);
    v4.variant = 2;
    cases.push((v4, bgra(n, true, 2), w * 4, false));
    let mut bf = info32(w, h, 0);
    bf.variant = 3;
    bf.channel_bits = [5, 6, 5];
    let opaque_ends: Vec<u8> = ends.chunks(4).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    cases.push((bf, opaque_ends, w * 4, false));
    for bits in [1, 4, 8] {
        let colors = 1usize << bits;
        let mut rng = Rng(bits as u32 + 40);
        let idx: Vec<u8> = (0..n).map(|_| rng.below(colors) as u8).collect();
        cases.push((info8(w, h, bits, &opaque_palette(colors, bits as u32)), idx, w, false));
    }
    let mut rle = info8(w, h, 8, &opaque_palette(256, 99));
    rle.compression = 1;
    let mut rng = Rng(3);
    let runs: Vec<u8> = (0..n).map(|i| if i % 7 < 4 { 5 } else { rng.next() as u8 }).collect();
    cases.push((rle, runs, w, true));
    for (k, (info, pixels, stride, is_rle)) in cases.into_iter().enumerate() {
        let mut out = Vec::new();
        assert!(bmp::write(&mut out, &info, &pixels, stride), "case {k}");
        let back = bmp::decode(&out).unwrap_or_else(|| panic!("case {k} reads back"));
        assert_eq!(back.info.compression, i32::from(is_rle), "case {k}");
        assert_eq!(back.pixels, pixels, "case {k}");
        if info.bpp == 8 {
            let count = info.palette_count as usize;
            assert_eq!(&back.info.palette[..count], &info.palette[..count], "case {k}");
        }
    }
}

/// Hostile headers: sizes near i32::MAX, a header size of 4 GiB, negative color counts, offsets
/// past the end. Each is refused or decoded without touching memory outside its buffers.
#[test]
fn bmp_hostile_headers() {
    let mut cases = vec![
        bmp_file(&dib40(i32::MAX, i32::MAX, 32, 0, 0), &[], &[0; 16]),
        bmp_file(&dib40(0x10000, 0x10000, 24, 0, 0), &[], &[0; 16]),
        bmp_file(&dib40(4, i32::MIN, 8, 0, 0), &[], &[0; 16]),
        bmp_file(&dib40(4, 4, 8, 0, 0x8000_0000), &[0; 64], &[0; 16]),
        bmp_file(&dib40(4, 4, 8, 0, 70000), &[0; 64], &[0; 16]),
        bmp_file(&dib40(4, 4, 0, 0, 0), &[], &[0; 16]),
        bmp_file(&dib40(4, 4, 48, 0, 0), &[], &[0; 16]),
        bmp_file(&dib40(255, 2, 8, 1, 0), &[0; 1024], &[0, 255, 1, 2, 3]),
        bmp_file(&dib40(3, 3, 24, 1, 0), &[], &[0, 200, 9, 9, 9]),
    ];
    let mut big_dib = dib40(2, 2, 24, 0, 0);
    big_dib[0..4].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
    cases.push(bmp_file(&big_dib, &[], &[1; 16]));
    let mut far = bmp_file(&dib40(2, 2, 24, 0, 0), &[], &[1; 16]);
    far[10..14].copy_from_slice(&0x7FFF_FFFFu32.to_le_bytes());
    cases.push(far);
    // Per case: `None` when refused, else the image's (width, height, bpp). Only two hostile files
    // decode: a palette count of 70000 (case 4) and a zero bit depth (case 5) both come back as the
    // declared 4x4 8-bit image; every other case (huge or i32::MIN sizes, a 4 GiB header, unsupported
    // depths, RLE with no data, offsets past the end) is refused.
    let expect: [Option<(i32, i32, i32)>; 11] =
        [None, None, None, None, Some((4, 4, 8)), Some((4, 4, 8)), None, None, None, None, None];
    for (i, file) in cases.iter().enumerate() {
        let img = capped(Module::Bmp as u32, file, 0);
        let got = img.as_ref().map(|m| (m.info.width, m.info.height, m.info.bpp));
        assert_eq!(got, expect[i], "bmp case {i}");
        assert_refused_or_sane(&format!("bmp case {i}"), &img);
        let _ = bmp::read_info(&mut av_image::stream::GStream::new(file, StreamKind::File));
    }
}

/// Every prefix of BMP files (palette, RLE, bitfields) decodes or fails without panicking, and
/// random corruption never panics.
#[test]
fn bmp_truncation_and_mutation_fuzz() {
    let mut rle = info8(9, 9, 8, &opaque_palette(256, 1));
    rle.compression = 1;
    let mut a = Vec::new();
    assert!(bmp::write(&mut a, &rle, &Rng(2).bytes(81), 9));
    let mut v4 = info32(6, 6, 8);
    v4.variant = 2;
    let mut b = Vec::new();
    assert!(bmp::write(&mut b, &v4, &bgra(36, true, 3), 24));
    let c = bmp_file(&dib40(6, 2, 4, 2, 16), &[0; 64], &[6, 0x12, 0, 0, 0, 6, 0xAB, 0xCD, 0xEF, 0, 0, 0]);
    for (k, file) in [a, b, c].iter().enumerate() {
        for cut in 0..file.len() {
            assert_refused_or_sane(&format!("bmp {k} prefix {cut}"), &capped(Module::Bmp as u32, &file[..cut], 0));
        }
        mutate_and_decode(Module::Bmp as u32, file, 0, 1000, 0xB300_0000 + k as u32);
    }
}

// ---------------------------------------------------------------------------------------------
// FSH and DXT
// ---------------------------------------------------------------------------------------------

/// One shape record: 16-byte header, data, then optional attachments chained by their offsets.
fn shape(code: u8, w: u16, h: u16, mips: u32, data: &[u8], attachment: Option<Vec<u8>>) -> Vec<u8> {
    let next = if attachment.is_some() { 16 + data.len() as u32 } else { 0 };
    let mut s = vec![code, next as u8, (next >> 8) as u8, (next >> 16) as u8];
    s.extend_from_slice(&w.to_le_bytes());
    s.extend_from_slice(&h.to_le_bytes());
    s.extend_from_slice(&[0, 0, 0, 0]);
    s.extend_from_slice(&(mips << 28).to_le_bytes());
    s.extend_from_slice(data);
    if let Some(a) = attachment {
        s.extend(a);
    }
    s
}

/// A 0x24 palette attachment of `colors` R, G, B triples.
fn palette_attachment(colors: &[[u8; 3]], height: u16, start: u16) -> Vec<u8> {
    let mut a = vec![0x24, 0, 0, 0];
    a.extend_from_slice(&(colors.len() as u16).to_le_bytes());
    a.extend_from_slice(&height.to_le_bytes());
    a.extend_from_slice(&[0, 0]);
    a.extend_from_slice(&start.to_le_bytes());
    a.extend_from_slice(&[0, 0, 0, 0]);
    for c in colors {
        a.extend_from_slice(c);
    }
    a
}

/// An "SHPI" file holding `shapes` in directory order.
fn shpi(shapes: &[Vec<u8>]) -> Vec<u8> {
    let dir_end = 16 + 8 * shapes.len();
    let total = dir_end + shapes.iter().map(Vec::len).sum::<usize>();
    let mut f = b"SHPI".to_vec();
    f.extend_from_slice(&(total as u32).to_le_bytes());
    f.extend_from_slice(&(shapes.len() as u32).to_le_bytes());
    f.extend_from_slice(b"G264");
    let mut at = dir_end;
    for (i, s) in shapes.iter().enumerate() {
        f.extend_from_slice(format!("s{i:03}").as_bytes());
        f.extend_from_slice(&(at as u32).to_le_bytes());
        at += s.len();
    }
    for s in shapes {
        f.extend_from_slice(s);
    }
    f
}

fn dxt1_block(c0: u16, c1: u16, indices: u32) -> [u8; 8] {
    let mut b = [0u8; 8];
    b[..2].copy_from_slice(&c0.to_le_bytes());
    b[2..4].copy_from_slice(&c1.to_le_bytes());
    b[4..].copy_from_slice(&indices.to_le_bytes());
    b
}

/// FSH probing reads the "ShpF"/"FntF" tool formats; game files ("SHPI") open but never probe.
#[test]
fn fsh_probe_and_open_rules() {
    let mut shpf = b"ShpF".to_vec();
    shpf.resize(32, 0);
    assert_eq!(fsh::is(&shpf), 100);
    shpf[..4].copy_from_slice(b"FntF");
    assert_eq!(fsh::is(&shpf), 98);
    assert_eq!(fsh::is(&shpf[..31]), 0);
    let file = shpi(&[shape(0x7F, 2, 2, 0, &[1; 12], None)]);
    assert_eq!(fsh::is(&file), 0);
    assert!(ShapeFile::open(&file).is_some());
    let mut longer = file.clone();
    longer.push(0);
    assert!(ShapeFile::open(&longer).is_none(), "the size field must equal the length");
    assert!(ShapeFile::open_record(&longer).is_some(), "a record may carry trailing bytes");
    assert!(ShapeFile::open_record(&file[..file.len() - 1]).is_none());
    assert!(ShapeFile::open(&[]).is_none());
    let mut no_frames = shpi(&[]);
    assert!(ShapeFile::open(&no_frames).is_none(), "frame 0 must exist");
    no_frames[8] = 5;
    assert!(ShapeFile::open(&no_frames).is_some(), "a directory past the end reads as zeros");
}

/// DXT1 frames decode through the DXT decoder: plain-shift 565 expansion, four-color and
/// three-color (transparent) blocks.
#[test]
fn fsh_dxt1_frames() {
    let mut data = Vec::new();
    data.extend_from_slice(&dxt1_block(0xFFFF, 0x0000, 0));
    data.extend_from_slice(&dxt1_block(0xFFFF, 0x0000, 0x5555_5555));
    data.extend_from_slice(&dxt1_block(0x0000, 0xFFFF, 0xFFFF_FFFF));
    data.extend_from_slice(&dxt1_block(0xF800, 0x001F, 0xAAAA_AAAA));
    let file = shpi(&[shape(0x60, 8, 8, 0, &data, None)]);
    let img = capped(Module::Fsh as u32, &file, 0).unwrap();
    assert_eq!((img.info.width, img.info.bpp, img.info.source_bpp, img.info.alpha_bits), (8, 32, 16, 1));
    assert_eq!(img.pixels, dxt::decompress_dxt1(&data, 8, 8, 0));
    let px = |x: usize, y: usize| &img.pixels[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4];
    assert_eq!(px(0, 0), [248, 252, 248, 255]);
    assert_eq!(px(5, 1), [0, 0, 0, 255]);
    assert_eq!(px(1, 6), [40, 96, 40, 0], "the 3-color block's fourth entry is the transparent back color");
    assert_eq!(px(6, 7), [82, 0, 165, 255], "index 2 is two thirds red (color 0) and one third blue (color 1)");
}

/// DXT3 explicit 4-bit alpha and DXT5 interpolated alpha.
#[test]
fn fsh_dxt3_and_dxt5_alpha() {
    let mut dxt3 = vec![0x10, 0x32, 0x54, 0x76, 0x98, 0xBA, 0xDC, 0xFE];
    dxt3.extend_from_slice(&dxt1_block(0xFFFF, 0, 0));
    let img = capped(Module::Fsh as u32, &shpi(&[shape(0x61, 4, 4, 0, &dxt3, None)]), 0).unwrap();
    let alphas: Vec<u8> = img.pixels.chunks(4).map(|p| p[3]).collect();
    assert_eq!(alphas, (0..16u8).map(|a| a << 4 | a).collect::<Vec<_>>());

    let mut dxt5 = vec![255, 0];
    let mut bits = 0u64;
    for i in 0..16u64 {
        bits |= (i % 8) << (3 * i);
    }
    dxt5.extend_from_slice(&bits.to_le_bytes()[..6]);
    dxt5.extend_from_slice(&dxt1_block(0xFFFF, 0, 0));
    let img = capped(Module::Fsh as u32, &shpi(&[shape(0x62, 4, 4, 0, &dxt5, None)]), 0).unwrap();
    let table = [255u8, 0, 218, 182, 145, 109, 72, 36];
    for (i, p) in img.pixels.chunks(4).enumerate() {
        assert_eq!(p[3], table[i % 8], "pixel {i}");
    }
}

/// 24-bit frames copy three bytes per pixel and add 255.
#[test]
fn fsh_rgb888_frames() {
    let data = Rng(888).bytes(5 * 3 * 3);
    let img = capped(Module::Fsh as u32, &shpi(&[shape(0x7F, 5, 3, 0, &data, None)]), 0).unwrap();
    assert_eq!(img.info.source_bpp, 24);
    let want: Vec<u8> = data.chunks(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    assert_eq!(img.pixels, want);
}

/// 8-bit frames: the 0x24 attachment gives the palette at its start index; rows advance by
/// `width + stride`, so with a zero stride they are contiguous and with the reader's own stride
/// every other row slot is skipped (later rows fall off the buffer).
#[test]
fn fsh_pal8_palette_and_row_spacing() {
    let colors: Vec<[u8; 3]> = (0..=255u8).map(|i| [i, 255 - i, i / 3]).collect();
    let px: Vec<u8> = (0..16).map(|i| i * 3).collect();
    let file = shpi(&[shape(0x7B, 4, 4, 0, &px, Some(palette_attachment(&colors, 1, 0)))]);
    let mut sf = fsh::open(&file).unwrap();
    let info = fsh::read_info(&mut sf, 0).unwrap();
    assert_eq!((info.bpp, info.source_bpp, info.palette_start), (8, 8, 0));
    assert_eq!(info.palette[10], 0xFF00_0000 | 10 << 16 | 245 << 8 | 3);
    let mut packed = vec![0u8; 16];
    assert!(fsh::read_pixels(&mut sf, &info, &mut packed, 0));
    assert_eq!(packed, px);
    let img = capped(Module::Fsh as u32, &file, 0).unwrap();
    let mut spaced = vec![0u8; 16];
    spaced[..4].copy_from_slice(&px[..4]);
    spaced[8..12].copy_from_slice(&px[4..8]);
    assert_eq!(img.pixels, spaced);

    // Without the attachment the frame has no palette and cannot be read.
    let bare = shpi(&[shape(0x7B, 4, 4, 0, &px, None)]);
    assert!(capped(Module::Fsh as u32, &bare, 0).is_none());
}

/// Texture layout: format per code, mip levels with 16-byte aligned offsets, per-level sizes,
/// several frames.
#[test]
fn fsh_texture_layout_mipmaps() {
    let level_data = vec![0u8; 128 + 32 + 8];
    let file = shpi(&[shape(0x60, 16, 16, 2, &level_data, None), shape(0x60, 16, 16, 2, &level_data, None)]);
    let mut sf = ShapeFile::open(&file).unwrap();
    let t = TextureLayout::read(fsh::TYPE_FSH, &mut sf).unwrap();
    assert_eq!((t.format, t.data_type, t.width, t.height, t.levels, t.frames), (7, 0, 16, 16, 3, 2));
    let base0 = 16 + 16 + 16;
    let base1 = base0 + level_data.len() + 16;
    assert_eq!(t.level_offsets, [base0, base0 + 128, base0 + 160, base1, base1 + 128, base1 + 160]);
    assert_eq!((t.level_size(0), t.level_size(1), t.level_size(2), t.level_size(3)), (128, 32, 8, 8));
    let mut sf = ShapeFile::open(&file).unwrap();
    assert!(TextureLayout::read(fsh::TYPE_FSH_ALT, &mut sf).is_some());

    for (code, format, data_type) in
        [(0x61u8, 9, 0), (0x62, 10, 0), (0x7D, 3, 1), (0x7F, 2, 1), (0x78, 2, 11), (0x6D, 3, 8), (0x7E, 3, 9)]
    {
        let mut sf = ShapeFile::open(&shpi(&[shape(code, 4, 4, 0, &[0; 64], None)])).unwrap();
        let t = TextureLayout::read(fsh::TYPE_FSH, &mut sf).unwrap();
        assert_eq!((t.format, t.data_type), (format, data_type), "code {code:#x}");
    }
    let colors = vec![[0u8; 3]; 256];
    let mut sf =
        ShapeFile::open(&shpi(&[shape(0x7B, 4, 4, 0, &[0; 16], Some(palette_attachment(&colors, 1, 0)))])).unwrap();
    assert_eq!(TextureLayout::read(fsh::TYPE_FSH, &mut sf).unwrap().format, 5);
}

/// The texture reader refuses: a wrong resource type, an unknown code, a height that is not a
/// power of two, frames that disagree, a palette that is not 256x1, and a huge declared size.
#[test]
fn fsh_texture_layout_rejections() {
    let read = |file: &[u8], ty: u32| TextureLayout::read(ty, &mut ShapeFile::open(file).unwrap());
    let ok = shpi(&[shape(0x60, 8, 8, 0, &[0; 32], None)]);
    assert!(read(&ok, 0x1234).is_none());
    assert!(read(&shpi(&[shape(0x22, 8, 8, 0, &[0; 32], None)]), fsh::TYPE_FSH).is_none());
    assert!(read(&shpi(&[shape(0x60, 8, 12, 0, &[0; 48], None)]), fsh::TYPE_FSH).is_none());
    assert!(
        read(&shpi(&[shape(0x60, 12, 8, 0, &[0; 48], None)]), fsh::TYPE_FSH).is_some(),
        "only the height is checked"
    );
    let mixed = shpi(&[shape(0x60, 8, 8, 0, &[0; 32], None), shape(0x61, 8, 8, 0, &[0; 64], None)]);
    assert!(read(&mixed, fsh::TYPE_FSH).is_none());
    let mips = shpi(&[shape(0x60, 8, 8, 1, &[0; 40], None), shape(0x60, 8, 8, 0, &[0; 32], None)]);
    assert!(read(&mips, fsh::TYPE_FSH).is_none());
    let small = vec![[0u8; 3]; 16];
    assert!(
        read(&shpi(&[shape(0x7B, 4, 4, 0, &[0; 16], Some(palette_attachment(&small, 1, 0)))]), fsh::TYPE_FSH).is_none()
    );
    assert!(read(&shpi(&[shape(0x7B, 4, 4, 0, &[0; 16], None)]), fsh::TYPE_FSH).is_none());
    assert!(
        read(&shpi(&[shape(0x7D, 8192, 8192, 0, &[0; 64], None)]), fsh::TYPE_FSH).is_none(),
        "256 MiB declared over 64 bytes"
    );
    assert!(read(&shpi(&[shape(0x60, 16384, 16, 0, &[0; 64], None)]), fsh::TYPE_FSH).is_none());
}

/// Damaged directories: entries pointing past the end or at the header, a frame count far beyond
/// the directory, negative sizes, unsupported codes. Info and reads fail or give a frame of the
/// declared size; nothing panics.
#[test]
fn fsh_corrupt_directories() {
    let good = shpi(&[shape(0x60, 8, 8, 0, &[7; 32], None), shape(0x7F, 2, 2, 0, &[1; 12], None)]);
    let mut cases = Vec::new();
    for (at, v) in [(20usize, 0xFFFF_FFF0u32), (20, 0), (20, 4), (8, 0xFFFF_FFFF), (28, 0x7FFF_FFFF), (8, 1000)] {
        let mut f = good.clone();
        f[at..at + 4].copy_from_slice(&v.to_le_bytes());
        cases.push(f);
    }
    for (w, h) in [(-4i16, 4i16), (4, -4), (i16::MIN, i16::MIN), (0, 0), (8192, 1)] {
        let mut f = good.clone();
        let entry = 16 + 16;
        f[entry + 4..entry + 6].copy_from_slice(&w.to_le_bytes());
        f[entry + 6..entry + 8].copy_from_slice(&h.to_le_bytes());
        cases.push(f);
    }
    for code in [0x6D, 0x78, 0x7D, 0x7A, 0x00, 0xFF] {
        let mut f = good.clone();
        f[32] = code;
        cases.push(f);
    }
    for (i, file) in cases.iter().enumerate() {
        let Some(mut sf) = ShapeFile::open(file) else { continue };
        for frame in [0, 1, 7, -1, i32::MAX] {
            assert_refused_or_sane(&format!("fsh case {i} frame {frame}"), &capped(Module::Fsh as u32, file, frame));
            let _ = fsh::read_info(&mut sf, frame);
        }
        let _ = TextureLayout::read(fsh::TYPE_FSH, &mut sf);
    }
}

/// The DXT decoder: empty and tiny sizes, sizes that are not multiples of 4 (pixels outside every
/// block stay zero), a source cut short (missing bytes read as zero), and the size ceiling.
#[test]
fn dxt_edge_sizes() {
    assert!(dxt::decompress_dxt1(&[], 0, 0, 0).is_empty());
    assert_eq!(dxt::decompress_dxt5(&[], 0, 5, 0).len(), 0);
    let block = dxt1_block(0xFFFF, 0, 0);
    assert_eq!(dxt::decompress_dxt1(&block, 1, 1, 0), [248, 252, 248, 255]);
    let six = dxt::decompress_dxt1(&block, 6, 6, 0);
    assert_eq!(six.len(), 6 * 6 * 4);
    assert_eq!(&six[..4], &[248, 252, 248, 255]);
    assert_eq!(&six[(5 * 6 + 5) * 4..], &[0, 0, 0, 0], "outside the single block");
    let short = dxt::decompress_dxt3(&[0xFF; 5], 8, 8, 0);
    assert_eq!(short.len(), 256);
    assert!(dxt::decompress_dxt1(&block, 8193, 8193, 0).is_empty(), "over the size ceiling");
    let pitched = dxt::decompress_dxt1(&[0; 64], 8, 8, 40);
    assert_eq!(pitched.len(), 256);
}

/// The FSH writer: "ShpF" layout with a big-endian directory, one 0x7D shape of raw pixels; frames
/// it cannot store are refused, and a writer with no shapes writes nothing.
#[test]
fn fsh_writer_layout_and_refusals() {
    let px = bgra(6, true, 7);
    let mut fw = fsh::FshWriter::open(1);
    assert!(fw.write(&info32(3, 2, 8), &px, 12));
    assert!(!fw.write(&info32(3, 2, 8), &px, 12), "one frame was asked for");
    let mut out = Vec::new();
    assert!(fw.close(&mut out));
    assert_eq!(&out[..4], b"ShpF");
    assert_eq!(u32::from_le_bytes(out[4..8].try_into().unwrap()) as usize, out.len());
    assert_eq!(&out[8..12], &1u32.to_be_bytes());
    assert_eq!(fsh::is(&out), 100);
    let shape_at = u32::from_be_bytes(out[16..20].try_into().unwrap()) as usize;
    assert_eq!(out[shape_at], 0x7D);
    assert_eq!(&out[shape_at + 32..shape_at + 32 + 24], &px[..]);

    let mut refused =
        vec![info32(2, 2, 8), info8(2, 2, 8, &[0xFF00_0000; 4]), info32(-1, 2, 8), info32(0x10000, 0x10000, 8)];
    refused[0].origin = [1, 0];
    for (k, info) in refused.iter().enumerate() {
        let mut fw = fsh::FshWriter::open(1);
        assert!(!fw.write(info, &px, 8), "case {k}");
        assert!(!fw.close(&mut Vec::new()));
    }
}

/// Random corruption of FSH files never panics.
#[test]
fn fsh_mutation_fuzz() {
    let colors: Vec<[u8; 3]> = (0..=255u8).map(|i| [i, i, i]).collect();
    let base = shpi(&[
        shape(0x60, 8, 8, 1, &Rng(1).bytes(40), None),
        shape(0x7B, 4, 4, 0, &Rng(2).bytes(16), Some(palette_attachment(&colors, 1, 0))),
        shape(0x61, 4, 4, 0, &Rng(3).bytes(16), None),
    ]);
    let mut rng = Rng(0xF500_0001);
    for _ in 0..2000 {
        let mut m = base.clone();
        for _ in 0..1 + rng.below(4) {
            let at = 16 + rng.below(m.len() - 16);
            m[at] = rng.next() as u8;
        }
        let Some(mut sf) = ShapeFile::open(&m) else { continue };
        for frame in 0..3 {
            assert_refused_or_sane(&format!("fsh mutation frame {frame}"), &capped(Module::Fsh as u32, &m, frame));
            let _ = fsh::read_info(&mut sf, frame);
        }
        let _ = TextureLayout::read(fsh::TYPE_FSH, &mut sf);
    }
}

// ---------------------------------------------------------------------------------------------
// PNG and JPEG (the vendored C codecs)
// ---------------------------------------------------------------------------------------------

/// PNG probing: the whole signature 100, its first four bytes 50.
#[test]
fn png_probe() {
    let sig = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    assert_eq!(png::is(&sig), 100);
    assert_eq!(png::is(&sig[..4]), 50);
    assert_eq!(png::is(b"\x89PNGxxxx"), 50);
    assert_eq!(png::is(b"GIF89a"), 0);
    assert_eq!(png::is(&[]), 0);
}

/// A chunk whose name is four invalid bytes (each printed as `[XX]` in libpng's error message) and a valid PNG whose
/// first chunk has such a name are refused, not decoded, and the process lives: the message once ran two bytes past
/// its stack buffer, which MSVC's stack check turned into a crash of the whole process.
#[test]
fn png_chunk_with_an_invalid_name_is_refused() {
    let mut out = Vec::new();
    assert!(png::write(&mut out, &info32(3, 2, 8), &bgra(6, true, 31), 12));
    // The first chunk (IHDR) starts after the signature: its length, then its name.
    let mut bad = out.clone();
    bad[12..16].copy_from_slice(&[0x03, 0x89, 0xF1, 0x10]);
    let mut huge = bad.clone();
    huge[8..12].copy_from_slice(&[0x75, 0x9C, 0x03, 0x7F]);
    for bytes in [&bad, &huge] {
        assert_eq!(Reader::open_stream(3, bytes, StreamKind::File).frame_count(), 0);
        assert!(png::decode(bytes).is_none());
    }
    assert!(png::decode(&out).is_some(), "the unchanged file still decodes");
}

/// PNG round trips: 32-bit B, G, R, A and 8-bit palettes come back exactly.
#[test]
fn png_round_trips() {
    let px = bgra(11 * 7, true, 21);
    let mut out = Vec::new();
    assert!(png::write(&mut out, &info32(11, 7, 8), &px, 44));
    let img = png::decode(&out).unwrap();
    assert_eq!((img.info.width, img.info.height, img.info.bpp), (11, 7, 32));
    assert_eq!(img.pixels, px);

    let palette = opaque_palette(16, 22);
    let idx: Vec<u8> = Rng(23).bytes(20).iter().map(|b| b & 15).collect();
    let mut out = Vec::new();
    assert!(png::write(&mut out, &info8(5, 4, 4, &palette), &idx, 5));
    let img = png::decode(&out).unwrap();
    assert_eq!(img.info.bpp, 8);
    assert_eq!(img.pixels, idx);
    assert_eq!(&img.info.palette[..16], &palette[..]);
}

/// Every prefix of a PNG, and random corruption past the signature, is handled by the C decoder
/// without crashing the process.
#[test]
fn png_truncation_and_mutation_fuzz() {
    let mut out = Vec::new();
    assert!(png::write(&mut out, &info32(16, 16, 8), &bgra(256, true, 31), 64));
    for cut in 0..out.len() {
        let _ = capped(Module::Png as u32, &out[..cut], 0);
    }
    mutate_and_decode(Module::Png as u32, &out, 33, 300, 0x0960_0001);
}

/// JPEG probing: FF D8 FF followed by E0, E1 or ED only.
#[test]
fn jpeg_probe() {
    for m in [0xE0u8, 0xE1, 0xED] {
        assert_eq!(jpeg::is(&[0xFF, 0xD8, 0xFF, m]), 100);
    }
    for m in [0xDBu8, 0xE2, 0xFE, 0xC0] {
        assert_eq!(jpeg::is(&[0xFF, 0xD8, 0xFF, m]), 0);
    }
    assert_eq!(jpeg::is(&[0xFF, 0xD8, 0xFF]), 0);
}

/// A JPEG round trip keeps the size and stays close to the source (it is lossy); truncated and
/// corrupted streams are handled by the C decoder without crashing the process.
#[test]
fn jpeg_round_trip_truncation_and_mutation() {
    let (w, h) = (16usize, 16usize);
    let px: Vec<u8> = (0..w * h).flat_map(|i| [(i % 16 * 16) as u8, (i / 16 * 16) as u8, 128, 255]).collect();
    let mut info = info32(w as i32, h as i32, 0);
    info.quality = 100;
    let mut out = Vec::new();
    assert!(jpeg::write(&mut out, &info, &px, (w * 4) as i32));
    assert_eq!(jpeg::is(&out), 100);
    let img = jpeg::decode(&out).unwrap();
    assert_eq!((img.info.width, img.info.height), (16, 16));
    let diff: u64 = img.pixels.iter().zip(&px).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
    assert!(diff / (w * h * 4) as u64 <= 16, "mean error {}", diff / (w * h * 4) as u64);
    for cut in (0..out.len()).step_by(7) {
        let _ = capped(Module::Jpg as u32, &out[..cut], 0);
    }
    let sos = out.windows(2).position(|p| p == [0xFF, 0xDA]).expect("a scan");
    mutate_and_decode(Module::Jpg as u32, &out, sos + 12, 300, 0x0A90_0001);
}

// ---------------------------------------------------------------------------------------------
// Module table, writers and the factory
// ---------------------------------------------------------------------------------------------

/// Module indices: 1..6 are the codecs, 0 and 7..47 the NULL module, 48 and up nothing; extension
/// lookup and the per-module probes agree with the table.
#[test]
fn module_table_and_probes() {
    let codecs =
        [(1, Module::Fsh), (2, Module::Jpg), (3, Module::Png), (4, Module::Bmp), (5, Module::Tga), (6, Module::Gif)];
    for (i, m) in codecs {
        assert_eq!(Module::from_index(i), Some(m));
    }
    for i in [0, 7, 20, 47] {
        assert_eq!(Module::from_index(i), Some(Module::Null));
        assert_eq!(gopenlib::is(i, b"BM anything"), 0);
    }
    assert_eq!(Module::from_index(48), None);
    assert_eq!(Module::from_index(u32::MAX), None);
    assert_eq!(gopenlib::find(".bmp").0, 4);
    assert_eq!(gopenlib::find("TGA").0, 5);
    assert_eq!(gopenlib::find(".vst").0, 5);
    assert_eq!(gopenlib::find(".gif").0, 6);
    assert_eq!(gopenlib::find(".xyz").0, 0);
    assert_eq!(gopenlib::find("").0, 0);
    assert!(gopenlib::about(1).extensions.contains(&".fsh"));
    assert!(gopenlib::about(99).extensions.is_empty());
    assert_eq!(gopenlib::probe(b"BM......"), 4);
    assert_eq!(gopenlib::probe(b"GIF89a.."), 6);
    assert_eq!(gopenlib::probe(&[0xFF, 0xD8, 0xFF, 0xE0]), 2);
    assert_eq!(gopenlib::probe(b""), 0);
}

/// Hints: 48 probes, 49 trusts the extension only, 50 tries the extension then probes, anything
/// else is the module index as given.
#[test]
fn module_selection_hints() {
    let gif_bytes = b"GIF89a\x01\x00\x01\x00\x00\x00\x00";
    assert_eq!(gopenlib::select_module(48, Some("x.bmp"), gif_bytes), Some(6));
    assert_eq!(gopenlib::select_module(49, Some("x.bmp"), gif_bytes), Some(4));
    assert_eq!(gopenlib::select_module(49, Some("x.unknown"), gif_bytes), None);
    assert_eq!(gopenlib::select_module(49, None, gif_bytes), None);
    assert_eq!(gopenlib::select_module(50, Some("x.unknown"), gif_bytes), Some(6));
    assert_eq!(gopenlib::select_module(50, Some("dir/X.TGA"), gif_bytes), Some(5));
    assert_eq!(gopenlib::select_module(50, Some(""), b"junk"), None);
    assert_eq!(gopenlib::select_module(3, None, b"junk"), Some(3));
    assert_eq!(gopenlib::select_module(200, None, b"junk"), Some(200));
}

/// Writers open for modules 1..=6 only; PNG writes one frame per writer.
#[test]
fn writer_open_rules() {
    for m in [0, 7, 47, 48, 1000] {
        assert!(Writer::open(m).is_none(), "module {m}");
    }
    let mut w = Writer::open(3).unwrap();
    let info = info32(2, 2, 8);
    assert!(w.write(&info, &bgra(4, true, 1), 8));
    assert!(!w.write(&info, &bgra(4, true, 1), 8), "a second PNG frame is refused");
    assert!(png::decode(&w.close()).is_some());
    let mut g = Writer::open(6).unwrap();
    assert!(g.write(&info8(2, 1, 1, &[0xFF00_0000, 0xFFFF_FFFF]), &[0, 1], 2));
    assert_eq!(gif::decode(&g.close(), 0).unwrap().pixels, [0, 1]);
}

/// Loading dispatches through the module and translates 32-bit frames into each buffer type.
#[test]
fn factory_translates_32_bit_frames() {
    let px: Vec<u8> = vec![0x10, 0x80, 0xF0, 0xFF, 0x08, 0x10, 0x18, 0x00, 0xFF, 0xFF, 0xFF, 0x80, 0, 0, 0, 0xFF];
    let mut file = Vec::new();
    assert!(tga::write(&mut file, &info32(2, 2, 8), &px, 8));
    let p = |i: usize| u32::from_le_bytes(px[i * 4..i * 4 + 4].try_into().unwrap());
    for ct in [COLOR_TYPE_ARGB8888, 9] {
        let b = factory::load(&file, 48, None, ct).unwrap();
        assert_eq!((b.width, b.height, b.bpp, b.stride), (2, 2, 32, 8));
        assert_eq!(b.bits, px);
    }
    let b = factory::load(&file, 5, None, COLOR_TYPE_RGB555).unwrap();
    let words: Vec<u16> = b.bits.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    for (i, w) in words.iter().enumerate() {
        let v = p(i);
        let want = (((v >> 19) & 31) << 10 | ((v >> 11) & 31) << 5 | ((v >> 3) & 31)) as u16 | 0x8000;
        assert_eq!(*w, want, "pixel {i}");
    }
    let b = factory::load(&file, 5, None, COLOR_TYPE_ARGB1555).unwrap();
    let alpha_bits: Vec<bool> = b.bits.chunks(2).map(|c| c[1] & 0x80 != 0).collect();
    assert_eq!(alpha_bits, [true, false, true, true]);
    let b = factory::load(&file, 5, None, COLOR_TYPE_ARGB4444).unwrap();
    assert_eq!((b.bpp, b.stride, b.bits.len()), (16, 4, 8));
    assert!(factory::load(&file, 5, None, 2).is_none(), "32-bit frames do not go into 8-bit buffers");
}

/// 8-bit frames translate into 8-bit (indices), 16-bit and 32-bit buffers through the palette.
#[test]
fn factory_translates_8_bit_frames() {
    let palette = [0xFF10_2030u32, 0xFFFF_FFFF, 0xFF00_0000, 0xFF80_4020];
    let idx = [0u8, 1, 2, 3, 3, 2];
    let mut file = Vec::new();
    assert!(tga::write(&mut file, &info8(3, 2, 2, &palette), &idx, 3));
    let b = factory::load(&file, 5, None, 2).unwrap();
    assert_eq!((b.bpp, b.stride), (8, 4));
    assert_eq!(&b.bits[..3], &idx[..3]);
    assert_eq!(&b.bits[4..7], &idx[3..]);
    let b = factory::load(&file, 5, None, 9).unwrap();
    let words: Vec<u32> = b.bits.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
    let want: Vec<u32> = idx.iter().map(|&i| palette[i as usize] & 0x00FF_FFFF).collect();
    assert_eq!(words, want);
    let b = factory::load(&file, 5, None, 5).unwrap();
    let first = u16::from_le_bytes([b.bits[0], b.bits[1]]);
    assert_eq!(first, (0x10 >> 3) << 11 | (0x20 >> 2) << 5 | (0x30 >> 3));
}

/// Load results: no module is a failure, a module that finds no frames is an untouched (empty)
/// success, a frame that will not read is a failure; a scratch buffer shared between loads does not
/// leak one image into the next.
#[test]
fn factory_load_outcomes() {
    assert!(factory::load(b"nothing here", 48, None, 8).is_none(), "no module probes");
    let empty = factory::load(b"anything", 7, None, 8).unwrap();
    assert_eq!((empty.width, empty.height, empty.bits.len()), (0, 0, 0));
    let no_trailer = factory::load(b"GIF89a\x02\x00\x02\x00\x00\x00\x00", 48, None, 8).unwrap();
    assert!(no_trailer.bits.is_empty());
    let mut zero_mask = dib40(2, 1, 16, 3, 0);
    zero_mask.extend_from_slice(&[0; 12]);
    assert!(factory::load(&bmp_file(&zero_mask, &[], &[0; 4]), 4, None, 8).is_none());

    let mut f = factory::GimexFactory::new();
    let mut big = Vec::new();
    assert!(tga::write(&mut big, &info32(8, 8, 8), &bgra(64, true, 5), 32));
    let mut small = Vec::new();
    assert!(tga::write(&mut small, &info32(2, 1, 8), &[1, 2, 3, 4, 5, 6, 7, 8], 8));
    assert_eq!(f.load(&big, 5, None, 8).unwrap().bits.len(), 256);
    assert_eq!(f.load(&small, 5, None, 8).unwrap().bits, [1, 2, 3, 4, 5, 6, 7, 8]);
}

/// Garbage of every shape, under every hint and path, never panics the factory. Inputs whose
/// header asks for more than 4 MiB are skipped (the factory would allocate it, as the original does).
#[test]
fn factory_garbage_resilience() {
    let mut rng = Rng(0xFAC7_0001);
    let heads: [&[u8]; 7] = [b"BM", b"GIF89a", b"\x89PNG\r\n\x1a\n", &[0xFF, 0xD8, 0xFF, 0xE0], b"ShpF", b"SHPI", b""];
    for round in 0..600 {
        let mut bytes = heads[round % heads.len()].to_vec();
        let n = rng.below(200);
        bytes.extend(rng.bytes(n));
        for (hint, path) in
            [(48, None), (50, Some("g.tga")), (50, Some("g.bmp")), (49, Some("g.fsh")), (5, None), (6, None)]
        {
            let Some(module) = gopenlib::select_module(hint, path, &bytes) else { continue };
            let mut r = Reader::open_stream(module, &bytes, StreamKind::File);
            if r.frame_count() > 0 && r.info(0).is_some_and(|i| i.frame_bytes().is_none_or(|n| n > 4 << 20)) {
                continue;
            }
            for ct in [2, 5, 7, 8] {
                if let Some(img) = factory::load(&bytes, hint, path, ct) {
                    // A loaded buffer holds exactly width * height * bytes-per-pixel bytes (or none at all).
                    let want = img.width as usize * img.height as usize * (img.bpp as usize / 8);
                    assert!(img.bits.len() == want || img.bits.is_empty(), "round {round} hint {hint} type {ct}");
                }
            }
        }
    }
}

/// The crate-level decode entry point follows the same rules for file and record streams.
#[test]
fn top_level_decode_for_files_and_records() {
    let px = bgra(12, true, 70);
    let mut tga_bytes = Vec::new();
    assert!(tga::write(&mut tga_bytes, &info32(4, 3, 8), &px, 16));
    let from_file = av_image::decode(&tga_bytes, 50, Some("a.tga"), 0).unwrap();
    let from_record = av_image::decode(&tga_bytes, 5, None, 0).unwrap();
    assert_eq!(from_file.pixels, px);
    assert_eq!(from_record.pixels, px);
    assert!(av_image::decode(&tga_bytes, 7, None, 0).is_none());
    assert!(av_image::decode(b"", 48, None, 0).is_none());
}
