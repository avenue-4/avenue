//! The one definition of the provider contract: every record with its field order, the operation tags of the request
//! and reply namespaces, the error codes, the page and result kinds, and the capacities. The `provider_schema!`
//! invocation below is the only place they are written; the encoders, decoders, tag tables and name tables are
//! generated from it. The golden bytes in `golden_tests.rs` are written by hand and do not use this file's macro.
//!
//! Layout: unsigned little-endian fields in declaration order, no padding; a list or a byte string is a `u32` count
//! then its items (see [`crate::wire`]). A frame is the 68-byte [`Envelope`] followed by exactly `payload_len` bytes
//! of one record. A field marked `[max N]` is refused from its count prefix, before any item is decoded.

use crate::wire::{Wire, WireError, from_bytes};

/// Refuses a list or byte string whose `u32` count prefix is over `cap`, without consuming the input.
fn peek_cap(input: &[u8], cap: usize) -> Result<(), WireError> {
    let mut peek = input;
    let count = u32::decode(&mut peek)?;
    if usize::try_from(count).map_or(true, |count| count > cap) { Err(WireError::TooLarge) } else { Ok(()) }
}

/// One namespace of operation tags: the tag enum, the record each tag carries, and the payload enum over them.
macro_rules! op_namespace {
    (
        $(#[$emeta:meta])* $tags:ident;
        $(#[$bmeta:meta])* $body:ident;
        $( $(#[$vmeta:meta])* $variant:ident = $tag:literal => $record:ident, $name:literal; )+
    ) => {
        $(#[$emeta])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        #[repr(u16)]
        pub enum $tags {
            $( $(#[$vmeta])* $variant = $tag, )+
        }

        impl $tags {
            /// Every operation of the namespace, in tag order.
            pub const ALL: &'static [$tags] = &[$($tags::$variant),+];

            /// The stable wire tag.
            #[must_use]
            pub const fn tag(self) -> u16 {
                self as u16
            }

            /// The operation of a wire tag; `None` for a tag the namespace does not have.
            #[must_use]
            pub const fn from_tag(tag: u16) -> Option<$tags> {
                match tag {
                    $( $tag => Some($tags::$variant), )+
                    _ => None,
                }
            }

            /// The operation's stable name, for diagnostics and the support matrix.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $( $tags::$variant => $name, )+
                }
            }
        }

        $(#[$bmeta])*
        #[derive(Clone, PartialEq, Eq, Debug)]
        pub enum $body {
            $( $variant($record), )+
        }

        impl $body {
            /// The operation the payload belongs to.
            #[must_use]
            pub const fn op(&self) -> $tags {
                match self {
                    $( $body::$variant(_) => $tags::$variant, )+
                }
            }

            /// Appends the payload's record bytes (no envelope).
            pub fn encode_payload(&self, out: &mut Vec<u8>) {
                match self {
                    $( $body::$variant(record) => record.encode(out), )+
                }
            }

            /// The record of `op` that `payload` holds, all of it.
            ///
            /// # Errors
            /// `WireError` when the bytes do not decode as that record, a capped list is over its cap, or bytes
            /// are left over.
            pub fn decode_payload(op: $tags, payload: &[u8]) -> Result<$body, WireError> {
                match op {
                    $( $tags::$variant => from_bytes(payload).map($body::$variant), )+
                }
            }
        }
    };
}

/// A small closed set of numbered values: the enum, its raw value, names, and a wire impl that refuses an unknown
/// value.
macro_rules! code_set {
    ( $(#[$emeta:meta])* $code:ident : $raw:ty { $( $(#[$vmeta:meta])* $variant:ident = $value:literal => $name:literal ),+ $(,)? } ) => {
        $(#[$emeta])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        #[repr($raw)]
        pub enum $code {
            $( $(#[$vmeta])* $variant = $value, )+
        }

        impl $code {
            /// Every value, in numeric order.
            pub const ALL: &'static [$code] = &[$($code::$variant),+];

            /// The raw value on the wire.
            #[must_use]
            pub const fn raw(self) -> $raw {
                self as $raw
            }

            /// The value of a raw number; `None` for a number the set does not have.
            #[must_use]
            pub const fn from_raw(raw: $raw) -> Option<$code> {
                match raw {
                    $( $value => Some($code::$variant), )+
                    _ => None,
                }
            }

            /// The value's stable name.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $( $code::$variant => $name, )+
                }
            }
        }

        /// The first value listed, so a record holding one has a default.
        impl Default for $code {
            fn default() -> Self {
                $code::ALL[0]
            }
        }

        impl Wire for $code {
            fn encode(&self, out: &mut Vec<u8>) {
                self.raw().encode(out);
            }
            fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
                let raw = <$raw>::decode(input)?;
                $code::from_raw(raw).ok_or(WireError::BadTag(raw.to_le_bytes()[0]))
            }
        }
    };
}

/// The one definition. See the module documentation for the layout rules.
macro_rules! provider_schema {
    (
        constants {
            $( $(#[$kmeta:meta])* $konst:ident : $kty:ty = $kval:expr; )+
        }
        codes {
            $( $(#[$cmeta:meta])* $code:ident : $craw:ty { $($codes:tt)+ } )+
        }
        records {
            $(
                $(#[$rmeta:meta])*
                $record:ident { $( $(#[$fmeta:meta])* $field:ident : $fty:ty $([max $cap:expr])? ),* $(,)? }
            )+
        }
        requests {
            $(#[$qtmeta:meta])* $qtags:ident; $(#[$qbmeta:meta])* $qbody:ident;
            $( $(#[$qvmeta:meta])* $qvariant:ident = $qtag:literal => $qrecord:ident, $qname:literal; )+
        }
        replies {
            $(#[$ptmeta:meta])* $ptags:ident; $(#[$pbmeta:meta])* $pbody:ident;
            $( $(#[$pvmeta:meta])* $pvariant:ident = $ptag:literal => $precord:ident, $pname:literal; )+
        }
    ) => {
        $( $(#[$kmeta])* pub const $konst: $kty = $kval; )+

        $( code_set!($(#[$cmeta])* $code : $craw { $($codes)+ }); )+

        $(
            $(#[$rmeta])*
            #[derive(Clone, PartialEq, Eq, Debug, Default)]
            pub struct $record {
                $( $(#[$fmeta])* pub $field: $fty, )*
            }

            impl Wire for $record {
                fn encode(&self, out: &mut Vec<u8>) {
                    let _ = &out;
                    $( Wire::encode(&self.$field, out); )*
                }
                fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
                    let _ = &input;
                    $(
                        $( peek_cap(input, $cap)?; )?
                        let $field = <$fty as Wire>::decode(input)?;
                    )*
                    Ok($record { $($field),* })
                }
            }
        )+

        op_namespace!(
            $(#[$qtmeta])* $qtags; $(#[$qbmeta])* $qbody;
            $( $(#[$qvmeta])* $qvariant = $qtag => $qrecord, $qname; )+
        );
        op_namespace!(
            $(#[$ptmeta])* $ptags; $(#[$pbmeta])* $pbody;
            $( $(#[$pvmeta])* $pvariant = $ptag => $precord, $pname; )+
        );

        /// Every operation tag with its name: the requests in tag order, then the replies in tag order.
        pub const OPS: &[(u16, &str)] = &[ $( ($qtag, $qname), )+ $( ($ptag, $pname), )+ ];
    };
}

provider_schema! {
    constants {
        /// The envelope version this contract speaks.
        ENVELOPE_VERSION: u16 = 1;
        /// The size of an encoded [`Envelope`].
        HEADER_BYTES: usize = 68;
        /// The largest whole frame, header included: the negotiated ABI v2 inbox.
        MAX_FRAME: usize = 65_536;
        /// The most payload bytes one frame carries.
        MAX_PAYLOAD: usize = 61_440;
        /// The most route requests in one solve.
        MAX_REQUESTS: usize = 32;
        /// The most reply pages one solve may answer with.
        MAX_REPLY_PAGES: u32 = 16;
        /// The most edges one route may hold; a longer answer is delegated before any result is published.
        MAX_PATH_EDGES: usize = 16_384;
        /// The most continuation calls one solve may take.
        MAX_CONTINUATIONS: u16 = 16;
        /// The fuel one provider call may burn.
        FUEL_PER_CALL: u64 = 20_000_000;
        /// The fuel one solve may burn across its calls.
        FUEL_PER_SOLVE: u64 = 80_000_000;
        /// The most context bytes an [`ErrorRecord`] carries.
        ERROR_CONTEXT_BYTES: usize = 256;
        /// A page is a square tile of `1 << PAGE_TILE_SHIFT` cells a side.
        PAGE_TILE_SHIFT: u32 = 4;
        /// The projection schema [`OpenRecord::schema`] names.
        PROJECTION_SCHEMA: u16 = 1;
        /// The provider contract a [`ProviderDecl`] speaks.
        PROVIDER_CONTRACT: u16 = 1;
        /// The longest slot name a [`ProviderDecl`] may hold, in bytes.
        MAX_SLOT_BYTES: usize = 64;
        /// Column bit: the per-cell adjacency masks.
        COLUMN_ADJACENCY: u64 = 1 << 0;
        /// Column bit: the jumps (tunnels) of a cell.
        COLUMN_JUMPS: u64 = 1 << 1;
        /// Column bit: the step cost of a cell, in integer milli-cost.
        COLUMN_COST_MS: u64 = 1 << 2;
        /// Column bit: the entry cost of a transit switch.
        COLUMN_SWITCH_ENTRY: u64 = 1 << 3;
        /// The columns projection schema 1 supports: all four, and only all four.
        COLUMNS_V1: u64 = 0b1111;
        /// The demand blocks one `economy.demand@1` call carries: the game's twelve tax blocks.
        MAX_DEMAND_BLOCKS: usize = 12;
        /// The largest modifier magnitude `economy.demand@1` accepts, in milli units (10.0).
        MODIFIER_LIMIT_MILLI: i32 = 10_000;
    }
    codes {
        /// Why a side refused a frame or an operation, carried by an [`ErrorRecord`].
        ErrorCode: u16 {
            /// The header or the payload does not decode, or does not match the frame.
            BadEnvelope = 1 => "bad_envelope",
            /// The operation tag is not one the receiver knows in this state.
            UnknownOp = 2 => "unknown_op",
            /// A page arrived out of order, or a part is missing.
            OutOfOrderPage = 3 => "out_of_order_page",
            /// A delta names a base revision the receiver does not hold.
            MissingBase = 4 => "missing_base",
            /// The sealed digest does not match the applied pages.
            DigestMismatch = 5 => "digest_mismatch",
            /// A count, a length or a quota is over its cap.
            CapacityExceeded = 6 => "capacity_exceeded",
            /// The provider failed in its own code.
            ProviderError = 7 => "provider_error",
        }
        /// What a [`PageRecord`] carries.
        PageKind: u8 {
            /// The cells, their adjacency masks and jumps of one tile.
            Topology = 0 => "topology",
            /// The costs and switch entries of one tile.
            Dynamic = 1 => "dynamic",
            /// The tile no longer has active cells; the body is empty.
            Tombstone = 2 => "tombstone",
        }
        /// The answer of one [`RouteResult`].
        ResultKind: u8 {
            /// A route: its edges, in travel order.
            Path = 0 => "path",
            /// No legal route exists in the pinned revision.
            Unreachable = 1 => "unreachable",
            /// The provider explicitly leaves the request to the game.
            Delegate = 2 => "delegate",
        }
        /// What a [`DemandModifiersReply`] holds.
        DemandAnswer: u8 {
            /// One answer per block, in block order.
            Values = 0 => "values",
            /// No answer: the game runs its own update this once.
            Delegate = 1 => "delegate",
        }
    }
    records {
        /// The 68-byte header of every provider frame.
        Envelope {
            /// [`ENVELOPE_VERSION`].
            version: u16,
            /// The operation: a request tag, or a reply tag (`0x8000 |` the request it answers).
            op: u16,
            /// Reserved; zero.
            flags: u32,
            /// The opaque city generation.
            city: u64,
            /// The opaque provider generation (package and session).
            generation: u64,
            /// Strictly increasing per logical message; never reused after a reload.
            sequence: u64,
            /// The topology revision.
            graph: u64,
            /// The revision of costs, policies, settings and state.
            inputs: u64,
            /// The authoritative simulation step.
            tick: u64,
            /// Zero-based part of this message.
            part: u32,
            /// Total parts of this message.
            count: u32,
            /// Exactly the bytes that follow the header.
            payload_len: u32,
        }
        /// `Open`: the slot, the dimensions, the selected columns and the effective limits.
        OpenRecord {
            /// The `SystemId` of the slot.
            system: u32,
            slot_major: u16,
            /// [`PROJECTION_SCHEMA`].
            schema: u16,
            /// A cell key is `x << cell_shift | z`.
            cell_shift: u8,
            /// Changes only on a city reset or a `cell_shift` change.
            epoch: u32,
            /// The selected column bits ([`COLUMNS_V1`]).
            columns: u64,
            max_requests: u16,
            max_path_edges: u32,
            page_payload: u32,
            reply_pages: u16,
            fuel_per_call: u64,
            fuel_per_solve: u64,
            continuations: u16,
            store_bytes: u32,
        }
        /// `Begin`: a baseline or a delta from an explicit base revision.
        BeginRecord {
            base_graph: u64,
            base_inputs: u64,
            target_graph: u64,
            target_inputs: u64,
            /// The pages that follow before the seal.
            pages: u32,
            /// A baseline replaces everything held; a delta applies on the base.
            baseline: bool,
        }
        /// `Page`: one tile's topology, dynamic columns or tombstone.
        PageRecord {
            kind: PageKind,
            /// The tile id: `(x >> 4) << (cell_shift - 4) | (z >> 4)`.
            page: u32,
            epoch: u32,
            body: Vec<u8> [max MAX_PAYLOAD],
        }
        /// `Seal`: the revision the pages make, and the projection digest the receiver must reproduce.
        SealRecord {
            graph: u64,
            inputs: u64,
            digest: u64,
        }
        /// `Solve`: an ordered, bounded request set against the pinned revision of the envelope.
        SolveRecord {
            requests: Vec<RouteRequest> [max MAX_REQUESTS],
        }
        /// One route request.
        RouteRequest {
            id: u64,
            leg: u8,
            start: RouteRect,
            goal: RouteRect,
            /// The travel types the trip may start with, one bit each.
            start_types: u16,
            /// The travel types the trip may use, one bit each.
            allowed_types: u16,
            max_edges: u32,
            travellers: u32,
            purpose: u8,
        }
        /// A rectangle of cells, edges included.
        RouteRect {
            x1: i16,
            z1: i16,
            x2: i16,
            z2: i16,
        }
        /// `Continue`: resume the staged work of a solve.
        ContinueRecord {
            cursor: u32,
            allowance: u64,
        }
        /// `Cancel`: drop the pending operation of a sequence. Takes effect on the host at once.
        CancelRecord {
            target_sequence: u64,
        }
        /// `Close`: drop the whole session.
        CloseRecord {}
        /// `Ready`: the answer to `Open`.
        ReadyRecord {
            system: u32,
            /// The accepted column bits.
            columns: u64,
            workspace_bytes: u32,
        }
        /// `Ack`: the answer to `Begin`, `Page` and `Seal` (the request in flight under the same sequence).
        AckRecord {
            part: u32,
            /// Nonzero only in the seal's ack: the receiver's projection digest.
            digest: u64,
        }
        /// `Results`: exactly one final answer per request, in request order.
        ResultsRecord {
            results: Vec<RouteResult> [max MAX_REQUESTS],
        }
        /// One answer.
        RouteResult {
            request: u64,
            kind: ResultKind,
            /// The route's edges; empty unless the kind is `Path`.
            edges: Vec<u32> [max MAX_PATH_EDGES],
        }
        /// `Pending`: explicit progress of a solve that needs a `Continue`.
        PendingRecord {
            cursor: u32,
            done: u16,
        }
        /// `Closed`: the answer to `Close`.
        ClosedRecord {}
        /// `Error`: a stable code and bounded context.
        ErrorRecord {
            /// An [`ErrorCode`] as its number; a number this side does not know is kept as is.
            code: u16,
            /// The operation tag that failed.
            op: u16,
            context: Vec<u8> [max ERROR_CONTEXT_BYTES],
        }
        /// The registration declaration of a provider (declaration kind 6, `DECLARE_PROVIDER`).
        ProviderDecl {
            /// The slot without its major, such as `traffic.routes`.
            slot: String [max MAX_SLOT_BYTES],
            major: u16,
            /// [`PROVIDER_CONTRACT`].
            contract: u16,
            /// The workspace the provider needs on top of the projection, in bytes.
            workspace_bytes: u32,
            /// The column bits the provider reads.
            columns: u64,
        }
        /// `DemandModifiers`: the facts of one tax and economy modifier update of `economy.demand@1`, one block per
        /// demand in the game's fixed block order. Every `_milli` field is the value times 1000, rounded half to even.
        DemandModifiersRecord {
            /// The `SystemId` of the slot.
            system: u32,
            /// The game date, as its day number.
            date_day: u32,
            /// The neutral tax rate, floored at 0.1.
            neutral_floor_milli: i32,
            blocks: Vec<DemandBlockFacts> [max MAX_DEMAND_BLOCKS],
        }
        /// The facts of one demand block.
        DemandBlockFacts {
            /// The demand's id.
            demand: u32,
            /// The demand's type.
            demand_type: u32,
            /// The minimum, maximum and average of the block's tax history over the history window.
            tax_min_milli: i32,
            tax_max_milli: i32,
            tax_avg_milli: i32,
            /// The cumulative ordinance factor of the block.
            ordinance_factor_milli: i32,
            /// The nation's economy modifier for the demand's type.
            nation_economy_milli: i32,
            /// The city's stored economy modifier the game adds for this block; zero when it adds none.
            stored_economy_milli: i32,
            /// The demand's supply and demand values, rounded.
            supply: i32,
            demand_value: i32,
        }
        /// The answer to `DemandModifiers`: values for every block, or a delegation to the game.
        DemandModifiersReply {
            kind: DemandAnswer,
            /// Empty for a delegation.
            values: Vec<DemandBlockAnswer> [max MAX_DEMAND_BLOCKS],
        }
        /// The modifiers of one demand block.
        DemandBlockAnswer {
            /// The block's demand id, as in the facts.
            demand: u32,
            tax_modifier_milli: i32,
            economy_modifier_milli: i32,
        }
    }
    requests {
        /// The request namespace: what the host sends a provider.
        ProviderOp;
        /// A request payload, by operation.
        RequestBody;
        Open = 1 => OpenRecord, "open";
        Begin = 2 => BeginRecord, "begin";
        Page = 3 => PageRecord, "page";
        Seal = 4 => SealRecord, "seal";
        Solve = 5 => SolveRecord, "solve";
        Continue = 6 => ContinueRecord, "continue";
        Cancel = 7 => CancelRecord, "cancel";
        Close = 8 => CloseRecord, "close";
        DemandModifiers = 9 => DemandModifiersRecord, "demand_modifiers";
    }
    replies {
        /// The reply namespace: `0x8000 |` the tag of the request answered; `Error` answers any.
        ProviderReply;
        /// A reply payload, by operation.
        ReplyBody;
        Ready = 0x8001 => ReadyRecord, "ready";
        Ack = 0x8003 => AckRecord, "ack";
        Results = 0x8005 => ResultsRecord, "results";
        Pending = 0x8006 => PendingRecord, "pending";
        Closed = 0x8008 => ClosedRecord, "closed";
        DemandModifiers = 0x8009 => DemandModifiersReply, "modifiers";
        Error = 0x80FF => ErrorRecord, "error";
    }
}

impl Envelope {
    /// The header of a frame. Every 68 bytes are a header; [`check_header`] says whether it is acceptable.
    #[must_use]
    pub fn read(header: &[u8; HEADER_BYTES]) -> Envelope {
        let mut input: &[u8] = header;
        // 68 bytes always hold the twelve fixed-width fields, so decoding cannot run short.
        Envelope::decode(&mut input).unwrap_or_default()
    }
}

/// Whether a header is acceptable on its own: the version, zero flags, a part inside a nonzero count, and a payload
/// length within [`MAX_PAYLOAD`]. A function of the 68 bytes only, so it runs before any allocation.
///
/// # Errors
/// [`ErrorCode::BadEnvelope`] for a wrong version, a set flag or a bad part; [`ErrorCode::CapacityExceeded`] for a
/// payload over the cap.
pub fn check_header(header: &Envelope) -> Result<(), ErrorCode> {
    if header.version != ENVELOPE_VERSION || header.flags != 0 || header.count == 0 || header.part >= header.count {
        return Err(ErrorCode::BadEnvelope);
    }
    if usize::try_from(header.payload_len).map_or(true, |len| len > MAX_PAYLOAD) {
        return Err(ErrorCode::CapacityExceeded);
    }
    Ok(())
}

/// Splits a frame into its checked header and its payload, which is exactly `payload_len` bytes.
///
/// # Errors
/// [`ErrorCode::CapacityExceeded`] for a frame over [`MAX_FRAME`] or a payload over [`MAX_PAYLOAD`];
/// [`ErrorCode::BadEnvelope`] for a frame shorter than the header, a header [`check_header`] refuses, or a payload
/// length that does not match the bytes that follow.
pub fn read_frame(frame: &[u8]) -> Result<(Envelope, &[u8]), ErrorCode> {
    if frame.len() > MAX_FRAME {
        return Err(ErrorCode::CapacityExceeded);
    }
    let (Some(header), payload) = (frame.first_chunk::<HEADER_BYTES>(), frame.get(HEADER_BYTES..).unwrap_or(&[]))
    else {
        return Err(ErrorCode::BadEnvelope);
    };
    let header = Envelope::read(header);
    check_header(&header)?;
    if usize::try_from(header.payload_len).ok() != Some(payload.len()) {
        return Err(ErrorCode::BadEnvelope);
    }
    Ok((header, payload))
}

/// Appends one frame: `header` with its `payload_len` set to the encoded size of `payload`, then the payload.
///
/// # Errors
/// [`ErrorCode::CapacityExceeded`] when the payload is over [`MAX_PAYLOAD`] (split before encoding);
/// [`ErrorCode::BadEnvelope`] when the header is refused by [`check_header`]. `out` is left as it was.
pub fn write_frame(mut header: Envelope, payload: &impl Wire, out: &mut Vec<u8>) -> Result<(), ErrorCode> {
    let start = out.len();
    out.resize(start + HEADER_BYTES, 0);
    payload.encode(out);
    let len = out.len() - start - HEADER_BYTES;
    header.payload_len = match u32::try_from(len) {
        Ok(len) if len as usize <= MAX_PAYLOAD => len,
        _ => {
            out.truncate(start);
            return Err(ErrorCode::CapacityExceeded);
        }
    };
    if let Err(code) = check_header(&header) {
        out.truncate(start);
        return Err(code);
    }
    let mut encoded = Vec::with_capacity(HEADER_BYTES);
    header.encode(&mut encoded);
    out[start..start + HEADER_BYTES].copy_from_slice(&encoded);
    Ok(())
}
