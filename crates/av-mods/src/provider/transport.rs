//! The reply side of the provider envelope: every header is judged from its 68 bytes before a byte of its payload is
//! looked at, and every payload is decoded with a bounded cursor that must end exactly at the frame's end.
//!
//! A reply is one frame, or up to [`MAX_REPLY_PAGES`] frames back to back that share one sequence and advance by
//! part (a long `Results`). Nothing after the last part is allowed.

use avenue_mod_api::provider::schema::{
    ENVELOPE_VERSION, Envelope, HEADER_BYTES, MAX_PAYLOAD, MAX_REPLY_PAGES, ProviderOp, ProviderReply, ReplyBody,
};
use avenue_mod_api::wire::WireError;

use super::session::ProviderFault;

/// What the reply to one request must be: the request it answers, the reply operations allowed for it in the
/// session's state ([`ProviderReply::Error`] is always allowed), and the identity it must echo.
#[derive(Clone, Copy, Debug)]
pub struct Expect {
    pub request: ProviderOp,
    pub replies: &'static [ProviderReply],
    pub city: u64,
    pub generation: u64,
    pub sequence: u64,
    pub graph: u64,
    pub inputs: u64,
    /// The part this frame must carry: the parts of one reply come strictly in order.
    pub part: u32,
}

impl Expect {
    fn malformed(&self, why: &'static str) -> ProviderFault {
        ProviderFault::Malformed { op: self.request.name(), why }
    }
}

/// Judges one reply header from its 68 bytes alone (so no allocation can happen before it): version 1, zero flags,
/// a reply-namespace operation allowed for the request, the echoed identity, a part inside a count of at most
/// [`MAX_REPLY_PAGES`] and equal to the expected part, and a payload length within [`MAX_PAYLOAD`].
///
/// # Errors
/// [`ProviderFault::Malformed`] naming the request and the first rule broken.
pub fn validate_header(header: &[u8; HEADER_BYTES], expect: &Expect) -> Result<Envelope, ProviderFault> {
    let envelope = Envelope::read(header);
    if envelope.version != ENVELOPE_VERSION {
        return Err(expect.malformed("the envelope version is not 1"));
    }
    if envelope.flags != 0 {
        return Err(expect.malformed("a reserved flag is set"));
    }
    if ProviderOp::from_tag(envelope.op).is_some() {
        return Err(expect.malformed("the reply carries a request operation"));
    }
    let Some(reply) = ProviderReply::from_tag(envelope.op) else {
        return Err(expect.malformed("the reply operation is unknown"));
    };
    if reply != ProviderReply::Error && !expect.replies.contains(&reply) {
        return Err(expect.malformed("the reply operation does not answer the request"));
    }
    if envelope.count == 0 || envelope.count > MAX_REPLY_PAGES {
        return Err(expect.malformed("the part count is outside 1 to 16"));
    }
    if envelope.part >= envelope.count {
        return Err(expect.malformed("the part is outside its count"));
    }
    if envelope.part != expect.part {
        return Err(expect.malformed("the parts are out of order"));
    }
    if usize::try_from(envelope.payload_len).map_or(true, |len| len > MAX_PAYLOAD) {
        return Err(expect.malformed("the payload is over the frame cap"));
    }
    if envelope.city != expect.city {
        return Err(expect.malformed("the city is not echoed"));
    }
    if envelope.generation != expect.generation {
        return Err(expect.malformed("the generation is not echoed"));
    }
    if envelope.sequence != expect.sequence {
        return Err(expect.malformed("the sequence is not echoed"));
    }
    if envelope.graph != expect.graph {
        return Err(expect.malformed("the graph revision is not echoed"));
    }
    if envelope.inputs != expect.inputs {
        return Err(expect.malformed("the inputs revision is not echoed"));
    }
    Ok(envelope)
}

/// The frames of one reply, decoded in order. `stale` sorts a header whose identity is not the expected one into a
/// stale reply (a cancelled sequence, a retired generation) before it is judged malformed.
pub(super) fn read_reply(
    reply: &[u8],
    expect: &Expect,
    stale: impl Fn(&Envelope) -> Option<ProviderFault>,
    mut each: impl FnMut(&Envelope, ReplyBody) -> Result<(), ProviderFault>,
) -> Result<(), ProviderFault> {
    let mut rest = reply;
    let mut expect = *expect;
    let mut first: Option<Envelope> = None;
    loop {
        let Some((header, after)) = rest.split_first_chunk::<HEADER_BYTES>() else {
            return Err(expect.malformed("the reply is shorter than a header"));
        };
        if let Some(fault) = stale(&Envelope::read(header)) {
            return Err(fault);
        }
        let envelope = validate_header(header, &expect)?;
        if let Some(first) = &first
            && (first.op != envelope.op || first.count != envelope.count)
        {
            return Err(expect.malformed("the parts of a reply disagree"));
        }
        // `validate_header` capped the length at MAX_PAYLOAD, so this conversion is exact.
        let length = envelope.payload_len as usize;
        let Some((payload, after)) = after.split_at_checked(length) else {
            return Err(expect.malformed("the payload length passes the end of the reply"));
        };
        let op = ProviderReply::from_tag(envelope.op).unwrap_or(ProviderReply::Error);
        let body = ReplyBody::decode_payload(op, payload).map_err(|error| {
            expect.malformed(match error {
                WireError::Trailing => "bytes trail the payload",
                WireError::TooLarge => "a list is over its cap",
                _ => "the payload does not decode",
            })
        })?;
        each(&envelope, body)?;
        rest = after;
        if envelope.part + 1 == envelope.count {
            return if rest.is_empty() { Ok(()) } else { Err(expect.malformed("bytes follow the last part")) };
        }
        first.get_or_insert(envelope);
        expect.part += 1;
    }
}

#[cfg(test)]
mod tests {
    use avenue_mod_api::provider::schema::{AckRecord, write_frame};

    use super::*;

    const EXPECT: Expect = Expect {
        request: ProviderOp::Seal,
        replies: &[ProviderReply::Ack],
        city: 3,
        generation: 9,
        sequence: 40,
        graph: 17,
        inputs: 4,
        part: 0,
    };

    fn header(edit: impl FnOnce(&mut Envelope)) -> [u8; HEADER_BYTES] {
        let mut envelope = Envelope {
            version: 1,
            op: ProviderReply::Ack.tag(),
            flags: 0,
            city: 3,
            generation: 9,
            sequence: 40,
            graph: 17,
            inputs: 4,
            tick: 0,
            part: 0,
            count: 1,
            payload_len: 12,
        };
        edit(&mut envelope);
        let mut bytes = Vec::new();
        avenue_mod_api::wire::Wire::encode(&envelope, &mut bytes);
        bytes.try_into().expect("68 bytes")
    }

    fn why(header: &[u8; HEADER_BYTES]) -> &'static str {
        match validate_header(header, &EXPECT) {
            Err(ProviderFault::Malformed { op: "seal", why }) => why,
            other => panic!("not refused as a malformed seal reply: {other:?}"),
        }
    }

    /// Behaviour: each header rule refuses on its own, from the 68 bytes alone, and a payload length of `u32::MAX`
    /// is refused without a payload to read. Why: lengths are judged against the session's caps before anything is
    /// allocated or decoded (contract section 4).
    #[test]
    fn each_header_rule_refuses_alone() {
        assert!(validate_header(&header(|_| {}), &EXPECT).is_ok());
        assert_eq!(why(&header(|e| e.version = 2)), "the envelope version is not 1");
        assert_eq!(why(&header(|e| e.flags = 1)), "a reserved flag is set");
        assert_eq!(why(&header(|e| e.op = ProviderOp::Seal.tag())), "the reply carries a request operation");
        assert_eq!(why(&header(|e| e.op = 0x8100)), "the reply operation is unknown");
        assert_eq!(
            why(&header(|e| e.op = ProviderReply::Results.tag())),
            "the reply operation does not answer the request"
        );
        assert_eq!(why(&header(|e| e.count = 17)), "the part count is outside 1 to 16");
        assert_eq!(why(&header(|e| e.count = 0)), "the part count is outside 1 to 16");
        assert_eq!(why(&header(|e| e.part = 1)), "the part is outside its count");
        assert_eq!(why(&header(|e| (e.part, e.count) = (1, 2))), "the parts are out of order");
        assert_eq!(why(&header(|e| e.payload_len = u32::MAX)), "the payload is over the frame cap");
        assert_eq!(why(&header(|e| e.city = 4)), "the city is not echoed");
        assert_eq!(why(&header(|e| e.generation = 8)), "the generation is not echoed");
        assert_eq!(why(&header(|e| e.sequence = 41)), "the sequence is not echoed");
        assert_eq!(why(&header(|e| e.graph = 18)), "the graph revision is not echoed");
        assert_eq!(why(&header(|e| e.inputs = 5)), "the inputs revision is not echoed");
        let error = Envelope { op: ProviderReply::Error.tag(), ..Envelope::read(&header(|_| {})) };
        let mut bytes = Vec::new();
        avenue_mod_api::wire::Wire::encode(&error, &mut bytes);
        assert!(validate_header(&bytes.try_into().expect("68 bytes"), &EXPECT).is_ok(), "an error answers any request");
    }

    fn frame(edit: impl FnOnce(&mut Envelope), record: &AckRecord) -> Vec<u8> {
        let mut out = Vec::new();
        let mut envelope = Envelope::read(&header(|_| {}));
        edit(&mut envelope);
        write_frame(envelope, record, &mut out).expect("a valid frame");
        out
    }

    fn read(reply: &[u8]) -> Result<Vec<u32>, ProviderFault> {
        let mut parts = Vec::new();
        read_reply(
            reply,
            &EXPECT,
            |_| None,
            |envelope, _| {
                parts.push(envelope.part);
                Ok(())
            },
        )?;
        Ok(parts)
    }

    /// Behaviour: a reply of several parts is read in part order, and a missing part, bytes after the last part, a
    /// payload length past the end of the reply and trailing payload bytes are each refused. Why: a reply is
    /// accepted whole or not at all (contract section 4: missing parts, trailing bytes).
    #[test]
    fn a_reply_is_read_whole_or_refused() {
        let ack = AckRecord { part: 0, digest: 7 };
        let mut two = frame(|e| e.count = 2, &ack);
        two.extend(frame(|e| (e.part, e.count) = (1, 2), &ack));
        assert_eq!(read(&two), Ok(vec![0, 1]));
        assert!(matches!(read(&frame(|e| e.count = 2, &ack)), Err(ProviderFault::Malformed { .. })));
        let mut extra = frame(|_| {}, &ack);
        extra.push(0);
        assert_eq!(read(&extra), Err(ProviderFault::Malformed { op: "seal", why: "bytes follow the last part" }));
        let mut short = frame(|_| {}, &ack);
        short.pop();
        assert_eq!(
            read(&short),
            Err(ProviderFault::Malformed { op: "seal", why: "the payload length passes the end of the reply" })
        );
        let mut trailing = frame(|_| {}, &ack);
        trailing.push(0);
        trailing[64] += 1;
        assert_eq!(read(&trailing), Err(ProviderFault::Malformed { op: "seal", why: "bytes trail the payload" }));
    }
}
