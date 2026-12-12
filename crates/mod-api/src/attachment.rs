//! A mod's own records on game objects: typed handles the mod keeps in a `static`, and the object-safe view the
//! host registers them by.

use std::marker::PhantomData;

use crate::command::StorageCommand;
use crate::host::{SimHost, SimView};
use crate::types::ObjRef;

/// What a record hangs on.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Holder {
    City,
    Lot(ObjRef),
    Occupant(ObjRef),
}

/// How a record's value turns into bytes and back. Plain function pointers, so a codec is a `const`.
pub struct Codec<T> {
    pub encode: fn(&T) -> Vec<u8>,
    pub decode: fn(&[u8]) -> Option<T>,
}

impl<T> Clone for Codec<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Codec<T> {}

impl Codec<u32> {
    /// Four bytes, little-endian.
    pub const U32: Codec<u32> = Codec {
        encode: |value| value.to_le_bytes().to_vec(),
        decode: |bytes| Some(u32::from_le_bytes(bytes.try_into().ok()?)),
    };
}

impl Codec<i64> {
    /// Eight bytes, little-endian.
    pub const I64: Codec<i64> = Codec {
        encode: |value| value.to_le_bytes().to_vec(),
        decode: |bytes| Some(i64::from_le_bytes(bytes.try_into().ok()?)),
    };
}

impl Codec<Vec<u8>> {
    /// The bytes behind a four-byte little-endian length (the wire layout of a list), so a record is
    /// self-delimiting: a payload of `n` bytes is stored as `n + 4` and counts so against the attachment cap.
    pub const BYTES: Codec<Vec<u8>> =
        Codec { encode: |value| crate::wire::to_bytes(value), decode: |bytes| crate::wire::from_bytes(bytes).ok() };
}

/// A kind of record of one mod: `static NOTE: AttachmentType<u32> = AttachmentType::new("id", "note", Codec::U32);`
///
/// # Writes land after the call
/// [`AttachmentType::set`] and [`AttachmentType::clear`] queue a command; the host commits the mod's commands when
/// its call returns. Within the same call, [`AttachmentType::get`] still answers the record as it was when the call
/// began, not the value just set. This is intended: a call reads one consistent snapshot, whatever it queues. So a
/// handler that gets a batch of events in one call (a batching guest, or a hook the host batches per tick in a
/// deterministic run, such as `CommuteTrip`) and does read-modify-write per event must fold the batch in its own
/// memory and `set` once, or it keeps only the last event. The same holds for [`crate::ChunkedAttachment`].
pub struct AttachmentType<T> {
    mod_id: &'static str,
    name: &'static str,
    codec: Codec<T>,
    value: PhantomData<fn() -> T>,
}

impl<T> AttachmentType<T> {
    #[must_use]
    pub const fn new(mod_id: &'static str, name: &'static str, codec: Codec<T>) -> AttachmentType<T> {
        AttachmentType { mod_id, name, codec, value: PhantomData }
    }

    /// The mod's record on a holder, decoded; `None` when there is none or it does not decode. It is the record as
    /// of the start of the current call: a `set` or `clear` queued earlier in the same call is not seen (see the
    /// type's docs).
    pub fn get<V: SimView + ?Sized>(&self, view: &V, holder: Holder) -> Option<T> {
        let bytes = view.attachment(holder, self.name)?;
        (self.codec.decode)(&bytes)
    }

    /// Queues saving the record on a holder, replacing the one it had. The host commits it after the call returns,
    /// so a `get` in the same call still reads the old record.
    // Public API: the record is handed over, and only its encoding is queued.
    #[allow(clippy::needless_pass_by_value, reason = "public setter; changing the signature would touch every caller")]
    pub fn set<H: SimHost + ?Sized>(&self, host: &mut H, holder: Holder, value: T) {
        let bytes = (self.codec.encode)(&value);
        host.command(crate::command::Command::Storage(StorageCommand::SetAttachment {
            holder,
            name: std::borrow::Cow::Borrowed(self.name),
            bytes,
        }));
    }

    /// Queues removing the record on a holder.
    pub fn clear<H: SimHost + ?Sized>(&self, host: &mut H, holder: Holder) {
        host.command(crate::command::Command::Storage(StorageCommand::ClearAttachment {
            holder,
            name: std::borrow::Cow::Borrowed(self.name),
        }));
    }
}

/// What the registrar sees of an `AttachmentType<T>`, whatever its `T`.
pub trait AnyAttachment: Send + Sync {
    fn mod_id(&self) -> &'static str;
    fn name(&self) -> &'static str;
}

impl<T> AnyAttachment for AttachmentType<T> {
    fn mod_id(&self) -> &'static str {
        self.mod_id
    }

    fn name(&self) -> &'static str {
        self.name
    }
}
