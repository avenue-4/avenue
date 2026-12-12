//! A flat-demand economy guest for `economy.demand@1`: a linear tax curve and nothing else.
//!
//! Per block: `tax = clamp(1000 - K * (tax_avg_milli - neutral_floor_milli) / 1000, LO, HI)` and
//! `economy = nation_economy_milli`. Integer math in `i64` (no overflow), division truncating toward zero. No ledger,
//! no state: the answer is a pure function of the facts.

use avenue_mod_api::provider::economy::{Answer, DemandBlockAnswer, DemandModel};
use avenue_mod_api::provider::schema::DemandModifiersRecord;
use avenue_mod_api::provider::sdk::ProviderError;
use avenue_mod_api::{Hooks, Registrar};

/// Slope: milli of modifier lost per one full tax point (1000 milli) above the neutral rate.
pub const K: i64 = 500;
/// Lowest tax modifier, milli (0.2).
pub const LO: i64 = 200;
/// Highest tax modifier, milli (2.0).
pub const HI: i64 = 2_000;

/// The tax modifier for one block's average tax and the neutral floor, both milli.
#[must_use]
pub fn tax_modifier(tax_avg_milli: i32, neutral_floor_milli: i32) -> i32 {
    let delta = i64::from(tax_avg_milli) - i64::from(neutral_floor_milli);
    let raw = 1_000 - K * delta / 1_000;
    i32::try_from(raw.clamp(LO, HI)).unwrap_or(1_000)
}

/// The mod instance: registers nothing.
#[derive(Default)]
pub struct FlatMod;

impl Hooks for FlatMod {
    fn register(&self, _registrar: &mut dyn Registrar) {}
}

/// The demand model: stateless.
#[derive(Default)]
pub struct FlatDemand;

impl DemandModel for FlatDemand {
    fn modifiers(
        &mut self,
        facts: &DemandModifiersRecord,
        out: &mut Vec<DemandBlockAnswer>,
    ) -> Result<Answer, ProviderError> {
        out.extend(facts.blocks.iter().map(|block| DemandBlockAnswer {
            demand: block.demand,
            tax_modifier_milli: tax_modifier(block.tax_avg_milli, facts.neutral_floor_milli),
            economy_modifier_milli: block.nation_economy_milli,
        }));
        Ok(Answer::Values)
    }
}

avenue_mod_api::export!(FlatMod, economy = FlatDemand);

#[cfg(test)]
mod tests {
    use super::*;
    use avenue_mod_api::provider::economy::{DemandBlockFacts, DemandHarness};

    fn block(demand: u32, tax_avg_milli: i32, nation: i32) -> DemandBlockFacts {
        DemandBlockFacts {
            demand,
            demand_type: demand & 0xffff,
            tax_avg_milli,
            nation_economy_milli: nation,
            ..DemandBlockFacts::default()
        }
    }

    fn ask(floor: i32, blocks: Vec<DemandBlockFacts>) -> Vec<(i32, i32)> {
        let facts = DemandModifiersRecord { system: 1, date_day: 730_000, neutral_floor_milli: floor, blocks };
        let mut harness = DemandHarness::new((economy_entry())());
        let reply = harness.ask(&facts).expect("a valid answer");
        assert_eq!(reply.kind, Answer::Values);
        reply.values.iter().map(|v| (v.tax_modifier_milli, v.economy_modifier_milli)).collect()
    }

    /// Floor 9000, averages 9000 / 11000 / 7000: deltas 0 / 2000 / -2000: 1000; 1000 - 500*2000/1000 = 0 clamps up to
    /// 200; 1000 + 1000 = 2000 sits exactly on HI. Economy passes the nation value through.
    #[test]
    fn interior_and_both_clamps() {
        let got =
            ask(9_000, vec![block(0x2_1010, 9_000, 0), block(0x2_1020, 11_000, 300), block(0x2_1030, 7_000, -250)]);
        assert_eq!(got, vec![(1_000, 0), (200, 300), (2_000, -250)]);
    }

    /// Floor 9000, averages 10000 / 8000 / 9001: 500*1000/1000 = 500 gives 500; -500 gives 1500; delta 1 gives
    /// 500*1/1000 = 0 (truncation), so 1000.
    #[test]
    fn linear_interior_and_truncation() {
        let got = ask(9_000, vec![block(1, 10_000, 5), block(2, 8_000, 10_000), block(3, 9_001, -10_000)]);
        assert_eq!(got, vec![(500, 5), (1_500, 10_000), (1_000, -10_000)]);
    }

    /// Floor 100 (the minimum), average 0: delta -100, 500*-100/1000 = -50, so 1050. Extreme
    /// average i32::MAX clamps to LO and i32::MIN clamps to HI without overflow.
    #[test]
    fn floor_edge_and_extremes() {
        let got = ask(100, vec![block(1, 0, 0), block(2, i32::MAX, 0), block(3, i32::MIN, 0), block(4, 100, 0)]);
        assert_eq!(got, vec![(1_050, 0), (200, 0), (2_000, 0), (1_000, 0)]);
    }

    /// Twelve blocks and an empty update both validate and keep block order.
    #[test]
    fn twelve_blocks_and_none() {
        let blocks: Vec<_> = (0..12).map(|at| block(0x2_1010 + at, 9_000, 0)).collect();
        assert_eq!(ask(9_000, blocks).len(), 12);
        assert!(ask(9_000, vec![]).is_empty());
    }
}
