//! Parses XA ADPCM records.
//! Record: `'X','A'`, 2 bytes (0 / 'I' / 'J' in the shipped data, ignored), then a u32 decoded size (`mDataSize`), then a 16-byte WAVEFORMAT whose tag must be 1; compressed frames start at offset 24.
//! Frames: mono 15 bytes (header + 14 data bytes = 28 samples), stereo 30 bytes (L header, R header, 14 L/R byte pairs). Header high nibble = filter index, low nibble = shift row of `xatablef`; each data byte gives the high-nibble sample then the low-nibble sample.
//! The decoder works in single precision, using this operation order so output is bit-exact: `A = s2*c2 + (c1*s1 + T[hi])`, `B = s1*c2 + (c1*A + T[lo])`, predictor state never clamped, output converted with the float magic number 12582912.0f (low 16 bits of the float, i.e. round-to-nearest-even then wrap, no saturation).
//! Deliberate quirks, kept to match existing output:
//! - The filter index is a full nibble (0..15) but the tables hold 4 entries, so lookups read past `xafilter2f`/`xafilter1f` into the following data. [`XA_MEM`] reproduces that memory layout.
//! - The predictor state is never reset by Open (only by construction).
//! - `Lock()` reads the decoded size in raw record bytes after the header (not decoded PCM); with real data that read fails, so Lock fails.
//! - The compressed data is read in 3840-byte chunks (256 mono / 128 stereo frames); a frame decoded past the end of a short last chunk uses the stale bytes of the previous chunk.

use std::cell::RefCell;
use std::rc::Rc;

use persist::ResourceKey;

use crate::com::Object;
use crate::gzsound::datasource::stream::RecordStream;
use crate::interfaces::{SndDataSource, WaveFormat};
use framework::cast::*;

/// The float tables, laid out contiguously: `xafilter2f[4]`, `xafilter1f[4]`, `xatablef[16][16]` (checked by `tests/xa_tables.rs`).
pub static XA_MEM: [f32; 264] = build_xa_mem();

// const initialiser: `as` is the only conversion available in a const context
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap, clippy::cast_precision_loss)]
const fn build_xa_mem() -> [f32; 264] {
    let mut m = [0.0f32; 264];
    // xafilter2f
    m[0] = 0.0;
    m[1] = 0.0;
    m[2] = -0.8125;
    m[3] = -0.859375;
    // xafilter1f
    m[4] = 0.0;
    m[5] = 0.9375;
    m[6] = 1.796875;
    m[7] = 1.53125;
    // xatablef[row][nibble] = sext4(nibble) << (12 - row) for rows 0..12, 0 after.
    let mut r = 0;
    while r < 16 {
        let mut n = 0;
        while n < 16 {
            let s = if n >= 8 { n as i32 - 16 } else { n as i32 };
            let v = if r <= 12 { (s * (1 << (12 - r))) as f32 } else { 0.0 };
            m[8 + r * 16 + n] = v;
            n += 1;
        }
        r += 1;
    }
    m
}

#[inline]
fn filter2(k: usize) -> f32 {
    XA_MEM[k]
}
#[inline]
fn filter1(k: usize) -> f32 {
    XA_MEM[4 + k]
}
#[inline]
fn table(row: usize, nibble: usize) -> f32 {
    XA_MEM[8 + row * 16 + nibble]
}

/// `(int)(x + 12582912.0f)` read as raw float bits, low 16 bits stored.
#[inline]
pub fn magic_to_i16(x: f32) -> u16 {
    ((x + 12582912.0f32).to_bits() & 0xFFFF) as u16
}

/// Chunk size the compressed stream is read in.
pub const XA_CHUNK: usize = 3840;

/// The decoder core: predictor state + chunk buffer + one decoded frame,
/// exactly as the object keeps them (fields fc..f24, +152, +264).
#[derive(Clone)]
pub struct XaDecoder {
    /// fc, f10: left/mono s1 (latest), s2.
    pub l1: f32,
    pub l2: f32,
    /// f14, f18: right s1, s2.
    pub r1: f32,
    pub r2: f32,
    /// f1c: read offset in `chunk` (3840 = refill).
    pub chunk_pos: usize,
    /// f20, f24: read offset / size of `frame`.
    pub frame_pos: usize,
    pub frame_len: usize,
    /// this+152: one decoded frame (28 samples × channels × 2 bytes).
    pub frame: [u8; 112],
    /// this+264
    pub chunk: [u8; XA_CHUNK],
}

impl Default for XaDecoder {
    fn default() -> Self {
        Self {
            l1: 0.0,
            l2: 0.0,
            r1: 0.0,
            r2: 0.0,
            chunk_pos: 0,
            frame_pos: 0,
            frame_len: 0,
            frame: [0; 112],
            chunk: [0; XA_CHUNK],
        }
    }
}

impl XaDecoder {
    /// `DecompressXAFrameMono` after the chunk refill.
    pub fn decode_mono_frame(&mut self) {
        let base = self.chunk_pos;
        let hdr = self.chunk[base];
        let k = (hdr >> 4) as usize;
        let c2 = filter2(k);
        let c1 = filter1(k);
        let row = (hdr & 0xF) as usize;
        let mut s1 = self.l1;
        let mut s2 = self.l2;
        let mut a = 0.0f32;
        for j in 0..14 {
            let b = self.chunk[base + 1 + j];
            let t = c1 * s1 + table(row, (b >> 4) as usize);
            a = s2 * c2 + t;
            let bv = s1 * c2 + (c1 * a + table(row, (b & 0xF) as usize));
            s2 = a;
            s1 = bv;
            self.frame[j * 4..j * 4 + 2].copy_from_slice(&magic_to_i16(a).to_le_bytes());
            self.frame[j * 4 + 2..j * 4 + 4].copy_from_slice(&magic_to_i16(bv).to_le_bytes());
        }
        self.l2 = a;
        self.l1 = s1;
        self.chunk_pos += 15;
        self.frame_pos = 0;
        self.frame_len = 56;
    }

    /// `DecompressXAFrameStereo` after the chunk refill.
    pub fn decode_stereo_frame(&mut self) {
        let base = self.chunk_pos;
        let hl = self.chunk[base];
        let hr = self.chunk[base + 1];
        let (c2l, c1l) = (filter2((hl >> 4) as usize), filter1((hl >> 4) as usize));
        let (c2r, c1r) = (filter2((hr >> 4) as usize), filter1((hr >> 4) as usize));
        let (rowl, rowr) = ((hl & 0xF) as usize, (hr & 0xF) as usize);
        let (mut l1, mut l2, mut r1, mut r2) = (self.l1, self.l2, self.r1, self.r2);
        let (mut al, mut ar) = (0.0f32, 0.0f32);
        for j in 0..14 {
            let bl = self.chunk[base + 2 + j * 2];
            let br = self.chunk[base + 3 + j * 2];
            let t = c1l * l1 + table(rowl, (bl >> 4) as usize);
            al = l2 * c2l + t;
            let bvl = l1 * c2l + (c1l * al + table(rowl, (bl & 0xF) as usize));
            l2 = al;
            l1 = bvl;
            let t = c1r * r1 + table(rowr, (br >> 4) as usize);
            ar = r2 * c2r + t;
            let bvr = r1 * c2r + (c1r * ar + table(rowr, (br & 0xF) as usize));
            r2 = ar;
            r1 = bvr;
            let o = j * 8;
            self.frame[o..o + 2].copy_from_slice(&magic_to_i16(al).to_le_bytes());
            self.frame[o + 2..o + 4].copy_from_slice(&magic_to_i16(ar).to_le_bytes());
            self.frame[o + 4..o + 6].copy_from_slice(&magic_to_i16(bvl).to_le_bytes());
            self.frame[o + 6..o + 8].copy_from_slice(&magic_to_i16(bvr).to_le_bytes());
        }
        self.l2 = al;
        self.l1 = l1;
        self.r2 = ar;
        self.r1 = r1;
        self.chunk_pos += 30;
        self.frame_pos = 0;
        self.frame_len = 112;
    }
}

struct XaState {
    key: ResourceKey,
    /// f40 (record) + f38 (its stream interface).
    stream: Option<RecordStream>,
    /// f48..f5b
    wave: WaveFormat,
    /// isOpen (0x5c)
    is_open: bool,
    /// mPosition (0x60)
    position: u32,
    /// f68: locked buffer, f70: lock count.
    locked: Option<Rc<[u8]>>,
    lock_count: i32,
    /// f74, f75
    valid: bool,
    valid_known: bool,
    /// f78: record size, f7c: stream read offset.
    stream_size: u32,
    read_offset: u32,
    /// f88..f8f: the 8 header bytes; mDataSize = u32 at f8c.
    header: [u8; 8],
    /// f90: error (3 bad header, 4 read failure); f94: bytes left to decode.
    error: u32,
    remaining: i32,
    dec: XaDecoder,
}

impl XaState {
    fn data_size(&self) -> u32 {
        u32::from_le_bytes([self.header[4], self.header[5], self.header[6], self.header[7]])
    }
}

/// SndSegmentDataSourceXA.
pub struct SndSegmentDataSourceXA {
    st: RefCell<XaState>,
}

impl SndSegmentDataSourceXA {
    /// SndSegmentDataSourceXA(type, group, instance).
    pub fn new(type_id: u32, group: u32, instance: u32) -> Rc<Self> {
        Rc::new(SndSegmentDataSourceXA {
            st: RefCell::new(XaState {
                key: ResourceKey { type_id, group_id: group, instance_id: instance },
                stream: None,
                wave: WaveFormat::default(),
                is_open: false,
                position: 0,
                locked: None,
                lock_count: 0,
                valid: false,
                valid_known: false,
                stream_size: 0,
                read_offset: 0,
                header: [0; 8],
                error: 0,
                remaining: 0,
                dec: XaDecoder::default(),
            }),
        })
    }

    /// f90: 3 = bad header, 4 = read failure.
    pub fn error_code(&self) -> u32 {
        self.st.borrow().error
    }

    /// Refill (when the chunk is used up) then decode one frame.
    fn decompress_frame(st: &mut XaState, stereo: bool) -> bool {
        if st.dec.chunk_pos >= XA_CHUNK {
            let n = if st.read_offset + XA_CHUNK.trunc::<u32>() > st.stream_size {
                st.stream_size.wrapping_sub(st.read_offset)
            } else {
                XA_CHUNK.trunc::<u32>()
            } as usize;
            let ok = match st.stream.as_mut() {
                Some(s) if n <= XA_CHUNK => s.get_void(&mut st.dec.chunk[..n]),
                _ => false,
            };
            if !ok {
                st.error = 4;
                return false;
            }
            st.read_offset += n.trunc::<u32>();
            st.dec.chunk_pos = 0;
        }
        if stereo {
            st.dec.decode_stereo_frame();
        } else {
            st.dec.decode_mono_frame();
        }
        true
    }
}

impl Object for SndSegmentDataSourceXA {
    framework::interfaces! { SndSegmentDataSourceXA {
        dyn Object,
        dyn SndDataSource,
    } }
}

impl SndDataSource for SndSegmentDataSourceXA {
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
        let Some(stream) = RecordStream::open(&key) else {
            return false;
        };
        let mut st = self.st.borrow_mut();
        st.is_open = true;
        st.stream = Some(stream);
        let mut header = [0u8; 8];
        let ok = st.stream.as_mut().unwrap().get_void(&mut header);
        if !ok {
            st.error = 4;
            drop(st);
            self.close();
            return false;
        }
        st.header = header;
        if !(header[0] == b'X' && header[1] == b'A') {
            st.error = 3;
            drop(st);
            self.close();
            return false;
        }
        let mut fmt = [0u8; 16];
        if !st.stream.as_mut().unwrap().get_void(&mut fmt) {
            st.error = 4;
            drop(st);
            self.close();
            return false;
        }
        let u16at = |o: usize| u16::from_le_bytes([fmt[o], fmt[o + 1]]);
        let u32at = |o: usize| u32::from_le_bytes([fmt[o], fmt[o + 1], fmt[o + 2], fmt[o + 3]]);
        if u16at(0) != 1 {
            st.error = 3;
            drop(st);
            self.close();
            return false;
        }
        st.wave = WaveFormat {
            format_tag: 1,
            channels: u16at(2),
            samples_per_sec: u32at(4),
            avg_bytes_per_sec: u32at(8),
            block_align: u16at(12),
            bits_per_sample: u16at(14),
            cb_size: 0,
        };
        st.remaining = st.data_size().cast_signed();
        st.read_offset = 24;
        st.stream_size = st.stream.as_ref().unwrap().size();
        st.position = 0;
        st.dec.chunk_pos = XA_CHUNK;
        st.dec.frame_pos = 0;
        st.dec.frame_len = 0;
        true
    }

    fn close(&self) -> bool {
        if self.is_locked() {
            self.unlock();
        }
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
        self.st.borrow().data_size()
    }

    /// Lock: on the first lock, allocates mDataSize bytes, Opens, reads that
    /// many raw bytes from the record (after the 24-byte header) and Closes.
    fn lock(&self) -> Option<Rc<[u8]>> {
        let first = {
            let mut st = self.st.borrow_mut();
            let c = st.lock_count;
            st.lock_count += 1;
            c == 0
        };
        if first {
            let size = self.st.borrow().data_size() as usize;
            if !self.open() {
                self.unlock();
                return None;
            }
            // The size comes from an untrusted header: never allocate more than the stream holds.
            if self.st.borrow().stream.as_ref().is_none_or(|s| size > s.remaining()) {
                self.unlock();
                return None;
            }
            let mut buf = vec![0u8; size];
            let ok = self.st.borrow_mut().stream.as_mut().is_some_and(|s| s.get_void(&mut buf));
            if !ok {
                self.unlock();
                return None;
            }
            self.st.borrow_mut().locked = Some(Rc::from(buf));
            // The original then calls Close(), which sees IsLocked() and
            // Unlocks once: the count drops back to 0 and the buffer is
            // freed, so the first Lock "succeeds" with a NULL pointer.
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
        let n = dst.len().trunc::<i32>();
        let locked = self.is_locked();
        let mut st = self.st.borrow_mut();
        let pos = st.position;
        let size = st.data_size();
        let count: i32 =
            if pos.wrapping_add(n.cast_unsigned()) <= size { n } else { size.wrapping_sub(pos).cast_signed() };
        if !locked {
            if st.remaining > 0 {
                let to_read = st.remaining.min(count);
                let stereo = match st.wave.channels {
                    1 => Some(false),
                    2 => Some(true),
                    _ => None,
                };
                if let Some(stereo) = stereo {
                    if to_read > 0 {
                        let mut left = to_read.wrap::<usize>();
                        let mut out = 0usize;
                        loop {
                            if st.dec.frame_len <= st.dec.frame_pos {
                                if !Self::decompress_frame(&mut st, stereo) {
                                    break;
                                }
                                continue;
                            }
                            let avail = st.dec.frame_len - st.dec.frame_pos;
                            let take = avail.min(left);
                            let fp = st.dec.frame_pos;
                            dst[out..out + take].copy_from_slice(&st.dec.frame[fp..fp + take]);
                            st.dec.frame_pos += take;
                            out += take;
                            if left > take {
                                left -= take;
                                continue;
                            }
                            st.remaining -= to_read;
                            break;
                        }
                    } else {
                        st.remaining -= to_read;
                    }
                }
            }
        } else if let Some(buf) = st.locked.clone() {
            let p = pos as usize;
            let m = (count.max(0).wrap::<usize>()).min(buf.len().saturating_sub(p));
            dst[..m].copy_from_slice(&buf[p..p + m]);
        }
        st.position = st.position.wrapping_add(count.cast_unsigned());
        count
    }

    fn read_reset(&self) -> bool {
        self.open()
    }

    fn get_wave_format(&self) -> WaveFormat {
        self.st.borrow().wave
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

/// Generous upper bound of decoded PCM bytes per payload byte.
const MAX_EXPANSION: usize = 8;

/// Decodes a whole XA record (bytes of the DBPF entry) the same way the sound loader drives the data source: one `ReadPart` of `GetDataSize()` bytes after Open.
/// Returns (wave format, PCM bytes, `ReadPart` result).
pub fn decode_record(record: &[u8]) -> Option<(WaveFormat, Vec<u8>, i32)> {
    if record.len() < 24 || &record[0..2] != b"XA" {
        return None;
    }
    let u16at = |o: usize| u16::from_le_bytes([record[o], record[o + 1]]);
    let u32at = |o: usize| u32::from_le_bytes([record[o], record[o + 1], record[o + 2], record[o + 3]]);
    if u16at(8) != 1 {
        return None;
    }
    let wave = WaveFormat {
        format_tag: 1,
        channels: u16at(10),
        samples_per_sec: u32at(12),
        avg_bytes_per_sec: u32at(16),
        block_align: u16at(20),
        bits_per_sample: u16at(22),
        cb_size: 0,
    };
    let size = u32at(4);
    // ADPCM expands a few times at most; a header promising more PCM than the payload could
    // possibly decode to is truncated or hostile and must not drive the allocation.
    if size as usize > (record.len() - 24).saturating_mul(MAX_EXPANSION) {
        return None;
    }
    let mut stream = RecordStream::from_bytes(record.to_vec());
    let mut skip = [0u8; 24];
    stream.get_void(&mut skip);
    let st = XaState {
        key: ResourceKey { type_id: 0, group_id: 0, instance_id: 0 },
        stream: Some(stream),
        wave,
        is_open: true,
        position: 0,
        locked: None,
        lock_count: 0,
        valid: true,
        valid_known: true,
        stream_size: record.len().trunc::<u32>(),
        read_offset: 24,
        header: [record[0], record[1], record[2], record[3], record[4], record[5], record[6], record[7]],
        error: 0,
        remaining: size.cast_signed(),
        dec: XaDecoder { chunk_pos: XA_CHUNK, ..XaDecoder::default() },
    };
    let src = SndSegmentDataSourceXA { st: RefCell::new(st) };
    let mut out = vec![0u8; size as usize];
    let n = src.read_part(&mut out);
    Some((wave, out, n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_rows_follow_the_shift_pattern() {
        assert_eq!(table(0, 1), 4096.0);
        assert_eq!(table(0, 8), -32768.0);
        assert_eq!(table(12, 15), -1.0);
        assert_eq!(table(13, 7), 0.0);
        // Out-of-range filter indices read the next table in memory.
        assert_eq!(filter2(4), filter1(0));
        assert_eq!(filter2(9), table(0, 1));
        assert_eq!(filter1(15), table(0, 11));
    }

    #[test]
    fn magic_rounding_wraps() {
        assert_eq!(magic_to_i16(1.5).cast_signed(), 2);
        assert_eq!(magic_to_i16(2.5).cast_signed(), 2);
        assert_eq!(magic_to_i16(-1.5).cast_signed(), -2);
        assert_eq!(magic_to_i16(40000.0).cast_signed(), (40000i32 - 65536).trunc::<i16>());
    }

    fn record(data_size: u32, payload: usize) -> Vec<u8> {
        let mut r = vec![0u8; 24 + payload];
        r[0..2].copy_from_slice(b"XA");
        r[4..8].copy_from_slice(&data_size.to_le_bytes());
        r[8..10].copy_from_slice(&1u16.to_le_bytes());
        r[10..12].copy_from_slice(&1u16.to_le_bytes());
        r[12..16].copy_from_slice(&22050u32.to_le_bytes());
        r[22..24].copy_from_slice(&16u16.to_le_bytes());
        r
    }

    #[test]
    fn oversized_header_is_rejected_without_allocating() {
        assert!(decode_record(&record(0xFFFF_FFFF, 40)).is_none());
        assert!(decode_record(&record(0x1000_0000, 0)).is_none());
    }

    #[test]
    fn truncated_records_are_rejected() {
        assert!(decode_record(&[]).is_none());
        assert!(decode_record(&record(16, 0)[..10]).is_none());
    }

    #[test]
    fn exact_chunk_boundary_record_decodes() {
        // One full 3840-byte compressed chunk, and one byte more (a short second chunk).
        for payload in [XA_CHUNK, XA_CHUNK + 1] {
            let (_, pcm, n) = decode_record(&record(1024, payload)).expect("decodes");
            assert_eq!(pcm.len(), 1024);
            assert!(n >= 0);
        }
    }
}
