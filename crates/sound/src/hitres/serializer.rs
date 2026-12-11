//! Picks the binary or the XML property-set serializer.
//! Read: checks the record's first four bytes as a magic value, then seeks back to the start (this fails on an empty record). Magic 0x2BEA4862 or 0xCBE750E0 selects the binary reader; any other value selects the XML reader. Returns that reader's result. 0xCBE750E0 selects the binary reader, which then rejects it (it only accepts 0x2BEA4862), so such a record always fails.
//! Write: a `binary` flag selects the binary writer, otherwise the XML writer is used.

use crate::property_set::PropertySet;

use super::stream::RecordReader;
use super::{binary, xml};

/// A second magic value that also selects the binary reader.
pub const MAGIC_BINARY_ALT: u32 = 0xCBE7_50E0;

/// Read(stream, set).
pub fn read(bytes: &[u8], set: &PropertySet) -> bool {
    let mut rec = RecordReader::new(bytes);
    let Some(magic) = rec.get_u32() else { return false };
    if !rec.seek_absolute(0) {
        return false;
    }
    if magic == binary::MAGIC || magic == MAGIC_BINARY_ALT {
        binary::read(&mut rec, set)
    } else {
        xml::read(bytes, set)
    }
}

/// Write(stream, set, binary): the result and the bytes written.
pub fn write(set: &PropertySet, binary: bool) -> (bool, Vec<u8>) {
    if binary { binary::write(set) } else { xml::write(set) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hitres::any::{self, AnyValue};

    #[test]
    fn dispatch() {
        let s = PropertySet::new();
        any::set_value(&s, 5, &AnyValue::Uint32(6));
        let (_, b) = write(&s, true);
        let t = PropertySet::new();
        assert!(read(&b, &t));
        assert_eq!(any::value_u32(&t, 5), Some(6));
        let mut alt = b.clone();
        alt[..4].copy_from_slice(&MAGIC_BINARY_ALT.to_le_bytes());
        assert!(!read(&alt, &PropertySet::new()));
        assert!(!read(&[], &PropertySet::new()));
        assert!(!read(&[1, 2, 3], &PropertySet::new()));
    }
}
