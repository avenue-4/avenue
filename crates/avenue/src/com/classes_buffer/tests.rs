use super::*;
use crate::db_segment::ReadRecord;
use graphic::color_type::ct;

fn buffer(w: u32, h: u32, t: u32) -> Rc<dyn BufferInterface> {
    let b = graphic::buffer::PixelBuffer::new() as Rc<dyn BufferInterface>;
    assert!(b.init(w, h, BufferColorType::of(t)));
    b
}

fn write_rec() -> Rc<ReadRecord> {
    ReadRecord::detached(zero_key(), Vec::new(), true)
}

fn read_rec(bytes: Vec<u8>) -> Rc<ReadRecord> {
    ReadRecord::detached(zero_key(), bytes, false)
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

/// `save_v2` then `LoadFromSerialRecord` gives the same pixels back; the header is
/// 2, size, width, height, color type, then the u32 size and the 0x10fb stream.
#[test]
fn v2_round_trip() {
    let b = buffer(5, 3, ct::RGB565);
    for y in 0..3 {
        for x in 0..5 {
            b.set_pixel(x, y, (x * 977 + y * 31) & 0xffff);
        }
    }
    let r = BufferResource::with_buffer(Some(b.clone()));
    let w = write_rec();
    assert!(r.save_to_serial_record(Some(&*w as &dyn PersistDBSerialRecord), BUFFER_WRITE_V2));
    let bytes = w.written_bytes().unwrap();
    let u = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    assert_eq!(u(0), 2);
    assert_eq!((u(8), u(12), u(16)), (5, 3, ct::RGB565));
    assert_eq!(u(4) as usize, bytes.len() - 20);
    assert_eq!(u(20), u(4));
    assert_eq!(&bytes[24..26], &[0x10, 0xfb]);
    let back = BufferResource::with_buffer(Some(buffer(1, 1, ct::RGB565)));
    assert!(back.load_from_serial_record(
        Some(&*read_rec(bytes) as &dyn PersistDBSerialRecord),
        &BufferColorType::of(ct::RGB565)
    ));
    let o = back.buffer().unwrap();
    assert_eq!((o.width(), o.height()), (5, 3));
    assert_eq!(pixels(&*o), pixels(&*b));
}

/// Version 0: magic, width, height, then width * height u32 set pixel by pixel in `ct`.
#[test]
fn v0_load() {
    let mut bytes = Vec::new();
    for v in [BUFFER_RESOURCE_TYPE, 2, 2, 1, 2, 3, 4] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    let r = BufferResource::with_buffer(Some(buffer(1, 1, ct::ARGB8888)));
    assert!(r.load_from_serial_record(
        Some(&*read_rec(bytes.clone()) as &dyn PersistDBSerialRecord),
        &BufferColorType::of(ct::ARGB8888)
    ));
    let out = r.buffer();
    assert_eq!(pixels(&*out.unwrap()), vec![1, 2, 3, 4]);
    // A short array: false.
    bytes.truncate(20);
    assert!(!r.load_from_serial_record(
        Some(&*read_rec(bytes) as &dyn PersistDBSerialRecord),
        &BufferColorType::of(ct::ARGB8888)
    ));
}

/// Version 1: the raw rows, the buffer in the header's own type.
#[test]
fn v1_load() {
    let mut bytes = Vec::new();
    for v in [1u32, 8, 2, 2, ct::RGB565] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes.extend_from_slice(&[1, 0, 2, 0, 3, 0, 4, 0]);
    let r = BufferResource::with_buffer(Some(buffer(1, 1, ct::ARGB8888)));
    assert!(r.load_from_serial_record(
        Some(&*read_rec(bytes) as &dyn PersistDBSerialRecord),
        &BufferColorType::of(ct::ARGB8888)
    ));
    let out = r.buffer();
    let o = out.unwrap();
    assert_eq!(o.get_color_type().color_type, ct::RGB565, "the header's type, not ct");
    assert_eq!(pixels(&*o), vec![1, 2, 3, 4]);
}

/// A 24-bit BMP (two rows bottom-up, padded) into a 32-bit buffer: `translate_24_to_32` reads
/// at `y * (stride >> 2)` bytes for y = height..1.
#[test]
fn bmp_24_to_32_and_save_bitmap_24() {
    let b = buffer(2, 2, ct::RGB565);
    b.set_pixel(0, 0, 0xf800);
    b.set_pixel(1, 1, 0x001f);
    let r = BufferResource::with_buffer(Some(b));
    let w = write_rec();
    assert!(r.save_to_serial_record(Some(&*w as &dyn PersistDBSerialRecord), BUFFER_WRITE_BITMAP_24));
    let bytes = w.written_bytes().unwrap();
    assert_eq!(&bytes[0..2], b"BM");
    assert_eq!(u32::from_le_bytes(bytes[2..6].try_into().unwrap()), 16 + 54);
    assert_eq!(u32::from_le_bytes(bytes[10..14].try_into().unwrap()), 54);
    assert_eq!(u16::from_le_bytes(bytes[28..30].try_into().unwrap()), 24);
    // Bottom row first: pixel (1,1) blue at 54.., then the top row with (0,0) red.
    let px = &bytes[54..];
    assert_eq!(px.len(), 16);
    assert!(px[3] > 0xf0 && px[4] == 0 && px[5] == 0, "B G R of the blue pixel: {:?}", &px[..8]);
    assert!(px[8 + 2] > 0xf0, "red of (0,0)");
    // Not a 16-bit buffer: false.
    let r32 = BufferResource::with_buffer(Some(buffer(2, 2, ct::ARGB8888)));
    assert!(!r32.save_to_serial_record(Some(&*write_rec() as &dyn PersistDBSerialRecord), BUFFER_WRITE_BITMAP_24));
    // Load it back into a 16-bit buffer through translate_24_to_16.
    let back = BufferResource::with_buffer(Some(buffer(1, 1, ct::RGB565)));
    assert!(back.load_from_serial_record(
        Some(&*read_rec(bytes) as &dyn PersistDBSerialRecord),
        &BufferColorType::of(ct::RGB565)
    ));
    let out = back.buffer();
    assert_eq!(pixels(&*out.unwrap()), vec![0xf800, 0, 0, 0x001f]);
}

/// An 8-bit BMP with a 2-entry palette into an 8-bit and a 16-bit buffer; a compressed one is
/// refused; an unknown version is refused.
#[test]
fn bmp_8_bit_and_refusals() {
    let mut bmp = Vec::new();
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&[0u8; 12]);
    let mut info = [0u8; 40];
    info[0..4].copy_from_slice(&40u32.to_le_bytes());
    info[4..8].copy_from_slice(&2u32.to_le_bytes());
    info[8..12].copy_from_slice(&1u32.to_le_bytes());
    info[14..16].copy_from_slice(&8u16.to_le_bytes());
    info[32..36].copy_from_slice(&2u32.to_le_bytes());
    bmp.extend_from_slice(&info);
    bmp.extend_from_slice(&[0, 0, 0, 0, 0xff, 0xff, 0xff, 0]);
    bmp.extend_from_slice(&[1, 0, 0, 0]);
    let r8 = BufferResource::with_buffer(Some(buffer(1, 1, ct::BYTE8)));
    assert!(r8.load_from_serial_record(
        Some(&*read_rec(bmp.clone()) as &dyn PersistDBSerialRecord),
        &BufferColorType::of(ct::BYTE8)
    ));
    let out = r8.buffer();
    assert_eq!(pixels(&*out.unwrap()), vec![1, 0]);
    let r16 = BufferResource::with_buffer(Some(buffer(1, 1, ct::RGB565)));
    assert!(r16.load_from_serial_record(
        Some(&*read_rec(bmp.clone()) as &dyn PersistDBSerialRecord),
        &BufferColorType::of(ct::RGB565)
    ));
    let out = r16.buffer();
    assert_eq!(pixels(&*out.unwrap()), vec![0xffff, 0]);
    let mut comp = bmp.clone();
    comp[14 + 16] = 1;
    assert!(!r16.load_from_serial_record(
        Some(&*read_rec(comp) as &dyn PersistDBSerialRecord),
        &BufferColorType::of(ct::RGB565)
    ));
    assert!(!r16.load_from_serial_record(
        Some(&*read_rec(vec![9, 0, 0, 0, 0, 0, 0, 0]) as &dyn PersistDBSerialRecord),
        &BufferColorType::of(ct::RGB565)
    ));
    assert!(!r16.load_from_serial_record(None, &BufferColorType::of(ct::RGB565)));
    assert!(
        !BufferResource::with_buffer(None).save_to_serial_record(Some(&*write_rec() as &dyn PersistDBSerialRecord), 2)
    );
    assert!(!r16.save_to_serial_record(Some(&*write_rec() as &dyn PersistDBSerialRecord), 7));
}

/// The interface lookup: the buffer's IIDs first, then the resource faces.
#[test]
fn resource_qi_and_buffer_slots() {
    let r = BufferResource::with_buffer(None);
    assert!(r.buffer().is_none());
    assert!(r.buffer_as(IID_IGZBUFFER).is_none());
    assert!(r.clone().by_id(IID_IGZBUFFER).is_none());
    let b = buffer(1, 1, ct::RGB565);
    assert!(r.set_buffer(Some(&b)));
    assert!(r.clone().by_id(IID_IGZBUFFER).is_some());
    let any = r.buffer_as(IID_IGZBUFFER);
    assert!(any.unwrap().role::<dyn BufferInterface>().is_some());
    assert!(r.clone().by_id(IID_IGZ_BUFFER_RESOURCE).unwrap().role::<dyn BufferResourceInterface>().is_some());
    assert!(r.clone().by_id(IID_IGZ_PERSIST_RESOURCE).unwrap().role::<dyn PersistResourceInterface>().is_some());
    assert!(r.set_type(BUFFER_RESOURCE_TYPE));
    assert_eq!(r.get_type(), BUFFER_RESOURCE_TYPE);
}

/// The factory: `CreateInstance` of its type only, the write version stack, SerialRead/Write,
/// the serial record and file loaders, and the factory face through COM's class object.
#[test]
fn factory() {
    let f = BufferResourceFactory::new();
    assert_eq!(f.color_type(), BufferColorType::new(3, 16));
    assert!(f.create_instance(1, IID_IGZ_PERSIST_RESOURCE).is_none());
    let res = f
        .create_instance(BUFFER_RESOURCE_TYPE, IID_IGZ_PERSIST_RESOURCE)
        .unwrap()
        .role::<dyn PersistResourceInterface>()
        .unwrap();
    assert_eq!(f.get_write_version(), 2);
    assert!(!f.pop_write_version(), "the last version stays");
    assert!(f.push_write_version(BUFFER_WRITE_BITMAP_24));
    assert_eq!(f.get_write_version(), BUFFER_WRITE_BITMAP_24);
    assert!(f.pop_write_version());
    assert_eq!(f.get_write_version(), 2);
    assert!(f.load_from_resource_id(1, false, &BufferColorType::of(5), false).is_none());
    assert!(f.load_from_resource_id_2(std::ptr::null_mut(), 1).is_none());
    // SerialRead needs the type.
    let b = buffer(2, 1, ct::RGB565);
    b.set_pixel(1, 0, 0x1234);
    let face = res.role::<dyn BufferResourceInterface>().unwrap();
    face.set_buffer(Some(&b));
    let w = write_rec();
    assert!(!f.serial_write(
        &(res.clone() as std::rc::Rc<dyn PersistResourceInterface>),
        &(w.clone() as std::rc::Rc<dyn PersistDBSerialRecord>)
    ));
    res.set_type(BUFFER_RESOURCE_TYPE);
    assert!(f.serial_write(
        &(res.clone() as std::rc::Rc<dyn PersistResourceInterface>),
        &(w.clone() as std::rc::Rc<dyn PersistDBSerialRecord>)
    ));
    let bytes = w.written_bytes().unwrap();
    f.set_color_type(&BufferColorType::of(ct::RGB565));
    assert!(f.serial_read(
        &(res.clone() as std::rc::Rc<dyn PersistResourceInterface>),
        &(read_rec(bytes.clone()) as std::rc::Rc<dyn PersistDBSerialRecord>)
    ));
    let out = f.load_from_serial_record(Some(&*read_rec(bytes) as &dyn PersistDBSerialRecord), false).unwrap();
    assert_eq!(pixels(&*out.unwrap()), vec![0, 0x1234]);
    assert!(!f.save_to_serial_record(None, Some(&*write_rec() as &dyn PersistDBSerialRecord)));
    // The files: SaveToFile needs the file to exist (SDF mode 3, disposition 0).
    let p = std::env::temp_dir().join(format!("sc4port-bufres-{}.bin", std::process::id()));
    let ps = EngineString::from_str(&p.to_string_lossy());
    let _ = std::fs::remove_file(&p);
    assert!(!f.save_to_file(&ps, Some(&b)));
    assert!(!f.save_to_file(&ps, None));
    std::fs::write(&p, b"").unwrap();
    assert!(f.save_to_file(&ps, Some(&b)));
    let out = f.load_from_file(&ps, false, &BufferColorType::of(ct::RGB565), false);
    assert_eq!(pixels(&*out.unwrap()), vec![0, 0x1234]);
    std::fs::remove_file(&p).unwrap();
    assert!(f.load_from_file(&ps, false, &BufferColorType::of(ct::RGB565), false).is_none(), "no file");
    // The COM object answers the factory faces.
    let obj: Rc<dyn Object> = create_gz_buffer_resource_factory().into();
    assert!(obj.clone().by_id(IID_IGZ_BUFFER_RESOURCE_FACTORY).is_some());
    assert!(obj.clone().by_id(persist::iface::IID_IGZ_PERSIST_RESOURCE_FACTORY).is_some());
    // Its own ID gives the concrete factory itself.
    let factory = PersistFactory::new(BufferResourceFactory::new());
    let own = factory.clone().by_id(BufferResourceFactory::OWN_IID).expect("its own ID");
    assert!(std::ptr::addr_eq(Rc::as_ptr(&own), Rc::as_ptr(&factory)));
    assert_eq!(BufferResourceFactoryInterface::get_write_version(&*factory), 2);
}
