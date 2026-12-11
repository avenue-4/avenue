//! The `FreeType` reimplementation (`graphic::font::ft`) on the synthetic
//! font of `font_support`: face fields, charmap lookups and glyph outlines
//! follow from the font's design, which is known exactly.

#[path = "font_support/mod.rs"]
mod synth;

use framework::cast::*;
use graphic::font::ft::Face;

#[test]
fn face_reports_the_names_and_glyph_count_of_the_font() {
    let dir = synth::FontDir::new("ft-face");
    let face = Face::new_face(dir.font()).expect("synthetic font loads");
    assert_eq!(face.num_glyphs, 6);
    assert_eq!(face.family_name.as_deref(), Some("Synth"));
}

fn sized(dir: &synth::FontDir, px: u32) -> Face {
    let mut face = Face::new_face(dir.font()).unwrap();
    assert_eq!(face.set_pixel_sizes(px, px), 0);
    face
}

#[test]
fn unicode_charmap_maps_characters_to_their_glyphs() {
    let dir = synth::FontDir::new("ft-cmap");
    let face = sized(&dir, 10);
    for (c, g, (), ()) in synth::GLYPHS.iter().filter_map(|g| g.0.map(|c| (c, g.1, (), ()))) {
        assert_eq!(face.get_char_index(c as u32), u32::from(g), "{c:?}");
    }
    assert_eq!(face.get_char_index('Z' as u32), 0, "unmapped characters give the missing glyph");
    assert_eq!(face.get_char_index(0x4E00), 0);
}

#[test]
fn advance_scales_with_the_pixel_size() {
    let dir = synth::FontDir::new("ft-advance");
    // 'A' advances 700 units of 1000: 7 px at 10 px, 14 px at 20 px.
    for (px, want) in [(10, 7), (20, 14), (30, 21)] {
        let face = sized(&dir, px);
        let g = face.load_glyph(face.get_char_index('A' as u32)).unwrap();
        assert_eq!(g.advance.x >> 16, want, "{px} px");
    }
}

#[test]
fn monochrome_bitmap_has_the_grid_fitted_cell_of_the_designed_box() {
    let dir = synth::FontDir::new("ft-bitmap");
    let face = sized(&dir, 12);
    let g = face.load_glyph(face.get_char_index('A' as u32)).unwrap();
    let bm = graphic::font::ft::face::glyph_to_bitmap(&g, true).unwrap();
    // 'A' covers x 100..600 and y 0..700 units: 1.2..7.2 by 0..8.4 px at 12 px,
    // so the grid-fitted cell is 7 columns by 9 rows starting 1 px in.
    assert_eq!((bm.left, bm.width, bm.rows), (1, 7, 9));
    assert_eq!(bm.top, 9);
    assert!(bm.buffer.len() >= bm.pitch.wrap::<usize>() * bm.rows as usize);
    assert!(bm.buffer.iter().any(|&b| b != 0), "the rectangle leaves some ink");
}

#[test]
fn smooth_bitmap_is_fully_covered_inside_the_box() {
    let dir = synth::FontDir::new("ft-smooth");
    let face = sized(&dir, 10);
    let g = face.load_glyph(face.get_char_index('i' as u32)).unwrap();
    let bm = graphic::font::ft::face::glyph_to_bitmap(&g, false).unwrap();
    assert_eq!((bm.width, bm.rows), (1, 7));
    assert!((0..7).all(|r| bm.buffer[r * bm.pitch.wrap::<usize>()] == 255));
}

#[test]
fn space_has_an_advance_and_no_ink() {
    let dir = synth::FontDir::new("ft-space");
    let face = sized(&dir, 10);
    let g = face.load_glyph(face.get_char_index(' ' as u32)).unwrap();
    assert_eq!(g.advance.x >> 16, 4);
    assert_eq!(g.outline.get_cbox().x_max, g.outline.get_cbox().x_min);
}

#[test]
fn glyph_index_past_the_end_is_rejected() {
    let dir = synth::FontDir::new("ft-range");
    let face = sized(&dir, 10);
    assert!(face.load_glyph(6).is_err());
    assert!(face.load_glyph(5).is_ok());
}

#[test]
fn file_that_is_not_a_font_is_rejected() {
    let dir = synth::FontDir::new("ft-bad");
    let p = dir.0.join("junk.ttf");
    std::fs::write(&p, b"this is not a font file at all").unwrap();
    assert!(Face::new_face(&p).is_err());
    assert!(Face::new_face(dir.0.join("missing.ttf")).is_err());
}

/// The synthetic font wrapped in the encrypted container: magic, big-endian
/// length, one key byte, then the data XOR the key.
fn wrapped(key: u8) -> (Vec<u8>, Vec<u8>) {
    let plain = synth::font_bytes("Synth");
    let mut file = b"MXFN".to_vec();
    file.extend_from_slice(&(plain.len().trunc::<u32>()).to_be_bytes());
    file.push(key);
    file.extend(plain.iter().map(|b| b ^ key));
    (plain, file)
}

#[test]
fn encrypted_container_reads_back_the_plain_font() {
    let (plain, file) = wrapped(0x5A);
    let s = graphic::font::stream::FontStream::from_bytes(file);
    assert!(s.is_mxf());
    assert_eq!(s.key(), 0x5A);
    let mut head = [0u8; 12];
    assert_eq!(s.read(0, &mut head), 12);
    assert_eq!(&head[..], &plain[..12]);
}

#[test]
fn encrypted_font_loads_like_the_plain_one() {
    let (_, file) = wrapped(0xC3);
    let face = Face::from_stream(graphic::font::stream::FontStream::from_bytes(file)).expect("loads");
    assert_eq!(face.num_glyphs, 6);
    assert_eq!(face.get_char_index('B' as u32), 3);
}

#[test]
fn files_without_the_magic_are_read_as_they_are() {
    let plain = synth::font_bytes("Synth");
    let s = graphic::font::stream::FontStream::from_bytes(plain.clone());
    assert!(!s.is_mxf());
    assert_eq!(s.size(), plain.len() as u64);
    let mut buf = vec![0u8; 20];
    assert_eq!(s.read(4, &mut buf), 20);
    assert_eq!(&buf[..], &plain[4..24]);
    let short = graphic::font::stream::FontStream::from_bytes(b"MXFN123".to_vec());
    assert!(!short.is_mxf());
}
