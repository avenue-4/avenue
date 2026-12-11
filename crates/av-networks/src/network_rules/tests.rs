use super::*;
use std::cell::{Cell, RefCell};

struct MemFile {
    data: Vec<u8>,
    pos: Cell<u32>,
    log: RefCell<Vec<String>>,
}
impl ResourceFile for MemFile {
    fn open(&self, a: i32, b: i32, c: i32) -> bool {
        self.log.borrow_mut().push(format!("open {a} {b} {c}"));
        true
    }
    fn is_open(&self) -> bool {
        false
    }
    fn position(&self) -> u32 {
        self.pos.get()
    }
    fn length(&self) -> u32 {
        self.data.len().trunc::<u32>()
    }
    fn seek_to_relative_position(&self, d: i32) -> u32 {
        self.pos.set((self.pos.get().cast_signed() + d).cast_unsigned());
        self.pos.get()
    }
    fn seek_to_position(&self, p: u32) -> u32 {
        self.pos.set(p);
        p
    }
    fn read(&self, buf: &mut [u8]) -> bool {
        let p = self.pos.get() as usize;
        if p + buf.len() > self.data.len() {
            return false;
        }
        buf.copy_from_slice(&self.data[p..p + buf.len()]);
        self.pos.set((p + buf.len()).trunc::<u32>());
        true
    }
}

/// `ReadLine` treats CRLF as one newline, still returns a last line that has no trailing newline, and spans lines longer than a 128-byte chunk across chunks.
/// `GetToken` skips `;` lines and empty lines, and appends `,` per line.
#[test]
fn read_line_and_tokens_follow_the_original_paths() {
    let long = "x".repeat(200);
    let text = format!("a,b\r\n;comment\n\nc\n{long}\nlast");
    let f = Rc::new(MemFile { data: text.into_bytes(), pos: Cell::new(0), log: RefCell::new(vec![]) });
    let mut l = EngineString::from_str("");
    assert!(read_line(&*f, &mut l));
    assert_eq!(l.as_str(), "a,b");
    assert_eq!(f.pos.get(), 5);
    assert_eq!(f.log.borrow()[0], "open 1 2 1");
    f.pos.set(0);
    let mut t = FileTokenizer { file: Some(f.clone()), initialized: true, ..Default::default() };
    let mut toks = vec![];
    while let Some(x) = t.get_token() {
        toks.push(x);
    }
    assert_eq!(toks, vec!["a".to_string(), "b".into(), "c".into(), long, "last".into()]);
}
