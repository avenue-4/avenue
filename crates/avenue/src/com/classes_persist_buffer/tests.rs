use super::*;
use crate::db_segment::ReadRecord;
use framework::object::RoleLookup as _;
use graphic::color_type::ct;
use graphic::ids::IID_IGZBUFFER;
use persist::iface::IID_IGZ_PERSIST_RESOURCE;

fn buffer(w: u32, h: u32, t: u32) -> Rc<dyn BufferInterface> {
    let b = graphic::buffer::PixelBuffer::new() as Rc<dyn BufferInterface>;
    assert!(b.init(w, h, BufferColorType::of(t)));
    b
}
fn rd(bytes: Vec<u8>) -> Rc<ReadRecord> {
    ReadRecord::detached(zero_key(), bytes, false)
}
fn wr() -> Rc<ReadRecord> {
    ReadRecord::detached(zero_key(), Vec::new(), true)
}
fn pixels(b: &dyn BufferInterface) -> Vec<u32> {
    let mut v = Vec::new();
    for y in 0..b.height() {
        for x in 0..b.width() {
            v.push(b.get_pixel(x, y));
        }
    }
    v
}
/// A BMP: file header, 40-byte header, palette, pixels.
fn bmp(w: u32, h: u32, bits: u16, comp: u32, pal: &[[u8; 4]], px: &[u8]) -> Vec<u8> {
    let off = 14 + 40 + pal.len().trunc::<u32>() * 4;
    let mut v = Vec::new();
    v.extend_from_slice(b"BM");
    v.extend_from_slice(&(off + px.len().trunc::<u32>()).to_le_bytes());
    v.extend_from_slice(&[0; 4]);
    v.extend_from_slice(&off.to_le_bytes());
    let mut info = [0u8; 40];
    info[0..4].copy_from_slice(&40u32.to_le_bytes());
    info[4..8].copy_from_slice(&w.to_le_bytes());
    info[8..12].copy_from_slice(&h.to_le_bytes());
    info[12..14].copy_from_slice(&1u16.to_le_bytes());
    info[14..16].copy_from_slice(&bits.to_le_bytes());
    info[16..20].copy_from_slice(&comp.to_le_bytes());
    info[20..24].copy_from_slice(&(px.len().trunc::<u32>()).to_le_bytes());
    info[32..36].copy_from_slice(&(pal.len().trunc::<u32>()).to_le_bytes());
    v.extend_from_slice(&info);
    for c in pal {
        v.extend_from_slice(c);
    }
    v.extend_from_slice(px);
    v
}

/// A 24-bit BMP record into a 32-bit buffer (rows bottom-up), and into a 24-bit-per-pixel
/// type through `translate_24_to_16` on a 16-bit buffer.
#[test]
fn bmp_record_24_bit() {
    // 1x2: bottom row blue, top row red (B, G, R + 1 byte pad each).
    let px = [0xff, 0, 0, 0, 0, 0, 0xff, 0];
    let data = bmp(1, 2, 24, 0, &[], &px);
    let r = PersistBufferResource::with_buffer(
        BufferColorType::of(ct::ARGB8888),
        Some(graphic::buffer::PixelBuffer::new() as Rc<dyn BufferInterface>),
    );
    assert!(r.load_from_record(&*rd(data.clone()), false));
    assert_eq!(pixels(&*r.get_buffer().unwrap()), vec![0xffff_0000, 0xff00_00ff]);
    let r16 = PersistBufferResource::with_buffer(
        BufferColorType::of(ct::RGB565),
        Some(graphic::buffer::PixelBuffer::new() as Rc<dyn BufferInterface>),
    );
    assert!(r16.load_bmp_from_record(&*rd(data), false));
    assert_eq!(pixels(&*r16.get_buffer().unwrap()), vec![0xf800, 0x001f]);
}

/// An RLE8 BMP record: a run, an absolute copy and the end markers; an 8-bit palette into a
/// 16-bit buffer.
#[test]
fn bmp_record_rle8() {
    let pal = [[0, 0, 0, 0], [0xff, 0xff, 0xff, 0]];
    // 4x1: run of 2 ones, absolute 2 bytes (0, 1), end of bitmap.
    let rle = [2, 1, 0, 2, 0, 1, 0, 1];
    let data = bmp(4, 1, 8, 1, &pal, &rle);
    let r = PersistBufferResource::with_buffer(
        BufferColorType::of(ct::RGB565),
        Some(graphic::buffer::PixelBuffer::new() as Rc<dyn BufferInterface>),
    );
    // The absolute copy reads 2 bytes after the (0, 2) marker: the "delta" branch takes
    // (0, 2) as a move (dx 0, dy 1), the original's reading.
    assert!(r.load_bmp_from_record(&*rd(data), false));
    let p = pixels(&*r.get_buffer().unwrap());
    assert_eq!(&p[..2], &[0xffff, 0xffff]);
    let mut out = vec![0u8; 8];
    rle8_decode_record(&[3, 7, 0, 0, 1, 9, 0, 1], &mut out, 4, 2);
    assert_eq!(out, vec![7, 7, 7, 0, 9, 0, 0, 0]);
    let mut out = vec![0u8; 8];
    rle8_decode_file(&[0, 3, 1, 2, 3, 0, 0, 0, 2, 5], &mut out, 4);
    assert_eq!(out, vec![1, 2, 3, 0, 5, 5, 0, 0]);
}

/// Not a BMP: the TGA reader takes it (type 2, 24 bits, bottom-up), plain and RLE.
#[test]
fn tga_record() {
    let mut t = vec![0u8, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    t.extend_from_slice(&2u16.to_le_bytes());
    t.extend_from_slice(&1u16.to_le_bytes());
    t.extend_from_slice(&[24, 0]);
    t.extend_from_slice(&[0xff, 0, 0, 0, 0xff, 0]); // blue, green
    let r = PersistBufferResource::with_buffer(
        BufferColorType::of(ct::ARGB8888),
        Some(graphic::buffer::PixelBuffer::new() as Rc<dyn BufferInterface>),
    );
    assert!(r.load_from_record(&*rd(t.clone()), false));
    // The converter makes an opaque alpha from a source without one.
    assert_eq!(pixels(&*r.get_buffer().unwrap()), vec![0xff00_00ff, 0xff00_ff00]);
    // RLE: one run packet of 2 red pixels.
    let mut rle = t[..18].to_vec();
    rle[2] = 10;
    rle.extend_from_slice(&[0x81, 0, 0, 0xff]);
    // The loader does not Shutdown first: Init on the initialised buffer fails.
    assert!(!r.load_tga_from_record(&*rd(rle.clone()), false));
    let r = PersistBufferResource::with_buffer(
        BufferColorType::of(ct::ARGB8888),
        Some(graphic::buffer::PixelBuffer::new() as Rc<dyn BufferInterface>),
    );
    assert!(r.load_tga_from_record(&*rd(rle), false));
    assert_eq!(pixels(&*r.get_buffer().unwrap()), vec![0xffff_0000, 0xffff_0000]);
    // Image type 1 (colour-mapped): refused.
    let mut bad = t.clone();
    bad[2] = 1;
    assert!(!r.load_tga_from_record(&*rd(bad), false));
    let mut out = vec![0u8; 6];
    tga_rle_decode(&[0x01, 1, 2, 3, 4, 5, 6], &mut out, 3, 6);
    assert_eq!(out, vec![1, 2, 3, 4, 5, 6]);
}

/// The dither into an ARGB4444 buffer when the color type is 1: white stays white, alpha 0xf.
#[test]
fn dither_24_to_argb4() {
    let px = [0xff; 8];
    let data = bmp(2, 1, 24, 0, &[], &px);
    let r = PersistBufferResource::with_buffer(BufferColorType::from_packed(1), Some(buffer(1, 1, ct::ARGB4444)));
    let b = r.get_buffer().unwrap();
    b.shutdown();
    // Init uses the color type field (type 1) in the port's PixelBuffer: give it a type-7 buffer
    // instead.
    assert!(b.init(2, 1, BufferColorType::of(ct::ARGB4444)));
    let info =
        BitmapInfo { width: 2, height: 1, bit_count: 24, compression: 0, clr_used: 0, colors: vec![[0; 4]; 256] };
    assert!(b.lock(LOCK_RW));
    assert!(r.bmp_translate(&*b, &info, &data[54..]));
    b.unlock(LOCK_RW);
    assert_eq!(pixels(&*b), vec![0xffff, 0xffff]);
    // ARGB8 with a dark pixel: the error carries to the next pixel.
    assert!(b.lock(LOCK_RW));
    r.translate_argb8_to_argb4_dither(&*b, 2, 1, &[0x08, 0x08, 0x08, 0xff, 0x08, 0x08, 0x08, 0xff], 0, 8);
    b.unlock(LOCK_RW);
    assert_eq!(pixels(&*b), vec![0xf000, 0xf000]);
}

/// The factory's own format: `SaveToSerialRecord` (raw and compressed) and back.
#[test]
fn factory_serial_round_trip() {
    let f = PersistBufferResourceFactory::new();
    let b = buffer(3, 2, ct::RGB565);
    for (i, v) in [1u32, 2, 3, 4, 5, 6].iter().enumerate() {
        b.set_pixel(i.trunc::<u32>() % 3, i.trunc::<u32>() / 3, *v);
    }
    for compress in [false, true] {
        let w = wr();
        assert!(f.save_to_serial_record(Some(&b), Some(&*w as &dyn PersistDBSerialRecord), compress));
        let bytes = w.written_bytes().unwrap();
        assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), if compress { 2 } else { 1 });
        let o = f.load_from_serial_record(Some(&*rd(bytes) as &dyn PersistDBSerialRecord), false).unwrap().unwrap();
        if compress || o.get_color_surface_stride().cast_unsigned() == 3 * 2 {
            assert_eq!(pixels(&*o), vec![1, 2, 3, 4, 5, 6]);
        } else {
            // Version 1 with a padded stride: the source row advances by the stride and the
            // destination by the packed row (the original's skew): row 1 lands at byte 6.
            let stride = o.get_color_surface_stride().wrap::<usize>();
            let mut tmp = Vec::new();
            for v in [1u16, 2, 3, 4, 5, 6] {
                tmp.extend_from_slice(&v.to_le_bytes());
            }
            let mut surf = vec![0u8; stride * 2];
            surf[..6].copy_from_slice(&tmp[..6]);
            for i in 0..6 {
                if 6 + i < surf.len() {
                    surf[6 + i] = tmp.get(stride + i).copied().unwrap_or(0);
                }
            }
            let want: Vec<u32> = (0..6)
                .map(|i| {
                    let (x, y) = (i % 3, i / 3);
                    let o = y * stride + x * 2;
                    u32::from(u16::from_le_bytes([surf[o], surf[o + 1]]))
                })
                .collect();
            assert_eq!(pixels(&*o), want);
        }
    }
    // The 0x856ddbac array.
    let mut v = Vec::new();
    for x in [PERSIST_BUFFER_RESOURCE_TYPE, 1, 2, 7, 9] {
        v.extend_from_slice(&x.to_le_bytes());
    }
    let o = f.load_from_serial_record(Some(&*rd(v) as &dyn PersistDBSerialRecord), false).unwrap().unwrap();
    assert_eq!(o.get_color_type().bits_per_pixel, 16, "type 3 (16 bits; GZBuffer resolves 3 to the screen format)");
    assert_eq!(pixels(&*o), vec![7, 9]);
    // An unknown version: accepted with no buffer.
    let out = f.load_from_serial_record(Some(&*rd(vec![5, 0, 0, 0]) as &dyn PersistDBSerialRecord), false);
    assert!(matches!(out, Ok(None)));
    assert!(f.load_from_serial_record(None, false).is_err());
    assert!(!f.save_to_serial_record(None, Some(&*wr() as &dyn PersistDBSerialRecord), true));
}

/// `CreateInstance`, `SerialRead` into a resource's buffer, `LoadFromFile` from a BMP on disk, the
/// zero slots and the COM faces.
#[test]
fn factory_slots() {
    let f = PersistBufferResourceFactory::new();
    assert_eq!(f.color_type(), 1);
    assert!(f.create_instance(1, IID_IGZ_PERSIST_RESOURCE).is_none());
    f.set_color_type(ct::ARGB8888);
    let res = f
        .create_instance(PERSIST_BUFFER_RESOURCE_TYPE, IID_IGZ_PERSIST_RESOURCE)
        .unwrap()
        .role::<dyn PersistResourceInterface>()
        .unwrap();
    let px = [0, 0xff, 0, 0];
    let data = bmp(1, 1, 24, 0, &[], &px);
    assert!(
        !f.serial_read(
            &(res.clone() as std::rc::Rc<dyn PersistResourceInterface>),
            &(rd(data.clone()) as std::rc::Rc<dyn PersistDBSerialRecord>)
        ),
        "type not set"
    );
    res.set_type(PERSIST_BUFFER_RESOURCE_TYPE);
    assert!(f.serial_read(
        &(res.clone() as std::rc::Rc<dyn PersistResourceInterface>),
        &(rd(data.clone()) as std::rc::Rc<dyn PersistDBSerialRecord>)
    ));
    let face = res.role::<dyn PersistBufferResourceInterface>().unwrap();
    assert_eq!(pixels(&*face.get_buffer().unwrap()), vec![0xff00_ff00]);
    assert!(!f.serial_write(
        &(res.clone() as std::rc::Rc<dyn PersistResourceInterface>),
        &(wr() as std::rc::Rc<dyn PersistDBSerialRecord>)
    ));
    let p = std::env::temp_dir().join(format!("sc4port-pbuf-{}.bmp", std::process::id()));
    std::fs::write(&p, &data).unwrap();
    let out = f.load_from_file(
        &EngineString::from_str(&p.to_string_lossy()),
        false,
        BufferColorType::of(ct::ARGB8888),
        false,
    );
    assert_eq!(pixels(&*out.unwrap()), vec![0xff00_ff00]);
    std::fs::remove_file(&p).unwrap();
    assert!(f.load_from_file(&EngineString::from_str(""), false, BufferColorType::of(5), false).is_none());
    assert!(!f.save_to_file(&EngineString::new(), &mut None));
    assert!(f.load_from_resource_id(1, false, BufferColorType::of(5), false).is_none());
    let obj: Rc<dyn Object> = create_gz_persist_buffer_resource_factory().into();
    assert!(obj.clone().by_id(IID_IGZ_PERSIST_BUFFER_RESOURCE_FACTORY).is_some());
    let factory = PersistFactory::new(PersistBufferResourceFactory::new());
    let own = factory.clone().by_id(PersistBufferResourceFactory::OWN_IID).expect("its own ID");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&own), Rc::as_ptr(&factory)), "its own ID gives the factory itself");
    assert!(face.buffer_as(IID_IGZBUFFER).is_some());
    face.set_buffer(None);
    assert!(face.buffer_as(IID_IGZBUFFER).is_none());
}
