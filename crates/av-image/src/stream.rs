//! Stream the image codecs read from, exposing `gread`, `gseek`, `glen` and `gtell` over a host-provided handle.
//! Callers supply one of two stream implementations, and they do not seek alike, which the BMP, TGA and GIF readers can observe:
//! - [`StreamKind::File`], a file on disk: `lseek` accepts any position below 2^31, past the end included; reads there return 0 bytes.
//! - [`StreamKind::Record`], a DBPF record: `SeekAbsolute` only accepts positions strictly below the record size and otherwise leaves the position where it was.
//!   A failed seek returns 0xFFFFFFFF, and `gseek` reports success when the returned position equals the requested one, so seeking to 0xFFFFFFFF "succeeds" without moving.

/// Which FileInterface the stream stands for.
use framework::cast::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    /// A file on disk (DiskFile).
    File,
    /// A DBPF record (DBSerialRecordAsFile).
    Record,
}

/// A GSTREAM over a block of memory.
#[derive(Clone, Debug)]
pub struct GStream<'a> {
    data: &'a [u8],
    pos: u32,
    kind: StreamKind,
}

impl<'a> GStream<'a> {
    pub fn new(bytes: &'a [u8], kind: StreamKind) -> GStream<'a> {
        // A GSTREAM position is 32 bits; longer inputs are cut there.
        let bytes = &bytes[..bytes.len().min(u32::MAX as usize)];
        GStream { data: bytes, pos: 0, kind }
    }

    pub fn kind(&self) -> StreamKind {
        self.kind
    }

    pub fn data(&self) -> &'a [u8] {
        self.data
    }

    /// `glen`.
    pub fn len(&self) -> u32 {
        self.data.len().trunc::<u32>()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// `gtell`.
    pub fn tell(&self) -> u32 {
        self.pos
    }

    /// `gseek(stream, pos)`: true when the stream reports `pos` back.
    pub fn seek(&mut self, pos: u32) -> bool {
        let accepted = match self.kind {
            StreamKind::File => pos < 0x8000_0000,
            StreamKind::Record => pos < self.len(),
        };
        if accepted {
            self.pos = pos;
        }
        accepted || pos == 0xFFFF_FFFF
    }

    /// `gread(stream, buf, count)`: copies up to `count` bytes to the start of
    /// `buf` and returns how many (0 for a negative count). Bytes that do not
    /// fit in `buf` are consumed and dropped (the original overruns its buffer).
    pub fn read(&mut self, buf: &mut [u8], count: i32) -> i32 {
        if count < 0 {
            return 0;
        }
        let left = (self.len() as usize).saturating_sub(self.pos as usize);
        let take = (count.wrap::<usize>()).min(left);
        if take == 0 {
            return 0;
        }
        let start = self.pos as usize;
        let keep = take.min(buf.len());
        buf[..keep].copy_from_slice(&self.data[start..start + keep]);
        self.pos += take.trunc::<u32>();
        take.trunc::<i32>()
    }

    /// True when every further read returns 0.
    pub fn at_end(&self) -> bool {
        self.pos >= self.len()
    }

    /// One byte, None at the end.
    pub fn byte(&mut self) -> Option<u8> {
        let mut b = [0u8];
        (self.read(&mut b, 1) == 1).then_some(b[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_seek_past_the_end_and_records_do_not() {
        let data = [1u8, 2, 3, 4];
        let mut f = GStream::new(&data, StreamKind::File);
        assert!(f.seek(4) && f.seek(100));
        assert_eq!(f.tell(), 100);
        assert_eq!(f.read(&mut [0; 4], 4), 0);
        assert!(!f.seek(0x8000_0000));
        assert_eq!(f.tell(), 100, "a refused seek leaves the position");
        assert!(f.seek(0xFFFF_FFFF), "the failure value compares equal to the request");
        assert_eq!(f.tell(), 100);

        let mut r = GStream::new(&data, StreamKind::Record);
        assert!(r.seek(3));
        assert!(!r.seek(4), "SeekAbsolute needs pos < size");
        assert_eq!(r.tell(), 3);
        assert!(r.seek(0xFFFF_FFFF));
        let mut b = [0u8; 4];
        assert_eq!(r.read(&mut b, 4), 1);
        assert_eq!(b[0], 4);
        assert_eq!(r.read(&mut b, -1), 0);
        assert!(!GStream::new(&[], StreamKind::Record).seek(0), "an empty record cannot even seek to 0");
    }
}
