//! An in-memory byte stream shared by the serialization tests. It is both the output and the input stream: writes
//! append little-endian values, reads consume them in order. A read past the end fails, puts the stream in error and
//! leaves the destination untouched; every later read fails too, as on a real save stream.

use std::cell::{Cell, RefCell};

use av_testkit::api::{FakeIStream, FakeOStream};

#[derive(Default)]
pub struct MemStream {
    buf: RefCell<Vec<u8>>,
    pos: Cell<usize>,
    error: Cell<bool>,
}

impl MemStream {
    /// An empty stream, ready to be written.
    pub fn new() -> Self {
        Self::default()
    }

    /// A stream holding `bytes`, ready to be read from the start.
    pub fn with_bytes(bytes: &[u8]) -> Self {
        Self { buf: RefCell::new(bytes.to_vec()), ..Self::default() }
    }

    /// A copy of everything written so far.
    pub fn bytes(&self) -> Vec<u8> {
        self.buf.borrow().clone()
    }

    /// Bytes not read yet.
    pub fn remaining(&self) -> usize {
        self.buf.borrow().len() - self.pos.get()
    }

    /// Whether a read has failed.
    pub fn failed(&self) -> bool {
        self.error.get()
    }

    /// A fresh input stream over everything written to this one.
    pub fn reader(&self) -> MemStream {
        MemStream::with_bytes(&self.bytes())
    }

    fn take<const N: usize>(&self) -> Option<[u8; N]> {
        let p = self.pos.get();
        let buf = self.buf.borrow();
        match buf.get(p..p + N) {
            Some(b) if !self.error.get() => {
                self.pos.set(p + N);
                Some(b.try_into().expect("N bytes"))
            }
            _ => {
                self.error.set(true);
                None
            }
        }
    }

    fn put(&self, bytes: &[u8]) -> bool {
        self.buf.borrow_mut().extend_from_slice(bytes);
        true
    }
}

impl framework::Object for MemStream {}

macro_rules! setters {
    ($($name:ident: $t:ty;)*) => {
        $(fn $name(&self, v: $t) -> bool {
            self.put(&v.to_le_bytes())
        })*
    };
}

macro_rules! getters {
    ($($name:ident: $t:ty;)*) => {
        $(fn $name(&self, v: &mut $t) -> bool {
            self.take().map(|b| *v = <$t>::from_le_bytes(b)).is_some()
        })*
    };
}

impl FakeOStream for MemStream {
    setters! {
        set_sint8: i8; set_uint8: u8; set_sint16: i16; set_uint16: u16; set_sint32: i32; set_uint32: u32;
        set_sint64: i64; set_uint64: u64; set_float32: f32; set_float64: f64;
    }
    fn get_error(&self) -> bool {
        false
    }
}

impl FakeIStream for MemStream {
    getters! {
        get_sint8: i8; get_uint8: u8; get_sint16: i16; get_uint16: u16; get_sint32: i32; get_uint32: u32;
        get_sint64: i64; get_uint64: u64; get_float32: f32; get_float64: f64;
    }
    fn get_error(&self) -> bool {
        self.error.get()
    }
}
