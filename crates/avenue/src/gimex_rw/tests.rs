use super::*;
use framework::object::RoleLookup;

/// A FileInterface over memory: its path, open flag, access bits and what was written.
struct MemFile {
    path: String,
    data: Vec<u8>,
    open: Cell<bool>,
    access: i32,
    written: RefCell<Vec<u8>>,
    closes: Cell<u32>,
}

impl MemFile {
    fn new(path: &str, contents: Vec<u8>, access: i32) -> Rc<MemFile> {
        Rc::new(MemFile {
            path: path.into(),
            data: contents,
            open: Cell::new(true),
            access,
            written: RefCell::new(Vec::new()),
            closes: Cell::new(0),
        })
    }
}

impl IniFileSource for MemFile {
    fn open(&self, _: i32, _: i32, _: i32) -> bool {
        self.open.set(true);
        true
    }
    fn is_open(&self) -> bool {
        self.open.get()
    }
    fn close(&self) -> bool {
        self.closes.set(self.closes.get() + 1);
        self.open.set(false);
        true
    }
    fn exists(&self) -> bool {
        true
    }
    fn set_path(&self, _: &str) {}
    fn open_access(&self) -> i32 {
        self.access
    }
    fn contents(&self) -> Vec<u8> {
        self.data.clone()
    }
    fn write(&self, bytes: &[u8]) -> bool {
        self.written.borrow_mut().extend_from_slice(bytes);
        true
    }
    fn get_path(&self) -> String {
        self.path.clone()
    }
}

/// A 2x1 32bpp BMP written by the port's own BMP writer.
fn bmp_bytes() -> Vec<u8> {
    let mut info = GimexInfo::new(0x450);
    info.width = 2;
    info.height = 1;
    info.bpp = 32;
    let px = [1u8, 2, 3, 255, 4, 5, 6, 255];
    av_image::writer::encode(4, &info, &px, 8).expect("bmp writer").1
}

fn as_file(f: &Rc<MemFile>) -> Rc<dyn IniFileSource> {
    f.clone()
}

#[test]
fn set_input_needs_open_readable_file() {
    let r = GimexReader::new();
    assert!(!r.set_input(None));
    let wo = MemFile::new("a.bmp", vec![], 2);
    assert!(!r.set_input(Some(&as_file(&wo))), "write-only file is refused");
    let closed = MemFile::new("a.bmp", vec![], 1);
    closed.open.set(false);
    assert!(!r.set_input(Some(&as_file(&closed))));
    let ok = MemFile::new("a.bmp", vec![], 1);
    assert!(r.set_input(Some(&as_file(&ok))));
    assert!(r.file.borrow().is_some());
    assert!(!r.set_input(None));
    assert!(r.file.borrow().is_none(), "the old file is released");
}

#[test]
fn begin_read_without_file_or_twice_fails() {
    let r = GimexReader::new();
    let mut n = 7;
    assert!(!r.begin_read(4, &mut n));
    assert_eq!(n, 7);
    let f = MemFile::new("", bmp_bytes(), 1);
    r.set_input(Some(&as_file(&f)));
    assert!(r.begin_read(4, &mut n));
    assert_eq!(n, 1);
    assert!(r.reading.get());
    assert!(!r.begin_read(4, &mut n), "already reading");
}

#[test]
fn begin_read_hints_pick_the_module() {
    let data = bmp_bytes();
    // 49: the extension only; an empty path finds nothing.
    let r = GimexReader::new();
    r.set_input(Some(&as_file(&MemFile::new("", data.clone(), 1))));
    let mut n = 0;
    assert!(!r.begin_read(49, &mut n));
    // 49 with a .bmp path: BMP (4).
    r.set_input(Some(&as_file(&MemFile::new("x/pic.bmp", data.clone(), 1))));
    assert!(r.begin_read(49, &mut n));
    assert_eq!(r.module.get(), 4);
    assert!(r.end_read());
    // 48: probing the content finds BMP even with a wrong extension.
    r.set_input(Some(&as_file(&MemFile::new("x/pic.png", data.clone(), 1))));
    assert!(r.begin_read(48, &mut n));
    assert_eq!(r.module.get(), 4);
    r.end_read();
    // 50: the extension wins over probing.
    r.set_input(Some(&as_file(&MemFile::new("x/pic.tga", data.clone(), 1))));
    assert!(r.begin_read(50, &mut n));
    assert_eq!(r.module.get(), 5);
    r.end_read();
    // 48 on bytes no module knows: false.
    r.set_input(Some(&as_file(&MemFile::new("", vec![0; 4], 1))));
    assert!(!r.begin_read(48, &mut n));
}

#[test]
fn frame_info_pixels_and_end_read() {
    let r = GimexReader::new();
    let f = MemFile::new("", bmp_bytes(), 1);
    r.set_input(Some(&as_file(&f)));
    let mut px = [0u8; 8];
    let info0 = GimexInfo::new(0x450);
    assert!(!r.get_frame_pixels(&info0, &mut px, 8), "not reading");
    let mut n = 0;
    assert!(r.begin_read(4, &mut n));
    let info = r.get_frame_info(0).expect("info");
    assert_eq!((info.width, info.height), (2, 1));
    // The pixels are what GIMEX_read gives on the same bytes.
    let data = bmp_bytes();
    let want = Reader::open_stream(4, &data, StreamKind::File).read_frame(0).expect("frame");
    let stride = info.row_bytes();
    let mut px = vec![0u8; info.frame_bytes().unwrap()];
    assert!(r.get_frame_pixels(&info, &mut px, stride.trunc::<u32>()));
    assert_eq!(px, want.pixels);
    assert!(r.free_g_info(Some(info)));
    assert!(r.free_g_info(None));
    assert!(r.end_read());
    assert!(!r.reading.get());
    assert_eq!(r.module.get(), 0);
    assert!(!r.end_read(), "not reading any more");
    // A NULL module opens with no handle: EndRead is 0.
    assert!(r.begin_read(20, &mut n));
    assert_eq!(n, 0);
    assert!(r.get_frame_info(0).is_none());
    assert!(!r.end_read());
}

#[test]
fn begin_read_ext_and_set_input_ends_read() {
    let r = GimexReader::new();
    r.set_input(Some(&as_file(&MemFile::new("", bmp_bytes(), 1))));
    let mut n = 0;
    assert!(!r.begin_read_ext(".zzz", &mut n));
    assert!(r.begin_read_ext(".bmp", &mut n));
    assert_eq!(r.module.get(), 4);
    // SetInput ends the read in progress.
    r.set_input(None);
    assert!(!r.reading.get());
}

#[test]
fn record_input_without_gzcom_fails() {
    let r = GimexReader::new();
    assert!(!r.set_input_record(None));
    let w = GimexWriter::new();
    assert!(!w.set_output_record(None));
}

#[test]
fn drop_closes_the_open_file() {
    let f = MemFile::new("", vec![], 1);
    {
        let r = GimexReader::new();
        r.set_input(Some(&as_file(&f)));
    }
    assert_eq!(f.closes.get(), 1);
    let g = MemFile::new("", vec![], 2);
    {
        let w = GimexWriter::new();
        w.set_output(Some(&as_file(&g)));
    }
    assert_eq!(g.closes.get(), 1);
}

#[test]
fn qi_answers_reader_and_writer_iids() {
    let r = GimexReader::new();
    assert!(r.clone().by_id(IID_IGZ_GIMEX_READER).is_some());
    assert!(r.clone().by_id(IID_IGZ_GIMEX_WRITER).is_none());
    assert!(r.clone().by_id(IID_IGZ_GIMEX_READER).unwrap().role::<dyn GimexReaderInterface>().is_some());
    let w = GimexWriter::new();
    assert!(w.clone().by_id(IID_IGZ_GIMEX_WRITER).is_some());
    assert!(w.clone().by_id(1).is_some());
    assert!(w.clone().by_id(IID_IGZ_GIMEX_WRITER).unwrap().role::<dyn GimexWriterInterface>().is_some());
}

#[test]
fn writer_hints_and_round_trip() {
    let w = GimexWriter::new();
    assert!(!w.begin_write(4, 1), "no file");
    let ro = MemFile::new("o.bmp", vec![], 1);
    assert!(!w.set_output(Some(&as_file(&ro))), "read-only file refused");
    let f = MemFile::new("o.bmp", vec![], 2);
    assert!(w.set_output(Some(&as_file(&f))));
    assert!(!w.begin_write(48, 1), "48 has no probing for a writer");
    assert!(!w.begin_write(20, 1), "NULL module: wopen 0");
    assert!(!w.writing.get());
    assert!(w.begin_write(49, 1));
    assert_eq!(w.module.get(), 4);
    assert!(!w.begin_write(49, 1), "already writing");
    let mut info = GimexInfo::new(0x450);
    info.width = 2;
    info.height = 1;
    info.bpp = 32;
    assert!(w.put_frame_pixels(&info, &[1, 2, 3, 255, 4, 5, 6, 255], 8));
    assert!(w.end_write());
    assert!(!w.end_write());
    assert!(!w.put_frame_pixels(&info, &[0; 8], 8));
    assert_eq!(&*f.written.borrow(), &bmp_bytes());
    // By extension.
    assert!(!w.begin_write_ext(".zzz", 1));
    assert!(w.begin_write_ext(".tga", 1));
    assert_eq!(w.module.get(), 5);
}
