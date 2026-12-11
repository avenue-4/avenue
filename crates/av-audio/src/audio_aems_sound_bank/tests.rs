use super::*;
use framework::cast::*;

/// A FileInterface over bytes, logging Close and the length of each Read.
struct BytesFile {
    data: Vec<u8>,
    log: RefCell<Vec<String>>,
}

impl framework::Object for BytesFile {}

impl framework::file::FileInterface for BytesFile {
    fn open(&self, _: i32, _: i32, _: i32) -> bool {
        true
    }
    fn is_open(&self) -> bool {
        true
    }
    fn close(&self) -> bool {
        self.log.borrow_mut().push("close".into());
        true
    }
    fn position(&self) -> i32 {
        0
    }
    fn length(&self) -> u32 {
        self.data.len().trunc::<u32>()
    }
    fn seek_to_begin(&self) -> i32 {
        0
    }
    fn seek_to_relative_position(&self, _: i32) -> i32 {
        -1
    }
    fn seek_to_position(&self, _: u32) -> i32 {
        -1
    }
    fn read(&self, buf: &mut [u8]) -> bool {
        self.log.borrow_mut().push(format!("read {}", buf.len()));
        if buf.len() > self.data.len() {
            return false;
        }
        buf.copy_from_slice(&self.data[..buf.len()]);
        true
    }
    fn read_with_count(&self, _: &mut [u8], _: &mut u32) -> bool {
        false
    }
    fn write(&self, _: &[u8]) -> bool {
        false
    }
    fn exists(&self) -> bool {
        true
    }
    fn get_path(&self) -> String {
        String::new()
    }
    fn set_path(&self, _: &str) {}
    fn get_open_modes(&self, _: &mut i32, _: &mut i32, _: &mut i32) -> bool {
        false
    }
}

/// Implements the file-stream interface: reports its length, reads the first `len` bytes into a buffer, and closes. The bank reads through it when loading from a file or from a resource.
#[test]
fn file_face_reads_into_the_bank_and_closes() {
    let f = Rc::new(BytesFile { data: vec![1, 2, 3, 4, 5], log: RefCell::new(Vec::new()) });
    let face: Rc<dyn AEMSFile> = Rc::new(FileFace(f.clone()));
    assert_eq!(face.length(), 5);
    let mut buf = [0u8; 8];
    assert!(face.read(&mut buf, 3));
    assert_eq!(&buf[..4], &[1, 2, 3, 0]);
    let bank = AudioAEMSSoundBank::new();
    let key = PersistResourceKey { type_id: 0, group_id: 0x8a59_71c5, instance_id: 7 };
    assert!(bank.load_from_resource_file(&key, Some(&face)));
    assert_eq!(*bank.data.borrow(), vec![1, 2, 3, 4, 5]);
    assert_eq!(bank.key.get().instance_id, 7);
    assert_eq!(*f.log.borrow(), vec!["read 3".to_string(), "read 5".into(), "close".into()]);
}
