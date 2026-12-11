//! `UTalk` (`MicroTalk`) records.
//! Record layout: u32 magic 'UTM0' (810374229), u32 decoded size, u32 format length (must be 20), 20 bytes of WAVEFORMATEX, then the compressed stream (record size − 32 bytes). Opening loads the whole compressed stream and runs `utalkinit`; `ReadPart` decodes 432-sample frames with `utalkdecode`.
//! `ReadPart` keeps the low 17 bits of each output float (`sample + 12582912.0f`). A value in 0x8000..=0x17FFF (outside int16) sets the end flag, writes 0, and makes the call zero the WHOLE destination buffer. Samples decoded past the requested count in the last frame are dropped, since frames are not buffered across calls. After the end flag, every call zeroes the destination and reports 0 bytes. An odd destination length is read as the even length below it, with its last byte zeroed.
//! No shipped `GameData` .dat file contains a `UTalk` record (no 'UTM0' magic found), so the codec is verified against reference behaviour in `tests/utalk_codec.rs`.

use std::cell::RefCell;
use std::rc::Rc;

use persist::ResourceKey;

use crate::com::Object;
use crate::gzsound::datasource::stream::RecordStream;
use crate::gzsound::datasource::utalk_codec::{self, F_OUT, UtalkState};
use crate::interfaces::{SndDataSource, WaveFormat};
use framework::cast::*;

/// 'UTM0'
pub const UTALK_MAGIC: u32 = 810374229;

struct UtState {
    key: ResourceKey,
    /// f18 (stream) / f20 (record)
    stream: Option<RecordStream>,
    /// dataSize (decoded bytes, from the header)
    data_size: u32,
    /// f28: 20-byte wave format.
    fmt: [u8; 20],
    /// f40: locked buffer, f48: lock count.
    locked: Option<Rc<[u8]>>,
    lock_count: i32,
    /// f50: the compressed stream once Open (`IsOpen` = f50 != 0).
    data: Option<Vec<u8>>,
    /// f58: compressed size, f60: bytes reported so far.
    comp_size: u32,
    reported: u32,
    /// f64, f65
    valid: bool,
    valid_known: bool,
    /// position (`SetPosition` / `GetPosition` only)
    position: u32,
    /// f70: end/overflow flag.
    ended: bool,
    /// f78: UTALKSTATE
    codec: UtalkState,
}

pub struct SndSegmentDataSourceUTalk {
    st: RefCell<UtState>,
}

impl SndSegmentDataSourceUTalk {
    pub fn new(type_id: u32, group: u32, instance: u32) -> Rc<Self> {
        Rc::new(SndSegmentDataSourceUTalk {
            st: RefCell::new(UtState {
                key: ResourceKey { type_id, group_id: group, instance_id: instance },
                stream: None,
                data_size: 0,
                fmt: [0; 20],
                locked: None,
                lock_count: 0,
                data: None,
                comp_size: 0,
                reported: 0,
                valid: false,
                valid_known: false,
                position: 0,
                ended: false,
                codec: UtalkState::default(),
            }),
        })
    }

    /// `OpenRecords`: opens the record and checks the header.
    fn open_records(&self) -> bool {
        if self.st.borrow().data.is_some() {
            return true;
        }
        let key = self.st.borrow().key;
        let Some(mut s) = RecordStream::open(&key) else {
            self.st.borrow_mut().stream = None;
            return false;
        };
        // 'UTM0', then dataSize is read straight into the member (so a bad
        // format length below still leaves it set), then the format length.
        let magic_ok = s.get_u32() == Some(UTALK_MAGIC);
        let size = if magic_ok { s.get_u32() } else { None };
        if let Some(size) = size {
            self.st.borrow_mut().data_size = size;
        }
        let ok = size.and_then(|_| {
            let hl = s.get_u32().unwrap_or(0);
            if hl != 20 {
                return None;
            }
            let mut fmt = [0u8; 20];
            if !s.get_void(&mut fmt) {
                return None;
            }
            let total = s.size();
            if total == 0 {
                return None;
            }
            Some((fmt, total.wrapping_sub(12).wrapping_sub(hl)))
        });
        if let Some((fmt, comp)) = ok {
            let mut st = self.st.borrow_mut();
            st.fmt = fmt;
            st.comp_size = comp;
            st.stream = Some(s);
            true
        } else {
            self.close_records();
            false
        }
    }

    /// `CloseRecords`.
    fn close_records(&self) {
        let mut st = self.st.borrow_mut();
        st.stream = None;
        st.comp_size = 0;
        st.reported = 0;
    }

    /// The raw codec state (tests).
    pub fn codec_state(&self) -> UtalkState {
        self.st.borrow().codec.clone()
    }

    /// Puts the object in the state `Open()` leaves for a compressed stream
    /// (utalkinit on `data`) without a record (tests against the original).
    pub fn install_stream_for_test(&self, stream_bytes: &[u8]) {
        let mut st = self.st.borrow_mut();
        let st = &mut *st;
        utalk_codec::utalkinit(stream_bytes, &mut st.codec);
        st.data = Some(stream_bytes.to_vec());
    }

    /// f70 (tests).
    pub fn ended_flag(&self) -> bool {
        self.st.borrow().ended
    }
}

impl Object for SndSegmentDataSourceUTalk {
    framework::interfaces! { SndSegmentDataSourceUTalk {
        dyn Object,
        dyn SndDataSource,
    } }
}

impl SndDataSource for SndSegmentDataSourceUTalk {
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

    /// Open: dataSize = 0, `OpenRecords`, read the compressed stream,
    /// utalkinit, SetDataIsValid(true).
    fn open(&self) -> bool {
        self.st.borrow_mut().data_size = 0;
        if !self.open_records() {
            return self.st.borrow().comp_size != 0;
        }
        let mut st = self.st.borrow_mut();
        let n = st.comp_size as usize;
        let mut buf = vec![0u8; n];
        if let Some(s) = st.stream.as_mut() {
            s.get_void(&mut buf);
        }
        let st = &mut *st;
        utalk_codec::utalkinit(&buf, &mut st.codec);
        st.data = Some(buf);
        st.position = 0;
        st.valid = true;
        st.valid_known = true;
        st.comp_size != 0
    }

    fn close(&self) -> bool {
        if self.is_locked() {
            self.unlock();
        }
        self.st.borrow_mut().data = None;
        self.close_records();
        true
    }

    fn is_open(&self) -> bool {
        self.st.borrow().data.is_some()
    }

    fn get_data_size(&self) -> u32 {
        self.st.borrow().data_size
    }

    /// Lock: Open, then reads `GetSize()` bytes from the current stream
    /// position into a dataSize buffer (never decoded), then Close.
    fn lock(&self) -> Option<Rc<[u8]>> {
        let first = {
            let mut st = self.st.borrow_mut();
            let c = st.lock_count;
            st.lock_count += 1;
            c == 0
        };
        if first {
            if !self.open() {
                self.unlock();
                return None;
            }
            let ok = {
                let mut st = self.st.borrow_mut();
                let size = st.data_size as usize;
                let mut buf = vec![0u8; size];
                let n = st.stream.as_ref().map_or(0, |s| s.size() as usize);
                let ok = n <= size && st.stream.as_mut().is_some_and(|s| s.get_void(&mut buf[..n]));
                if ok {
                    st.locked = Some(Rc::from(buf));
                }
                ok
            };
            if !ok {
                self.unlock();
                return None;
            }
            self.close();
        }
        Some(self.st.borrow().locked.clone().unwrap_or_else(|| Rc::from(Vec::new())))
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
        // Samples are 2 bytes and the frame loop stops on the sample ending exactly at the end of
        // the buffer, which an odd length never has (the loop would run until a sample left the
        // 16-bit range, forever on silence). An odd length is served as the even length below it,
        // and its last byte is zeroed.
        let even = dst.len() & !1;
        let (dst, odd_tail) = dst.split_at_mut(even);
        odd_tail.fill(0);
        let a3 = dst.len().trunc::<u32>();
        let mut st = self.st.borrow_mut();
        let st = &mut *st;
        let reported_len: u32;
        if st.ended {
            reported_len = a3;
            dst.fill(0);
        } else if a3 == 0 {
            reported_len = 0;
        } else {
            let mut remaining = a3;
            let mut out = 0usize; // byte offset of v6 in dst
            let ended_at_end;
            'frames: loop {
                utalk_codec::utalkdecode(&mut st.codec);
                let last_offset = remaining.wrapping_sub(2);
                let mut sample_idx = 0usize;
                loop {
                    if sample_idx > 431 {
                        break;
                    }
                    let byte_pos = (sample_idx * 2).trunc::<u32>();
                    let bits = st.codec.f[F_OUT + sample_idx].to_bits() & 0x1FFFF;
                    let mut sample = bits.trunc::<u16>();
                    if bits.wrapping_sub(32768) <= 65535 {
                        st.ended = true;
                        sample = 0;
                    }
                    let o = out + sample_idx * 2;
                    if o + 2 <= dst.len() {
                        dst[o..o + 2].copy_from_slice(&sample.to_le_bytes());
                    }
                    if last_offset == byte_pos {
                        ended_at_end = st.ended;
                        break 'frames;
                    }
                    if st.ended {
                        let left = last_offset.wrapping_sub(byte_pos);
                        dst.fill(0);
                        st.reported = st.reported.wrapping_add(left);
                        return a3.wrapping_sub(left).cast_signed();
                    }
                    sample_idx += 1;
                }
                remaining = remaining.wrapping_sub(864);
                out += 864;
            }
            reported_len = 0;
            if ended_at_end {
                dst.fill(0);
            }
        }
        st.reported = st.reported.wrapping_add(reported_len);
        a3.wrapping_sub(reported_len).cast_signed()
    }

    fn read_reset(&self) -> bool {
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
            if st.valid_known {
                return st.valid;
            }
        }
        let ok = self.open_records();
        self.set_data_is_valid(ok);
        self.close_records();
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
