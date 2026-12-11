//! The texture helpers: power-of-two sizes, box corners and the box mesh, textures from a locked
//! 32-bit buffer (plain and DXT3-compressed text), the DXT decode entry points, and the x86 NaN
//! square root. Buffers are real in-memory `PixelBuffer`s; the binding factory is a recorder.

use std::cell::RefCell;
use std::rc::Rc;

use av_iface::{BoundingBox, IntPoint, Rect2D, Vector3};
use av_scene3d::mesh_builder::MeshBuilder;
use av_scene3d::res_model::PrimitiveData;
use av_scene3d::texture_binding::{TextureBindingRef, TextureBufferInfo};
use av_scene3d::texture_utilities::{
    BlockTag, TextureBindingSource, TextureUtilityServices, add_box_mesh, ceil_pow2, convert_dxt1_to_argb8,
    convert_dxt3_to_argb8, create_compressed_texture_from_text_buffer, create_texture_from_buffer,
    create_texture_from_text, make_box_corners, sqrt,
};
use framework::cast::*;
use framework::math::Rect;
use graphic::buffer::{BufferInterface, PixelBuffer};
use graphic::color_type::{BufferColorType, ct};
use graphic::font::FontInterface;
use graphic::wgpu_driver::tex_convert::{PixelDest, dxt_decoder, set_dxt_decoder};

/// What the factory was asked: `(frames, levels, width, height, format, data type, level 0 bytes)`.
type Asked = (u32, u32, u32, u32, u32, u32, Vec<u8>);

/// A binding factory that records every request and answers with driver texture 42, or nothing.
struct Recorder {
    answer: bool,
    asked: RefCell<Vec<Asked>>,
}

impl Recorder {
    fn new(answer: bool) -> Recorder {
        Recorder { answer, asked: RefCell::new(Vec::new()) }
    }
    fn only(&self) -> Asked {
        let a = self.asked.borrow();
        assert_eq!(a.len(), 1, "exactly one factory request");
        a[0].clone()
    }
}

impl TextureBindingSource for Recorder {
    fn get_binding_info(&self, info: &TextureBufferInfo<'_>) -> Option<TextureBindingRef> {
        assert_eq!(info.level_data.len(), 1, "one frame, one level");
        self.asked.borrow_mut().push((
            info.frames,
            info.levels,
            info.width,
            info.height,
            info.format,
            info.data_type,
            info.level_data[0].to_vec(),
        ));
        self.answer.then(|| TextureBindingRef::standalone(vec![42]))
    }
}

/// A `PixelBuffer` of the given size and colour type; every pixel `(x, y)` set by `pixel`.
fn buffer(w: u32, h: u32, color_type: u32, bpp: u32, pixel: impl Fn(u32, u32) -> u32) -> Rc<PixelBuffer> {
    let b = PixelBuffer::new();
    assert!(b.init(w, h, BufferColorType::new(color_type, bpp)), "the buffer initialises");
    for y in 0..h {
        for x in 0..w {
            b.set_pixel(x, y, pixel(x, y));
        }
    }
    b
}

fn le_words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// `ceil_pow2` returns the smallest power of two not below the value, 1 for 0 and 1.
/// Why: textures made from text and buffers are sized to powers of two for the driver.
#[test]
fn ceil_pow2_rounds_up_to_a_power_of_two() {
    let cases = [(0, 1), (1, 1), (2, 2), (3, 4), (5, 8), (17, 32), (1024, 1024), (1025, 2048), (1 << 30, 1 << 30)];
    for (v, want) in cases {
        assert_eq!(ceil_pow2(v), want, "ceil_pow2({v})");
    }
}

/// Past 2^30 the doubling int overflows: the loop stops and returns 0. Values above `i32::MAX`
/// are negative as an int, so the loop never runs and the answer is 1.
/// Why: the helper doubles a signed int, as the original does; it must not loop forever.
#[test]
fn ceil_pow2_past_the_int_range_gives_0_or_1() {
    assert_eq!(ceil_pow2((1 << 30) + 1), 0);
    assert_eq!(ceil_pow2(i32::MAX.cast_unsigned()), 0);
    assert_eq!(ceil_pow2(0x8000_0000), 1);
    assert_eq!(ceil_pow2(u32::MAX), 1);
}

fn bbox(min: [f32; 3], max: [f32; 3]) -> BoundingBox {
    let v = |a: [f32; 3]| Vector3 { x: a[0], y: a[1], z: a[2] };
    BoundingBox { min: v(min), max: v(max) }
}

/// Corner `i` takes max.x for bit 0, max.y for bit 1 and max.z for bit 2.
/// Why: the box mesh indexes the corners by these bits.
#[test]
fn box_corners_follow_the_bit_order() {
    let mut c = [Vector3::default(); 8];
    make_box_corners(&bbox([-1.0, -2.0, -3.0], [1.0, 2.0, 3.0]), &mut c);
    for (i, p) in c.iter().enumerate() {
        let want = Vector3 {
            x: if i & 1 != 0 { 1.0 } else { -1.0 },
            y: if i & 2 != 0 { 2.0 } else { -2.0 },
            z: if i & 4 != 0 { 3.0 } else { -3.0 },
        };
        assert_eq!(*p, want, "corner {i}");
    }
}

/// The corners copy the coordinates bit for bit, NaN payloads and signed zeros included.
/// Why: an empty or degenerate box must not be altered on its way to the mesh.
#[test]
fn box_corners_copy_the_bits_unchanged() {
    let nan = f32::from_bits(0x7FC0_1234);
    let mut c = [Vector3::default(); 8];
    make_box_corners(&bbox([-0.0, nan, 0.0], [0.0, 1.0, -0.0]), &mut c);
    assert_eq!(c[0].x.to_bits(), (-0.0f32).to_bits());
    assert_eq!(c[0].y.to_bits(), 0x7FC0_1234);
    assert_eq!(c[7].z.to_bits(), (-0.0f32).to_bits());
}

/// The box mesh is one primitive of type 6 (quads) with 24 vertices, four per face; its count is
/// set to the vertices added. The first face (normal -z) visits corners 2, 3, 1, 0.
/// Why: this is the mesh the debug bounding boxes draw.
#[test]
fn the_box_mesh_is_six_quads_from_the_corners() {
    let mut c = [Vector3::default(); 8];
    make_box_corners(&bbox([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]), &mut c);
    let mut mb = MeshBuilder::new();
    add_box_mesh(&mut mb, &c);
    let va = mb.mesh.vertices.as_ref().unwrap();
    assert_eq!(va.count, 24);
    assert_eq!(mb.mesh.prims.as_ref().unwrap().prims, [PrimitiveData { prim_type: 6, first: 0, count: 24 }]);
    let want = [[0.0, 2.0, 0.0], [1.0, 2.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 0.0]];
    for (i, w) in want.iter().enumerate() {
        assert_eq!(va.position(i), *w, "face 0 vertex {i}");
    }
    // The last face (normal -x) visits corners 2, 0, 4, 6: all at x = 0.
    assert!((20..24).all(|i| va.position(i)[0] == 0.0));
    assert_eq!(mb.normal, [-1.0, 0.0, 0.0], "the builder keeps the last face's normal");
    assert!(mb.normal[1].is_sign_negative() && mb.normal[2].is_sign_negative());
}

/// Each face is lit by its own normal: with the light along +z and a white colour, the +z face is
/// fully lit (0xFFFFFFFF), the side faces get the ambient 0x4D and the -z face, at factor -0.4,
/// wraps to 0x9B per channel.
/// Why: the face colours make the box readable; the unclamped back face is the original's look.
#[test]
fn the_box_faces_are_lit_by_their_normals() {
    let mut c = [Vector3::default(); 8];
    make_box_corners(&bbox([0.0; 3], [1.0; 3]), &mut c);
    let mut mb = MeshBuilder::new();
    mb.set_dir_light(&[0.0, 0.0, 1.0]).c4(&[1.0, 1.0, 1.0, 1.0]);
    add_box_mesh(&mut mb, &c);
    let va = mb.mesh.vertices.as_ref().unwrap();
    let color = |i: usize| u32::from_le_bytes(va.data[i * 16 + 12..i * 16 + 16].try_into().unwrap());
    assert!((0..4).all(|i| color(i) == 0xFF9B_9B9B), "-z face");
    assert!((4..8).all(|i| color(i) == 0xFFFF_FFFF), "+z face");
    assert!((8..24).all(|i| color(i) == 0xFF4D_4D4D), "side faces");
}

/// On a builder that already holds vertices, the box primitive starts after them and counts only
/// its own 24.
/// Why: the count is `vertex count - first`, not the total.
#[test]
fn the_box_mesh_counts_only_its_own_vertices() {
    let c = [Vector3::default(); 8];
    let mut mb = MeshBuilder::new();
    mb.begin(0).p(&[0.0; 3]).p(&[0.0; 3]);
    add_box_mesh(&mut mb, &c);
    let prims = &mb.mesh.prims.as_ref().unwrap().prims;
    assert_eq!(prims[1], PrimitiveData { prim_type: 6, first: 2, count: 24 });
    assert_eq!(prims[0].count, 0, "the earlier primitive is not closed");
}

/// The block tag wraps a float and gives it back unchanged.
/// Why: it is a plain value wrapper; equality is float equality.
#[test]
fn the_block_tag_round_trips_its_float() {
    assert_eq!(BlockTag::new(2.5).to_f32(), 2.5);
    assert_eq!(BlockTag::default(), BlockTag(0.0));
    assert_eq!(BlockTag::new(-0.0), BlockTag(0.0), "float equality: -0 == 0");
    assert_ne!(BlockTag::new(f32::NAN), BlockTag::new(f32::NAN));
}

/// The square root of a negative number is the x86 default NaN 0xFFC00000 (sign set) on every
/// target; a NaN argument stays a NaN; -0 and infinity follow IEEE.
/// Why: the NaN bits flow into saves and the differential tests compare them bit for bit.
#[test]
fn sqrt_uses_the_x86_default_nan() {
    assert_eq!(sqrt(4.0), 2.0);
    assert_eq!(sqrt(2.0), std::f32::consts::SQRT_2);
    assert_eq!(sqrt(-1.0).to_bits(), 0xFFC0_0000);
    assert_eq!(sqrt(f32::NEG_INFINITY).to_bits(), 0xFFC0_0000);
    assert_eq!(sqrt(-0.0).to_bits(), (-0.0f32).to_bits());
    assert_eq!(sqrt(f32::INFINITY), f32::INFINITY);
    assert!(sqrt(f32::NAN).is_nan());
}

/// Without a buffer or an out slot the call fails and the factory is never asked.
/// Why: callers pass optional pointers, as the original's do.
#[test]
fn a_texture_needs_a_buffer_and_an_out_slot() {
    let f = Recorder::new(true);
    let b = buffer(4, 4, ct::ARGB8888, 32, |_, _| 0);
    let mut out = None;
    assert!(!create_texture_from_buffer(None, Some(&mut out), None, Some(&f)));
    assert!(!create_texture_from_buffer(Some(&*b), None, None, Some(&f)));
    assert!(f.asked.borrow().is_empty());
    assert!(out.is_none());
}

/// The whole buffer becomes one frame, one level, in format 3 with the 32-bit data type 1; the
/// level data is the locked surface; the buffer is unlocked afterwards.
/// Why: UI images become textures this way.
#[test]
fn a_whole_buffer_becomes_a_one_level_texture() {
    let f = Recorder::new(true);
    let b = buffer(4, 2, ct::ARGB8888, 32, |x, y| 0xFF00_0000 | (y << 8) | x);
    let mut out = None;
    assert!(create_texture_from_buffer(Some(&*b), Some(&mut out), None, Some(&f)));
    assert_eq!(out.as_ref().map(|b| b.texture(0)), Some(42));
    let (frames, levels, w, h, format, data_type, data) = f.only();
    assert_eq!((frames, levels, w, h, format, data_type), (1, 1, 4, 2, 3, 1));
    let want: Vec<u32> = (0..2).flat_map(|y| (0..4).map(move |x| 0xFF00_0000 | (y << 8) | x)).collect();
    assert_eq!(data, le_words(&want));
    assert!(!b.is_locked());
}

/// With a rectangle the size is its width and height, and the data starts at
/// `stride * top + bytes_per_pixel * left`.
/// Why: sub-images of an atlas buffer become their own textures.
#[test]
fn a_rectangle_selects_the_size_and_the_data_start() {
    let f = Recorder::new(true);
    let b = buffer(4, 3, ct::ARGB8888, 32, |x, y| y * 16 + x);
    let mut out = None;
    let r = Rect::new(1, 1, 3, 3);
    assert!(create_texture_from_buffer(Some(&*b), Some(&mut out), Some(&r), Some(&f)));
    let (_, _, w, h, _, _, data) = f.only();
    assert_eq!((w, h), (2, 2));
    // Stride 16: the data starts at 16 + 4 = 20, pixel (1, 1), and runs to the end of the surface.
    assert_eq!(data.len(), 48 - 20);
    assert_eq!(&data[..8], &le_words(&[17, 18])[..]);
}

/// Each buffer colour type maps to its data type (RGB555 and ARGB1555 10, ARGB4444 13, RGB565 and
/// 8-bit 14, the 32-bit types 1), always in format 3.
/// Why: the driver picks the texel layout from this pair.
#[test]
fn buffer_colour_types_map_to_their_data_types() {
    let cases = [
        (ct::BYTE8, 8, 14),
        (ct::RGB555, 16, 10),
        (ct::RGB565, 16, 14),
        (ct::ARGB1555, 16, 10),
        (ct::ARGB4444, 16, 13),
        (ct::XRGB8888, 32, 1),
        (ct::ARGB8888, 32, 1),
    ];
    for (color_type, bpp, want) in cases {
        let f = Recorder::new(true);
        let b = buffer(2, 2, color_type, bpp, |_, _| 0);
        let mut out = None;
        assert!(create_texture_from_buffer(Some(&*b), Some(&mut out), None, Some(&f)));
        let (_, _, _, _, format, data_type, _) = f.only();
        assert_eq!((format, data_type), (3, want), "colour type {color_type}");
    }
}

/// When the factory makes no binding the call fails, the out slot holds nothing and the buffer
/// is unlocked all the same.
/// Why: a failed texture must not leave the buffer locked for the next drawer.
#[test]
fn a_refused_binding_fails_and_unlocks() {
    let f = Recorder::new(false);
    let b = buffer(2, 2, ct::ARGB8888, 32, |_, _| 0);
    let mut out = Some(TextureBindingRef::standalone(vec![7]));
    assert!(!create_texture_from_buffer(Some(&*b), Some(&mut out), None, Some(&f)));
    assert!(out.is_none(), "the old content is replaced by the factory's answer");
    assert!(!b.is_locked());
}

/// A buffer that cannot be locked (never initialised: no surface) fails before asking anything.
/// Why: the lock is the only way to reach the pixels.
#[test]
fn an_unlockable_buffer_fails_without_asking() {
    let f = Recorder::new(true);
    let b = PixelBuffer::new();
    let mut out = None;
    assert!(!create_texture_from_buffer(Some(&*b), Some(&mut out), None, Some(&f)));
    assert!(f.asked.borrow().is_empty());
}

/// A lockable buffer with no factory service is a broken setup.
/// Why: the original dereferences the missing service; the port stops with a clear message.
#[test]
#[should_panic(expected = "cIS3DTextureBindingFactory service")]
fn a_missing_factory_service_panics() {
    let b = buffer(2, 2, ct::ARGB8888, 32, |_, _| 0);
    let mut out = None;
    create_texture_from_buffer(Some(&*b), Some(&mut out), None, None);
}

/// The compressed path only takes 32-bit ARGB buffers (colour type 9) whose sides are multiples
/// of 4.
/// Why: DXT3 works on whole 4x4 blocks of an alpha channel.
#[test]
fn compressed_text_needs_argb8888_and_whole_blocks() {
    let f = Recorder::new(true);
    let mut out = None;
    let xrgb = buffer(4, 4, ct::XRGB8888, 32, |_, _| 0);
    assert!(!create_compressed_texture_from_text_buffer(&*xrgb, &mut out, &f));
    let narrow = buffer(6, 4, ct::ARGB8888, 32, |_, _| 0);
    assert!(!create_compressed_texture_from_text_buffer(&*narrow, &mut out, &f));
    let short = buffer(4, 2, ct::ARGB8888, 32, |_, _| 0);
    assert!(!create_compressed_texture_from_text_buffer(&*short, &mut out, &f));
    assert!(!create_compressed_texture_from_text_buffer(&*PixelBuffer::new(), &mut out, &f), "no surface to lock");
    assert!(f.asked.borrow().is_empty());
}

/// One 4x4 block: each row's alpha word holds the top nibble of the four pixels' alpha, first
/// pixel lowest; then the colours 0x0000 and 0xFFFF and every index 1 (white). Colour channels and
/// the low alpha nibble are ignored. Format 9, data type 0.
/// Why: text is drawn white and its antialiased coverage lives in the alpha channel.
#[test]
fn a_text_block_keeps_the_alpha_nibbles_and_turns_white() {
    let f = Recorder::new(true);
    let b = buffer(4, 4, ct::ARGB8888, 32, |x, y| ((((y * 4 + x) << 4) | 0xF) << 24) | 0x0012_3456);
    let mut out = None;
    assert!(create_compressed_texture_from_text_buffer(&*b, &mut out, &f));
    let (frames, levels, w, h, format, data_type, data) = f.only();
    assert_eq!((frames, levels, w, h, format, data_type), (1, 1, 4, 4, 9, 0));
    let block = [0x10, 0x32, 0x54, 0x76, 0x98, 0xBA, 0xDC, 0xFE, 0x00, 0x00, 0xFF, 0xFF, 0x55, 0x55, 0x55, 0x55];
    assert_eq!(data, block);
    assert!(out.is_some());
    assert!(!b.is_locked());
}

/// Blocks go left to right along a block row, then down: an 8x4 buffer gives two blocks side by
/// side and a 4x8 buffer two blocks one above the other.
/// Why: the block order must match DXT3's, or glyphs come out shuffled.
#[test]
fn text_blocks_are_ordered_by_rows_of_blocks() {
    let f = Recorder::new(true);
    let wide = buffer(8, 4, ct::ARGB8888, 32, |x, _| (x << 4) << 24);
    let mut out = None;
    assert!(create_compressed_texture_from_text_buffer(&*wide, &mut out, &f));
    let tall = buffer(4, 8, ct::ARGB8888, 32, |_, y| (y << 4) << 24);
    assert!(create_compressed_texture_from_text_buffer(&*tall, &mut out, &f));
    let asked = f.asked.borrow();
    let alpha_rows = |d: &[u8], block: usize| -> Vec<u16> {
        (0..4).map(|r| u16::from_le_bytes([d[block * 16 + r * 2], d[block * 16 + r * 2 + 1]])).collect()
    };
    assert_eq!((asked[0].2, asked[0].3, asked[0].6.len()), (8, 4, 32));
    assert_eq!(alpha_rows(&asked[0].6, 0), [0x3210; 4]);
    assert_eq!(alpha_rows(&asked[0].6, 1), [0x7654; 4]);
    assert_eq!((asked[1].2, asked[1].3, asked[1].6.len()), (4, 8, 32));
    assert_eq!(alpha_rows(&asked[1].6, 0), [0x0000, 0x1111, 0x2222, 0x3333]);
    assert_eq!(alpha_rows(&asked[1].6, 1), [0x4444, 0x5555, 0x6666, 0x7777]);
}

/// A refused compressed binding fails and still unlocks the buffer.
/// Why: the same cleanup as the uncompressed path.
#[test]
fn a_refused_compressed_binding_fails_and_unlocks() {
    let f = Recorder::new(false);
    let b = buffer(4, 4, ct::ARGB8888, 32, |_, _| 0);
    let mut out = None;
    assert!(!create_compressed_texture_from_text_buffer(&*b, &mut out, &f));
    assert_eq!(f.asked.borrow().len(), 1);
    assert!(!b.is_locked());
}

/// Services without any font: text textures cannot be made.
struct NoFont(Recorder);

impl TextureUtilityServices for NoFont {
    fn texture_binding_factory(&self) -> Option<&dyn TextureBindingSource> {
        Some(&self.0)
    }
    fn sl_texture_binding_factory(&self) -> &dyn TextureBindingSource {
        &self.0
    }
    fn system_font(&self, _id: i32) -> Option<Rc<dyn FontInterface>> {
        None
    }
    fn create_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        unreachable!("no buffer is made without a font")
    }
}

/// Without a font and without the system font the call fails at once: no buffer is made and the
/// size and rectangle outputs are left untouched.
/// Why: the outputs are only written once a font exists.
#[test]
fn text_without_any_font_fails_and_writes_nothing() {
    let s = NoFont(Recorder::new(true));
    let mut out = None;
    let mut size = IntPoint { x: -7, y: -9 };
    let mut rect = Rect2D { right: 1.0, bottom: 2.0, left: 3.0, top: 4.0 };
    assert!(!create_texture_from_text(b"Hello\0junk", &mut out, None, Some(&mut size), Some(&mut rect), true, &s));
    assert_eq!((size.x, size.y), (-7, -9));
    assert_eq!(rect, Rect2D { right: 1.0, bottom: 2.0, left: 3.0, top: 4.0 });
    assert!(s.0.asked.borrow().is_empty());
}

/// Writes the decoder's arguments into the first bytes of the destination.
fn recording_decoder(dxt: u32, dst: &mut [u8], pitch: usize, src: &[u8], w: u32, h: u32, to: PixelDest) {
    dst[..6].copy_from_slice(&[
        dxt.trunc::<u8>(),
        w.trunc::<u8>(),
        h.trunc::<u8>(),
        pitch.trunc::<u8>(),
        src.len().trunc::<u8>(),
        u8::from(to == PixelDest::Argb8),
    ]);
}

/// The DXT entry points pass the DXT kind, the destination pitch and the size rounded down to
/// whole 4x4 blocks to the installed decoder, in ARGB8; the source pitch is not used. Without a
/// decoder nothing is written.
/// Why: the decoding itself lives in the image crate; these are the arguments it relies on.
#[test]
fn dxt_conversion_hands_whole_blocks_to_the_installed_decoder() {
    let previous = dxt_decoder();
    let src = [0u8; 24];
    set_dxt_decoder(Some(recording_decoder));
    let mut dst = [0u8; 8];
    convert_dxt1_to_argb8(&mut dst, &src, 64, 999, 10, 7);
    assert_eq!(dst[..6], [1, 8, 4, 64, 24, 1]);
    let mut dst = [0u8; 8];
    convert_dxt3_to_argb8(&mut dst, &src, 32, 0, 16, 16);
    assert_eq!(dst[..6], [3, 16, 16, 32, 24, 1]);
    set_dxt_decoder(None);
    let mut dst = [0xAAu8; 8];
    convert_dxt1_to_argb8(&mut dst, &src, 64, 0, 8, 8);
    assert_eq!(dst, [0xAA; 8]);
    set_dxt_decoder(previous);
}
