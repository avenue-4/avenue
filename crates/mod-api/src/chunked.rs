//! A record too big for one attachment, split over a header and numbered chunks.
//!
//! The host only takes attachment names that were declared, so a chunked record declares its header and every chunk
//! it may use ([`ChunkedAttachment::register`]). Writing it queues the header and the chunks in one hook call and
//! clears the chunks it no longer needs; reading checks the length and a checksum, so a half-written or mixed set
//! reads as nothing.
//!
//! ```ignore
//! avenue_mod_api::chunked_attachment!(static PAINT: "painter", "strokes", version = 2, chunks = 8);
//! // in register():   PAINT.register(r);
//! // later:           PAINT.set(host, Holder::City, &bytes)?;  PAINT.get(host, Holder::City)
//! ```

use crate::attachment::{AttachmentType, Codec, Holder};
use crate::host::{SimHost, SimView};
use crate::registrar::Registrar;

/// The payload bytes of one chunk, below the host's cap of one attachment.
pub const CHUNK_BYTES: usize = 60 << 10;
/// The most chunks one record may declare.
pub const MAX_CHUNKS: usize = 32;
/// The layout of the header, bumped if it ever changes.
const LAYOUT: u8 = 1;
/// Layout byte, version, length, checksum.
const HEADER_BYTES: usize = 1 + 4 + 4 + 4;

/// One record split into chunks. Made by [`crate::chunked_attachment!`].
pub struct ChunkedAttachment {
    pub header: AttachmentType<Vec<u8>>,
    pub chunks: &'static [AttachmentType<Vec<u8>>],
    /// The version of the mod's own data inside.
    pub version: u32,
}

/// A chunk is stored as its bytes, with no framing: the header has the length.
pub const RAW: Codec<Vec<u8>> = Codec { encode: Clone::clone, decode: |bytes| Some(bytes.to_vec()) };

/// FNV-1a over the whole payload.
fn checksum(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193))
}

/// The header of a payload.
fn header_of(version: u32, payload: &[u8]) -> Vec<u8> {
    let mut header = Vec::with_capacity(HEADER_BYTES);
    header.push(LAYOUT);
    header.extend_from_slice(&version.to_le_bytes());
    header.extend_from_slice(&u32::try_from(payload.len()).unwrap_or(u32::MAX).to_le_bytes());
    header.extend_from_slice(&checksum(payload).to_le_bytes());
    header
}

/// The version, length and checksum a header holds.
fn read_header(bytes: &[u8]) -> Option<(u32, usize, u32)> {
    if bytes.len() != HEADER_BYTES || bytes[0] != LAYOUT {
        return None;
    }
    let word = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    Some((word(1)?, usize::try_from(word(5)?).ok()?, word(9)?))
}

impl ChunkedAttachment {
    /// The most bytes the record holds.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.chunks.len() * CHUNK_BYTES
    }

    /// Declares the header and every chunk.
    pub fn register(&'static self, registrar: &mut dyn Registrar) {
        registrar.attachment(&self.header);
        for chunk in self.chunks {
            registrar.attachment(chunk);
        }
    }

    /// Queues saving the payload. As with [`crate::AttachmentType::set`], the host commits it after the call
    /// returns, so a `get` in the same call still reads the old payload.
    ///
    /// # Errors
    /// The payload is over [`ChunkedAttachment::capacity`]; nothing is queued.
    pub fn set<H: SimHost + ?Sized>(&self, host: &mut H, holder: Holder, payload: &[u8]) -> Result<(), String> {
        if payload.len() > self.capacity() {
            return Err(format!("{} bytes do not fit in {}", payload.len(), self.capacity()));
        }
        let mut parts = payload.chunks(CHUNK_BYTES);
        for chunk in self.chunks {
            match parts.next() {
                Some(part) => chunk.set(host, holder, part.to_vec()),
                None if chunk.get(host, holder).is_some() => chunk.clear(host, holder),
                None => {}
            }
        }
        self.header.set(host, holder, header_of(self.version, payload));
        Ok(())
    }

    /// The version the record was saved with and its payload; `None` when there is none or it does not add up.
    pub fn get_versioned<V: SimView + ?Sized>(&self, view: &V, holder: Holder) -> Option<(u32, Vec<u8>)> {
        let (version, length, sum) = read_header(&self.header.get(view, holder)?)?;
        if length > self.capacity() {
            return None;
        }
        let mut payload = Vec::with_capacity(length);
        for chunk in self.chunks.iter().take(length.div_ceil(CHUNK_BYTES)) {
            payload.extend_from_slice(&chunk.get(view, holder)?);
        }
        (payload.len() == length && checksum(&payload) == sum).then_some((version, payload))
    }

    /// The payload, when it was saved with this record's version.
    pub fn get<V: SimView + ?Sized>(&self, view: &V, holder: Holder) -> Option<Vec<u8>> {
        self.get_versioned(view, holder).filter(|(version, _)| *version == self.version).map(|(_, payload)| payload)
    }

    /// Queues removing the header and every chunk.
    pub fn clear<H: SimHost + ?Sized>(&self, host: &mut H, holder: Holder) {
        self.header.clear(host, holder);
        for chunk in self.chunks {
            chunk.clear(host, holder);
        }
    }
}

/// The chunk types named by the literals, for [`crate::chunked_attachment!`].
#[doc(hidden)]
#[macro_export]
macro_rules! __chunk_types {
    ($id:literal, $name:literal, [$($n:literal)*]) => {
        [$($crate::AttachmentType::new($id, concat!($name, ".", $n), $crate::chunked::RAW)),*]
    };
}

/// Declares a `static` [`ChunkedAttachment`](crate::chunked::ChunkedAttachment) of `chunks` chunks (1..=32).
#[macro_export]
macro_rules! chunked_attachment {
    ($vis:vis static $item:ident: $id:literal, $name:literal, version = $version:expr, chunks = $count:expr) => {
        $vis static $item: $crate::chunked::ChunkedAttachment = {
            static TYPES: [$crate::AttachmentType<Vec<u8>>; $crate::chunked::MAX_CHUNKS] = $crate::__chunk_types!(
                $id,
                $name,
                [0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31]
            );
            $crate::chunked::ChunkedAttachment {
                header: $crate::AttachmentType::new($id, $name, $crate::chunked::RAW),
                chunks: TYPES.split_at($count).0,
                version: $version,
            }
        };
    };
}
