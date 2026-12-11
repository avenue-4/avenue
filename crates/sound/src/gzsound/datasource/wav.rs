//! RIFF/WAVE records, PCM passed through.
//! Open: finds the `fmt ` chunk and reads its declared number of bytes raw into the format (16 in all shipped records), then clears cbSize. Finds the `data` chunk to get the sample size, leaving the stream positioned at the samples.
//! Quirks:
//! - Chunk lookup does not walk chunks properly: it reads u32 after u32 from the current position until one matches the FOURCC (so only 4-byte aligned tags are found), then reads the next u32 as the size.
//! - A `fmt ` chunk longer than 20 bytes has its extra bytes read and discarded, so the format struct is never overrun.
//! - `ReadPart` ignores a failed stream read and still advances and returns the requested count. Lock allocates the data size but never fills it, so the buffer is zero-filled here.

use std::cell::RefCell;
use std::rc::Rc;

use persist::ResourceKey;

use crate::com::Object;
use crate::gzsound::datasource::stream::RecordStream;
use crate::interfaces::{SndDataSource, WaveFormat};
use framework::cast::*;

/// 'fmt ' (544501094) and 'data' (1635017060).
pub const FOURCC_FMT: u32 = 544501094;
pub const FOURCC_DATA: u32 = 1635017060;

struct WavState {
    key: ResourceKey,
    stream: Option<RecordStream>,
    /// fc: lock count, f58: locked buffer.
    lock_count: i32,
    locked: Option<Rc<[u8]>>,
    /// f30, f31
    valid: bool,
    valid_known: bool,
    /// f34: data size, f38: position.
    data_size: u32,
    position: u32,
    /// f3c..f4f: the format bytes as read.
    fmt: [u8; 20],
    is_open: bool,
}

pub struct SndSegmentWavDataSource {
    st: RefCell<WavState>,
}

impl SndSegmentWavDataSource {
    pub fn new(type_id: u32, group: u32, instance: u32) -> Rc<Self> {
        Rc::new(SndSegmentWavDataSource {
            st: RefCell::new(WavState {
                key: ResourceKey { type_id, group_id: group, instance_id: instance },
                stream: None,
                lock_count: 0,
                locked: None,
                valid: false,
                valid_known: false,
                data_size: 0,
                position: 0,
                fmt: [0; 20],
                is_open: false,
            }),
        })
    }

    /// FindChunk(fourcc, &size).
    fn find_chunk(stream: &mut RecordStream, fourcc: u32) -> Option<u32> {
        if fourcc != 0 {
            loop {
                match stream.get_u32() {
                    Some(v) if v == fourcc => break,
                    Some(_) => {}
                    None => return None,
                }
            }
        }
        stream.get_u32()
    }

    /// Shutdown (not in the interface): Close, then drops a lock.
    pub fn shutdown(&self) -> bool {
        self.close();
        let mut st = self.st.borrow_mut();
        if st.lock_count == 0 {
            return true;
        }
        st.locked = None;
        st.lock_count = 0;
        true
    }
}

impl Object for SndSegmentWavDataSource {
    framework::interfaces! { SndSegmentWavDataSource {
        dyn Object,
        dyn SndDataSource,
    } }
}

impl SndDataSource for SndSegmentWavDataSource {
    fn set_path(&self, _path: &str) -> bool {
        false
    }
    fn get_path(&self) -> Option<String> {
        None
    }
    fn set_key(&self, key: ResourceKey) -> bool {
        self.st.borrow_mut().key = key;
        true
    }
    fn get_key(&self) -> ResourceKey {
        self.st.borrow().key
    }

    fn open(&self) -> bool {
        {
            let st = self.st.borrow();
            if st.is_open && st.position == 0 {
                return true;
            }
        }
        if self.st.borrow().is_open {
            self.close();
        }
        let key = self.st.borrow().key;
        let Some(mut stream) = RecordStream::open(&key) else {
            return false;
        };
        self.st.borrow_mut().is_open = true;
        let Some(fmt_size) = Self::find_chunk(&mut stream, FOURCC_FMT) else {
            self.st.borrow_mut().stream = Some(stream);
            self.close();
            return false;
        };
        // GetFieldVoid fails without reading when the chunk runs past the
        // record; the original then keeps the format it had and goes on.
        let fits = u64::from(stream.position()) + u64::from(fmt_size) <= u64::from(stream.size());
        let mut fmt = vec![0u8; if fits { fmt_size as usize } else { 0 }];
        if fits {
            stream.get_void(&mut fmt);
        }
        if fits {
            let mut st = self.st.borrow_mut();
            let n = fmt.len().min(16);
            st.fmt = [0; 20];
            st.fmt[..n].copy_from_slice(&fmt[..n]);
            if fmt.len() > 16 {
                let m = (fmt.len() - 16).min(4);
                st.fmt[16..16 + m].copy_from_slice(&fmt[16..16 + m]);
            }
            // f4c = 0: cbSize cleared after the copy.
            st.fmt[16] = 0;
            st.fmt[17] = 0;
        }
        let Some(data_size) = Self::find_chunk(&mut stream, FOURCC_DATA) else {
            self.st.borrow_mut().stream = Some(stream);
            self.close();
            return false;
        };
        let mut st = self.st.borrow_mut();
        st.data_size = data_size;
        st.position = 0;
        st.stream = Some(stream);
        true
    }

    fn close(&self) -> bool {
        let mut st = self.st.borrow_mut();
        if !st.is_open {
            return true;
        }
        st.stream = None;
        st.is_open = false;
        true
    }

    fn is_open(&self) -> bool {
        self.st.borrow().is_open
    }

    fn get_data_size(&self) -> u32 {
        self.st.borrow().data_size
    }

    /// Lock: allocates the data size on the first lock (never filled).
    fn lock(&self) -> Option<Rc<[u8]>> {
        let mut st = self.st.borrow_mut();
        let c = st.lock_count;
        st.lock_count += 1;
        if c == 0 {
            st.locked = Some(Rc::from(vec![0u8; st.data_size as usize]));
        }
        st.locked.clone()
    }

    fn unlock(&self) -> bool {
        let mut st = self.st.borrow_mut();
        st.lock_count -= 1;
        if st.lock_count != 0 {
            return true;
        }
        st.locked = None;
        true
    }

    fn is_locked(&self) -> bool {
        self.st.borrow().lock_count != 0
    }

    fn read_part(&self, dst: &mut [u8]) -> i32 {
        if !self.st.borrow().is_open && !self.open() {
            return 0;
        }
        let mut st = self.st.borrow_mut();
        let left = st.data_size.wrapping_sub(st.position);
        let n = (left as usize).min(dst.len());
        if st.lock_count == 0 {
            if let Some(s) = st.stream.as_mut() {
                s.get_void(&mut dst[..n]);
            }
        } else if let Some(buf) = st.locked.clone() {
            let p = st.position as usize;
            let m = n.min(buf.len().saturating_sub(p));
            dst[..m].copy_from_slice(&buf[p..p + m]);
        }
        st.position = st.position.wrapping_add(n.trunc::<u32>());
        n.trunc::<i32>()
    }

    /// `ReadReset`: position 0, Close, Open.
    fn read_reset(&self) -> bool {
        self.st.borrow_mut().position = 0;
        self.close();
        self.open()
    }

    fn get_wave_format(&self) -> WaveFormat {
        let f = self.st.borrow().fmt;
        let u16at = |o: usize| u16::from_le_bytes([f[o], f[o + 1]]);
        let u32at = |o: usize| u32::from_le_bytes([f[o], f[o + 1], f[o + 2], f[o + 3]]);
        WaveFormat {
            format_tag: u16at(0),
            channels: u16at(2),
            samples_per_sec: u32at(4),
            avg_bytes_per_sec: u32at(8),
            block_align: u16at(12),
            bits_per_sample: u16at(14),
            cb_size: u16at(16),
        }
    }

    fn data_is_valid(&self) -> bool {
        {
            let st = self.st.borrow();
            if st.valid {
                return true;
            }
            if st.valid_known {
                return false;
            }
        }
        let ok = self.open();
        self.set_data_is_valid(ok);
        self.close();
        self.st.borrow().valid
    }

    fn set_data_is_valid(&self, valid: bool) -> bool {
        let mut st = self.st.borrow_mut();
        st.valid = valid;
        st.valid_known = true;
        true
    }

    fn get_position(&self) -> u32 {
        self.st.borrow().position
    }

    fn set_position(&self, pos: u32) -> bool {
        self.st.borrow_mut().position = pos;
        true
    }
}
