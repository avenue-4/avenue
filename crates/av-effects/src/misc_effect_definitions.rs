//! Stream readers for the effect description records and the event records they fill.

use av_iface::*;

/// The inlined `operator>>(IStream&, std::string&)`: `GetStr` (slot 15) into `inString`, then
/// `std::string::operator=`.
pub(crate) fn read_std_string(s: &dyn IStream, out: &mut String) {
    THREAD_STATE.with(|tls| {
        let st = &tls.misc_effect_definitions_in_string;
        let mut st = st.borrow_mut();
        s.get_gz_str(&mut st);
        *out = st.as_str().to_owned();
    });
}

use crate::effects_resource::read_records;
use crate::thread_state::THREAD_STATE;
pub use av_iface::types::{DescriptionRec, EventRec, FxEffectDescription};

/// Reads one description record in order: a string, a u8 and a u32 into locals, an S3
/// transform via its legacy load, a u8, a u8, a u16, a u16, four f32, a u16, a u16,
/// and an s32 via `GetSint32`.
/// The two locals start at zero, so they are defined even if an earlier read fails.
/// Returns the result of the final read.
pub fn read_description_rec(s: &dyn IStream, r: &mut DescriptionRec) -> bool {
    read_std_string(s, &mut r.name);
    let mut b = 0u8;
    s.get_uint8(&mut b);
    r.byte_18 = b;
    let mut u = 0u32;
    s.get_uint32(&mut u);
    r.dword_20 = u;
    ::av_lib::load_save_help::transform_legacy_load(s, &mut r.transform);
    s.get_uint8(&mut r.byte_60);
    s.get_uint8(&mut r.byte_61);
    s.get_uint16(&mut r.word_62);
    s.get_uint16(&mut r.word_64);
    for f in &mut r.floats_68 {
        s.get_float32(f);
    }
    s.get_uint16(&mut r.last_tick);
    s.get_uint16(&mut r.word_7a);
    s.get_sint32(&mut r.int_7c)
}

/// Reads one event record: a u32 into a local, a string, an f32, and a u32.
/// Returns the result of the final read.
pub fn read_event_rec(s: &dyn IStream, r: &mut EventRec) -> bool {
    let mut u = 0u32;
    s.get_uint32(&mut u);
    r.id = u;
    read_std_string(s, &mut r.name);
    s.get_float32(&mut r.float_20);
    s.get_uint32(&mut r.sfx_id)
}

/// The stream reader of FxEffectDescription; the record lives in `av_iface::types` (etapa J2).
pub trait EffectDescriptionRead {
    fn read_version1(&mut self, s: &dyn IStream) -> bool;
}

impl EffectDescriptionRead for FxEffectDescription {
    /// Reads the version 1 payload into this effect definition.
    /// A u32 goes into a field via a local, and another u32 goes straight into another field.
    /// Then comes a count for the description record list, with each record read in turn,
    /// followed by a count for the event list, with each event read in turn.
    /// The string field is read through the shared string buffer, and a value field is then set to 0.
    /// The locals start at zero, so they are defined even if a read fails.
    /// Returns false, ending the read, when a list cannot be read.
    fn read_version1(&mut self, s: &dyn IStream) -> bool {
        let mut l60 = 0u32;
        s.get_uint32(&mut l60);
        self.id = u64::from(l60);
        s.get_uint32(&mut self.value);
        let mut n_desc = 0u32;
        s.get_uint32(&mut n_desc);
        let descriptions = read_records(s, &mut self.descriptions, n_desc, DescriptionRec::default, |r| {
            read_description_rec(s, r);
            true
        });
        if !descriptions {
            return false;
        }
        let mut n_events = 0u32;
        s.get_uint32(&mut n_events);
        let events = read_records(s, &mut self.events, n_events, EventRec::default, |r| {
            read_event_rec(s, r);
            true
        });
        if !events {
            return false;
        }
        read_std_string(s, &mut self.name);
        self.int_40 = 0;
        true
    }
}
