//! The economy slot `economy.demand@1`: what a demand model implements, the rules every answer keeps, the guest's
//! handler of one call, and a native harness.
//!
//! The slot is light: the host asks its owner once per tax and economy modifier update, synchronously, with one
//! [`DemandModifiersRecord`] frame ([`ProviderOp::DemandModifiers`]) on the provider hook of the owner's main
//! instance, and the guest answers one [`DemandModifiersReply`] frame ([`ProviderReply::DemandModifiers`]) or an
//! [`ErrorRecord`]. Every value is milli fixed point (the host divides by 1000), so no NaN crosses.
//!
//! [`validate_modifiers`] is the one rule set: the guest checks its own answer with it before replying, the host
//! checks what crossed with it, and [`DemandHarness`] checks with it natively.
//!
//! # What the numbers mean
//!
//! * **Units.** Every modifier is an integer in milli: the host sets `milli / 1000` as the game's `f32` modifier
//!   (`update_tax_and_economy_modifiers` in `crates/av-sim/src/demand_simulator.rs`). So `1000` is the factor 1.0,
//!   `500` is 0.5 and `-250` is -0.25. The host applies the value as it is: it does not round, scale or clamp it
//!   (the one bound is the range below).
//! * **Range.** A tax or economy modifier must lie within `-MODIFIER_LIMIT_MILLI..=MODIFIER_LIMIT_MILLI`
//!   (-10_000..=10_000, that is -10.0..=10.0), both ends included. One value outside it makes the whole answer a
//!   [`ModifierFault::Range`]; the host then faults the owner and keeps the modifiers it last committed (see
//!   [`validate_modifiers`]). Clamp in the guest.
//! * **Rounding of facts.** The host carries each fact times 1000 as an `i32`, rounded half to even (`2.5` milli is
//!   `2`, `3.5` is `4`), saturating at the `i32` ends, with NaN carried as 0. `supply` and `demand_value` are not
//!   milli: they are whole units, rounded half to even the same way.
//! * **Rounding of answers.** The host expects no particular rounding: an answer is already an integer in milli, so
//!   any rule that ends in an `i32` within the range is taken as it is. Pick one and keep it integer-only (`i64`
//!   intermediates, an explicit rounding or truncation), so the answer is the same on every machine.
//! * **Stored and nation economy.** The game's own economy modifier of a block is the nation's value
//!   ([`DemandBlockFacts::nation_economy_milli`]) plus, for the commercial and industrial blocks, the city's stored
//!   value ([`DemandBlockFacts::stored_economy_milli`], zero on every other block). An answer replaces the sum, it
//!   does not add to it: the host sets exactly `economy_modifier_milli`. To keep the game's economy modifier, answer
//!   `nation_economy_milli + stored_economy_milli` (mind the range); answering the nation value alone drops the
//!   stored part.
//! * **Tax.** The game's own tax modifier is its tax curve of the block's highest tax in the window times 0.1
//!   over the neutral floor ([`DemandModifiersRecord::neutral_floor_milli`], the neutral rate floored at 0.1) plus the
//!   ordinance factor minus 1 ([`DemandBlockFacts::ordinance_factor_milli`] is the factor, so `1000` adds nothing).
//!   An answer replaces all of it: the host sets exactly `tax_modifier_milli`.
//! * **Delegate.** [`Answer::Delegate`] with no values means the game runs its own update once, this time; the
//!   next update asks again. An error reply or a rule fault is different: the owner is switched off and the game
//!   keeps the modifiers it last committed instead of resuming its own update.
//!
//! # Example
//!
//! A model that keeps the game's economy modifier and sets the tax modifier from the average tax, driven through a
//! real frame by [`DemandHarness`]:
//!
//! ```
//! use avenue_mod_api::provider::economy::{Answer, DemandBlockAnswer, DemandHarness, DemandModel};
//! use avenue_mod_api::provider::schema::{DemandBlockFacts, DemandModifiersRecord};
//! use avenue_mod_api::provider::sdk::ProviderError;
//!
//! #[derive(Default)]
//! struct Flat;
//! impl DemandModel for Flat {
//!     fn modifiers(
//!         &mut self,
//!         facts: &DemandModifiersRecord,
//!         out: &mut Vec<DemandBlockAnswer>,
//!     ) -> Result<Answer, ProviderError> {
//!         for block in &facts.blocks {
//!             // Integer math; 1000 milli is 1.0. One point of tax over the floor takes half a point off.
//!             let over = i64::from(block.tax_avg_milli) - i64::from(facts.neutral_floor_milli);
//!             let tax = (1000 - over / 2).clamp(200, 2000) as i32;
//!             // The game's economy modifier is nation + stored; an answer replaces it, so add both.
//!             let economy = block.nation_economy_milli.saturating_add(block.stored_economy_milli);
//!             out.push(DemandBlockAnswer {
//!                 demand: block.demand,
//!                 tax_modifier_milli: tax,
//!                 economy_modifier_milli: economy.clamp(-10_000, 10_000),
//!             });
//!         }
//!         Ok(Answer::Values)
//!     }
//! }
//!
//! let block = DemandBlockFacts {
//!     demand: 0x2_4100,
//!     demand_type: 0x4100,
//!     tax_avg_milli: 2_000,
//!     nation_economy_milli: 900,
//!     stored_economy_milli: 150,
//!     ..DemandBlockFacts::default()
//! };
//! let facts = DemandModifiersRecord { neutral_floor_milli: 1_000, blocks: vec![block], ..Default::default() };
//! let answer = DemandHarness::new(Box::new(Flat)).ask(&facts).expect("a valid answer");
//! assert_eq!(answer.kind, Answer::Values);
//! assert_eq!(answer.values[0].tax_modifier_milli, 500);
//! assert_eq!(answer.values[0].economy_modifier_milli, 1_050);
//! ```

use super::guest::{error, reply};
use super::schema::{
    DemandModifiersRecord, DemandModifiersReply, ENVELOPE_VERSION, Envelope, ErrorCode, ErrorRecord, HEADER_BYTES,
    MODIFIER_LIMIT_MILLI, PROVIDER_CONTRACT, ProviderDecl, ProviderOp, ProviderReply, read_frame, write_frame,
};
use super::sdk::ProviderError;
use super::testing::HarnessError;
use crate::wire::from_bytes;

pub use super::schema::{DemandAnswer as Answer, DemandBlockAnswer, DemandBlockFacts};

/// The slot a [`DemandModel`] implements.
pub const DEMAND_SLOT: &str = "economy.demand";
/// Its major.
pub const DEMAND_MAJOR: u16 = 1;

/// The behaviour of the slot `economy.demand@1`: the tax and economy modifiers of the game's demand blocks.
pub trait DemandModel {
    /// Answers the modifiers of every block of `facts`, in block order, into `out` (empty on entry), and says
    /// whether they are values or leave this update to the game ([`Answer::Delegate`], with `out` left empty).
    ///
    /// # Errors
    /// A [`ProviderError`]; the host then gets an error reply and keeps the modifiers it last committed.
    fn modifiers(
        &mut self,
        facts: &DemandModifiersRecord,
        out: &mut Vec<DemandBlockAnswer>,
    ) -> Result<Answer, ProviderError>;
}

/// Makes the module's demand model.
pub type MakeDemand = fn() -> Box<dyn DemandModel>;

/// Why an answer breaks the slot's rules.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ModifierFault {
    /// Values that are not exactly one per block, or a delegation that carries values.
    Count,
    /// An answer names another demand than the block in its place.
    Order,
    /// A modifier outside `-MODIFIER_LIMIT_MILLI..=MODIFIER_LIMIT_MILLI`.
    Range,
}

impl ModifierFault {
    /// The fault as bounded error context.
    #[must_use]
    pub const fn why(self) -> &'static str {
        match self {
            ModifierFault::Count => "the answer does not hold one value per block",
            ModifierFault::Order => "the answer names its demands out of block order",
            ModifierFault::Range => "a modifier is outside the slot's range",
        }
    }
}

/// Checks an answer against the facts it answers: a delegation carries no values; values are one per block, naming
/// the block's demand in the block's place, each modifier within [`MODIFIER_LIMIT_MILLI`] either side of zero.
///
/// # Errors
/// The first [`ModifierFault`] found.
pub fn validate_modifiers(facts: &DemandModifiersRecord, reply: &DemandModifiersReply) -> Result<(), ModifierFault> {
    let expected = match reply.kind {
        Answer::Values => facts.blocks.len(),
        Answer::Delegate => 0,
    };
    if reply.values.len() != expected {
        return Err(ModifierFault::Count);
    }
    let limit = -MODIFIER_LIMIT_MILLI..=MODIFIER_LIMIT_MILLI;
    for (block, answer) in facts.blocks.iter().zip(&reply.values) {
        if answer.demand != block.demand {
            return Err(ModifierFault::Order);
        }
        if !limit.contains(&answer.tax_modifier_milli) || !limit.contains(&answer.economy_modifier_milli) {
            return Err(ModifierFault::Range);
        }
    }
    Ok(())
}

/// The provider declaration (declaration kind 6) of a module implementing [`DEMAND_SLOT`]: it reads no route
/// projection, so it names no columns and no workspace.
#[must_use]
pub fn economy_decl() -> ProviderDecl {
    ProviderDecl {
        slot: DEMAND_SLOT.to_owned(),
        major: DEMAND_MAJOR,
        contract: PROVIDER_CONTRACT,
        workspace_bytes: 0,
        columns: 0,
    }
}

/// Runs one call of the slot against `model` and leaves one reply frame in `out` (cleared first); whether there is
/// a reply. The reply echoes the request's identity; a refused frame, another operation, facts that do not decode, a
/// failing model or an answer [`validate_modifiers`] refuses all give an [`ErrorRecord`].
pub fn respond(model: &mut dyn DemandModel, input: &[u8], out: &mut Vec<u8>) -> bool {
    out.clear();
    let (header, payload) = match read_frame(input) {
        Ok(request) => request,
        Err(code) => {
            let header = input.first_chunk::<HEADER_BYTES>().map(Envelope::read).unwrap_or_default();
            return error(&header, code, b"the frame is refused", out);
        }
    };
    if ProviderOp::from_tag(header.op) != Some(ProviderOp::DemandModifiers) {
        return error(&header, ErrorCode::UnknownOp, b"not an economy operation", out);
    }
    let Ok(facts) = from_bytes::<DemandModifiersRecord>(payload) else {
        return error(&header, ErrorCode::BadEnvelope, b"the payload does not decode", out);
    };
    let mut values = Vec::with_capacity(facts.blocks.len());
    let Ok(kind) = model.modifiers(&facts, &mut values) else {
        return error(&header, ErrorCode::ProviderError, b"the demand model failed", out);
    };
    let answer = DemandModifiersReply { kind, values };
    if let Err(fault) = validate_modifiers(&facts, &answer) {
        return error(&header, ErrorCode::ProviderError, fault.why().as_bytes(), out);
    }
    reply(&header, ProviderReply::DemandModifiers, &answer, out)
}

/// A demand model driven natively, as the host calls its owner: each request goes through a real frame, and the
/// reply is checked for the echoed identity and with [`validate_modifiers`].
pub struct DemandHarness {
    model: Box<dyn DemandModel>,
    sequence: u64,
    frame: Vec<u8>,
    reply: Vec<u8>,
}

impl DemandHarness {
    #[must_use]
    pub fn new(model: Box<dyn DemandModel>) -> DemandHarness {
        DemandHarness { model, sequence: 0, frame: Vec::new(), reply: Vec::new() }
    }

    /// Asks the model for the modifiers of `facts`.
    ///
    /// # Errors
    /// [`HarnessError::Guest`] for an error reply, [`HarnessError::Empty`] for no reply, and
    /// [`HarnessError::Malformed`] for a reply that breaks the envelope or the slot's rules.
    pub fn ask(&mut self, facts: &DemandModifiersRecord) -> Result<DemandModifiersReply, HarnessError> {
        self.sequence += 1;
        let header = Envelope {
            version: ENVELOPE_VERSION,
            op: ProviderOp::DemandModifiers.tag(),
            city: 1,
            generation: 1,
            sequence: self.sequence,
            part: 0,
            count: 1,
            ..Envelope::default()
        };
        self.frame.clear();
        write_frame(header.clone(), facts, &mut self.frame)
            .map_err(|_| HarnessError::Malformed("the facts do not fit one frame"))?;
        if !respond(self.model.as_mut(), &self.frame, &mut self.reply) {
            return Err(HarnessError::Empty);
        }
        let (echo, payload) =
            read_frame(&self.reply).map_err(|_| HarnessError::Malformed("the reply frame is refused"))?;
        if (echo.city, echo.generation, echo.sequence, echo.part, echo.count)
            != (header.city, header.generation, header.sequence, 0, 1)
        {
            return Err(HarnessError::Malformed("the reply does not echo the request"));
        }
        match ProviderReply::from_tag(echo.op) {
            Some(ProviderReply::DemandModifiers) => {
                let answer = from_bytes::<DemandModifiersReply>(payload)
                    .map_err(|_| HarnessError::Malformed("the reply does not decode"))?;
                validate_modifiers(facts, &answer).map_err(|fault| HarnessError::Malformed(fault.why()))?;
                Ok(answer)
            }
            Some(ProviderReply::Error) => Err(from_bytes::<ErrorRecord>(payload)
                .map_or(HarnessError::Malformed("the error does not decode"), HarnessError::Guest)),
            _ => Err(HarnessError::Malformed("the reply is not a modifier reply")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::guest::Driver;
    use crate::provider::schema::{DemandModifiersRecord, MAX_DEMAND_BLOCKS};
    use crate::provider::sdk::{RouteWriter, TrafficRoutes, TrafficWorld, Trip};
    use crate::wire::{Wire, WireError, to_bytes};

    fn block(demand: u32) -> DemandBlockFacts {
        DemandBlockFacts { demand, demand_type: demand & 0xffff, ..DemandBlockFacts::default() }
    }

    fn facts(demands: &[u32]) -> DemandModifiersRecord {
        DemandModifiersRecord {
            system: 7,
            date_day: 730_000,
            neutral_floor_milli: 9_000,
            blocks: demands.iter().copied().map(block).collect(),
        }
    }

    fn answer(demand: u32, tax: i32, economy: i32) -> DemandBlockAnswer {
        DemandBlockAnswer { demand, tax_modifier_milli: tax, economy_modifier_milli: economy }
    }

    fn values(answers: Vec<DemandBlockAnswer>) -> DemandModifiersReply {
        DemandModifiersReply { kind: Answer::Values, values: answers }
    }

    /// Behaviour: the validator takes one in-range value per block in block order and a bare delegation; it refuses
    /// swapped demands (`Order`), a modifier one milli past the limit on either side and in either field (`Range`),
    /// a missing or extra value or a delegation carrying values (`Count`). Thirteen blocks or thirteen answers are
    /// refused from the count prefix, before any item is decoded.
    /// Why: the host assigns the values by position into the game's twelve fixed blocks; a reordered or unbounded
    /// answer would silently move demand between zones.
    #[test]
    fn validator_refuses_reordered_and_out_of_range() {
        let facts = facts(&[0x2_1010, 0x2_1020]);
        let good = values(vec![answer(0x2_1010, -10_000, 10_000), answer(0x2_1020, 0, 1)]);
        assert_eq!(validate_modifiers(&facts, &good), Ok(()), "the limits themselves are in range");
        let delegate = DemandModifiersReply { kind: Answer::Delegate, values: vec![] };
        assert_eq!(validate_modifiers(&facts, &delegate), Ok(()));

        let swapped = values(vec![answer(0x2_1020, 0, 0), answer(0x2_1010, 0, 0)]);
        assert_eq!(validate_modifiers(&facts, &swapped), Err(ModifierFault::Order));
        for (tax, economy) in [(10_001, 0), (-10_001, 0), (0, 10_001), (0, -10_001)] {
            let over = values(vec![answer(0x2_1010, 0, 0), answer(0x2_1020, tax, economy)]);
            assert_eq!(validate_modifiers(&facts, &over), Err(ModifierFault::Range), "{tax} {economy}");
        }
        let short = values(vec![answer(0x2_1010, 0, 0)]);
        assert_eq!(validate_modifiers(&facts, &short), Err(ModifierFault::Count));
        let long = values(vec![answer(0x2_1010, 0, 0), answer(0x2_1020, 0, 0), answer(0x2_1030, 0, 0)]);
        assert_eq!(validate_modifiers(&facts, &long), Err(ModifierFault::Count));
        let loaded = DemandModifiersReply { kind: Answer::Delegate, values: good.values.clone() };
        assert_eq!(validate_modifiers(&facts, &loaded), Err(ModifierFault::Count));

        // A count prefix of 13 with no items behind it: refused as too large, not as truncated.
        let mut thirteen = Vec::new();
        for field in [7u32, 730_000, 9_000] {
            field.encode(&mut thirteen);
        }
        let count = u32::try_from(MAX_DEMAND_BLOCKS + 1).expect("13 fits");
        count.encode(&mut thirteen);
        assert_eq!(from_bytes::<DemandModifiersRecord>(&thirteen), Err(WireError::TooLarge));
        let mut answers = vec![Answer::Values.raw()];
        count.encode(&mut answers);
        assert_eq!(from_bytes::<DemandModifiersReply>(&answers), Err(WireError::TooLarge));
        let twelve: Vec<u32> = (0..12).map(|at| 0x2_1010 + at).collect();
        let full = self::facts(&twelve);
        assert_eq!(from_bytes::<DemandModifiersRecord>(&to_bytes(&full)), Ok(full));
    }

    /// A model that answers each block's nation modifier plus a fixed housing premium, or delegates, or breaks a rule.
    #[derive(Clone, Copy)]
    enum Housing {
        Premium(i32),
        Delegate,
        Swapped,
        Fails,
    }

    impl DemandModel for Housing {
        fn modifiers(
            &mut self,
            facts: &DemandModifiersRecord,
            out: &mut Vec<DemandBlockAnswer>,
        ) -> Result<Answer, ProviderError> {
            match *self {
                Housing::Premium(premium) => {
                    out.extend(facts.blocks.iter().map(|block| {
                        answer(block.demand, block.tax_avg_milli / 10, block.nation_economy_milli + premium)
                    }));
                    Ok(Answer::Values)
                }
                Housing::Delegate => Ok(Answer::Delegate),
                Housing::Swapped => {
                    out.extend(facts.blocks.iter().rev().map(|block| answer(block.demand, 0, 0)));
                    Ok(Answer::Values)
                }
                Housing::Fails => Err(ProviderError::Internal(3)),
            }
        }
    }

    /// Behaviour: through real frames, a model's values come back validated and in block order, a delegation comes
    /// back bare, and a model that breaks a rule or fails gives a `provider_error` record naming the operation,
    /// never values.
    /// Why: the guest checks its own answer with the host's rule set, so a broken model is a clear fault, not a
    /// silently wrong demand.
    #[test]
    fn the_harness_drives_a_demand_model_through_frames() {
        let mut facts = facts(&[0x2_1010, 0x2_3110]);
        facts.blocks[0].tax_avg_milli = 4_000;
        facts.blocks[0].nation_economy_milli = 1_000;
        facts.blocks[1].nation_economy_milli = -2_000;
        let premium = DemandHarness::new(Box::new(Housing::Premium(250))).ask(&facts);
        assert_eq!(premium, Ok(values(vec![answer(0x2_1010, 400, 1_250), answer(0x2_3110, 0, -1_750)])));
        let delegate = DemandHarness::new(Box::new(Housing::Delegate)).ask(&facts);
        assert_eq!(delegate, Ok(DemandModifiersReply { kind: Answer::Delegate, values: vec![] }));
        for (model, context) in [
            (Housing::Swapped, ModifierFault::Order.why().as_bytes()),
            (Housing::Fails, b"the demand model failed".as_slice()),
            (Housing::Premium(20_000), ModifierFault::Range.why().as_bytes()),
        ] {
            let refused = DemandHarness::new(Box::new(model)).ask(&facts);
            let expected = ErrorRecord {
                code: ErrorCode::ProviderError.raw(),
                op: ProviderOp::DemandModifiers.tag(),
                context: context.to_vec(),
            };
            assert_eq!(refused, Err(HarnessError::Guest(expected)));
        }
    }

    /// A route provider that never routes: the shape of a guest built before the economy slot.
    struct RoutesOnly;

    impl TrafficRoutes for RoutesOnly {
        fn solve(
            &mut self,
            _world: &dyn TrafficWorld,
            _trips: &[Trip],
            _out: &mut dyn RouteWriter,
        ) -> Result<(), ProviderError> {
            Err(ProviderError::Internal(1))
        }
    }

    fn demand_frame(facts: &DemandModifiersRecord) -> Vec<u8> {
        let header = Envelope {
            version: ENVELOPE_VERSION,
            op: ProviderOp::DemandModifiers.tag(),
            sequence: 5,
            part: 0,
            count: 1,
            ..Envelope::default()
        };
        let mut frame = Vec::new();
        write_frame(header, facts, &mut frame).expect("the facts fit");
        frame
    }

    fn error_of(out: &[u8]) -> (Envelope, ErrorRecord) {
        let (header, payload) = read_frame(out).expect("one reply frame");
        assert_eq!(header.op, ProviderReply::Error.tag());
        (header, from_bytes(payload).expect("an error record"))
    }

    /// Behaviour: a route-only driver answers the demand operation with `unknown_op` echoing sequence and operation,
    /// whether or not its session is open; the demand handler answers a route operation with `unknown_op` too.
    /// Why: a guest built before the economy slot must refuse it clearly, never route on its bytes, and the two slots'
    /// handlers never read each other's operations.
    #[test]
    fn a_route_only_guest_answers_unknown_op_to_the_demand_operation() {
        let frame = demand_frame(&facts(&[0x2_1010]));
        let mut out = Vec::new();
        let mut driver = Driver::new(Box::new(RoutesOnly));
        assert!(driver.handle(&frame, &mut out));
        let (header, record) = error_of(&out);
        assert_eq!((header.sequence, record.code, record.op), (5, ErrorCode::UnknownOp.raw(), 9));

        let close =
            Envelope { version: ENVELOPE_VERSION, op: ProviderOp::Close.tag(), count: 1, ..Envelope::default() };
        let mut close_frame = Vec::new();
        write_frame(close, &crate::provider::schema::CloseRecord {}, &mut close_frame).expect("fits");
        assert!(respond(&mut Housing::Delegate, &close_frame, &mut out));
        let (_, record) = error_of(&out);
        assert_eq!((record.code, record.op), (ErrorCode::UnknownOp.raw(), ProviderOp::Close.tag()));
    }

    /// Behaviour: a guest with only a demand model answers the demand operation through `dispatch`, with a fresh model
    /// per call, and answers no route operation; a guest with only a route provider answers the demand operation with
    /// `unknown_op`. The economy declaration names `economy.demand@1` with no columns and no workspace.
    /// Why: `export!(Mod, economy = Model)` routes by operation tag to the second maker, and the declaration is what
    /// the loader checks against the manifest's `[[providers]]`.
    #[test]
    fn dispatch_routes_the_demand_operation_to_the_economy_maker() {
        use crate::provider::guest::{dispatch, install, install_economy};
        let frame = demand_frame(&facts(&[0x2_1010]));
        let mut out = Vec::new();
        install(|| Box::new(RoutesOnly));
        assert!(dispatch(&frame, &mut out));
        assert_eq!(error_of(&out).1.code, ErrorCode::UnknownOp.raw());

        install_economy(|| Box::new(Housing::Premium(5)));
        assert!(dispatch(&frame, &mut out));
        let (header, payload) = read_frame(&out).expect("one reply frame");
        assert_eq!((header.op, header.sequence), (0x8009, 5));
        let answered: DemandModifiersReply = from_bytes(payload).expect("a modifier reply");
        assert_eq!(answered, values(vec![answer(0x2_1010, 0, 5)]));

        let decl = economy_decl();
        assert_eq!((decl.slot.as_str(), decl.major, decl.contract), ("economy.demand", 1, 1));
        assert_eq!((decl.workspace_bytes, decl.columns), (0, 0));
    }

    #[derive(Default)]
    struct Plain;
    impl crate::Hooks for Plain {
        fn register(&self, _registrar: &mut dyn crate::Registrar) {}
    }

    #[derive(Default)]
    struct Flat;
    impl DemandModel for Flat {
        fn modifiers(
            &mut self,
            facts: &DemandModifiersRecord,
            out: &mut Vec<DemandBlockAnswer>,
        ) -> Result<Answer, ProviderError> {
            out.extend(facts.blocks.iter().map(|block| answer(block.demand, 100, 200)));
            Ok(Answer::Values)
        }
    }

    mod exported {
        crate::export!(super::Plain, economy = super::Flat);
    }

    /// Behaviour: `export!(Mod, economy = Model)` gives the mod's entry and a native maker of its demand model that
    /// the harness drives.
    /// Why: a provider crate tests its model natively against the same maker its wasm module installs.
    #[test]
    fn export_with_an_economy_model_gives_its_maker() {
        assert_eq!(exported::mod_entry().api, crate::API);
        let mut harness = DemandHarness::new((exported::economy_entry())());
        let answered = harness.ask(&facts(&[0x2_4100])).expect("values");
        assert_eq!(answered, values(vec![answer(0x2_4100, 100, 200)]));
    }
}
